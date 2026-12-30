//! Ter backend: application state and the commands the UI calls.

mod pty;
mod scan;
mod ssh;
mod sys;
mod vault;
mod web;
#[cfg(all(test, unix))]
mod tests;

use anyhow::{Context, Result as Any};
use dashmap::DashMap;
use pty::{Input, Pty, Source};
use serde_json::{json, Value};
use ssh::{Listing, Session};
use std::{collections::HashMap, path::Path, path::PathBuf, sync::Arc, sync::Mutex, sync::OnceLock, time::Duration};
use tauri::ipc::{Channel, InvokeResponseBody, Request, Response};
use tauri::{AppHandle, Emitter, Manager, RunEvent, State, WindowEvent};
use tauri_plugin_clipboard_manager::ClipboardExt;
use tauri_plugin_dialog::DialogExt;
use tauri_plugin_opener::OpenerExt;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::{net::TcpListener, process::Child, sync::oneshot, task::AbortHandle};
use vault::{Bookmark, Server, Vault};

const REMOTE_SNAPSHOT: &str = "/tmp/current_ui.png";
const MAX_EDIT: u64 = 8 << 20;
const MAX_VIEW: u64 = 64 << 20;

struct App {
    vault: Mutex<Vault>,
    session: Mutex<Option<Arc<Session>>>,
    ptys: DashMap<String, Pty>,
    monitor: Mutex<Option<AbortHandle>>,
    mihomo: Mutex<Option<Child>>,
    /// Control API callers waiting for the UI to deliver a snapshot.
    snapshots: Mutex<Vec<oneshot::Sender<String>>>,
}

impl App {
    fn session(&self) -> Any<Arc<Session>> {
        self.session.lock().unwrap().clone().context("No active SSH session")
    }

    fn monitor(&self, task: impl Future<Output = ()> + Send + 'static) {
        let task = tauri::async_runtime::spawn(task).inner().abort_handle();
        if let Some(old) = self.monitor.lock().unwrap().replace(task) {
            old.abort();
        }
    }
}

/// Command errors reach the UI as one readable line.
#[derive(Debug)]
struct Failure(anyhow::Error);
type Result<T = ()> = std::result::Result<T, Failure>;

impl<E: Into<anyhow::Error>> From<E> for Failure {
    fn from(e: E) -> Self {
        Self(e.into())
    }
}

impl serde::Serialize for Failure {
    fn serialize<S: serde::Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
        s.collect_str(&format_args!("{:#}", self.0))
    }
}

pub(crate) fn home() -> PathBuf {
    dirs::home_dir().unwrap_or_else(std::env::temp_dir)
}

/// `~/.ter/<sub>`, created on demand.
pub(crate) fn ter_dir(sub: &str) -> PathBuf {
    let dir = home().join(".ter").join(sub);
    let _ = std::fs::create_dir_all(&dir);
    dir
}

fn emit(app: &AppHandle, event: &str, payload: impl serde::Serialize + Clone) {
    let _ = app.emit_to("main", event, payload);
}

// --- Vault ---

#[tauri::command]
fn vault_unlocked(app: State<App>) -> bool {
    app.vault.lock().unwrap().is_unlocked()
}

#[tauri::command(async)]
fn unlock(password: String, app: State<App>) -> Result {
    Ok(app.vault.lock().unwrap().unlock(&password)?)
}

#[tauri::command(async)]
fn servers(app: State<App>) -> Result<Vec<Server>> {
    Ok(app.vault.lock().unwrap().servers()?)
}

#[tauri::command(async)]
fn save_server(server: Server, app: State<App>) -> Result {
    Ok(app.vault.lock().unwrap().save_server(&server)?)
}

#[tauri::command(async)]
fn delete_server(id: String, app: State<App>) -> Result {
    Ok(app.vault.lock().unwrap().delete_server(&id)?)
}

#[tauri::command(async)]
fn server_chain(id: String, app: State<App>) -> Result<Vec<Server>> {
    Ok(app.vault.lock().unwrap().chain(&id)?)
}

#[tauri::command(async)]
fn bookmarks(host: String, app: State<App>) -> Result<Vec<Bookmark>> {
    Ok(app.vault.lock().unwrap().bookmarks(&host)?)
}

