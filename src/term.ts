// xterm instances. They outlive their components, so moving a tab between panes keeps its screen and scrollback.
import { Channel } from '@tauri-apps/api/core';
import { FitAddon } from '@xterm/addon-fit';
import { WebglAddon } from '@xterm/addon-webgl';
import { Terminal } from '@xterm/xterm';
import '@xterm/xterm/css/xterm.css';
import { reactive, watch } from 'vue';
import { autoSync, call, connected, ctrlHeld, fastSync, fontSize, log, online, safeMode, tabs, triggers } from './state';

interface Entry { term: Terminal; fit: FitAddon; box: HTMLElement; gl?: WebglAddon; opened: boolean; size: string; busy: number }
const entries = new Map<string, Entry>();
/** Terminals that are scrolled up. */
export const scrolledUp = reactive(new Set<string>());
/** Set by actions.ts, which reacts to addresses printed by programs. */
export const hooks = { localUrl: (_: string) => {} };

const FONT = "'JetBrains Mono', 'Fira Code', 'Ubuntu Mono', Menlo, Consolas, monospace";
const ACK = 128 * 1024;
let lastTrigger = 0;

export const type = (id: string | undefined, data: string) =>
  id ? call('pty_write', { tab: id, data }).catch(e => log(`[ERROR] ${e}`)) : Promise.resolve();

function create(id: string): Entry {
  const term = new Terminal({
    cursorBlink: true, fontSize: fontSize.value, fontFamily: FONT, scrollback: 5000,
    theme: { background: '#000000', foreground: '#d4d4d8' },
  });
  const fit = new FitAddon();
  term.loadAddon(fit);
  const box = document.createElement('div');
  box.className = 'term-box';
  term.onData(data => {
    if (ctrlHeld.value && /^[a-z@[\\\]^_ ]$/i.test(data)) {
      data = String.fromCharCode(data.toUpperCase().charCodeAt(0) & 31);
      ctrlHeld.value = false;
    }
    type(id, data);
  });
  const updateScroll = () => {
    const b = term.buffer.active;
    if (b.type === 'normal' && b.viewportY < b.baseY - 5) scrolledUp.add(id);
    else scrolledUp.delete(id);
  };
  term.onScroll(updateScroll);
  box.addEventListener('wheel', () => requestAnimationFrame(updateScroll), { passive: true });
  const entry: Entry = { term, fit, box, opened: false, size: '', busy: 0 };
  entries.set(id, entry);
  return entry;
}

/** AUTO_SYNC: answers known prompts and follows local addresses. */
function watchText(id: string, data: Uint8Array) {
  const text = new TextDecoder().decode(data).replace(/\x1b\[[0-9;?]*[ -/]*[@-~]/g, '');
  const url = text.match(/https?:\/\/(?:localhost|127\.0\.0\.1|0\.0\.0\.0):\d+[^\s'"<>)\]]*/);
  if (url) hooks.localUrl(url[0]);
  const now = Date.now();
  if (now - lastTrigger > (fastSync.value ? 500 : 1500) && triggers.value.some(t => t && text.includes(t))) {
    lastTrigger = now;
    setTimeout(() => type(id, '\r'), 300);
  }
}

function markBusy(id: string, entry: Entry) {
  const tab = !entry.busy && tabs.value.find(t => t.id === id);
  if (!tab) return;
  tab.busy = true;
  entry.busy = window.setTimeout(() => { entry.busy = 0; tab.busy = false; }, 1000);
}

/** Starts the program behind a tab, or attaches to its tmux session again. */
export async function start(id: string) {
  const entry = entries.get(id) ?? create(id);
  const { term } = entry;
  let unacked = 0;
  const output = new Channel<ArrayBuffer | number[]>();
  output.onmessage = message => {
    const data = new Uint8Array(message);
    term.write(data, () => {
      unacked += data.length;
      if (unacked < ACK) return;
      call('pty_ack', { tab: id, bytes: unacked }).catch(() => {});
      unacked = 0;
    });
    markBusy(id, entry);
    if (autoSync.value) watchText(id, data);
  };
  try {
    await call('pty_open', { tab: id, cols: term.cols, rows: term.rows, output });
    // The size may have changed while the program was starting.
    entry.size = '';
    refit(id);
  } catch (e) {
    term.writeln(`\r\n\x1b[31m${e}\x1b[0m`);
    log(`[ERROR] ${e}`);
  }
}

function refit(id: string) {
  const e = entries.get(id);
  if (!e || !e.box.offsetWidth || !e.box.offsetHeight) return;
  const follow = e.term.buffer.active.viewportY >= e.term.buffer.active.baseY;
  e.fit.fit();
  if (follow) e.term.scrollToBottom();
  const size = `${e.term.cols}x${e.term.rows}`;
  if (size === e.size || !connected.value || !online.value) return;
  e.size = size;
  call('pty_resize', { tab: id, cols: e.term.cols, rows: e.term.rows }).catch(() => {});
}

function accelerate(e: Entry) {
  if (safeMode.value || e.gl || !e.opened) return;
  try {
    e.gl = new WebglAddon(true); // snapshots read the canvas back
    e.gl.onContextLoss(() => { e.gl?.dispose(); e.gl = undefined; });
    e.term.loadAddon(e.gl);
  } catch {
    e.gl = undefined; // xterm keeps its DOM renderer
  }
}

/** Shows a terminal inside `parent` until the returned function is called. */
export function attach(id: string, parent: HTMLElement): () => void {
  const e = entries.get(id) ?? create(id);
  parent.appendChild(e.box);
  if (!e.opened) {
    e.term.open(e.box);
    e.opened = true;
  }
  accelerate(e);
  let timer = 0;
  const observer = new ResizeObserver(() => {
    clearTimeout(timer);
    timer = window.setTimeout(refit, 40, id);
  });
  observer.observe(parent);
  refit(id);
  return () => {
    observer.disconnect();
    clearTimeout(timer);
    // Another pane may have taken the terminal over already.
    if (e.box.parentElement !== parent) return;
    e.box.remove();
    e.gl?.dispose();
    e.gl = undefined;
  };
}

export function destroy(id: string) {
  const e = entries.get(id);
  if (!e) return;
  clearTimeout(e.busy);
  entries.delete(id);
  scrolledUp.delete(id);
  e.term.dispose();
  e.box.remove();
}

export const terminal = (id: string | undefined) => (id ? entries.get(id)?.term : undefined);

/** The last `lines` lines of a terminal as text. */
export function screenText(id: string | undefined, lines = 1000) {
  const b = terminal(id)?.buffer.active;
  if (!b) return '';
  const out: string[] = [];
  for (let y = Math.max(0, b.length - lines); y < b.length; y++) {
    const line = b.getLine(y);
    const text = line?.translateToString(true) ?? '';
    if (line?.isWrapped && out.length) out[out.length - 1] += text;
    else out.push(text);
  }
  return out.join('\n').trimEnd();
}

watch(fontSize, size => entries.forEach((e, id) => { e.term.options.fontSize = size; refit(id); }));
watch(safeMode, on => entries.forEach(e => {
  if (on) { e.gl?.dispose(); e.gl = undefined; }
  else if (e.box.isConnected) accelerate(e);
}));
