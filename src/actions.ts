// What the user, the menus and programs on the server can make Ter do.
import { listen } from '@tauri-apps/api/event';
import { computed, nextTick, ref } from 'vue';
import {
  active, activePage, ask, attempt, audits, autoSync, call, clipMode, confirmed, connected, focusedTab, host, isLocal, log, logs,
  link, menu, nativeWeb, newId, noTunnel, online, pages, prefs, preview, pushStats, quote, recent, serverId, show, showLogs, skillEdits,
  split, stats, history, tabs, terminalTab, visibleTabs, type File, type MenuItem, type Page, type Skill, type Tab, type TabKind,
} from './state';
import { destroy, hooks, screenText, start, terminal, type } from './term';

export { type };
export function openMenu(e: MouseEvent | { clientX: number; clientY: number }, title: string, items: MenuItem[]) {
  menu.value = { x: e.clientX, y: e.clientY, title, items };
}

// --- Tabs ---
const tabsKey = () => `ter_tabs_${host.value.replace(/\s+/g, '_')}`;
export function saveTabs() {
  if (!connected.value) return;
  const terminals = tabs.value.filter(t => t.kind === 'terminal').map(({ id, title, background }) => ({ id, title, background }));
  localStorage.setItem(tabsKey(), JSON.stringify(terminals));
}

export function openTab(id: string, pane = split.value ? active.pane : 'primary' as const) {
  const tab = tabs.value.find(t => t.id === id);
  if (!tab) return;
  tab.background = false;
  if (split.value && active.primary === id) active.pane = 'primary';
  else if (split.value && active.secondary === id) active.pane = 'secondary';
  else {
    active.pane = pane;
    active[pane] = id;
  }
  nextTick(() => terminal(id)?.focus());
}

export async function newTab(title = 'SHELL', kind: TabKind = 'terminal', extra: Partial<Tab> = {}) {
  const id = extra.id ?? newId('tab');
  if (!tabs.value.some(t => t.id === id)) {
    tabs.value.push({ title, kind, background: false, ...extra, id });
    if (kind === 'terminal') start(id);
  }
  if (!extra.background) openTab(id);
  return id;
}

/** Leaves a terminal's tmux session running on the server; `kill` ends it. */
export async function closeTab(id: string, kill = false) {
  const tab = tabs.value.find(t => t.id === id);
  if (!tab) return;
  if (tab.dirty && !(await confirmed(`Discard unsaved changes in ${tab.title}?`))) return;
  tabs.value = tabs.value.filter(t => t.id !== id);
  leave(id);
  if (tab.kind === 'terminal') {
    destroy(id);
    await attempt('Close', () => call('pty_close', { tab: id, kill }));
  }
}
function leave(id: string) {
  const free = () => visibleTabs.value.find(t => t.id !== id && t.id !== active.primary && t.id !== active.secondary)?.id ?? null;
  if (active.primary === id) active.primary = free();
  if (active.secondary === id) active.secondary = free();
}
export function sendToBackground(id: string) {
  const tab = tabs.value.find(t => t.id === id);
  if (!tab) return;
  tab.background = true;
  leave(id);
}
export async function renameTab(id: string) {
  const tab = tabs.value.find(t => t.id === id);
  const answer = tab && await ask('RENAME', [{ key: 'title', label: 'TITLE', value: tab.title }]);
  if (tab && answer?.title.trim()) tab.title = answer.title.trim();
}
export function toggleSplit() {
  split.value = !split.value;
  if (split.value) active.secondary = visibleTabs.value.find(t => t.id !== active.primary)?.id ?? null;
  else active.pane = 'primary';
}
export const attachTmux = (name: string) => newTab(tabs.value.find(t => t.id === name)?.title ?? name, 'terminal', { id: name });
export async function killTmux(name: string) {
  if (!(await confirmed(`End session ${name} and everything running in it?`))) return;
  if (tabs.value.some(t => t.id === name)) await closeTab(name, true);
  else await attempt('Kill session', () => call('pty_close', { tab: name, kill: true }));
}
export async function killProcess(pid: number, name: string) {
  if (await confirmed(`Terminate ${name} (PID ${pid})?`)) await attempt('Kill', () => call('kill_process', { pid }));
}