#[tauri::command(async)]
fn save_bookmark(bookmark: Bookmark, app: State<App>) -> Result {
    Ok(app.vault.lock().unwrap().save_bookmark(&bookmark)?)
}

#[tauri::command(async)]
fn delete_bookmark(id: String, app: State<App>) -> Result {
    Ok(app.vault.lock().unwrap().delete_bookmark(&id)?)
}

#[tauri::command(async)]
fn preferences(app: State<App>) -> Result<HashMap<String, String>> {
    Ok(app.vault.lock().unwrap().preferences()?)
}

#[tauri::command(async)]
fn save_preference(key: String, value: String, app: State<App>) -> Result {
    Ok(app.vault.lock().unwrap().save_preference(&key, &value)?)
}

// --- Connection ---

/// Connects to a server, or watches this machine when `id` is empty.
#[tauri::command]
async fn connect(id: Option<String>, app: State<'_, App>, handle: AppHandle) -> Result {
    let Some(id) = id else {
        app.ptys.clear();
        *app.session.lock().unwrap() = None;
        app.monitor(watch_local(handle));
        return Ok(());
    };
    let chain = app.vault.lock().unwrap().credentials(&id)?;
    let auto_tunnel = chain.last().is_some_and(|s| s.auto_tunnel);
    let session = Arc::new(Session::connect(chain, |line| emit(&handle, "log", line)).await?);
    if auto_tunnel {
        let port = session.socks().await?;
        emit(&handle, "log", format!("[SUCCESS] SOCKS5 proxy ready on 127.0.0.1:{port}"));
    }
    app.ptys.clear();
    *app.session.lock().unwrap() = Some(session.clone());
    app.monitor(watch_remote(session, handle));
    Ok(())
}

async fn watch_local(handle: AppHandle) {
    let mut local = sys::Local::new();
    loop {
        let (back, stats) = match tokio::task::spawn_blocking(move || { let s = local.sample(); (local, s) }).await {
            Ok(done) => done,
            Err(_) => return,
        };
        local = back;
        emit(&handle, "stats", stats);
        tokio::time::sleep(Duration::from_secs(3)).await;
    }
}

async fn watch_remote(session: Arc<Session>, handle: AppHandle) {
    let stats = async {
        let probe = format!("exec sh -c {} 2>/dev/null", ssh::quote(sys::PROBE));
        let mut rates = sys::Rates::default();
        loop {
            if let Ok(Ok(text)) = tokio::time::timeout(Duration::from_secs(20), session.exec(&probe)).await {
                emit(&handle, "stats", rates.parse(&text));
            }
            tokio::time::sleep(Duration::from_secs(3)).await;
        }
    };
    let link = async {
        let mut missed = 0;
        while missed < 3 && !session.is_closed().await {
            match sys::link(&session).await {
                Ok(link) => { missed = 0; emit(&handle, "link", link) }
                Err(_) => missed += 1,
            }
            for _ in 0..8 {
                if session.is_closed().await { break }
                tokio::time::sleep(Duration::from_secs(1)).await;
            }
        }
    };
    tokio::select! { _ = stats => {}, _ = link => {} }
    let app = handle.state::<App>();
    app.ptys.clear();
    app.session.lock().unwrap().take_if(|s| Arc::ptr_eq(s, &session));
    emit(&handle, "disconnected", &session.id);
}

#[tauri::command]
async fn ping(app: State<'_, App>) -> Result<f64> {
    Ok(app.session()?.ping().await?.as_secs_f64() * 1000.0)
}

#[tauri::command]
async fn tunnel(port: u16, app: State<'_, App>) -> Result<u16> {
    Ok(app.session()?.tunnel(port).await?)
}

#[tauri::command]
async fn reverse_tunnel(remote: u16, local: u16, app: State<'_, App>) -> Result {
    Ok(app.session()?.reverse_tunnel(remote, local).await?)
}

#[tauri::command]
async fn socks_port(app: State<'_, App>) -> Result<Option<u16>> {
    Ok(match app.session() { Ok(s) => s.socks_port().await, Err(_) => None })
}

#[tauri::command]
async fn kill_process(pid: u32, app: State<'_, App>) -> Result {
    let kill = match app.session() {
        Ok(session) => session.exec(&format!("kill {pid} 2>&1")).await?,
        Err(_) => {
            let system = sysinfo::System::new_all();
            let done = system.process(sysinfo::Pid::from_u32(pid)).is_some_and(|p| p.kill_with(sysinfo::Signal::Term).unwrap_or_else(|| p.kill()));
            if done { String::new() } else { "not permitted, or the process is gone".into() }
        }
    };
    if !kill.trim().is_empty() { return Err(anyhow::anyhow!("{}", kill.trim()).into()) }
    Ok(())
}

