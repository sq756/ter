package main

import (
	"encoding/json"
	"net/http/httptest"
	"strings"
	"testing"
	"time"
)

func request(a *Agent, method, path, body string) *httptest.ResponseRecorder {
	r := httptest.NewRequest(method, path, strings.NewReader(body))
	r.Header.Set("X-Ter-Token", a.token)
	w := httptest.NewRecorder()
	a.handler().ServeHTTP(w, r)
	return w
}

func status(t *testing.T, a *Agent, id string) string {
	var list []Task
	if err := json.Unmarshal(request(a, "GET", "/task/list", "").Body.Bytes(), &list); err != nil {
		t.Fatal(err)
	}
	for _, task := range list {
		if task.ID == id {
			return task.Status
		}
	}
	return "missing"
}

func await(t *testing.T, a *Agent, id, want string) {
	t.Helper()
	for range 100 {
		if status(t, a, id) == want {
			return
		}
		time.Sleep(20 * time.Millisecond)
	}
	t.Fatalf("%s is %s, not %s", id, status(t, a, id), want)
}

func TestTasks(t *testing.T) {
	dir := t.TempDir()
	a, err := newAgent(dir, "secret")
	if err != nil {
		t.Fatal(err)
	}
	long := strings.Repeat("x", 100_000) // longer than a bufio.Scanner line
	request(a, "POST", "/task/start", `{"id":"echo","command":"echo","args":["`+long+`"]}`)
	await(t, a, "echo", "stopped")
	if got := request(a, "GET", "/task/logs?id=echo", "").Body.String(); got != long+"\n" {
		t.Fatalf("log has %d bytes", len(got))
	}
	request(a, "POST", "/task/start", `{"id":"bad","command":"false"}`)
	await(t, a, "bad", "failed")

	request(a, "POST", "/task/start", `{"id":"nap","command":"sh","args":["-c","sleep 60; true"]}`)
	if w := request(a, "POST", "/task/start", `{"id":"nap","command":"true"}`); w.Code != 409 {
		t.Fatal(w.Code)
	}
	// A restarted agent still knows the task and can stop it.
	b, err := newAgent(dir, "secret")
	if err != nil || status(t, b, "nap") != "running" {
		t.Fatal(err, status(t, b, "nap"))
	}
	request(b, "POST", "/task/stop?id=nap", "")
	await(t, b, "nap", "stopped")
	await(t, a, "nap", "failed") // the first agent saw it being killed
}

func TestRefusals(t *testing.T) {
	a, _ := newAgent(t.TempDir(), "secret")
	for _, id := range []string{"../../x", "", "a/b", ".hidden"} {
		if w := request(a, "POST", "/task/start", `{"id":"`+id+`","command":"true"}`); w.Code != 400 {
			t.Errorf("%q: %d", id, w.Code)
		}
	}
	for _, pid := range []string{"0", "-1", "1", "x", ""} {
		if w := request(a, "POST", "/proc/kill?pid="+pid, ""); w.Code != 400 {
			t.Errorf("pid %q: %d", pid, w.Code)
		}
	}
	a.token = "other"
	r := httptest.NewRequest("GET", "/stats", nil)
	r.Header.Set("X-Ter-Token", "secret")
	w := httptest.NewRecorder()
	a.handler().ServeHTTP(w, r)
	if w.Code != 401 {
		t.Error(w.Code)
	}
}

func TestStats(t *testing.T) {
	a, _ := newAgent(t.TempDir(), "secret")
	var s Stats
	if err := json.Unmarshal(request(a, "GET", "/stats", "").Body.Bytes(), &s); err != nil || s.MemTotal == 0 || len(s.Processes) != 10 {
		t.Fatal(err, s)
	}
}
