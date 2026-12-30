// The right-click menus of the tab bar and the status bar.
import {
  attachTmux, audit, clip, closeTab, copy, exportText, newTab, openMenu, ping, reconnect, renameTab, runReport, runtimeEnv,
  saveEditor, sendToBackground, toggleSplit, type,
} from './actions';
import {
  ask, attempt, audits, autoLock, autoSync, call, clipMode, confirmed, fastSync, host, keymap, link, log, logs, look, macros, matrix,
  online, preview, recent, safeMode, show, sidebarOpen, tabs, terminalTab, type MenuItem,
} from './state';
import { screenText, terminal } from './term';

const ERROR = /error|exception|traceback|fail|panic|fatal|denied|not found/i;
const mark = (on: boolean) => (on ? 'current' : undefined);

const settingsFile = () => JSON.stringify(Object.fromEntries(Object.entries(localStorage).filter(([k]) => k.startsWith('ter_'))), null, 2);

async function autoLockDialog() {
  const a = await ask('AUTO_LOCK', [{ key: 'min', label: 'LOCK AFTER MINUTES (0 = NEVER)', value: autoLock.value, type: 'number' }]);
  if (a) autoLock.value = Math.max(0, Number(a.min) || 0);
}

const MENUS = {
  tab: () => ['NEW_TAB_DECK', [
    { label: '🐚 NEW_TERMINAL', style: 'highlight', run: () => newTab() },
    { label: '🌐 NEW_BROWSER_DECK', run: () => newTab('Browser', 'webview', { url: 'https://www.google.com' }) },
    { label: '📝 NEW_EDITOR_DECK', run: () => newTab('new_file.txt', 'editor', { path: '/tmp/new_file.txt', content: '' }) },
    null,
    { label: '◫ TOGGLE_SPLIT_SCREEN', run: toggleSplit },
  ]],
  node: () => ['NODE_GROUP_CONTROL', [
    { label: '🌐 View Network Matrix', run: () => { show.network = true; } },
    { label: '📡 Ping Check', run: ping },
    { label: '📊 Refresh Stats', run: async () => { await ping(); log(`[NET] ${link.value.protocol}, relay ${link.value.relay ?? 'none'}`); } },
    null,
    { label: '🔄 Reset Connection', style: 'danger', run: reconnect },
  ]],
  render: () => ['RENDER_CONFIG', [
    { label: '🛡️ Safe Mode', style: mark(safeMode.value), run: () => { safeMode.value = !safeMode.value; } },
    { label: '🌓 High Contrast', style: mark(look.value.contrast), run: () => { look.value.contrast = !look.value.contrast; } },
    { label: '🧊 Reduce Animations', style: mark(look.value.still), run: () => { look.value.still = !look.value.still; } },
    { label: '⚙️ Advanced UI Settings', run: () => { show.settings = true; } },
  ]],
  clip: () => ['HARVEST_MODE', ([['terminal', '📟 TERMINAL_BUFFER'], ['editor', '📝 EDITOR_CONTENT'], ['webview', '🌐 WEBVIEW_DOM'], ['bundle', '📦 SMART_BUNDLE']] as const)
    .map(([mode, label]) => ({ label, style: mark(clipMode.value === mode), run: () => { clipMode.value = mode; clip(); } }))],
  audit: () => ['AUDIT_CONTROL', [
    { label: '📸 Snapshot', run: audit },
    { label: '🕒 History', run: () => { preview.value = { title: 'UI SNAPSHOTS', text: audits.value.join('\n') || 'None yet.' }; } },
    { label: '📥 Export', run: () => exportText('ter-audit.txt', audits.value.join('\n')) },
  ]],
  sync: () => ['SYNC_CONTROL', [
    { label: '🤖 Auto-Sync', style: mark(autoSync.value), run: () => { autoSync.value = !autoSync.value; } },
    { label: '⏱️ Sync Frequency: High', style: mark(fastSync.value), run: () => { fastSync.value = !fastSync.value; } },
    { label: '⚔️ Resolve: Remote Wins', run: async () => {
      const open = tabs.value.filter(t => t.kind === 'editor' && t.path);
      if (open.some(t => t.dirty) && !(await confirmed('Replace the text of every open editor with the version on the server?'))) return;
      for (const t of open) await attempt(t.title, async () => { t.content = await call<string>('read_text', { path: t.path }); t.dirty = false; });
    } },
    null,
    { label: '📤 Manual Sync Push', style: 'highlight', run: async () => {
      for (const t of tabs.value.filter(t => t.dirty)) await saveEditor(t);
      log('[SYSTEM] Every open editor is saved on the server.');
    } },
  ]],
  sidebar: () => ['SIDEBAR_CONTROL', [
    { label: '🌓 Toggle View', run: () => { sidebarOpen.value = !sidebarOpen.value; } },
    { label: '📌 Reset Width', run: () => { matrix.value.leftRatio = 25; } },
    { label: '🧹 Clear Cache', run: () => { logs.value = []; recent.value = []; log('[SYS] Logs and history cleared'); } },
  ]],
  key: () => ['HOTKEY_MAPPING', [
    { label: '⌨️ Macro Config', run: () => { show.settings = true; } },
    { label: '🖱️ Keymap Edit', run: async () => {
      const a = await ask('KEYMAP', [
        { key: 'newTab', label: 'NEW TERMINAL', value: keymap.value.newTab }, { key: 'lock', label: 'LOCK', value: keymap.value.lock },
      ], 'Write keys like ctrl+t or alt+shift+l.');
      if (a) keymap.value = { newTab: a.newTab.toLowerCase(), lock: a.lock.toLowerCase() };
    } },
    { label: '⏺️ Clipboard Clear', style: 'danger', run: () => copy('', 'nothing (cleared)') },
  ]],
  scan: () => ['QUANTUM_CONTROL', [
    { label: '🔍 Rapid Scan', style: 'highlight', run: () => { show.scan = 'layers'; } },
    { label: '🧠 Deep Audit', run: () => { show.scan = 'all'; } },
    { label: '📥 Log Export', run: () => exportText('ter-log.txt', logs.value.map(l => l.text).join('\n')) },
  ]],
  settings: () => ['SYS_PREFERENCES', [
    { label: '⚙️ Profile Edit', style: 'highlight', run: () => { show.settings = true; } },
    { label: '📤 Export', run: () => exportText('ter-settings.json', settingsFile()) },
    { label: '📥 Import', run: () => attempt('Import', async () => {
      const text = await call<string | null>('import_file');
      if (!text) return;
      const entries = Object.entries(JSON.parse(text)).filter(([k, v]) => k.startsWith('ter_') && typeof v === 'string');
      if (!entries.length) throw 'No Ter settings in this file';
      entries.forEach(([k, v]) => localStorage.setItem(k, v as string));
      if (await confirmed(`${entries.length} settings imported. Restart the window to apply them?`)) location.reload();
    }) },
    { label: '☢️ Factory Reset', style: 'danger', run: async () => {
      if (!(await confirmed('Reset layout, macros and look to the defaults? Saved servers are kept.'))) return;
      Object.keys(localStorage).filter(k => k.startsWith('ter_')).forEach(k => localStorage.removeItem(k));
      for (const [key, value] of Object.entries({ ui_scale: '1', glow_intensity: '50', pulse_speed: '50' })) await call('save_preference', { key, value });
      location.reload();
    } },
  ]],
  lock: () => ['ACCESS_CONTROL', [
    { label: `🔒 Auto-Lock: ${autoLock.value ? `${autoLock.value} min` : 'OFF'}`, run: autoLockDialog },
    { label: '🧼 Matrix Theme', style: mark(look.value.matrix), run: () => { look.value.matrix = !look.value.matrix; } },
    { label: '🚪 Security Pulse', style: 'highlight', run: async () => {
      log(`[AUTH] Vault ${await call<boolean>('vault_unlocked') ? 'unlocked' : 'locked'}, node ${host.value} ${online.value ? 'online' : 'offline'}, auto-lock ${autoLock.value ? `${autoLock.value} min` : 'off'}`);
      ping();
    } },
  ]],
} satisfies Record<string, () => [string, MenuItem[]]>;

