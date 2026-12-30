// Everything the components share. `stored` values survive restarts in localStorage.
import { invoke } from '@tauri-apps/api/core';
import { computed, reactive, ref, shallowRef, triggerRef, watch, type Ref } from 'vue';

export type TabKind = 'terminal' | 'webview' | 'editor' | 'explorer';
export interface Tab {
  id: string; title: string; kind: TabKind; background: boolean;
  url?: string; path?: string; content?: string; dirty?: boolean; busy?: boolean;
}
export interface Page { id: string; title: string; url: string; path?: string }
export interface Server {
  id: string; label: string; host: string; port: number; user: string; password?: string; key_path?: string | null;
  proxy_id?: string | null; pre_connect_script?: string | null; auto_tunnel: boolean;
}
export interface File { name: string; path: string; is_dir: boolean; size: number }
export interface Skill { id?: string; name: string; rpc?: string; description?: string; icon?: string }
export interface Stats {
  cpu: number; mem_used: number; mem_total: number; disk_used: number; disk_total: number; net_up: number; net_down: number;
  uptime: number; ip: string; gpu: string; tmux: string[]; processes: { pid: number; name: string; cpu: number; mem: number }[];
}
export type Widget = 'SIDEBAR_PANEL' | 'SFTP_EXPLORER' | 'CYBER_HUD' | 'RUNNING_PROCESSES' | 'TERMINAL_MAIN' | 'NONE';
export type View = 'OPS' | 'ARS' | 'NAV' | 'LOGS';

