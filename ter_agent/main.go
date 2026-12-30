// Ter agent: an optional helper for servers. It reports health and keeps long tasks running.
// It can start programs, so it listens on localhost only and every request needs the token.
package main

import (
	"bufio"
	"cmp"
	"crypto/rand"
	"crypto/subtle"
	"encoding/json"
	"errors"
	"flag"
	"fmt"
	"log"
	"net"
	"net/http"
	"os"
	"os/exec"
	"path/filepath"
	"regexp"
	"slices"
	"strconv"
	"strings"
	"sync"
	"syscall"
	"time"

	"github.com/shirou/gopsutil/v3/cpu"
	"github.com/shirou/gopsutil/v3/disk"
	"github.com/shirou/gopsutil/v3/host"
	"github.com/shirou/gopsutil/v3/mem"
	psnet "github.com/shirou/gopsutil/v3/net"
	"github.com/shirou/gopsutil/v3/process"
)

type Stats struct {
	CPUUsage  float64       `json:"cpu_usage"`
	MemTotal  uint64        `json:"mem_total"`
	MemUsed   uint64        `json:"mem_used"`
	DiskTotal uint64        `json:"disk_total"`
	DiskUsed  uint64        `json:"disk_used"`
	NetSent   uint64        `json:"net_sent"`
	NetRecv   uint64        `json:"net_recv"`
	Processes []ProcessInfo `json:"processes"`
	Uptime    uint64        `json:"uptime"`
	Timestamp int64         `json:"timestamp"`
	GPUInfo   string        `json:"gpu_info"`
	IP        string        `json:"ip"`
}

type ProcessInfo struct {
	PID      int32   `json:"pid"`
	Name     string  `json:"name"`
	CPUUsage float64 `json:"cpu_usage"`
	MemUsage float32 `json:"mem_usage"`
	Status   string  `json:"status"`
}

type Task struct {
	ID        string    `json:"id"`
	Command   string    `json:"command"`
	Args      []string  `json:"args"`
	PID       int       `json:"pid"`
	Status    string    `json:"status"` // running, stopped, failed
	StartTime time.Time `json:"start_time"`
	LogPath   string    `json:"log_path"`
}

// alive also compares start times, because after a reboot the PID may belong to another program.
func (t *Task) alive() bool {
	p, err := process.NewProcess(int32(t.PID))
	if err != nil {
		return false
	}
	born, err := p.CreateTime()
	return err == nil && time.UnixMilli(born).Sub(t.StartTime).Abs() < 3*time.Second
}

type Agent struct {
	dir   string
	token string
	mu    sync.Mutex
	tasks map[string]*Task
}

func newAgent(dir, token string) (*Agent, error) {
	a := &Agent{dir: dir, token: token, tasks: map[string]*Task{}}
	if err := os.MkdirAll(filepath.Join(dir, "logs"), 0o700); err != nil {
		return nil, err
	}
	if data, err := os.ReadFile(a.stateFile()); err == nil {
		if err := json.Unmarshal(data, &a.tasks); err != nil {
			return nil, fmt.Errorf("%s: %w", a.stateFile(), err)
		}
	}
	for _, t := range a.tasks {
		if t.Status == "running" && !t.alive() {
			t.Status = "stopped"
		}
	}
	return a, nil
}

func (a *Agent) stateFile() string { return filepath.Join(a.dir, "tasks_state.json") }

// save needs a.mu held. It replaces the file in one step, so a crash cannot leave half of it.
func (a *Agent) save() {
	data, _ := json.Marshal(a.tasks)
	tmp := a.stateFile() + ".tmp"
	if err := os.WriteFile(tmp, data, 0o600); err == nil {
		err = os.Rename(tmp, a.stateFile())
		if err != nil {
			log.Print(err)
		}
	}
}

func fail(w http.ResponseWriter, code int, err any) { http.Error(w, fmt.Sprint(err), code) }
func reply(w http.ResponseWriter, v any) {
	w.Header().Set("Content-Type", "application/json")
	json.NewEncoder(w).Encode(v)
}