export type MenuName = keyof typeof MENUS;
export const showMenu = (e: MouseEvent, name: MenuName) => {
  const [title, items] = MENUS[name]() as [string, MenuItem[]];
  openMenu(e, title, items);
};

export function macroMenu(e: MouseEvent) {
  openMenu(e, 'QUICK MACROS', macros.value.map(m => ({ label: `⚡ ${m.name}`, run: () => type(terminalTab.value?.id, `${m.cmd}\r`) })));
}

export function tabMenu(e: MouseEvent, id: string) {
  const tab = tabs.value.find(t => t.id === id);
  if (!tab) return;
  const general: MenuItem[] = [
    { label: '✏️ Rename', run: () => renameTab(id) },
    tab.background ? { label: '🪟 Foreground', run: () => attachTmux(id) } : { label: '🚀 Background', run: () => sendToBackground(id) },
  ];
  const close: MenuItem = { label: '❌ Close', style: 'danger', run: () => closeTab(id) };
  if (tab.kind !== 'terminal') return openMenu(e, 'TAB ACTIONS', [...general, null, close]);
  const term = terminal(id);
  const selection = term?.getSelection() ?? '';
  const tmux = (label: string, keys: string, style?: 'danger') => ({ label, style, run: () => type(id, `\x02${keys}`) });
  openMenu(e, 'TERMINAL ACTIONS', [
    ...(ERROR.test(selection) ? [{ label: '🤖 Diagnose Error', style: 'highlight' as const, run: () =>
      term?.paste(`Explain this error and how to fix it:\n${selection}`) }] : []),
    ...general,
    null,
    { label: '📋 Copy', run: () => copy(selection || screenText(id, 200), selection ? 'selection' : 'screen') },
    { label: '📥 Paste', run: () => attempt('Paste', async () => term?.paste(await call<string>('paste'))) },
    { label: '🆔 Copy Tab ID', run: () => copy(id) },
    { label: '🧭 Copy Runtime Env', run: () => copy(runtimeEnv()) },
    { label: '📄 Run Report', run: () => exportText('ter-report.md', runReport()) },
    'TMUX CONTROL',
    tmux('◫ Split Horizontal', '%'), tmux('⬒ Split Vertical', '"'), tmux('⤢ Toggle Zoom', 'z'), tmux('✕ Kill Pane', 'x', 'danger'),
    null,
    close,
    { label: '☠️ Close and End Session', style: 'danger', run: () => closeTab(id, true) },
  ]);
}