// --- Connection ---
export async function connect(id: string | null, label: string) {
  await call('connect', { id });
  serverId.value = id;
  host.value = label;
  history.value = [];
  stats.value = null;
  connected.value = online.value = true;
  if (!pages.value.length) addPage('https://cstimer.net', `${label}_DECK`);
  let saved: Partial<Tab>[] = [];
  try { saved = JSON.parse(localStorage.getItem(tabsKey()) ?? '[]'); } catch { /* start fresh */ }
  if (!Array.isArray(saved) || !saved.length) saved = [{ id: 'tab-1', title: `${label}_CORE` }];
  for (const t of saved.slice(0, 20)) await newTab(t.title, 'terminal', { id: t.id, background: !!t.background });
  openTab(visibleTabs.value[0]?.id ?? saved[0]!.id!);
  files.value = [];
  if (id) {
    changeDir('');
    skills.value = (await attempt('Skills', () => call<Skill[]>('skills'))) ?? [];
  } else skills.value = [];
}

export function disconnect() {
  tabs.value.forEach(t => destroy(t.id));
  tabs.value = [];
  pages.value = [];
  active.primary = active.secondary = null;
  split.value = connected.value = online.value = false;
}

/** Restores the connection in place; tmux brings every terminal back as it was. */
export async function reconnect() {
  if (isLocal.value) return log('[WARN] The local shell has no connection to reset.');
  log('[SYSTEM] Reconnecting...');
  online.value = false;
  if (await attempt('Reconnect', async () => { await call('connect', { id: serverId.value }); return true; })) {
    online.value = true;
    log('[SYSTEM] Reconnected.');
    for (const t of tabs.value) if (t.kind === 'terminal') { terminal(t.id)?.reset(); start(t.id); }
  }
}
export async function ping() {
  const ms = isLocal.value ? 0 : await attempt('Ping', () => call<number>('ping'));
  if (ms !== undefined) log(`[NET] ${host.value} answered in ${ms.toFixed(1)} ms`);
}

// --- Files ---
export const files = ref<File[]>([]);
export const path = ref('');
export const loading = ref(false);
export async function changeDir(to: string) {
  if (isLocal.value) return;
  loading.value = true;
  const list = await attempt('SFTP', () => call<{ path: string; files: File[] }>('list_dir', { path: to }));
  loading.value = false;
  if (!list) return;
  files.value = list.files;
  if (path.value !== list.path) {
    path.value = list.path;
    recent.value = [list.path, ...recent.value.filter(p => p !== list.path)].slice(0, 5);
  }
}
export const refreshFiles = () => changeDir(path.value);
export const parentDir = computed(() => path.value.replace(/\/[^/]*\/?$/, '') || '/');

export const editFile = (f: File) => attempt('Editor', async () => {
  const open = tabs.value.find(t => t.kind === 'editor' && t.path === f.path);
  if (open) return openTab(open.id);
  await newTab(f.name, 'editor', { path: f.path, content: await call<string>('read_text', { path: f.path }) });
});
export async function saveEditor(tab: Tab, as = tab.path!) {
  const content = tab.content ?? '';
  const ok = await attempt(`Save ${as}`, async () => { await call('write_file', { path: as, content }); return true; });
  if (!ok) return;
  tab.path = as;
  tab.title = as.split('/').pop() || as;
  tab.dirty = tab.content !== content; // typing went on while saving
  log(`[STATUS] Saved ${as}`);
}
async function transfer(name: string, job: () => Promise<string | null>) {
  showLogs();
  const result = await attempt(name, job);
  if (result) log(`[SUCCESS] ${name}: ${result}`);
  return result;
}
const run = (text: string) => type(terminalTab.value?.id, `${text}\r`);

