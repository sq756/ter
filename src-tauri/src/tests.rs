//! End-to-end tests against a throwaway OpenSSH server. Skipped where `/usr/sbin/sshd` is missing.
//! `cargo test --release -- --ignored --nocapture` also runs the benchmarks.

use crate::pty::{self, Input, Source};
use crate::{scan::Signal, ssh::Session, sys, vault::Server};
use std::{fs, path::PathBuf, process::Command, sync::Arc, sync::LazyLock, sync::Mutex, time::Duration, time::Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc;

struct Sshd {
    child: std::process::Child,
    dir: PathBuf,
    port: u16,
}

impl Drop for Sshd {
    fn drop(&mut self) {
        let _ = Command::new("tmux").env("TMUX_TMPDIR", &self.dir).arg("kill-server").output();
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = fs::remove_dir_all(&self.dir);
    }
}

/// `~/.ter` must not be the developer's own.
static HOME: LazyLock<PathBuf> = LazyLock::new(|| {
    let home = std::env::temp_dir().join(format!("ter-home-{}", std::process::id()));
    fs::create_dir_all(&home).unwrap();
    unsafe { std::env::set_var("HOME", &home) };
    home
});

fn sshd() -> Option<Sshd> {
    LazyLock::force(&HOME);
    if !std::path::Path::new("/usr/sbin/sshd").exists() {
        eprintln!("skipped: no sshd");
        return None;
    }
    // Short path: tmux sockets are limited to about 100 bytes.
    let dir = PathBuf::from("/tmp").join(format!("ter{}", &uuid::Uuid::new_v4().simple().to_string()[..8]));
    fs::create_dir_all(&dir).unwrap();
    for name in ["host", "user"] {
        let out = Command::new("ssh-keygen").args(["-q", "-t", "ed25519", "-N", "", "-f"]).arg(dir.join(name)).output().unwrap();
        assert!(out.status.success());
    }
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let d = dir.display();
    let config = format!(
        "Port {port}\nListenAddress 127.0.0.1\nHostKey {d}/host\nAuthorizedKeysFile {d}/user.pub\nStrictModes no\nUsePAM no\n\
         PasswordAuthentication no\nPidFile none\nMaxSessions 100\nSubsystem sftp internal-sftp\nSetEnv TMUX_TMPDIR={d} HOME={d} LANG=en_US.UTF-8 PATH={d}:/usr/bin:/bin:/usr/sbin:/sbin\n"
    );
    fs::write(dir.join("config"), config).unwrap();
    let child = Command::new("/usr/sbin/sshd").args(["-D", "-f"]).arg(dir.join("config")).arg("-E").arg(dir.join("log")).spawn().unwrap();
    let sshd = Sshd { child, dir, port };
    for _ in 0..100 {
        if std::net::TcpStream::connect(("127.0.0.1", port)).is_ok() {
            return Some(sshd);
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    panic!("sshd did not start: {:?}", fs::read_to_string(sshd.dir.join("log")));
}

impl Sshd {
    fn server(&self, id: &str, port: u16) -> Server {
        serde_json::from_value(serde_json::json!({
            "id": id, "label": id, "host": "127.0.0.1", "port": port, "key_path": self.dir.join("user"),
            "user": String::from_utf8(Command::new("id").arg("-un").output().unwrap().stdout).unwrap().trim(),
        })).unwrap()
    }
    async fn connect(&self) -> Arc<Session> {
        Arc::new(Session::connect(vec![self.server("a", self.port)], |_| {}).await.unwrap())
    }
    fn path(&self, name: &str) -> String {
        self.dir.join(name).display().to_string()
    }
}

/// Relays to `target`, delivering every byte `delay` late in both directions.
async fn slow_link(target: u16, delay: Duration) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    fn pump(mut from: impl AsyncReadExt + Unpin + Send + 'static, mut to: impl AsyncWriteExt + Unpin + Send + 'static, delay: Duration) {
        let (tx, mut rx) = mpsc::channel::<(Instant, Vec<u8>)>(4096);
        tokio::spawn(async move {
            let mut buf = vec![0; 64 * 1024];
            while let Ok(n @ 1..) = from.read(&mut buf).await {
                if tx.send((Instant::now() + delay, buf[..n].to_vec())).await.is_err() { break }
            }
        });
        tokio::spawn(async move {
            while let Some((due, data)) = rx.recv().await {
                tokio::time::sleep_until(due.into()).await;
                if to.write_all(&data).await.is_err() { break }
            }
        });
    }
    tokio::spawn(async move {
        while let Ok((a, _)) = listener.accept().await {
            let b = TcpStream::connect(("127.0.0.1", target)).await.unwrap();
            a.set_nodelay(true).unwrap();
            b.set_nodelay(true).unwrap();
            let ((ar, aw), (br, bw)) = (a.into_split(), b.into_split());
            pump(ar, bw, delay);
            pump(br, aw, delay);
        }
    });
    port
}

#[derive(Clone, Default)]
struct Probe(Arc<Mutex<(Vec<u8>, Vec<Signal>, bool, usize)>>);

impl pty::Sink for Probe {
    fn output(&self, data: Vec<u8>) -> bool {
        let mut p = self.0.lock().unwrap();
        p.0.extend(data);
        p.3 += 1;
        true
    }
    fn signal(&self, signal: Signal) {
        self.0.lock().unwrap().1.push(signal);
    }
    fn exit(&self) {
        self.0.lock().unwrap().2 = true;
    }
}

impl Probe {
    fn text(&self) -> String {
        String::from_utf8_lossy(&self.0.lock().unwrap().0).into_owned()
    }
    async fn until(&self, what: &str, ok: impl Fn(&Self) -> bool) {
        let start = Instant::now();
        while !ok(self) {
            assert!(start.elapsed() < Duration::from_secs(15), "waiting for {what}: {:?}", self.text());
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn files_round_trip() {
    let Some(sshd) = sshd() else { return };
    let ssh = sshd.connect().await;
    let data: Vec<u8> = (0..10_000_019u32).flat_map(|i| i.to_le_bytes()).step_by(3).collect();
    let (local, back) = (sshd.dir.join("in.bin"), sshd.dir.join("out.bin"));
    fs::write(&local, &data).unwrap();
    assert_eq!(ssh.upload(&local, &sshd.path("it's 中文.bin")).await.unwrap(), data.len() as u64);
    assert_eq!(ssh.download(&sshd.path("it's 中文.bin"), &back).await.unwrap(), data.len() as u64);
    assert!(fs::read(&back).unwrap() == data, "content differs");

    ssh.write(&sshd.path("note.txt"), "long content".as_bytes()).await.unwrap();
    ssh.write(&sshd.path("note.txt"), "短".as_bytes()).await.unwrap();
    assert_eq!(ssh.read(&sshd.path("note.txt"), 100).await.unwrap(), ("短".as_bytes().to_vec(), false));
    assert_eq!(ssh.read(&sshd.path("in.bin"), 5).await.unwrap(), (data[..5].to_vec(), true));
    fs::write(sshd.dir.join("empty"), "").unwrap();
    assert_eq!(ssh.download(&sshd.path("empty"), &back).await.unwrap(), 0);

    fs::create_dir(sshd.dir.join("sub")).unwrap();
    std::os::unix::fs::symlink(sshd.dir.join("sub"), sshd.dir.join("link")).unwrap();
    let list = ssh.list(&sshd.path("sub/..")).await.unwrap();
    assert!(list.path.ends_with(sshd.dir.file_name().unwrap().to_str().unwrap()), "{}", list.path);
    let dirs: Vec<_> = list.files.iter().take_while(|f| f.is_dir).map(|f| f.name.as_str()).collect();
    assert!(dirs.contains(&"link") && dirs.contains(&"sub"), "{dirs:?}");

    ssh.delete(&sshd.path("note.txt")).await.unwrap();
    let gone = ssh.read(&sshd.path("note.txt"), 1).await.unwrap_err();
    assert!(gone.to_string().to_lowercase().contains("no such file"), "{gone}");
    assert!(ssh.download("/nonexistent", &back).await.is_err());
    assert!(!sshd.dir.join("out.bin.part").exists());
}

#[tokio::test(flavor = "multi_thread")]
async fn tunnels_carry_traffic() {
    let Some(sshd) = sshd() else { return };
    let ssh = sshd.connect().await;
    let echo = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = echo.local_addr().unwrap().port();
    tokio::spawn(async move {
        while let Ok((mut s, _)) = echo.accept().await {
            tokio::spawn(async move { let (mut r, mut w) = s.split(); let _ = tokio::io::copy(&mut r, &mut w).await; });
        }
    });
    async fn echoes(mut s: TcpStream) {
        s.write_all(b"hello").await.unwrap();
        let mut buf = [0; 5];
        tokio::time::timeout(Duration::from_secs(5), s.read_exact(&mut buf)).await.expect("no echo").unwrap();
        assert_eq!(&buf, b"hello");
    }
    let tunnel = ssh.tunnel(port).await.unwrap();
    assert_eq!(ssh.tunnel(port).await.unwrap(), tunnel, "an open tunnel is reused");
    assert_ne!(ssh.tunnel(sshd.port).await.unwrap(), tunnel);
    echoes(TcpStream::connect(("127.0.0.1", tunnel)).await.unwrap()).await;

    let socks = ssh.socks().await.unwrap();
    let mut s = TcpStream::connect(("127.0.0.1", socks)).await.unwrap();
    s.write_all(&[5, 1, 0]).await.unwrap();
    let mut two = [0; 2];
    s.read_exact(&mut two).await.unwrap();
    let mut ask = vec![5, 1, 0, 3, 9];
    ask.extend(b"127.0.0.1");
    ask.extend(port.to_be_bytes());
    s.write_all(&ask).await.unwrap();
    let mut reply = [0; 10];
    s.read_exact(&mut reply).await.unwrap();
    assert_eq!((two, reply[1]), ([5, 0], 0));
    echoes(s).await;

    let free = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    ssh.reverse_tunnel(free, port).await.unwrap();
    echoes(TcpStream::connect(("127.0.0.1", free)).await.unwrap()).await;

    drop(ssh);
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(TcpStream::connect(("127.0.0.1", tunnel)).await.is_err(), "tunnels end with the session");
}

#[tokio::test(flavor = "multi_thread")]
async fn chain_and_host_keys() {
    let Some(sshd) = sshd() else { return };
    let mut jump = sshd.server("jump", sshd.port);
    jump.pre_connect_script = Some(format!("touch '{}'", sshd.path("ran")));
    let ssh = Session::connect(vec![jump, sshd.server("target", sshd.port)], |_| {}).await.unwrap();
    assert_eq!(ssh.exec("echo $((6*7))").await.unwrap().trim(), "42");
    assert!(sshd.dir.join("ran").exists(), "pre-connect script ran");
    assert!(ssh.ping().await.unwrap() < Duration::from_secs(1));

    // Same address, different key: refused.
    let known = crate::ter_dir("").join("known_hosts");
    let text = fs::read_to_string(&known).unwrap();
    let other = fs::read_to_string(sshd.dir.join("user.pub")).unwrap();
    let forged: Vec<_> = other.split_whitespace().take(2).collect();
    let spoof = sshd.server("spoof", slow_link(sshd.port, Duration::ZERO).await);
    fs::write(&known, format!("{text}\n[127.0.0.1]:{} {}\n", spoof.port, forged.join(" "))).unwrap();
    let refused = Session::connect(vec![spoof], |_| {}).await.err().expect("must refuse");
    assert!(format!("{refused:#}").contains("HOST KEY CHANGED"), "{refused:#}");
}

#[tokio::test(flavor = "multi_thread")]
async fn terminals_run_programs() {
    let Some(sshd) = sshd() else { return };
    let ssh = sshd.connect().await;
    for local in [false, true] {
        let source = if local { Source::Local(pty::local::Shell::open(80, 24).unwrap()) } else { Source::remote(&ssh, "it's; a tab", 80, 24).await.unwrap() };
        let ui = Probe::default();
        let pty = pty::spawn("t", source, ui.clone());
        let send = |s: &str| { let (input, s) = (pty.input.clone(), s.to_string()); async move { input.send(Input::Data(s)).await.unwrap() } };
        tokio::time::sleep(Duration::from_millis(700)).await;
        pty.input.send(Input::Resize(101, 33)).await.unwrap();
        send("stty size; echo do''ne\r").await;
        ui.until("resize", |u| u.text().contains("33 101")).await;
        send("printf '[TER_%s] {\"action\":\"notify\",\"n\":{\"a\":1}}\\n' RPC\r").await;
        ui.until("rpc", |u| !u.0.lock().unwrap().1.is_empty()).await;
        assert_eq!(ui.0.lock().unwrap().1[0], Signal::Rpc(serde_json::json!({"action": "notify", "n": {"a": 1}})));
        send("exit\r").await;
        ui.until("exit", |u| u.0.lock().unwrap().2).await;
    }
}

/// A stand-in for tmux shows which arguments reach it through the two shells.
#[tokio::test(flavor = "multi_thread")]
async fn tmux_gets_the_session_name_intact() {
    let Some(sshd) = sshd() else { return };
    use std::os::unix::fs::PermissionsExt;
    fs::write(sshd.dir.join("tmux"), "#!/bin/sh\nfor a in \"$@\"; do echo \"<$a>\"; done\n").unwrap();
    fs::set_permissions(sshd.dir.join("tmux"), fs::Permissions::from_mode(0o755)).unwrap();
    let ssh = sshd.connect().await;
    let name = "it's; a \"$HOME\" tab";
    let ui = Probe::default();
    let _pty = pty::spawn("x", Source::remote(&ssh, name, 80, 24).await.unwrap(), ui.clone());
    ui.until("exit", |u| u.0.lock().unwrap().2).await;
    let text = ui.text().replace('\r', "");
    assert_eq!(text, format!("<-u>\n<new-session>\n<-A>\n<-s>\n<{name}>\n<;>\n<set-option>\n<status>\n<off>\n"));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_lost_connection_is_not_an_exit() {
    let Some(sshd) = sshd() else { return };
    let ssh = sshd.connect().await;
    let ui = Probe::default();
    let _pty = pty::spawn("lost", Source::remote(&ssh, "lost", 80, 24).await.unwrap(), ui.clone());
    ui.until("a prompt", |u| !u.text().is_empty()).await;
    // Only the processes serving this connection: the descendants of our own sshd.
    let mut doomed = vec![sshd.child.id().to_string()];
    let mut next = 0;
    while next < doomed.len() {
        let children = Command::new("pgrep").args(["-P", &doomed[next]]).output().unwrap();
        doomed.extend(String::from_utf8(children.stdout).unwrap().split_whitespace().map(Into::into));
        next += 1;
    }
    assert!(doomed.len() > 1);
    Command::new("kill").arg("-9").args(&doomed[1..]).status().unwrap();
    let start = Instant::now();
    while !ssh.is_closed().await { assert!(start.elapsed() < Duration::from_secs(5)); tokio::time::sleep(Duration::from_millis(20)).await }
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(!ui.0.lock().unwrap().2, "the tab must stay open for reconnecting");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_long_paste_and_a_flood_do_not_block_each_other() {
    LazyLock::force(&HOME);
    let ui = Probe::default();
    let pty = pty::spawn("flood", Source::Local(pty::local::Shell::open(80, 24).unwrap()), ui.clone());
    pty.input.send(Input::Data("stty -echo raw; cat; echo\r".into())).await.unwrap();
    tokio::time::sleep(Duration::from_millis(700)).await;
    ui.0.lock().unwrap().0.clear();
    let paste = "x".repeat(300_000);
    pty.input.send(Input::Data(paste.clone())).await.unwrap();
    ui.until("the paste to come back", |u| { let n = u.0.lock().unwrap().0.len(); pty.ack(1 << 20); n >= paste.len() }).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn health_probe_runs_in_a_plain_shell() {
    let Some(sshd) = sshd() else { return };
    let text = sshd.connect().await.exec(&format!("exec sh -c {} 2>/dev/null", crate::ssh::quote(sys::PROBE))).await.unwrap();
    let stats = sys::Rates::default().parse(&text);
    assert!(stats.disk_total > 0, "{text}");
    let mut local = sys::Local::new();
    local.sample();
    std::thread::sleep(Duration::from_millis(300));
    let s = local.sample();
    assert!(s.mem_total > 0 && s.disk_total > 0 && !s.processes.is_empty() && s.uptime > 0, "{s:?}");
}

// --- Benchmarks ---

/// The transfer loop of version 2: a new SFTP session, then 8 KB per round trip.
async fn v2_download(sshd: &Sshd, port: u16, remote: &str) -> usize {
    let ssh = Session::connect(vec![sshd.server("b", port)], |_| {}).await.unwrap();
    let channel = ssh.channel().await.unwrap();
    channel.request_subsystem(true, "sftp").await.unwrap();
    let sftp = russh_sftp::client::SftpSession::new(channel.into_stream()).await.unwrap();
    let (mut file, mut buf, mut total) = (sftp.open(remote).await.unwrap(), vec![0; 8192], 0);
    while let Ok(n @ 1..) = file.read(&mut buf).await { total += n }
    total
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "benchmark"]
async fn bench_files_at_50ms() {
    let sshd = sshd().unwrap();
    let port = slow_link(sshd.port, Duration::from_millis(25)).await;
    let ssh = Session::connect(vec![sshd.server("b", port)], |_| {}).await.unwrap();
    fs::write(sshd.dir.join("small"), vec![7; 2 << 20]).unwrap();
    fs::write(sshd.dir.join("big"), vec![7; 256 << 20]).unwrap();
    let start = Instant::now();
    let old = v2_download(&sshd, port, &sshd.path("small")).await as f64 / start.elapsed().as_secs_f64();
    let start = Instant::now();
    let size = ssh.download(&sshd.path("big"), &sshd.dir.join("got")).await.unwrap();
    let new = size as f64 / start.elapsed().as_secs_f64();
    let start = Instant::now();
    ssh.upload(&sshd.dir.join("got"), &sshd.path("up")).await.unwrap();
    let up = size as f64 / start.elapsed().as_secs_f64();
    println!("download MB/s: v2 {:.2}, v3 {:.1} ({:.0}x); upload v3 {:.1}", old / 1e6, new / 1e6, new / old, up / 1e6);
    ssh.list("/usr/bin").await.unwrap();
    let start = Instant::now();
    for _ in 0..5 { ssh.list(&sshd.path("")).await.unwrap(); }
    println!("list a directory: {:.0} ms", start.elapsed().as_secs_f64() * 200.0);
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "benchmark"]
async fn bench_terminal_flood() {
    let sshd = sshd().unwrap();
    let ssh = sshd.connect().await;
    fs::write(sshd.dir.join("log.txt"), "2026-12-30 12:00:00 INFO  some ordinary log line with [brackets] in it\n".repeat(1_500_000)).unwrap();
    let channel = ssh.channel().await.unwrap();
    channel.exec(true, format!("cat '{}'", sshd.path("log.txt"))).await.unwrap();
    let ui = Probe::default();
    let start = Instant::now();
    let pty = pty::spawn("bench", Source::Remote(channel), ui.clone());
    while !ui.0.lock().unwrap().2 { pty.ack(1 << 20); tokio::time::sleep(Duration::from_millis(1)).await }
    let (bytes, messages) = { let p = ui.0.lock().unwrap(); (p.0.len(), p.3) };
    println!("terminal: {:.0} MB/s in {messages} UI messages ({} KB each)", bytes as f64 / 1e6 / start.elapsed().as_secs_f64(), bytes / messages / 1024);
}