func (a *Agent) stats(w http.ResponseWriter, _ *http.Request) {
	s := Stats{Timestamp: time.Now().Unix(), GPUInfo: "N/A", IP: "127.0.0.1", Processes: []ProcessInfo{}}
	if c, err := cpu.Percent(0, false); err == nil && len(c) > 0 {
		s.CPUUsage = c[0]
	}
	if m, err := mem.VirtualMemory(); err == nil {
		s.MemTotal, s.MemUsed = m.Total, m.Used
	}
	if d, err := disk.Usage("/"); err == nil {
		s.DiskTotal, s.DiskUsed = d.Total, d.Used
	}
	if n, err := psnet.IOCounters(false); err == nil && len(n) > 0 {
		s.NetSent, s.NetRecv = n[0].BytesSent, n[0].BytesRecv
	}
	s.Uptime, _ = host.Uptime()
	if out, err := exec.Command("nvidia-smi", "--query-gpu=name,memory.used,memory.total", "--format=csv,noheader,nounits").Output(); err == nil {
		s.GPUInfo = strings.TrimSpace(string(out))
	}
	addrs, _ := net.InterfaceAddrs()
	for _, addr := range addrs {
		if ip, ok := addr.(*net.IPNet); ok && !ip.IP.IsLoopback() && ip.IP.To4() != nil {
			s.IP = ip.IP.String()
			break
		}
	}
	procs, _ := process.Processes()
	for _, p := range procs {
		info := ProcessInfo{PID: p.Pid, Status: "R"}
		info.CPUUsage, _ = p.CPUPercent()
		s.Processes = append(s.Processes, info)
	}
	slices.SortFunc(s.Processes, func(x, y ProcessInfo) int { return cmp.Compare(y.CPUUsage, x.CPUUsage) })
	s.Processes = s.Processes[:min(10, len(s.Processes))]
	for i := range s.Processes { // the details are only worth reading for the ten that are shown
		p := &s.Processes[i]
		proc := process.Process{Pid: p.PID}
		p.Name, _ = proc.Name()
		p.MemUsage, _ = proc.MemoryPercent()
		if st, err := proc.Status(); err == nil && len(st) > 0 {
			p.Status = st[0]
		}
	}
	reply(w, s)
}

func (a *Agent) kill(w http.ResponseWriter, r *http.Request) {
	pid, err := strconv.Atoi(r.URL.Query().Get("pid"))
	if err != nil || pid <= 1 { // 0 and negative numbers would mean whole process groups
		fail(w, http.StatusBadRequest, "Invalid pid")
	} else if err := syscall.Kill(pid, syscall.SIGKILL); errors.Is(err, syscall.ESRCH) {
		fail(w, http.StatusNotFound, "Process not found")
	} else if err != nil {
		fail(w, http.StatusInternalServerError, err)
	} else {
		fmt.Fprintf(w, "Process %d killed", pid)
	}
}

var validID = regexp.MustCompile(`^[\w-][\w.-]{0,99}$`) // becomes a file name

func (a *Agent) start(w http.ResponseWriter, r *http.Request) {
	var t Task
	if err := json.NewDecoder(r.Body).Decode(&t); err != nil {
		fail(w, http.StatusBadRequest, err)
		return
	}
	if !validID.MatchString(t.ID) || t.Command == "" {
		fail(w, http.StatusBadRequest, "A task needs a command and an id of letters, digits, '.', '_' and '-'")
		return
	}
	a.mu.Lock()
	defer a.mu.Unlock()
	if old := a.tasks[t.ID]; old != nil && old.Status == "running" {
		fail(w, http.StatusConflict, "Task is already running")
		return
	}
	t.LogPath = filepath.Join(a.dir, "logs", t.ID+".log")
	out, err := os.OpenFile(t.LogPath, os.O_CREATE|os.O_WRONLY|os.O_APPEND, 0o600)
	if err != nil {
		fail(w, http.StatusInternalServerError, err)
		return
	}
	defer out.Close() // the program has its own copy
	cmd := exec.Command(t.Command, t.Args...)
	cmd.Stdout, cmd.Stderr = out, out
	cmd.SysProcAttr = &syscall.SysProcAttr{Setpgid: true} // so that stopping also reaches its children
	if err := cmd.Start(); err != nil {
		fail(w, http.StatusInternalServerError, "Failed to start command: "+err.Error())
		return
	}
	t.PID, t.Status, t.StartTime = cmd.Process.Pid, "running", time.Now()
	task := &t
	a.tasks[t.ID] = task
	a.save()
	reply(w, task)
	go func() {
		err := cmd.Wait()
		a.mu.Lock()
		defer a.mu.Unlock()
		if task.Status == "running" { // otherwise it was stopped on request
			task.Status = "stopped"
			if err != nil {
				task.Status = "failed"
			}
			a.save()
		}
	}()
}

func (a *Agent) list(w http.ResponseWriter, _ *http.Request) {
	a.mu.Lock()
	defer a.mu.Unlock()
	list := []*Task{}
	for _, t := range a.tasks {
		list = append(list, t)
	}
	slices.SortFunc(list, func(x, y *Task) int { return x.StartTime.Compare(y.StartTime) })
	reply(w, list)
}

