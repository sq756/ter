//! Machine health for the sidebar (local or remote), link quality, plugins and the Mihomo proxy.

use crate::ssh::Session;
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::{collections::HashMap, fs, process::Stdio, time::Duration, time::Instant};
use sysinfo::{Disks, Networks, ProcessesToUpdate, System};
use tokio::process::Command;

#[derive(Debug, Default, Clone, Serialize, PartialEq)]
pub struct Process {
    pub pid: u32,
    pub name: String,
    pub cpu: f32,
    pub mem: f32,
}

#[derive(Debug, Default, Clone, Serialize)]
pub struct Stats {
    pub cpu: f32,
    pub mem_used: u64,
    pub mem_total: u64,
    pub disk_used: u64,
    pub disk_total: u64,
    /// Bytes per second.
    pub net_up: u64,
    pub net_down: u64,
    pub uptime: u64,
    pub ip: String,
    pub gpu: String,
    pub processes: Vec<Process>,
    pub tmux: Vec<String>,
}

/// Needs only a POSIX shell and /proc on the server; nothing gets installed there.
pub const PROBE: &str = r#"
head -n1 /proc/stat | sed 's/^/cpu|/'
awk '/^MemTotal|^MemAvailable/{print "mem|" $1 $2}' /proc/meminfo
awk -F'[: ]+' 'NR>2{sub(/^ +/,""); if($1!="lo"){r+=$2;t+=$10}} END{print "net|" r+0 " " t+0}' /proc/net/dev
df -Pk / | awk 'NR==2{print "disk|" $3 " " $2}'
sed 's/^/up|/' /proc/uptime
hostname -I | sed 's/^/ip|/'
nvidia-smi --query-gpu=name,memory.used,memory.total --format=csv,noheader,nounits | sed 's/^/gpu|/'
ps -eo pid=,pcpu=,pmem=,comm= | sort -k2,2nr | head -n 11 | sed 's/^ */ps|/'
tmux ls -F '#S' | sed 's/^/tmux|/'"#;

/// Turns cumulative counters into rates between two samples.
#[derive(Default)]
pub struct Rates {
    last: Option<(Instant, [u64; 4])>,
}

impl Rates {
    pub fn parse(&mut self, text: &str) -> Stats {
        let mut s = Stats::default();
        let (mut busy, mut total, mut recv, mut sent, mut available) = (0, 0, 0, 0, 0);
        for (kind, rest) in text.lines().filter_map(|l| l.split_once('|')) {
            let nums = || rest.split_whitespace().map(|n| n.parse::<f64>().unwrap_or(0.0) as u64);
            match kind {
                "cpu" => {
                    // user nice system idle iowait irq softirq steal (guest time is already in user)
                    let t: Vec<_> = nums().skip(1).take(8).collect();
                    total = t.iter().sum();
                    busy = total - t.iter().skip(3).take(2).sum::<u64>();
                }
                "mem" => match rest.split_once(':') {
                    Some(("MemTotal", kb)) => s.mem_total = kb.parse::<u64>().unwrap_or(0) * 1024,
                    Some((_, kb)) => available = kb.parse::<u64>().unwrap_or(0) * 1024,
                    None => {}
                },
                "net" => (recv, sent) = (nums().next().unwrap_or(0), nums().nth(1).unwrap_or(0)),
                "disk" => (s.disk_used, s.disk_total) = (nums().next().unwrap_or(0) * 1024, nums().nth(1).unwrap_or(0) * 1024),
                "up" => s.uptime = nums().next().unwrap_or(0),
                "ip" => s.ip = rest.split_whitespace().next().unwrap_or_default().into(),
                "gpu" if s.gpu.is_empty() => s.gpu = rest.trim().into(),
                "ps" => {
                    let mut f = rest.split_whitespace();
                    let mut num = || f.next().and_then(|v| v.parse::<f32>().ok()).unwrap_or(0.0);
                    let (pid, cpu, mem) = (num() as u32, num(), num());
                    let name = f.collect::<Vec<_>>().join(" ");
                    if name != "ps" { s.processes.push(Process { pid, name, cpu, mem }) }
                }
                "tmux" => s.tmux.push(rest.into()),
                _ => {}
            }
        }
        s.mem_used = s.mem_total.saturating_sub(available);
        s.processes.truncate(10);
        let now = [busy, total, recv, sent];
        if let Some((then, last)) = self.last.replace((Instant::now(), now)) {
            let d: Vec<_> = now.iter().zip(last).map(|(a, b)| a.saturating_sub(b)).collect();
            let secs = then.elapsed().as_secs_f64().max(0.001);
            s.cpu = 100.0 * d[0] as f32 / d[1].max(1) as f32;
            s.net_down = (d[2] as f64 / secs) as u64;
            s.net_up = (d[3] as f64 / secs) as u64;
        }
        s
    }
}