// --- Terminals ---

struct UiSink {
    tab: String,
    output: Channel<InvokeResponseBody>,
    app: AppHandle,
}

impl pty::Sink for UiSink {
    fn output(&self, data: Vec<u8>) -> bool {
        self.output.send(InvokeResponseBody::Raw(data)).is_ok()
    }
    fn signal(&self, signal: scan::Signal) {
        emit(&self.app, "signal", json!({ "tab": self.tab, "signal": signal }));
    }
    fn exit(&self) {
        emit(&self.app, "pty-exit", &self.tab);
    }
}

#[tauri::command]
async fn pty_open(tab: String, cols: u16, rows: u16, output: Channel<InvokeResponseBody>, app: State<'_, App>, handle: AppHandle) -> Result {
    let source = match app.session() {
        Ok(session) => Source::remote(&session, &tab, cols, rows).await?,
        #[cfg(not(target_os = "android"))]
        Err(_) => Source::Local(pty::local::Shell::open(cols, rows)?),
        #[cfg(target_os = "android")]
        Err(e) => return Err(e.into()),
    };
    let pty = pty::spawn(&tab, source, UiSink { tab: tab.clone(), output, app: handle });
    app.ptys.insert(tab, pty);
    Ok(())
}

#[tauri::command]
async fn pty_write(tab: String, data: String, app: State<'_, App>) -> Result {
    // Clone first: holding the map entry across an await could deadlock.
    let input = app.ptys.get(&tab).context("This terminal is not running")?.input.clone();
    Ok(input.send(Input::Data(data)).await?)
}

#[tauri::command]
fn pty_resize(tab: String, cols: u16, rows: u16, app: State<App>) {
    if let Some(pty) = app.ptys.get(&tab) {
        let _ = pty.input.try_send(Input::Resize(cols, rows));
    }
}

#[tauri::command]
fn pty_ack(tab: String, bytes: usize, app: State<App>) {
    if let Some(pty) = app.ptys.get(&tab) {
        pty.ack(bytes);
    }
}

/// Closes a terminal; with `kill` its tmux session ends too instead of staying on the server.
#[tauri::command]
async fn pty_close(tab: String, kill: bool, app: State<'_, App>) -> Result {
    app.ptys.remove(&tab);
    if let (true, Ok(session)) = (kill, app.session()) {
        session.exec(&format!("tmux kill-session -t {}", ssh::quote(&format!("={tab}")))).await?;
    }
    Ok(())
}

// --- Files ---

#[tauri::command]
async fn list_dir(path: String, app: State<'_, App>) -> Result<Listing> {
    Ok(app.session()?.list(&path).await?)
}

/// Text for the editor. Refuses what could not be saved back unchanged.
#[tauri::command]
async fn read_text(path: String, app: State<'_, App>) -> Result<String> {
    let (data, more) = app.session()?.read(&path, MAX_EDIT).await?;
    let text = (!more).then(|| String::from_utf8(data)).context("File is larger than 8 MB; download it instead")?;
    Ok(text.context("Not a UTF-8 text file; editing would damage it")?)
}

/// The start of any file, readable or not.
#[tauri::command]
async fn preview(path: String, app: State<'_, App>) -> Result<String> {
    let (data, more) = app.session()?.read(&path, 256 << 10).await?;
    let note = if more { "\n\n[... first 256 KB shown ...]" } else { "" };
    Ok(String::from_utf8_lossy(&data).into_owned() + note)
}

#[tauri::command]
async fn read_bytes(path: String, app: State<'_, App>) -> Result<Response> {
    let (data, more) = app.session()?.read(&path, MAX_VIEW).await?;
    if more { return Err(anyhow::anyhow!("File is larger than 64 MB; download it instead").into()) }
    Ok(Response::new(data))
}

#[tauri::command]
async fn write_file(path: String, content: String, app: State<'_, App>) -> Result {
    Ok(app.session()?.write(&path, content.as_bytes()).await?)
}

