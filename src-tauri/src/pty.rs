//! Terminals. Local shells and SSH channels share one pump that batches, filters and throttles output.

use crate::scan::{Capture, Scanner, Signal};
use crate::ssh::{quote, Session};
use anyhow::Result;
use russh::{client, Channel, ChannelMsg, ChannelReadHalf};
use std::sync::{atomic::AtomicUsize, atomic::Ordering::SeqCst, Arc};
use std::time::Duration;
use tokio::{sync::mpsc, sync::oneshot, sync::Notify, time::Instant};

/// Output the UI may have pending before we stop reading, which in turn slows the program down.
const HIGH_WATER: usize = 1 << 20;
const FRAME: Duration = Duration::from_millis(8);
const MAX_BATCH: usize = 256 * 1024;

pub enum Input {
    Data(String),
    Resize(u16, u16),
}

#[derive(Default)]
struct Credit {
    pending: AtomicUsize,
    freed: Notify,
}

#[derive(Clone)]
pub struct Pty {
    pub input: mpsc::Sender<Input>,
    credit: Arc<Credit>,
}

impl Pty {
    /// The UI has rendered `n` bytes.
    pub fn ack(&self, n: usize) {
        let _ = self.credit.pending.fetch_update(SeqCst, SeqCst, |p| Some(p.saturating_sub(n)));
        self.credit.freed.notify_one();
    }
}

pub trait Sink: Send + 'static {
    /// Returns false once nobody is listening any more.
    fn output(&self, data: Vec<u8>) -> bool;
    fn signal(&self, signal: Signal);
    fn exit(&self);
}

pub enum Source {
    Remote(Channel<client::Msg>),
    #[cfg(not(target_os = "android"))]
    Local(local::Shell),
}

enum Reader {
    /// The flag is set when the program ended, as opposed to the connection.
    Remote(ChannelReadHalf, bool),
    #[cfg(not(target_os = "android"))]
    Local(local::Output),
}

impl Reader {
    async fn read(&mut self) -> Option<Vec<u8>> {
        match self {
            Self::Remote(channel, ended) => loop {
                match channel.wait().await? {
                    ChannelMsg::Data { data } | ChannelMsg::ExtendedData { data, .. } => return Some(data.to_vec()),
                    ChannelMsg::ExitStatus { .. } | ChannelMsg::ExitSignal { .. } | ChannelMsg::Eof | ChannelMsg::Close => *ended = true,
                    _ => {}
                }
            },
            #[cfg(not(target_os = "android"))]
            Self::Local(output) => output.recv().await,
        }
    }

    fn ended(&self) -> bool {
        !matches!(self, Self::Remote(_, false))
    }
}

impl Source {
    /// Opens a shell inside a tmux session named `name`, or a plain login shell without tmux.
    pub async fn remote(session: &Session, name: &str, cols: u16, rows: u16) -> Result<Self> {
        let channel = session.channel().await?;
        channel.request_pty(true, "xterm-256color", cols.into(), rows.into(), 0, 0, &[]).await?;
        let script = format!(
            r#"if command -v tmux >/dev/null 2>&1; then exec tmux -u new-session -A -s {} \; set-option status off; else exec "${{SHELL:-/bin/sh}}" -l; fi"#,
            quote(name)
        );
        channel.exec(true, format!("exec sh -c {}", quote(&script))).await?;
        Ok(Self::Remote(channel))
    }

    /// Input runs on its own: a program that is busy printing may not read a long paste until we drain its output.
    fn start(self, mut inputs: mpsc::Receiver<Input>, closed: oneshot::Sender<()>) -> Reader {
        match self {
            Self::Remote(channel) => {
                let (reader, writer) = channel.split();
                tokio::spawn(async move {
                    let _closed = closed;
                    while let Some(input) = inputs.recv().await {
                        let done = match input {
                            Input::Data(data) => writer.data(data.as_bytes()).await,
                            Input::Resize(cols, rows) => writer.window_change(cols.into(), rows.into(), 0, 0).await,
                        };
                        if done.is_err() { return }
                    }
                    let _ = writer.close().await;
                });
                Reader::Remote(reader, false)
            }
            #[cfg(not(target_os = "android"))]
            Self::Local(shell) => Reader::Local(shell.start(inputs, closed)),
        }
    }
}