export function fileMenu(e: MouseEvent, f: File) {
  const term = terminalTab.value?.id;
  const full = { label: '🌌 OPEN FULLSCREEN VIEW', style: 'highlight', run: () => newTab(`Files: ${host.value}`, 'explorer') } as const;
  const copyPath = { label: '🔗 Copy Path', run: () => copy(f.path) };
  if (f.is_dir) {
    return openMenu(e, 'FILE ACTIONS', [
      full,
      { label: '📂 Open Folder', run: async () => { await changeDir(f.path); if (term) type(term, ` cd ${quote(f.path)}\r`); } },
      { label: '📤 Upload', run: async () => {
        if (await transfer('Upload', () => call('upload', { dir: f.path }))) refreshFiles();
      } },
      copyPath,
    ]);
  }
  openMenu(e, 'FILE ACTIONS', [
    full,
    { label: '👁️ OPEN_IN_WEBVIEW', style: 'highlight', run: () => newTab(f.name, 'webview', { path: f.path, url: '' }) },
    { label: '📟 DUMP_TO_TERMINAL', run: () => {
      const cmd = /\.pdf$/i.test(f.path) ? `pdftotext -layout ${quote(f.path)} -` : `cat ${quote(f.path)}`;
      run(prefs.conda_path ? `${quote(prefs.conda_path)} run -n base ${cmd}` : cmd);
    } },
    { label: '📝 QUICK_EDIT', run: () => editFile(f) },
    null,
    { label: '📥 Download', run: () => transfer(`Download ${f.name}`, () => call('download', { path: f.path })) },
    { label: '👁️ Preview', run: () => attempt('Preview', async () => {
      preview.value = { title: f.name, text: await call<string>('preview', { path: f.path }) };
    }) },
    copyPath,
    null,
    { label: '🐱 cat', run: () => run(`cat ${quote(f.path)}`) },
    { label: '🖊️ vim', run: () => run(`vim ${quote(f.path)}`) },
    { label: '▶️ Run', run: () => run(quote(f.path)) },
    null,
    { label: '🗑️ Delete', style: 'danger', run: async () => {
      if (!(await confirmed(`Delete ${f.path}? This cannot be undone.`))) return;
      await attempt('Delete', () => call('delete_file', { path: f.path }));
      refreshFiles();
    } },
  ]);
}

// --- Skills and plugins ---
export const skills = ref<Skill[]>([]);
export const skillList = computed(() => skills.value.map(s => ({ ...s, ...skillEdits.value[s.id ?? s.name] })));
export function runSkill(s: Skill, file?: string) {
  if (!s.rpc) return log(`[WARN] Skill ${s.name} has no command. Right-click it to set one.`);
  run(s.rpc + (file ? ` --context ${quote(file)}` : ''));
}
export async function editSkill(s: Skill) {
  const answer = await ask(`SKILL_CONFIG: ${s.name}`, [
    { key: 'rpc', label: 'RPC_COMMAND', value: s.rpc ?? '' },
    { key: 'description', label: 'DESCRIPTION', value: s.description ?? '', type: 'area' },
  ]);
  if (answer) skillEdits.value = { ...skillEdits.value, [s.id ?? s.name]: answer };
}
export interface Plugin { id: string; name: string; description: string; parameters: { name: string; description: string; default: unknown }[] }
export async function runPlugin(p: Plugin) {
  const params = p.parameters.length
    ? await ask(p.name, p.parameters.map(x => ({ key: x.name, label: x.description || x.name, value: String(x.default ?? '') }))) : {};
  if (!params) return;
  await attempt(p.name, async () => showResult(p.name, await call<string>('run_plugin', { id: p.id, params })));
}
/** Plugins may answer `{"type": "chart" | "text", "message": …}` or plain text. */
function showResult(title: string, output: string) {
  let data: any = null;
  try { data = JSON.parse(output); } catch { /* plain text */ }
  if (data?.type === 'chart') showChart(title, data.message);
  else preview.value = { title, text: String(data?.message ?? output) };
}
function showChart(title: string, data: any) {
  const values = (Array.isArray(data) ? data : Object.values(data ?? {})).map(Number).filter(Number.isFinite);
  const names = Array.isArray(data) ? '' : Object.entries(data ?? {}).map(([k, v]) => `${k}: ${v}`).join('\n');
  preview.value = { title, values, text: names };
  log(`[AI CHART] ${title} ${JSON.stringify(data)}`);
}

// --- Pages ---
export function addPage(url = 'https://google.com', title = 'New Page') {
  const id = newId('web');
  pages.value.push({ id, url, title });
  activePage.value = id;
}
export function closePage(id: string) {
  if (tabs.value.some(t => t.id === id)) return closeTab(id);
  pages.value = pages.value.filter(p => p.id !== id);
  if (activePage.value === id) activePage.value = pages.value[0]?.id ?? null;
}
const pageOf = (id: string): Page | Tab | undefined => pages.value.find(p => p.id === id) ?? tabs.value.find(t => t.id === id);
/** The page that commands without an explicit target refer to. */
export const currentPage = computed(() =>
  focusedTab.value?.kind === 'webview' ? focusedTab.value.id : activePage.value ?? tabs.value.find(t => t.kind === 'webview')?.id);