#[tauri::command]
async fn delete_file(path: String, app: State<'_, App>) -> Result {
    Ok(app.session()?.delete(&path).await?)
}

fn file_name(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

fn summary(bytes: u64, start: std::time::Instant) -> String {
    let (mb, secs) = (bytes as f64 / 1e6, start.elapsed().as_secs_f64().max(0.001));
    format!("{mb:.1} MB in {secs:.1}s ({:.1} MB/s)", mb / secs)
}

/// Asks where to save, then downloads. Returns nothing when cancelled.
#[tauri::command]
async fn download(path: String, app: State<'_, App>, handle: AppHandle) -> Result<Option<String>> {
    let session = app.session()?;
    let Some(to) = handle.dialog().file().set_file_name(file_name(&path)).blocking_save_file() else { return Ok(None) };
    let start = std::time::Instant::now();
    Ok(Some(summary(session.download(&path, &to.into_path()?).await?, start)))
}

#[tauri::command]
async fn upload(dir: String, app: State<'_, App>, handle: AppHandle) -> Result<Option<String>> {
    let session = app.session()?;
    let Some(from) = handle.dialog().file().blocking_pick_file() else { return Ok(None) };
    let from = from.into_path()?;
    let name = from.file_name().context("no file name")?.to_string_lossy();
    let start = std::time::Instant::now();
    let size = session.upload(&from, &format!("{}/{name}", dir.trim_end_matches('/'))).await?;
    Ok(Some(format!("{name}: {}", summary(size, start))))
}

#[tauri::command]
async fn skills(app: State<'_, App>) -> Result<Vec<Value>> {
    let Ok((data, _)) = app.session()?.read(".ter/skills.json", MAX_EDIT).await else { return Ok(vec![]) };
    let manifest: Value = serde_json::from_slice(&data).context("~/.ter/skills.json is not valid JSON")?;
    let list = manifest.get("skills").unwrap_or(&manifest);
    Ok(list.as_array().context("~/.ter/skills.json has no list of skills")?.clone())
}

#[tauri::command]
async fn export_file(name: String, content: String, handle: AppHandle) -> Result<bool> {
    let Some(to) = handle.dialog().file().set_file_name(name).blocking_save_file() else { return Ok(false) };
    tokio::fs::write(to.into_path()?, content).await?;
    Ok(true)
}

#[tauri::command]
async fn import_file(handle: AppHandle) -> Result<Option<String>> {
    let Some(from) = handle.dialog().file().add_filter("JSON", &["json"]).blocking_pick_file() else { return Ok(None) };
    Ok(Some(tokio::fs::read_to_string(from.into_path()?).await?))
}

// --- AI archives, clipboard, plugins ---

#[tauri::command(async)]
fn archives() -> Vec<String> {
    scan::vault_list()
}

#[tauri::command(async)]
fn read_archive(name: String) -> Result<String> {
    Ok(scan::vault_read(&name)?)
}

#[tauri::command(async)]
fn latest_reply(tab: String) -> Result<String> {
    Ok(scan::vault_latest(&tab)?)
}

#[tauri::command(async)]
fn copy(text: String, handle: AppHandle) -> Result {
    Ok(handle.clipboard().write_text(text)?)
}

#[tauri::command(async)]
fn paste(handle: AppHandle) -> Result<String> {
    Ok(handle.clipboard().read_text()?)
}

#[tauri::command(async)]
fn open_external(url: String, handle: AppHandle) -> Result {
    if !url.starts_with("http://") && !url.starts_with("https://") {
        return Err(anyhow::anyhow!("Only web links can be opened").into());
    }
    Ok(handle.opener().open_url(url, None::<&str>)?)
}

#[tauri::command(async)]
fn plugins() -> Vec<sys::Plugin> {
    sys::plugins()
}

#[tauri::command]
async fn run_plugin(id: String, params: HashMap<String, String>) -> Result<String> {
    Ok(sys::run_plugin(&id, params).await?)
}

// --- Mihomo ---

#[tauri::command]
async fn mihomo_start(bin: String, config: String, app: State<'_, App>, handle: AppHandle) -> Result {
    let mut cmd = sys::command(&bin);
    cmd.args(["-f", &config]).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped());
    let mut child = cmd.spawn().with_context(|| format!("Cannot start {bin}"))?;
    let (out, err) = (child.stdout.take().unwrap(), child.stderr.take().unwrap());
    // Both pipes must be drained or the proxy eventually blocks on a full one.
    fn follow(pipe: impl tokio::io::AsyncRead + Unpin + Send + 'static, handle: AppHandle) {
        tokio::spawn(async move {
            let mut lines = BufReader::new(pipe).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                emit(&handle, "log", format!("[MIHOMO] {line}"));
            }
        });
    }
    follow(out, handle.clone());
    follow(err, handle);
    tokio::time::sleep(Duration::from_millis(300)).await;
    if let Some(status) = child.try_wait()? {
        return Err(anyhow::anyhow!("Mihomo stopped right away ({status}); see the logs").into());
    }
    // Replacing drops the previous process, which kills it.
    *app.mihomo.lock().unwrap() = Some(child);
    Ok(())
}