/// Runs a terminal until the program exits, the UI goes away or the returned [`Pty`] is dropped.
pub fn spawn(tab: &str, source: Source, sink: impl Sink) -> Pty {
    let (input, inputs) = mpsc::channel(1024);
    let (closing, mut closed) = oneshot::channel();
    let credit = Arc::new(Credit::default());
    let pty = Pty { input, credit: credit.clone() };
    let mut reader = source.start(inputs, closing);
    let (mut scanner, mut capture) = (Scanner::default(), Capture::new(tab));
    tokio::spawn(async move {
        let mut batch = Vec::new();
        let mut sent = Instant::now();
        let mut exited = false;
        loop {
            let open = credit.pending.load(SeqCst) < HIGH_WATER;
            let flush_at = if batch.is_empty() { scanner.patience().map(|p| Instant::now() + p) } else { Some(sent + FRAME) };
            tokio::select! {
                biased;
                _ = &mut closed => break,
                _ = credit.freed.notified(), if !open => continue,
                _ = tokio::time::sleep_until(flush_at.unwrap_or(sent)), if flush_at.is_some() => {
                    if batch.is_empty() { batch = scanner.release() }
                }
                data = reader.read(), if open => match data {
                    Some(data) => {
                        capture.feed(&data);
                        batch.extend_from_slice(&scanner.feed(&data, |s| sink.signal(s)));
                        // The first bytes after a pause go out at once; a flood is sent once per frame.
                        if batch.is_empty() || (sent.elapsed() < FRAME && batch.len() < MAX_BATCH) { continue }
                    }
                    None => { exited = reader.ended(); break }
                },
                _ = tokio::time::sleep(Duration::from_secs(5)) => {
                    // A UI that stopped acknowledging must not stall the other terminals on this connection.
                    credit.pending.store(0, SeqCst);
                    capture.finish_if_idle();
                    continue
                }
            }
            credit.pending.fetch_add(batch.len(), SeqCst);
            sent = Instant::now();
            if !sink.output(std::mem::take(&mut batch)) { break }
        }
        batch.extend(scanner.release());
        if !batch.is_empty() { sink.output(batch); }
        capture.finish();
        if exited { sink.exit() }
    });
    pty
}

#[cfg(not(target_os = "android"))]
pub mod local {
    use super::*;
    use portable_pty::{native_pty_system, ChildKiller, CommandBuilder, MasterPty, PtySize};
    use std::io::{Read, Write};

    pub struct Shell {
        output: mpsc::Receiver<Vec<u8>>,
        master: Box<dyn MasterPty + Send>,
        killer: Killer,
    }

    struct Killer(Box<dyn ChildKiller + Send + Sync>);

    impl Drop for Killer {
        fn drop(&mut self) {
            let _ = self.0.kill();
        }
    }

    /// Shell output; the shell is killed when this is dropped.
    pub struct Output(mpsc::Receiver<Vec<u8>>, #[allow(dead_code)] Killer);

    impl Output {
        pub async fn recv(&mut self) -> Option<Vec<u8>> {
            self.0.recv().await
        }
    }

    fn size(cols: u16, rows: u16) -> PtySize {
        PtySize { rows, cols, pixel_width: 0, pixel_height: 0 }
    }

    impl Shell {
        pub fn open(cols: u16, rows: u16) -> Result<Self> {
            let pair = native_pty_system().openpty(size(cols, rows))?;
            #[cfg(windows)]
            let mut cmd = CommandBuilder::new("powershell.exe");
            #[cfg(not(windows))]
            let mut cmd = CommandBuilder::new_default_prog();
            cmd.cwd(crate::home());
            cmd.env("TERM", "xterm-256color");
            // Apps started from a desktop launcher inherit no locale, which breaks non-ASCII output.
            if ["LC_ALL", "LC_CTYPE", "LANG"].iter().all(|k| std::env::var_os(k).is_none()) {
                cmd.env("LANG", if cfg!(target_os = "macos") { "en_US.UTF-8" } else { "C.UTF-8" });
            }
            let mut child = pair.slave.spawn_command(cmd)?;
            drop(pair.slave);
            let killer = Killer(child.clone_killer());
            let mut reader = pair.master.try_clone_reader()?;
            let (tx, output) = mpsc::channel(8);
            std::thread::spawn(move || {
                let mut buf = vec![0; 64 * 1024];
                while let Ok(n @ 1..) = reader.read(&mut buf) {
                    if tx.blocking_send(buf[..n].to_vec()).is_err() { break }
                }
                drop(tx);
                let _ = child.wait();
            });
            Ok(Self { output, master: pair.master, killer })
        }

        pub fn start(self, mut inputs: mpsc::Receiver<Input>, closed: oneshot::Sender<()>) -> Output {
            let master = self.master;
            std::thread::spawn(move || {
                let _closed = closed;
                let Ok(mut writer) = master.take_writer() else { return };
                while let Some(input) = inputs.blocking_recv() {
                    let done = match input {
                        Input::Data(data) => writer.write_all(data.as_bytes()).and_then(|()| writer.flush()).is_ok(),
                        Input::Resize(cols, rows) => master.resize(size(cols, rows)).is_ok(),
                    };
                    if !done { break }
                }
            });
            Output(self.output, self.killer)
        }
    }
}
