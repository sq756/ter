//! One SSH connection: jump-host chain, exec, SFTP and tunnels.

use crate::vault::Server;
use anyhow::{bail, ensure, Context, Result};
use dashmap::DashMap;
use futures_util::{stream, StreamExt, TryStreamExt};
use russh::{client, keys, Channel, ChannelMsg};
use russh_sftp::{client::error::Error as SftpError, client::SftpSession, protocol::OpenFlags};
use std::{future::Future, io::SeekFrom, path::Path, path::PathBuf, sync::Arc, time::Duration};
use tokio::io::{copy_bidirectional, AsyncRead, AsyncReadExt, AsyncSeekExt, AsyncWrite, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::{sync::Mutex, sync::RwLock, task::AbortHandle, time::timeout};

type Handle = client::Handle<Client>;
type Forwards = Arc<DashMap<u32, u16>>;

const CHUNK: u64 = 255 * 1024;
const LANES: u64 = 32;

struct Client {
    /// Name under which the host key is remembered; jump-host targets are scoped by their proxy.
    alias: String,
    port: u16,
    forwards: Forwards,
}

impl client::Handler for Client {
    type Error = anyhow::Error;

    /// Trust on first use. A different key later, of any algorithm, is refused.
    async fn check_server_key(&mut self, key: &keys::PublicKey) -> Result<bool> {
        let path = crate::ter_dir("").join("known_hosts");
        let known = keys::known_hosts::known_host_keys_path(&self.alias, self.port, &path).unwrap_or_default();
        if known.is_empty() {
            keys::known_hosts::learn_known_hosts_path(&self.alias, self.port, key, &path)?;
            log::info!("[SSH] New host key for {}: {}", self.alias, key.fingerprint(keys::HashAlg::Sha256));
        } else if !known.iter().any(|(_, k)| k.key_data() == key.key_data()) {
            bail!(
                "HOST KEY CHANGED for {}. Someone may be intercepting the connection. If the server was reinstalled, remove its line from {}",
                self.alias,
                path.display()
            );
        }
        Ok(true)
    }

    async fn server_channel_open_forwarded_tcpip(
        &mut self, channel: Channel<client::Msg>, _: &str, port: u32, _: &str, _: u32, _: &mut client::Session,
    ) -> Result<()> {
        if let Some(local) = self.forwards.get(&port).map(|p| *p) {
            tokio::spawn(async move {
                let mut socket = TcpStream::connect(("127.0.0.1", local)).await?;
                copy_bidirectional(&mut socket, &mut channel.into_stream()).await
            });
        }
        Ok(())
    }
}

pub struct Session {
    pub id: String,
    pub host: String,
    handle: RwLock<Handle>,
    _proxies: Vec<Handle>,
    forwards: Forwards,
    sftp: Mutex<Option<Arc<SftpSession>>>,
    tunnels: Mutex<Vec<(u16, u16, AbortHandle)>>,
    socks: Mutex<Option<(u16, AbortHandle)>>,
}

impl Drop for Session {
    fn drop(&mut self) {
        self.tunnels.get_mut().iter().for_each(|t| t.2.abort());
        self.socks.get_mut().iter().for_each(|s| s.1.abort());
    }
}

async fn authenticate(handle: &mut Handle, hop: &Server) -> Result<()> {
    let password = hop.password.as_deref().unwrap_or_default();
    if let Some(path) = &hop.key_path {
        let path = match path.strip_prefix("~/") {
            Some(rest) => crate::home().join(rest),
            None => PathBuf::from(path),
        };
        let key = keys::load_secret_key(&path, Some(password).filter(|p| !p.is_empty())).with_context(|| format!("key {}", path.display()))?;
        let hash = handle.best_supported_rsa_hash().await?.flatten();
        let key = keys::PrivateKeyWithHashAlg::new(Arc::new(key), hash);
        ensure!(handle.authenticate_publickey(&hop.user, key).await?.success(), "{} refused the key for {}", hop.label, hop.user);
        return Ok(());
    }
    if handle.authenticate_password(&hop.user, password).await?.success() {
        return Ok(());
    }
    // Servers with PAM often offer keyboard-interactive instead of plain passwords.
    use client::KeyboardInteractiveAuthResponse as Reply;
    let mut reply = handle.authenticate_keyboard_interactive_start(&hop.user, None).await?;
    for _ in 0..4 {
        reply = match reply {
            Reply::Success => return Ok(()),
            Reply::Failure { .. } => break,
            Reply::InfoRequest { prompts, .. } => {
                let answers = prompts.iter().map(|_| password.to_string()).collect();
                handle.authenticate_keyboard_interactive_respond(answers).await?
            }
        };
    }
    bail!("{} refused the password for {}", hop.label, hop.user)
}

impl Session {
    /// Connects through every hop of `chain`, reporting progress as it goes.
    pub async fn connect(chain: Vec<Server>, status: impl Fn(String)) -> Result<Self> {
        let config = Arc::new(client::Config { nodelay: true, window_size: 16 << 20, ..Default::default() });
        let forwards = Forwards::default();
        let mut handles: Vec<Handle> = Vec::new();
        let mut proxy: Option<&Server> = None;
        for hop in &chain {
            status(format!("[STEP] Connecting to {}:{}...", hop.host, hop.port));
            let alias = proxy.map_or(hop.host.clone(), |p| format!("{}.via.{}", hop.host, p.id));
            let client = Client { alias, port: hop.port, forwards: forwards.clone() };
            let handshake = async {
                match (handles.last(), proxy.and_then(|p| p.pre_connect_script.as_ref())) {
                    (Some(via), script) => {
                        if let Some(script) = script {
                            status("[STEP] Running the jump host's pre-connect script...".into());
                            match timeout(Duration::from_secs(30), async { run(via.channel_open_session().await?, script).await }).await {
                                Ok(done) => drop(done?),
                                Err(_) => status("[WARN] Script still running after 30s, continuing".into()),
                            }
                        }
                        let tcp = via.channel_open_direct_tcpip(&hop.host, hop.port.into(), "127.0.0.1", 0);
                        let tcp = timeout(Duration::from_secs(10), tcp).await.context("jump host cannot reach the target")??;
                        client::connect_stream(config.clone(), tcp.into_stream(), client).await
                    }
                    _ => {
                        let tcp = TcpStream::connect((hop.host.as_str(), hop.port));
                        let tcp = timeout(Duration::from_secs(5), tcp).await.context("TCP connection timed out")??;
                        tcp.set_nodelay(true)?;
                        client::connect_stream(config.clone(), tcp, client).await
                    }
                }
            };
            let mut handle = timeout(Duration::from_secs(50), handshake).await.context("SSH handshake timed out")?.with_context(|| hop.label.clone())?;
            timeout(Duration::from_secs(20), authenticate(&mut handle, hop)).await.context("Login timed out")??;
            handles.push(handle);
            proxy = Some(hop);
        }
        let (target, handle) = (chain.last().context("Nothing to connect to")?, handles.pop().unwrap());
        Ok(Self {
            id: target.id.clone(),
            host: target.host.clone(),
            handle: RwLock::new(handle),
            _proxies: handles,
            forwards,
            sftp: Default::default(),
            tunnels: Default::default(),
            socks: Default::default(),
        })
    }

    pub async fn is_closed(&self) -> bool {
        self.handle.read().await.is_closed()
    }

    pub async fn channel(&self) -> Result<Channel<client::Msg>> {
        let open = async { Ok(self.handle.read().await.channel_open_session().await?) };
        timeout(Duration::from_secs(15), open).await.context("The server is not responding")?
    }

    pub async fn exec(&self, cmd: &str) -> Result<String> {
        // The handle is only locked while opening, or a slow command would hold up everything else.
        run(self.channel().await?, cmd).await
    }

    /// Round-trip time of an SSH keepalive.
    pub async fn ping(&self) -> Result<Duration> {
        let start = std::time::Instant::now();
        timeout(Duration::from_secs(10), async { self.handle.read().await.send_ping().await }).await.context("No reply within 10s")??;
        ensure!(!self.is_closed().await, "Connection closed");
        Ok(start.elapsed())
    }

    /// Runs an operation on the shared SFTP session, reopening it once if it died.
    async fn sftp<T, F: Future<Output = Result<T, SftpError>>>(&self, op: impl Fn(Arc<SftpSession>) -> F) -> Result<T> {
        for retry in [true, false] {
            let sftp = {
                let mut cached = self.sftp.lock().await;
                match &*cached {
                    Some(sftp) => sftp.clone(),
                    None => {
                        let channel = self.channel().await?;
                        channel.request_subsystem(true, "sftp").await?;
                        cached.insert(Arc::new(SftpSession::new_opts(channel.into_stream(), Some(30)).await?)).clone()
                    }
                }
            };
            match op(sftp).await {
                Err(SftpError::Status(s)) => bail!("{}", if s.error_message.is_empty() { s.status_code.to_string() } else { s.error_message }),
                Err(e) => {
                    *self.sftp.lock().await = None;
                    if !retry { return Err(e.into()) }
                }
                Ok(v) => return Ok(v),
            }
        }
        unreachable!()
    }

    pub async fn list(&self, path: &str) -> Result<Listing> {
        let path = if path.is_empty() { "." } else { path };
        self.sftp(|sftp| async move {
            let path = sftp.canonicalize(path).await?;
            let base = path.trim_end_matches('/');
            let mut files: Vec<_> = sftp.read_dir(&path).await?.map(|e| {
                let (name, meta) = (e.file_name(), e.metadata());
                Entry { path: format!("{base}/{name}"), is_dir: meta.is_dir(), is_link: meta.is_symlink(), size: meta.len(), name }
            }).collect();
            // A link to a directory should open like one.
            let links: Vec<_> = files.iter().enumerate().filter(|(_, f)| f.is_link).map(|(i, f)| (i, f.path.clone())).collect();
            let sftp = &sftp;
            let mut kinds = stream::iter(links).map(|(i, path)| async move { (i, sftp.metadata(path).await.is_ok_and(|m| m.is_dir())) }).buffer_unordered(32);
            while let Some((i, is_dir)) = kinds.next().await {
                files[i].is_dir = is_dir;
            }
            files.sort_by_cached_key(|f| (!f.is_dir, f.name.to_lowercase()));
            Ok(Listing { path, files })
        }).await
    }

    /// Reads at most `limit` bytes; the flag tells whether there was more.
    pub async fn read(&self, path: &str, limit: u64) -> Result<(Vec<u8>, bool)> {
        self.sftp(|sftp| async move {
            let mut data = Vec::new();
            sftp.open(path).await?.take(limit + 1).read_to_end(&mut data).await?;
            let more = data.len() as u64 > limit;
            data.truncate(limit as usize);
            Ok((data, more))
        }).await
    }

    pub async fn write(&self, path: &str, data: &[u8]) -> Result<()> {
        self.sftp(|sftp| async move {
            let mut file = sftp.create(path).await?;
            file.write_all(data).await?;
            Ok(file.shutdown().await?)
        }).await
    }

    pub async fn delete(&self, path: &str) -> Result<()> {
        self.sftp(|sftp| async move { sftp.remove_file(path).await }).await
    }

    pub async fn download(&self, remote: &str, local: &Path) -> Result<u64> {
        let part = PathBuf::from(format!("{}.part", local.display()));
        let part = &part;
        let done = self.sftp(|sftp| async move {
            let size = sftp.metadata(remote).await?.len();
            let mut out = tokio::fs::File::create(part).await?;
            if size == 0 {
                // Also covers /proc-style files that report no size.
                let copied = tokio::io::copy(&mut sftp.open(remote).await?, &mut out).await?;
                out.flush().await?;
                return Ok(copied);
            }
            parallel(size, |_| async { Ok((sftp.open(remote).await?, tokio::fs::OpenOptions::new().write(true).open(part).await?)) }).await?;
            Ok(size)
        }).await;
        match done {
            Ok(size) => tokio::fs::rename(part, local).await.map(|()| size).map_err(Into::into),
            Err(e) => {
                let _ = tokio::fs::remove_file(part).await;
                Err(e)
            }
        }
    }

    pub async fn upload(&self, local: &Path, remote: &str) -> Result<u64> {
        self.sftp(|sftp| async move {
            let size = tokio::fs::metadata(local).await?.len();
            sftp.create(remote).await?.shutdown().await?;
            parallel(size, |_| async { Ok((tokio::fs::File::open(local).await?, sftp.open_with_flags(remote, OpenFlags::WRITE).await?)) }).await?;
            Ok(size)
        }).await
    }

    /// Forwards a local port to `port` on the server and returns the local one. Reuses open tunnels.
    pub async fn tunnel(self: &Arc<Self>, port: u16) -> Result<u16> {
        let mut tunnels = self.tunnels.lock().await;
        if let Some(t) = tunnels.iter().find(|t| t.0 == port) {
            return Ok(t.1);
        }
        let (local, task) = self.listen(move |session, mut socket| async move {
            let mut remote = session.dial("127.0.0.1", port).await?;
            copy_bidirectional(&mut socket, &mut remote).await?;
            Ok(())
        }).await?;
        tunnels.push((port, local, task));
        Ok(local)
    }

    /// Starts a SOCKS5 proxy that exits at the server.
    pub async fn socks(self: &Arc<Self>) -> Result<u16> {
        let mut socks = self.socks.lock().await;
        if let Some((port, _)) = &*socks {
            return Ok(*port);
        }
        let (port, task) = self.listen(|session, mut socket| async move {
            let (host, port) = timeout(Duration::from_secs(10), socks_request(&mut socket)).await??;
            let remote = session.dial(&host, port).await;
            let code = if remote.is_ok() { 0 } else { 5 };
            socket.write_all(&[5, code, 0, 1, 0, 0, 0, 0, 0, 0]).await?;
            copy_bidirectional(&mut socket, &mut remote?).await?;
            Ok(())
        }).await?;
        *socks = Some((port, task));
        Ok(port)
    }

    pub async fn socks_port(&self) -> Option<u16> {
        self.socks.lock().await.as_ref().map(|s| s.0)
    }

    /// Makes the server listen on `remote` and forward to `local` on this machine.
    pub async fn reverse_tunnel(&self, remote: u16, local: u16) -> Result<()> {
        if self.forwards.insert(remote.into(), local).is_some() {
            return Ok(()); // already listening, only the local target changed
        }
        let asked = self.handle.write().await.tcpip_forward("127.0.0.1", remote.into()).await;
        if asked.is_err() {
            self.forwards.remove(&remote.into());
        }
        asked.map(drop).with_context(|| format!("The server refused to listen on port {remote}"))
    }

    async fn dial(&self, host: &str, port: u16) -> Result<impl AsyncRead + AsyncWrite> {
        Ok(self.handle.read().await.channel_open_direct_tcpip(host, port.into(), "127.0.0.1", 0).await?.into_stream())
    }

    async fn listen<F>(self: &Arc<Self>, serve: impl Fn(Arc<Self>, TcpStream) -> F + Send + 'static) -> Result<(u16, AbortHandle)>
    where
        F: Future<Output = Result<()>> + Send + 'static,
    {
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let port = listener.local_addr()?.port();
        let session = Arc::downgrade(self);
        let task = tokio::spawn(async move {
            while let (Ok((socket, _)), Some(session)) = (listener.accept().await, session.upgrade()) {
                let _ = socket.set_nodelay(true);
                let serving = serve(session, socket);
                tokio::spawn(async move {
                    if let Err(e) = serving.await {
                        log::debug!("[TUNNEL] {e:#}");
                    }
                });
            }
        });
        Ok((port, task.abort_handle()))
    }
}

async fn run(mut channel: Channel<client::Msg>, cmd: &str) -> Result<String> {
    channel.exec(true, cmd).await?;
    let mut out = Vec::new();
    while let Some(msg) = channel.wait().await {
        if let ChannelMsg::Data { data } = msg {
            out.extend_from_slice(&data);
        }
    }
    Ok(String::from_utf8_lossy(&out).into_owned())
}

/// Copies `size` bytes over many handles at once, so throughput is not limited to one chunk per round trip.
async fn parallel<R, W, F>(size: u64, open: impl Fn(u64) -> F) -> Result<(), SftpError>
where
    R: AsyncRead + AsyncSeekExt + Unpin,
    W: AsyncWrite + AsyncSeekExt + Unpin,
    F: Future<Output = Result<(R, W), SftpError>>,
{
    let next = std::sync::atomic::AtomicU64::new(0);
    let (next, open) = (&next, &open);
    let lanes = (0..size.div_ceil(CHUNK).min(LANES)).map(|lane| async move {
        let (mut from, mut to) = open(lane).await?;
        let mut buf = vec![0; CHUNK as usize];
        loop {
            let at = next.fetch_add(CHUNK, std::sync::atomic::Ordering::Relaxed);
            if at >= size {
                break;
            }
            let chunk = &mut buf[..CHUNK.min(size - at) as usize];
            from.seek(SeekFrom::Start(at)).await?;
            from.read_exact(chunk).await?;
            to.seek(SeekFrom::Start(at)).await?;
            to.write_all(chunk).await?;
        }
        Ok(to.shutdown().await?)
    });
    stream::iter(lanes).buffer_unordered(LANES as usize).try_collect::<()>().await
}

async fn socks_request(s: &mut TcpStream) -> Result<(String, u16)> {
    ensure!(s.read_u8().await? == 5, "not SOCKS5");
    let mut methods = vec![0; s.read_u8().await?.into()];
    s.read_exact(&mut methods).await?;
    s.write_all(&[5, 0]).await?;
    let mut head = [0; 4];
    s.read_exact(&mut head).await?;
    let host = match head[3] {
        1 => std::net::Ipv4Addr::from(s.read_u32().await?).to_string(),
        4 => std::net::Ipv6Addr::from(s.read_u128().await?).to_string(),
        3 => {
            let mut name = vec![0; s.read_u8().await?.into()];
            s.read_exact(&mut name).await?;
            String::from_utf8(name)?
        }
        _ => bail!("bad address type"),
    };
    let port = s.read_u16().await?;
    if head[1] != 1 {
        s.write_all(&[5, 7, 0, 1, 0, 0, 0, 0, 0, 0]).await?;
        bail!("only CONNECT is supported");
    }
    Ok((host, port))
}

#[derive(serde::Serialize)]
pub struct Entry {
    pub name: String,
    pub path: String,
    pub is_dir: bool,
    #[serde(skip)]
    is_link: bool,
    pub size: u64,
}

#[derive(serde::Serialize)]
pub struct Listing {
    pub path: String,
    pub files: Vec<Entry>,
}

pub fn quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}