func (a *Agent) stop(w http.ResponseWriter, r *http.Request) {
	a.mu.Lock()
	defer a.mu.Unlock()
	t := a.tasks[r.URL.Query().Get("id")]
	if t == nil {
		fail(w, http.StatusNotFound, "Task not found")
		return
	}
	if t.Status == "running" && t.alive() {
		if err := syscall.Kill(-t.PID, syscall.SIGKILL); err != nil {
			fail(w, http.StatusInternalServerError, err)
			return
		}
	}
	if t.Status == "running" {
		t.Status = "stopped"
		a.save()
	}
	fmt.Fprintf(w, "Task %s stopped", t.ID)
}

// logs sends the last 1000 lines, reading at most the final megabyte.
func (a *Agent) logs(w http.ResponseWriter, r *http.Request) {
	a.mu.Lock()
	t := a.tasks[r.URL.Query().Get("id")]
	a.mu.Unlock()
	if t == nil {
		fail(w, http.StatusNotFound, "Task not found")
		return
	}
	f, err := os.Open(t.LogPath)
	if err != nil {
		fail(w, http.StatusInternalServerError, err)
		return
	}
	defer f.Close()
	info, err := f.Stat()
	if err != nil {
		fail(w, http.StatusInternalServerError, err)
		return
	}
	const window = 1 << 20
	from := max(0, info.Size()-window)
	data := make([]byte, info.Size()-from)
	n, _ := f.ReadAt(data, from)
	lines := strings.SplitAfter(string(data[:n]), "\n")
	if last := len(lines) - 1; lines[last] == "" {
		lines = lines[:last]
	}
	out := bufio.NewWriter(w)
	defer out.Flush()
	for _, line := range lines[max(0, len(lines)-1000):] {
		out.WriteString(line)
	}
}

func (a *Agent) guiStatus(w http.ResponseWriter, _ *http.Request) {
	_, missing := exec.LookPath("vncserver")
	_, down := os.Stat("/tmp/.X11-unix/X1")
	reply(w, map[string]bool{"installed": missing == nil, "running": down == nil})
}

func (a *Agent) guiInit(w http.ResponseWriter, _ *http.Request) {
	const script = `set -e
command -v vncserver || { sudo -n apt-get update; sudo -n apt-get install -y tigervnc-standalone-server fluxbox xterm; }
[ -e /tmp/.X11-unix/X1 ] || vncserver :1 -localhost yes -SecurityTypes None
DISPLAY=:1 nohup fluxbox >/dev/null 2>&1 &`
	if out, err := exec.Command("sh", "-c", script).CombinedOutput(); err != nil {
		fail(w, http.StatusInternalServerError, fmt.Sprintf("%v\n%s", err, out))
		return
	}
	fmt.Fprint(w, "GUI initialized")
}

func (a *Agent) handler() http.Handler {
	mux := http.NewServeMux()
	mux.HandleFunc("GET /stats", a.stats)
	mux.HandleFunc("POST /proc/kill", a.kill)
	mux.HandleFunc("POST /task/start", a.start)
	mux.HandleFunc("GET /task/list", a.list)
	mux.HandleFunc("POST /task/stop", a.stop)
	mux.HandleFunc("GET /task/logs", a.logs)
	mux.HandleFunc("GET /gui/status", a.guiStatus)
	mux.HandleFunc("POST /gui/init", a.guiInit)
	return http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if subtle.ConstantTimeCompare([]byte(r.Header.Get("X-Ter-Token")), []byte(a.token)) != 1 {
			fail(w, http.StatusUnauthorized, "Unauthorized")
			return
		}
		mux.ServeHTTP(w, r)
	})
}

func main() {
	port := flag.Int("port", 34567, "port on localhost")
	token := flag.String("token", os.Getenv("TER_AGENT_TOKEN"), "access token; by default one is kept in ~/.ter/agent.token")
	flag.Parse()
	home, err := os.UserHomeDir()
	if err != nil {
		log.Fatal(err)
	}
	dir := filepath.Join(home, ".ter")
	if *token == "" {
		file := filepath.Join(dir, "agent.token")
		saved, _ := os.ReadFile(file)
		if *token = strings.TrimSpace(string(saved)); *token == "" {
			*token = rand.Text()
			if err := errors.Join(os.MkdirAll(dir, 0o700), os.WriteFile(file, []byte(*token), 0o600)); err != nil {
				log.Fatal(err)
			}
		}
		fmt.Println("Token file:", file)
	}
	a, err := newAgent(dir, *token)
	if err != nil {
		log.Fatal(err)
	}
	addr := fmt.Sprintf("127.0.0.1:%d", *port)
	fmt.Println("Ter agent on", addr)
	server := &http.Server{Addr: addr, Handler: a.handler(), ReadHeaderTimeout: 10 * time.Second}
	log.Fatal(server.ListenAndServe())
}