export function navigate(url: string, id = activePage.value) {
  url = url.trim();
  if (/^\d+$/.test(url)) url = `http://localhost:${url}`;
  else if (!/^\w+:\/\//.test(url)) url = `${/^(localhost|[\d.]+)(:|\/|$)/.test(url) ? 'http' : 'https'}://${url}`;
  const page = id && pageOf(id);
  if (page) page.url = url;
  else addPage(url);
}
/** Addresses on the server's own localhost are reached through a tunnel. */
export async function reachable(url: string) {
  let u: URL;
  try { u = new URL(url); } catch { return url; }
  if (isLocal.value || noTunnel.value || !['localhost', '127.0.0.1', '0.0.0.0'].includes(u.hostname)) return url;
  const remote = Number(u.port || (u.protocol === 'https:' ? 443 : 80));
  const port = await attempt('Tunnel', () => call<number>('tunnel', { port: remote }));
  if (!port) return url;
  log(`[NET] Tunnel localhost:${port} -> ${host.value}:${remote}`);
  u.hostname = '127.0.0.1';
  u.port = String(port);
  return u.href;
}
export const pageAct = (id: string | null | undefined, act: string, arg?: unknown) =>
  attempt('Page', async () => {
    if (!id) throw 'No page is open';
    if (!nativeWeb.value) throw 'This needs the NATIVE web engine';
    await call('web_act', { label: id, act: arg === undefined ? { do: act } : { do: act, arg } });
  });
export function pageMenu(e: { clientX: number; clientY: number }, id: string) {
  openMenu(e, 'WEB ACTIONS', [
    { label: '🔄 Reload', run: () => reloadPage(id) },
    { label: '➕ New Web Instance', run: () => addPage() },
    { label: '🧬 Extract DOM', run: () => pageAct(id, 'dom') },
    { label: '📊 Scrape...', run: async () => {
      const a = await ask('SCRAPE', [{ key: 'css', label: 'CSS_SELECTOR', value: 'h3' }]);
      if (a?.css) pageAct(id, 'scrape', a.css);
    } },
    { label: '🌍 Open in Browser', run: () => openOutside(id) },
    null,
    { label: '❌ Close Page', style: 'danger', run: () => closePage(id) },
  ]);
}
/** Iframes reload when their counter changes. */
export const reloads = ref<Record<string, number>>({});
export function reloadPage(id: string) {
  if (nativeWeb.value) pageAct(id, 'reload');
  else reloads.value[id] = (reloads.value[id] ?? 0) + 1;
}
export const openOutside = (id: string) =>
  attempt('Browser', async () => call('open_external', { url: await reachable(pageOf(id)?.url ?? '') }));

// --- Clipboard ---
export const flash = ref(false);
export async function copy(text: string, what = 'text') {
  if (await attempt('Copy', async () => { await call('copy', { text }); return true; })) log(`[CLIP] Copied ${what}`);
}
export async function clip() {
  const tab = focusedTab.value;
  const editor = () => tab?.kind === 'editor' ? tab.content ?? '' : Promise.reject('The active tab is not an editor');
  const reply = async () => call<string>('latest_reply', { tab: terminalTab.value?.id ?? '' }).catch(() => screenText(terminalTab.value?.id, 200));
  await attempt('CLIP', async () => {
    let text = '';
    if (clipMode.value === 'terminal') text = await reply();
    else if (clipMode.value === 'editor') text = await editor();
    else if (clipMode.value === 'webview') text = `[WEBVIEW_URL]: ${(currentPage.value && pageOf(currentPage.value)?.url) || 'none'}`;
    else text = [
      ...tabs.value.filter(t => t.kind === 'editor').map(t => `--- EDITOR_CONTENT (${t.path}) ---\n${t.content}`),
      `--- TERMINAL (${terminalTab.value?.title ?? 'none'}) ---\n${await reply()}`,
      ...pages.value.map(p => `--- WEBVIEW_URL ---\n${p.url}`),
    ].join('\n\n');
    await copy(text, clipMode.value.toUpperCase());
    flash.value = true;
    setTimeout(() => { flash.value = false; }, 500);
  });
}

// --- Snapshots ---
export const audit = () => attempt('Audit', async () => {
  const { default: html2canvas } = await import('html2canvas');
  const canvas = await html2canvas(document.querySelector<HTMLElement>('.app-shell')!, { backgroundColor: '#000', logging: false, useCORS: true });
  const png = await new Promise<Blob | null>(done => canvas.toBlob(done, 'image/png'));
  if (!png) throw 'The snapshot is empty';
  const { invoke } = await import('@tauri-apps/api/core');
  const saved = await invoke<string>('save_snapshot', await png.arrayBuffer());
  audits.value = [`${new Date().toLocaleString()}  ${saved}`, ...audits.value].slice(0, 100);
  log(`[SYSTEM] UI snapshot saved: ${saved}`);
});
export const exportText = (name: string, content: string) => attempt('Export', async () => {
  if (await call<boolean>('export_file', { name, content })) log(`[SYSTEM] Exported ${name}`);
});
export const runReport = () => [
  `# Run report: ${host.value}`, new Date().toString(), '', '## Environment', runtimeEnv(), '',
  `## Terminal: ${terminalTab.value?.title ?? 'none'}`, '```', screenText(terminalTab.value?.id), '```', '',
  '## Recent log', ...logs.value.slice(-100).map(l => l.text),
].join('\n');
export const runtimeEnv = () => [
  `HOST=${host.value}`, `CWD=${path.value || '~'}`, `TAB=${terminalTab.value?.id ?? ''}`,
  `LINK=${link.value.protocol} ${link.value.latency.toFixed(0)}ms`, `IP=${stats.value?.ip ?? ''}`, `GPU=${stats.value?.gpu ?? ''}`,
].join('\n');

// --- Requests from programs and pages ---
function rpc(tab: string, r: any) {
  switch (r.action) {
    case 'screenshot': return audit();
    case 'navigate': return r.url && navigate(String(r.url));
    case 'split_webview':
      if (!r.url) return;
      split.value = true;
      active.pane = 'secondary';
      return newTab('AI Web', 'webview', { url: String(r.url) });
    case 'extract_dom': return pageAct(currentPage.value, 'dom');
    case 'notify': return log(`[AI NOTIFY] ${r.msg ?? r.message ?? ''}`);
    case 'chart': return showChart(r.title ?? tab, r.data);
    default: log(`[WARN] Unknown TER_RPC action: ${r.action}`);
  }
}

let agentUrl = '';
hooks.localUrl = url => {
  if (url === agentUrl) return;
  agentUrl = url;
  navigate(url);
};

export function listenToBackend() {
  const on = <T>(event: string, run: (payload: T) => unknown) => listen<T>(event, e => run(e.payload));
  on<string>('log', log);
  on<typeof stats.value & {}>('stats', pushStats);
  on<typeof link.value>('link', l => { link.value = l; });
  on('audit', audit);
  on<string>('pty-exit', id => { if (online.value) closeTab(id); });
  on<string>('disconnected', async () => {
    if (!online.value) return;
    online.value = false;
    log('[ERROR] Connection lost.');
    if (await ask('CONNECTION LOST', [], `Reconnect to ${host.value}? Terminals continue where they were.`)) {
      await reconnect();
    }
  });
  on<{ id: string; x: number; y: number }>('page-menu', p => pageMenu({ clientX: p.x, clientY: p.y }, p.id));
  on<{ text: string }>('page-text', ({ text }) => {
    const id = terminalTab.value?.id;
    if (!id) return copy(text, 'page content');
    terminal(id)?.paste(text);
    if (autoSync.value) setTimeout(() => type(id, '\r'), 100);
    log('[INFO] Page content was pasted into the terminal.');
  });
  on<{ tab: string; signal: { kind: string; value?: any } }>('signal', ({ tab, signal }) => {
    if (signal.kind === 'auth') show.locked = true;
    else if (signal.kind === 'rpc') rpc(tab, signal.value);
    else if (autoSync.value) {
      const { act, id, text } = signal.value;
      pageAct(currentPage.value, act, act === 'type' ? [id, text] : id);
    }
  });
}