pub struct Local {
    system: System,
    networks: Networks,
    at: Instant,
}

impl Local {
    pub fn new() -> Self {
        Self { system: System::new(), networks: Networks::new_with_refreshed_list(), at: Instant::now() }
    }

    pub fn sample(&mut self) -> Stats {
        let sys = &mut self.system;
        sys.refresh_cpu_usage();
        sys.refresh_memory();
        sys.refresh_processes(ProcessesToUpdate::All, true);
        self.networks.refresh(true);
        let secs = std::mem::replace(&mut self.at, Instant::now()).elapsed().as_secs_f64().max(0.001);
        let rate = |bytes: u64| (bytes as f64 / secs) as u64;
        let disks = Disks::new_with_refreshed_list();
        let root = disks.iter().find(|d| d.mount_point() == std::path::Path::new("/")).or(disks.iter().next());
        let total = sys.total_memory();
        let mut processes: Vec<_> = sys.processes().values().filter(|p| p.thread_kind().is_none()).collect();
        processes.sort_by(|a, b| b.cpu_usage().total_cmp(&a.cpu_usage()));
        let ip = self.networks.values().flat_map(|n| n.ip_networks()).map(|n| n.addr).find(|a| a.is_ipv4() && !a.is_loopback());
        Stats {
            cpu: sys.global_cpu_usage(),
            mem_used: sys.used_memory(),
            mem_total: total,
            disk_used: root.map_or(0, |d| d.total_space() - d.available_space()),
            disk_total: root.map_or(0, |d| d.total_space()),
            net_up: rate(self.networks.values().map(|n| n.transmitted()).sum()),
            net_down: rate(self.networks.values().map(|n| n.received()).sum()),
            uptime: System::uptime(),
            ip: ip.map(|a| a.to_string()).unwrap_or_default(),
            processes: processes.iter().take(10).map(|p| Process {
                pid: p.pid().as_u32(),
                name: p.name().to_string_lossy().into(),
                cpu: p.cpu_usage(),
                mem: 100.0 * p.memory() as f32 / total.max(1) as f32,
            }).collect(),
            ..Default::default()
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Link {
    pub protocol: &'static str,
    pub relay: Option<String>,
    pub is_direct: bool,
    pub latency: f64,
}

/// Measures the link and, for Tailscale peers, tells direct paths from relayed ones.
pub async fn link(session: &Session) -> Result<Link> {
    let latency = session.ping().await?.as_secs_f64() * 1000.0;
    let status = command("tailscale").args(["status", "--json"]).output();
    let status = tokio::time::timeout(Duration::from_secs(3), status).await.ok().and_then(Result::ok);
    let peer = status.and_then(|out| tailscale_path(&out.stdout, &session.host));
    Ok(match peer {
        Some(None) => Link { protocol: "UDP/Direct", relay: None, is_direct: true, latency },
        Some(relay) => Link { protocol: "TCP/Relay", relay, is_direct: false, latency },
        None => Link { protocol: "SSH/TCP", relay: None, is_direct: false, latency },
    })
}

/// `None`: not a peer. `Some(None)`: direct. `Some(Some(region))`: relayed.
fn tailscale_path(status: &[u8], host: &str) -> Option<Option<String>> {
    let status: serde_json::Value = serde_json::from_slice(status).ok()?;
    let host = host.to_lowercase();
    let peer = status["Peer"].as_object()?.values().find(|p| {
        let dns = p["DNSName"].as_str().unwrap_or_default().trim_end_matches('.').to_lowercase();
        p["TailscaleIPs"].as_array().is_some_and(|ips| ips.iter().any(|ip| ip == host.as_str()))
            || p["HostName"].as_str().is_some_and(|h| h.eq_ignore_ascii_case(&host))
            || dns == host
            || dns.split('.').next() == Some(&host)
    })?;
    // `Relay` names the home region even on direct connections; only `CurAddr` tells them apart.
    let direct = peer["CurAddr"].as_str().is_some_and(|a| !a.is_empty());
    Some((!direct).then(|| peer["Relay"].as_str().unwrap_or("?").to_string()))
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Parameter {
    pub name: String,
    #[serde(default)]
    pub description: String,
    pub default: Option<serde_json::Value>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Plugin {
    #[serde(default)]
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    pub command: String,
    #[serde(default)]
    pub parameters: Vec<Parameter>,
}

pub fn plugins() -> Vec<Plugin> {
    let dirs = fs::read_dir(crate::ter_dir("plugins")).into_iter().flatten().flatten();
    let load = |dir: fs::DirEntry| -> Option<Plugin> {
        let text = fs::read_to_string(dir.path().join("manifest.yaml")).ok()?;
        let id = dir.file_name().to_string_lossy().into_owned();
        serde_yaml::from_str(&text).map(|p| Plugin { id: id.clone(), ..p }).map_err(|e| log::warn!("[PLUGIN] {id}: {e}")).ok()
    };
    let mut found: Vec<_> = dirs.filter_map(load).collect();
    found.sort_by(|a, b| a.name.cmp(&b.name));
    found
}

/// Runs a plugin in its folder. Parameters arrive as `TER_PARAM_<NAME>` environment variables.
pub async fn run_plugin(id: &str, params: HashMap<String, String>) -> Result<String> {
    let plugin = plugins().into_iter().find(|p| p.id == id).with_context(|| format!("Plugin {id} not found"))?;
    let (shell, flag) = if cfg!(windows) { ("cmd", "/C") } else { ("sh", "-c") };
    let mut cmd = command(shell);
    cmd.args([flag, &plugin.command]).current_dir(crate::ter_dir("plugins").join(id));
    cmd.envs(params.iter().map(|(k, v)| (format!("TER_PARAM_{}", k.to_uppercase()), v)));
    let out = tokio::time::timeout(Duration::from_secs(120), cmd.output()).await.context("Plugin timed out after 120s")??;
    anyhow::ensure!(out.status.success(), "{} failed: {}", plugin.name, String::from_utf8_lossy(&out.stderr).trim());
    Ok(String::from_utf8_lossy(&out.stdout).trim().into())
}

pub fn command(program: &str) -> Command {
    let mut cmd = Command::new(program);
    cmd.stdin(Stdio::null()).kill_on_drop(true);
    #[cfg(windows)]
    cmd.creation_flags(0x0800_0000); // no console window
    cmd
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn probe_output_becomes_rates() {
        let sample = |busy: u64, idle: u64, net: u64| format!("cpu|cpu  {busy} 0 0 {idle} 0 0 0 0 0 0\nmem|MemTotal:1000\nmem|MemAvailable:400\nnet|{net} {net}\ndisk|5 10\nup|99.5 1\nip|10.0.0.2 fe80::1\nps|42 12.5 1.0 my proc\nps|43 9 0 ps\ntmux|tab-1\n");
        let mut r = Rates::default();
        assert_eq!(r.parse(&sample(100, 900, 0)).cpu, 0.0);
        std::thread::sleep(Duration::from_millis(100));
        let s = r.parse(&sample(125, 975, 1_000_000));
        assert_eq!((s.cpu, s.mem_used, s.disk_total, s.uptime), (25.0, 600 * 1024, 10240, 99));
        assert!((1_000_000..=10_000_000).contains(&s.net_down), "{}", s.net_down);
        assert_eq!((s.ip.as_str(), s.tmux.as_slice()), ("10.0.0.2", &["tab-1".to_string()][..]));
        assert_eq!(s.processes, [Process { pid: 42, name: "my proc".into(), cpu: 12.5, mem: 1.0 }]);
    }

    #[test]
    fn tailscale_relay_is_told_from_direct() {
        let json = br#"{"Peer":{"a":{"TailscaleIPs":["100.1.1.1"],"HostName":"box","DNSName":"box.t.ts.net.","Relay":"tok","CurAddr":"1.2.3.4:41641"},"b":{"TailscaleIPs":["100.1.1.2"],"HostName":"far","DNSName":"far.t.ts.net.","Relay":"tok","CurAddr":""}}}"#;
        assert_eq!(tailscale_path(json, "BOX"), Some(None));
        assert_eq!(tailscale_path(json, "100.1.1.2"), Some(Some("tok".into())));
        assert_eq!(tailscale_path(json, "example.com"), None);
    }
}
