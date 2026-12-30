# Architecture

## Backend (`src-tauri/src`)

| File | Responsibility |
| :-- | :-- |
| `lib.rs` | App state, all commands, the control API on 127.0.0.1:1414 |
| `ssh.rs` | One SSH session: jump chain, host keys, files, tunnels, SOCKS5 |
| `pty.rs` | Terminals, local or remote, with flow control towards the interface |
| `scan.rs` | Finds `[TER_*]` commands in terminal output, archives AI sessions |
| `vault.rs` | SQLite and encryption, migration from version 2 |
| `sys.rs` | Health probe, link quality, plugins, Mihomo |
| `web.rs`, `page.js` | Native pages placed over the window, and the script injected into them |

Rules that keep it fast and safe:

- **Terminal bytes are binary.** Output goes through a Tauri channel, batched, never as JSON. The interface acknowledges
  what it has drawn (`pty_ack`); a flood therefore slows the program down instead of the window. Input and output are
  independent, so a long paste cannot block the output that has to be read first.
- **One SFTP session** is opened and reused. Transfers keep many requests in flight, so latency does not limit them.
- **No lock is held while waiting for the network.**
- **Nothing from outside becomes shell text** without quoting. Passwords never leave the backend.
- **Host keys** are remembered on first use; a changed key refuses the connection.

## Interface (`src`)

`state.ts` holds the shared state (persisted values use `stored`), `actions.ts` everything the user can do,
`menus.ts` the context menus, `term.ts` the xterm.js instances. Terminals live outside the components: moving a tab to
another pane moves its element, so nothing restarts. Components only render state and call actions.

To add a widget: write the component, add its name to `Widget` in `state.ts` and to `WIDGETS` in `App.vue`, and list it
in `Settings.vue`. It must work in any zone.

## Tests

`src-tauri/src/tests.rs` starts a private `sshd` with throwaway keys and goes through the real code: files, tunnels,
jump hosts, changed host keys, terminals, lost connections. They are skipped where no `sshd` exists.