#[tauri::command]
fn mihomo_stop(app: State<App>) {
    app.mihomo.lock().unwrap().take();
}

#[tauri::command]
fn mihomo_running(app: State<App>) -> bool {
    app.mihomo.lock().unwrap().as_mut().is_some_and(|c| matches!(c.try_wait(), Ok(None)))
}

// --- Pages ---

#[tauri::command]
async fn web_open(label: String, url: String, rect: web::Rect, handle: AppHandle) -> Result {
    Ok(web::open(&handle, &label, &url, rect)?)
}

#[tauri::command]
async fn web_place(label: String, rect: Option<web::Rect>, handle: AppHandle) -> Result {
    Ok(web::place(&handle, &label, rect)?)
}

#[tauri::command]
async fn web_close(label: String, handle: AppHandle) -> Result {
    Ok(web::close(&handle, &label)?)
}

#[tauri::command]
async fn web_act(label: String, act: web::Act, handle: AppHandle) -> Result {
    Ok(web::act(&handle, &label, act)?)
}

// --- Snapshots and the control API ---

/// Stores a PNG of the UI locally and, when connected, on the server for the AI to look at.
#[tauri::command]
async fn save_snapshot(request: Request<'_>, app: State<'_, App>) -> Result<String> {
    let tauri::ipc::InvokeBody::Raw(png) = request.body() else { return Err(anyhow::anyhow!("expected PNG bytes").into()) };
    let path = ter_dir("snapshots").join(format!("ter_audit_{}.png", chrono::Local::now().format("%Y%m%d_%H%M%S")));
    tokio::fs::write(&path, png).await?;
    let mut saved = path.display().to_string();
    if let Ok(session) = app.session() {
        session.write(REMOTE_SNAPSHOT, png).await.context("snapshot upload")?;
        saved += &format!(", server:{REMOTE_SNAPSHOT}");
    }
    let waiting = std::mem::take(&mut *app.snapshots.lock().unwrap());
    waiting.into_iter().for_each(|w| drop(w.send(saved.clone())));
    Ok(saved)
}

/// `curl http://127.0.0.1:1414` takes a snapshot of the UI and answers with its path.
async fn control_api(handle: AppHandle) {
    let listener = match TcpListener::bind("127.0.0.1:1414").await {
        Ok(listener) => listener,
        Err(e) => return log::warn!("[API] Port 1414 is taken, control API disabled: {e}"),
    };
    while let Ok((mut socket, _)) = listener.accept().await {
        let handle = handle.clone();
        tokio::spawn(async move {
            let mut head = [0; 4096];
            let read = tokio::time::timeout(Duration::from_secs(5), socket.read(&mut head)).await;
            let Ok(Ok(n)) = read else { return };
            let head = String::from_utf8_lossy(&head[..n]).to_lowercase();
            // Browsers send Origin or a foreign Host; web pages must not be able to trigger this.
            let local = head.contains("\r\nhost: 127.0.0.1:1414\r\n") || head.contains("\r\nhost: localhost:1414\r\n");
            let (code, body) = if !local || head.contains("\r\norigin:") || head.contains("\r\nsec-fetch-site:") {
                ("403 Forbidden", "ERR: local tools only".to_string())
            } else {
                let (tx, rx) = oneshot::channel();
                handle.state::<App>().snapshots.lock().unwrap().push(tx);
                emit(&handle, "audit", ());
                match tokio::time::timeout(Duration::from_secs(20), rx).await {
                    Ok(Ok(path)) => ("200 OK", format!("OK: {path}")),
                    _ => ("500 Internal Server Error", "ERR: no snapshot from the UI".into()),
                }
            };
            let reply = format!("HTTP/1.1 {code}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}\n", body.len() + 1);
            let _ = socket.write_all(reply.as_bytes()).await;
        });
    }
}