export const call = <T = void>(cmd: string, args?: Record<string, unknown>) => invoke<T>(cmd, args);
export const newId = (prefix: string) => `${prefix}-${crypto.randomUUID().slice(0, 8)}`;
export const quote = (s: string) => `'${s.replace(/'/g, `'\\''`)}'`;

export function stored<T>(key: string, initial: T): Ref<T> {
  const raw = localStorage.getItem(key);
  let value = initial;
  if (raw !== null) {
    try { value = JSON.parse(raw); } catch { value = raw as T; } // Version 2 stored plain strings.
    if (typeof value !== typeof initial || value === null) value = initial;
    else if (typeof initial === 'object' && !Array.isArray(initial)) value = { ...initial, ...value };
  }
  const state = ref(value) as Ref<T>;
  watch(state, v => localStorage.setItem(key, typeof v === 'string' ? v : JSON.stringify(v)), { deep: true });
  return state;
}

// --- Connection ---
export const host = ref('');
export const serverId = ref<string | null>(null);
export const connected = ref(false);
export const online = ref(false);
export const isLocal = computed(() => serverId.value === null);
export const link = ref({ protocol: 'SSH/TCP', relay: null as string | null, is_direct: false, latency: 0 });
export const stats = shallowRef<Stats | null>(null);
export const history = shallowRef<Stats[]>([]);
export function pushStats(s: Stats) {
  stats.value = s;
  history.value = [...history.value.slice(-59), s];
}

// --- Workspace ---
export const tabs = ref<Tab[]>([]);
export const active = reactive({ primary: null as string | null, secondary: null as string | null, pane: 'primary' as 'primary' | 'secondary' });
export const split = ref(false);
export const splitVertical = stored('ter_split_vertical', false);
export const visibleTabs = computed(() => tabs.value.filter(t => !t.background));
export const focusedTab = computed(() => tabs.value.find(t => t.id === active[split.value ? active.pane : 'primary']));
/** Where commands are typed: the focused terminal, or else any visible one. */
export const terminalTab = computed(() => {
  const shown = [active.primary, split.value ? active.secondary : null].map(id => tabs.value.find(t => t.id === id));
  return [focusedTab.value, ...shown].find(t => t?.kind === 'terminal');
});
export const pages = ref<Page[]>([]);
export const activePage = ref<string | null>(null);

export const LAYOUTS = {
  classic: { zoneLeft: 'SIDEBAR_PANEL', zoneMain: 'TERMINAL_MAIN', zoneRight: 'NONE', leftRatio: 25, rightRatio: 25 },
  developer: { zoneLeft: 'SIDEBAR_PANEL', zoneMain: 'TERMINAL_MAIN', zoneRight: 'CYBER_HUD', leftRatio: 20, rightRatio: 30 },
  ops: { zoneLeft: 'SIDEBAR_PANEL', zoneMain: 'TERMINAL_MAIN', zoneRight: 'SFTP_EXPLORER', leftRatio: 20, rightRatio: 20 },
} satisfies Record<string, { zoneLeft: Widget; zoneMain: Widget; zoneRight: Widget; leftRatio: number; rightRatio: number }>;
export type Layout = { zoneLeft: Widget; zoneMain: Widget; zoneRight: Widget; leftRatio: number; rightRatio: number };
export const matrix = stored<Layout>('ter_matrix', { ...LAYOUTS.classic });
export const sidebarOpen = ref(innerWidth > 768);

// --- Preferences ---
export const safeMode = stored('ter_safe_mode', false);
export const nativeWeb = stored('ter_use_native_webview', true);
export const noTunnel = stored('ter_disable_tunnel', false);
export const gridMode = stored('ter_grid_mode', false);
export const grid = stored('ter_grid', { rows: 2, cols: 3 });
export const clipMode = stored<'terminal' | 'editor' | 'webview' | 'bundle'>('ter_clip_mode', 'terminal');
export const fontSize = stored('ter_terminal_font_size', 14);
export const cursor = stored('ter_cursor', { enabled: true, size: 8, glow: 15, color: '#ffffff', breathing: true });
export const macros = stored('ter_macros', [
  { name: 'Root', cmd: 'sudo su -' }, { name: 'Exit', cmd: 'exit' }, { name: 'Status', cmd: 'top' }, { name: 'Clear', cmd: 'clear' },
]);
export const triggers = stored('ter_triggers', ['Allow execution of:', '1. Allow once']);
export const keymap = stored('ter_keymap', { newTab: 'ctrl+t', lock: 'alt+l' });
export const look = stored('ter_look', { contrast: false, still: false, matrix: false });
export const autoLock = stored('ter_auto_lock', 0);
export const fastSync = stored('ter_fast_sync', false);
export const skillEdits = stored<Record<string, Partial<Skill>>>('ter_skill_edits', {});
export const recent = stored<string[]>('ter_fast_access', []);
export const audits = stored<string[]>('ter_audits', []);
export const slots = stored<View[]>('ter_sidebar_slots', ['OPS', 'ARS', 'NAV']);
/** UI look, kept in the database so that it is shared with version 2. */
export const prefs = reactive({ ui_scale: 1, glow_intensity: 50, pulse_speed: 50, conda_path: '', mihomo_bin: '/usr/bin/mihomo', mihomo_config: '/tmp/mihomo.yaml' });

export async function loadPrefs() {
  const saved = await call<Record<string, string>>('preferences');
  if (!saved.ui_scale && innerWidth < 600) prefs.ui_scale = 1.5;
  for (const key of Object.keys(prefs) as (keyof typeof prefs)[]) {
    const value = saved[key];
    if (value === undefined) continue;
    if (typeof prefs[key] === 'string') Object.assign(prefs, { [key]: value });
    else if (Number.isFinite(parseFloat(value))) Object.assign(prefs, { [key]: parseFloat(value) });
  }
  prefs.ui_scale = Math.min(2, Math.max(0.5, prefs.ui_scale));
  let last = { ...prefs };
  let timer = 0;
  watch(prefs, () => {
    clearTimeout(timer);
    timer = window.setTimeout(() => {
      for (const [key, value] of Object.entries(prefs)) {
        if (last[key as keyof typeof prefs] !== value) call('save_preference', { key, value: String(value) }).catch(e => log(`[ERROR] ${e}`));
      }
      last = { ...prefs };
    }, 500);
  });
}

// --- Overlays ---
export const show = reactive({ settings: false, network: false, scan: false as false | 'layers' | 'all', locked: false });
export const autoSync = ref(false);
export const ctrlHeld = ref(false);
export const view = ref<View>('OPS');
export const displaced = ref<View | null>(null);
export function showLogs() {
  if (!slots.value.includes('LOGS')) {
    displaced.value = slots.value[2] ?? null;
    slots.value = [...slots.value.slice(0, 2), 'LOGS'];
  }
  view.value = 'LOGS';
}
watch(view, v => {
  if (v !== 'LOGS' && displaced.value) {
    slots.value = [...slots.value.slice(0, 2), displaced.value];
    displaced.value = null;
  }
});

export type MenuItem = { label: string; run: () => unknown; style?: 'highlight' | 'danger' | 'current' } | null | string;
export const menu = shallowRef<{ x: number; y: number; title: string; items: MenuItem[] } | null>(null);

export interface Field { key: string; label: string; value?: string | number | boolean; type?: 'text' | 'password' | 'number' | 'area' }
export const dialog = shallowRef<{ title: string; text?: string; fields: Field[]; danger?: boolean; done: (v: Record<string, any> | null) => void } | null>(null);
export function ask(title: string, fields: Field[], text?: string): Promise<Record<string, any> | null> {
  dialog.value?.done(null);
  return new Promise(resolve => {
    dialog.value = { title, text, fields, done: v => { dialog.value = null; resolve(v); } };
  });
}
export const confirmed = async (text: string) => {
  const answer = ask('CONFIRM', [], text);
  dialog.value = { ...dialog.value!, danger: true };
  return (await answer) !== null;
};
export const preview = shallowRef<{ title: string; text?: string; values?: number[] } | null>(null);
/** Native pages float above the window, so they must hide while something is drawn over them. */
export const covered = computed(() => !!(menu.value || dialog.value || preview.value || show.settings || show.scan || show.locked));

// --- Logs ---
export const logs = shallowRef<{ id: number; text: string }[]>([]);
let logId = 0;
let flushing = false;
export function log(text: string) {
  logs.value.push({ id: logId++, text });
  if (flushing) return;
  flushing = true;
  setTimeout(() => {
    flushing = false;
    if (logs.value.length > 2000) logs.value.splice(0, logs.value.length - 2000);
    triggerRef(logs);
  }, 50);
}
export const attempt = async <T>(what: string, job: () => Promise<T>): Promise<T | undefined> => {
  try { return await job(); } catch (e) { log(`[ERROR] ${what}: ${e}`); }
};
export const LOG_FILTERS = {
  ALL: /(?:)/,
  NET: /NET|SSH|Tunnel|SOCKS|MIHOMO|\[STEP\]|MB\/s/i,
  AI: /\bAI\b|Reasoning|Thinking|Observation/,
  SYS: /\[(SYSTEM|SYS|STATUS|UI|INFO|WARN|ERROR)\]/,
  SEC: /\[(AUTH|SEC|LOCK)\]|HOST KEY|host key|password/i,
};
export const logColor = (s: string) =>
  s.includes('[ERROR]') ? '#ef4444' : /\[(SYSTEM|STATUS|SUCCESS)\]/.test(s) ? '#22c55e'
  : /\[(DEBUG|INFO)\]/.test(s) ? '#888888' : /\bAI\b|Reasoning/.test(s) ? '#a855f7' : '#a1a1aa';

const UNITS = ['B', 'KB', 'MB', 'GB', 'TB'];
export function bytes(n: number) {
  const i = Math.min(4, Math.floor(Math.log2(Math.max(1, n)) / 10));
  return `${(n / 1024 ** i).toFixed(i ? 1 : 0)} ${UNITS[i]}`;
}
