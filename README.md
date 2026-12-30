# Ter (⚡) – visual SSH workstation

Terminals, files, web pages and system health of a server in one window, built so that programs
(and AI agents) running in the terminal can drive the interface too. Tauri 2 + Rust, Vue 3, xterm.js.

## What it does

- **Terminals** over SSH or local, split view, background tabs, tmux sessions that survive a lost connection
- **Files** over SFTP: browse, preview, edit, upload, download, dump text or PDF into the terminal
- **Web deck**: `localhost:PORT` of the server opens through an automatic tunnel; grid view, bookmarks, DOM extraction
- **Network**: jump host chains, SOCKS5 proxy, reverse tunnels, Mihomo, link quality (TCP, Tailscale direct or relayed)
- **Health** of the server, read with a plain shell: nothing has to be installed there
- **Vault**: passwords encrypted with AES-256-GCM under a master password (Argon2id, own salt per installation)
- Skills (`~/.ter/skills.json` on the server), plugins (`~/.ter/plugins` on this machine), archived AI sessions, macros,
  Morse input, lock screen, layout matrix, safe mode without GPU

## Control from the terminal

A program prints one of these lines and Ter acts on it. The line itself is not shown.
See [TER_AGENT_PROTOCOL.md](TER_AGENT_PROTOCOL.md) for all of them.

```
[TER_RPC] {"action": "notify", "msg": "Build finished"}
[TER_RPC] {"action": "navigate", "url": "http://localhost:3000"}
[TER_ACTION: click(12)]
```

`curl http://127.0.0.1:1414` takes a snapshot of the window and answers with its path; the picture is also
uploaded to `/tmp/current_ui.png` on the connected server.

## Plugins

`~/.ter/plugins/my-plugin/manifest.yaml`:

```yaml
name: "Server Traffic"
description: "Shows traffic as a chart"
command: "python traffic.py"
parameters: []
```

The command prints JSON: `{"type": "text", "message": "..."}` or `{"type": "chart", "message": [400, 300, 500]}`.

## Development

```bash
npm install
npm run tauri dev      # run the app
npm run build          # type-check and bundle the interface
cd src-tauri && cargo test --lib                                        # includes tests against a private local sshd
cd src-tauri && cargo test --lib --release -- --ignored --nocapture     # benchmarks
```

[ARCHITECTURE.md](ARCHITECTURE.md) explains the code. The Go program in `ter_agent/` is an optional helper for servers
(health and long-running tasks over HTTP on localhost, token required); the app does not need it.

MIT License. Built by [sq756](https://github.com/sq756).