// --- Startup ---

/// Shows Ter's own messages and library warnings in the LOGS panel. `TER_LOG=debug` shows more.
struct UiLog(OnceLock<AppHandle>);
static LOG: UiLog = UiLog(OnceLock::new());

impl log::Log for UiLog {
    fn enabled(&self, m: &log::Metadata) -> bool {
        let limit = if m.target().starts_with("ter") { log::max_level() } else { log::LevelFilter::Warn };
        m.level() <= limit
    }
    fn log(&self, r: &log::Record) {
        if self.enabled(r.metadata()) {
            eprintln!("[{}] {}", r.level(), r.args());
            if let Some(app) = self.0.get() {
                emit(app, "log", format!("[{}] {}", r.level(), r.args()));
            }
        }
    }
    fn flush(&self) {}
}

/// WebKitGTK renders blank windows on some drivers. WSL needs software rendering; elsewhere it is opt-in.
#[cfg(target_os = "linux")]
fn work_around_webkit() {
    let set = |k, v| {
        if std::env::var_os(k).is_none() {
            // SAFETY: called first in `run`, before any other thread exists.
            unsafe { std::env::set_var(k, v) }
        }
    };
    set("WEBKIT_DISABLE_DMABUF_RENDERER", "1");
    let wsl = std::fs::read_to_string("/proc/version").is_ok_and(|v| v.to_lowercase().contains("microsoft"));
    if wsl || std::env::var_os("TER_SOFTWARE_RENDER").is_some() {
        set("WEBKIT_DISABLE_COMPOSITING_MODE", "1");
        set("LIBGL_ALWAYS_SOFTWARE", "1");
    }
}

fn open_vault(app: &tauri::App) -> Any<Vault> {
    let dir = app.path().app_data_dir()?;
    std::fs::create_dir_all(&dir)?;
    let file = dir.join("ter.db");
    let backup = dir.join("ter-v2-backup.db");
    if file.exists() && !backup.exists() {
        std::fs::copy(&file, backup).context("backing up the database")?;
    }
    Vault::open(Path::new(&file))
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    #[cfg(target_os = "linux")]
    work_around_webkit();
    let level = std::env::var("TER_LOG").ok().and_then(|l| l.parse().ok()).unwrap_or(log::LevelFilter::Info);
    let _ = log::set_logger(&LOG).map(|()| log::set_max_level(level));

    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_clipboard_manager::init())
        .manage(web::Windows::default())
        .setup(|app| {
            let _ = LOG.0.set(app.handle().clone());
            app.manage(App {
                vault: Mutex::new(open_vault(app)?),
                session: Default::default(),
                ptys: Default::default(),
                monitor: Default::default(),
                mihomo: Default::default(),
                snapshots: Default::default(),
            });
            #[cfg(desktop)]
            tauri::async_runtime::spawn(control_api(app.handle().clone()));
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            vault_unlocked, unlock, servers, save_server, delete_server, server_chain, bookmarks, save_bookmark, delete_bookmark,
            preferences, save_preference, connect, ping, tunnel, reverse_tunnel, socks_port, kill_process, pty_open, pty_write,
            pty_resize, pty_ack, pty_close, list_dir, read_text, preview, read_bytes, write_file, delete_file, download, upload,
            skills, export_file, import_file, archives, read_archive, latest_reply, copy, paste, open_external, plugins,
            run_plugin, mihomo_start, mihomo_stop, mihomo_running, web_open, web_place, web_close, web_act, save_snapshot
        ])
        .build(tauri::generate_context!())
        .expect("Ter could not start")
        .run(|handle, event| match event {
            RunEvent::WindowEvent { label, event, .. } if label == "main" => match event {
                WindowEvent::Moved(_) | WindowEvent::ScaleFactorChanged { .. } => web::follow(handle),
                WindowEvent::Destroyed => handle.exit(0),
                _ => {}
            },
            RunEvent::Exit => {
                let app = handle.state::<App>();
                app.ptys.clear();
                app.mihomo.lock().unwrap().take();
            }
            _ => {}
        });
}
