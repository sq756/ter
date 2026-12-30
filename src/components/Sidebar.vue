<script setup lang="ts">
import { computed, ref, shallowRef, watch } from 'vue';
import { attachTmux, changeDir, editSkill, openTab, pageMenu, path, runPlugin, runSkill, skillList, type Plugin } from '../actions';
import { tabMenu } from '../menus';
import {
  activePage, attempt, bytes, call, displaced, history, LOG_FILTERS, logColor, logs, pages, preview, recent, show, slots, stats,
  stored, tabs, view, type View,
} from '../state';
import { copy } from '../actions';
import Explorer from './Explorer.vue';
import Icon from './Icon.vue';
import Spark from './Spark.vue';

const health = stored<'resource' | 'network' | 'detail'>('ter_health_mode', 'resource');
const MODES = ['resource', 'network', 'detail'] as const;
const nextMode = () => { health.value = MODES[(MODES.indexOf(health.value) + 1) % 3]!; };
const mem = computed(() => (stats.value ? (100 * stats.value.mem_used) / Math.max(1, stats.value.mem_total) : 0));
const share = (used = 0, total = 0) => (total ? `${bytes(used)} / ${bytes(total)}` : 'N/A');
const uptime = computed(() => {
  const s = stats.value?.uptime;
  if (!s) return 'N/A';
  return `${Math.floor(s / 86400)}d ${Math.floor((s % 86400) / 3600)}h ${Math.floor((s % 3600) / 60)}m`;
});
const background = computed(() => tabs.value.filter(t => t.background));
const sessions = computed(() => (stats.value?.tmux ?? []).filter(s => !background.value.some(t => t.id === s)));

function wheel(e: WheelEvent) {
  if (!e.shiftKey && !(e.target as HTMLElement).closest('.views')) return;
  e.preventDefault();
  const step = (e.deltaY || e.deltaX) > 0 ? 1 : -1;
  view.value = slots.value[(slots.value.indexOf(view.value) + step + slots.value.length) % slots.value.length] as View;
}
watch(slots, s => { if (!s.includes(view.value)) view.value = s[0]!; });

// --- Splitters ---
const root = ref<HTMLElement>();
const processShare = stored('ter_sidebar_split', 40);
const sftpHeight = stored('ter_sftp_height', 200);
function drag(move: (e: PointerEvent, box: DOMRect) => void) {
  const box = root.value!.getBoundingClientRect();
  const onMove = (e: PointerEvent) => move(e, box);
  addEventListener('pointermove', onMove);
  addEventListener('pointerup', () => removeEventListener('pointermove', onMove), { once: true });
}
const dragProcesses = () => drag((e, b) => { processShare.value = Math.max(10, Math.min(75, (100 * (e.clientY - b.top)) / b.height - 15)); });
const dragSftp = () => drag((e, b) => { sftpHeight.value = Math.max(100, Math.min(b.height - 160, b.bottom - e.clientY)); });

function dropOnSkill(e: DragEvent, i: number) {
  const file = e.dataTransfer?.getData('text/ter-path');
  if (file) runSkill(skillList.value[i]!, file);
}
const plugins = shallowRef<Plugin[]>([]);
watch(view, async v => { if (v === 'ARS') plugins.value = (await attempt('Plugins', () => call<Plugin[]>('plugins'))) ?? []; }, { immediate: true });

// --- Logs and archives ---
const LOG_TABS = ['ALL', 'NET', 'AI', 'VAULT', 'SYS', 'SEC'] as const;
const logTab = ref<(typeof LOG_TABS)[number]>('ALL');
const shownLogs = computed(() => {
  if (logTab.value === 'VAULT') return [];
  const filter = LOG_FILTERS[logTab.value];
  return logs.value.filter(l => filter.test(l.text)).slice(-500);
});
const archives = shallowRef<string[]>([]);
const loadArchives = () => attempt('Vault', async () => { archives.value = await call<string[]>('archives'); });
watch(logTab, t => { if (t === 'VAULT') loadArchives(); });
const readArchive = (name: string) => call<string>('read_archive', { name });
const openArchive = (name: string) => attempt('Vault', async () => { preview.value = { title: name, text: await readArchive(name) }; });
const vStick = { updated: (el: HTMLElement) => { if (el.scrollHeight - el.scrollTop - el.clientHeight < 80) el.scrollTop = el.scrollHeight; } };
</script>

<template>
  <aside ref="root" class="sidebar" @wheel="wheel">
    <div class="brand" @click="show.settings = true">TER // CYBER_DECK</div>
    <nav class="views">
      <button v-for="(s, i) in slots" :key="s" :class="{ active: view === s, overlay: i === 2 && displaced }" @click="view = s">[{{ s }}]</button>
    </nav>

    <template v-if="view === 'OPS'">
      <div class="module click" @click="nextMode">
        <header>System Health ({{ health }})</header>
        <template v-if="health === 'resource'">
          <div class="meter"><span>CPU</span><i><b :style="{ width: `${stats?.cpu ?? 0}%` }" /></i><em>{{ (stats?.cpu ?? 0).toFixed(0) }}%</em></div>
          <div class="meter blue"><span>RAM</span><i><b :style="{ width: `${mem}%` }" /></i><em>{{ mem.toFixed(0) }}%</em></div>
          <Spark :values="history.map(h => h.cpu)" :max="100" />
        </template>
        <template v-else-if="health === 'network'">
          <div class="pair"><span>UP</span><b>{{ bytes(stats?.net_up ?? 0) }}/s</b></div>
          <div class="pair"><span>DOWN</span><b>{{ bytes(stats?.net_down ?? 0) }}/s</b></div>
          <Spark :values="history.map(h => h.net_down)" color="#3b82f6" />
        </template>
        <template v-else>
          <div class="pair"><span>GPU</span><b>{{ stats?.gpu || 'N/A' }}</b></div>
          <div class="pair"><span>UPT</span><b>{{ uptime }}</b></div>
          <div class="pair"><span>IP</span><b>{{ stats?.ip || 'N/A' }}</b></div>
          <div class="pair"><span>RAM</span><b>{{ share(stats?.mem_used, stats?.mem_total) }}</b></div>
          <div class="pair"><span>DISK</span><b>{{ share(stats?.disk_used, stats?.disk_total) }}</b></div>
        </template>
      </div>
      <div class="module scroll" :style="{ height: `${processShare}%` }">
        <header>Running Processes</header>
        <ul class="list">
          <li v-for="t in background" :key="t.id" @click="openTab(t.id)" @contextmenu.prevent.stop="tabMenu($event, t.id)">
            <Icon name="list" /><span class="name">{{ t.title }}</span><span class="tag green" :class="{ breathing: t.busy }">ACTIVE</span>
          </li>
          <li v-for="p in pages" :key="p.id" @click="activePage = p.id" @contextmenu.prevent.stop="pageMenu($event, p.id)">
            <Icon name="webview" /><span class="name">{{ p.title }}</span><span class="tag" :class="{ purple: activePage === p.id }">WEB</span>
          </li>
          <li v-for="s in sessions" :key="s" @click="attachTmux(s)">
            <Icon name="tmux" /><span class="name">tmux-{{ s }}</span>
            <span class="tag" :class="tabs.some(t => t.id === s) ? 'green' : 'amber'">{{ tabs.some(t => t.id === s) ? 'LINKED' : 'DETACHED' }}</span>
          </li>
        </ul>
      </div>
      <div class="splitter" @pointerdown.prevent="dragProcesses" />
      <Explorer class="fill" />
    </template>

    <template v-else-if="view === 'ARS'">
      <div class="module fill scroll">
        <header>Skill Hub</header>
        <ul class="list">
          <li v-for="(s, i) in skillList" :key="s.id ?? s.name" :title="s.description" @click="runSkill(s)" @contextmenu.prevent.stop="editSkill(s)" @dragover.prevent @drop.prevent="dropOnSkill($event, i)">
            <span v-if="s.icon">{{ s.icon }}</span><Icon v-else name="tool" /><span class="name">{{ s.name }}</span><span class="tag">RUN</span>
          </li>
        </ul>
        <p v-if="!skillList.length" class="empty">NO SKILLS IN ~/.ter/skills.json</p>
        <header>Plugins</header>
        <ul class="list">
          <li v-for="p in plugins" :key="p.id" :title="p.description" @click="runPlugin(p)"><Icon name="tool" /><span class="name">{{ p.name }}</span><span class="tag">RUN</span></li>
        </ul>
        <p v-if="!plugins.length" class="empty">NO PLUGINS IN ~/.ter/plugins</p>
      </div>
    </template>

    <template v-else-if="view === 'NAV'">
      <div class="module fill scroll">
        <header>Fast Access</header>
        <ul class="list">
          <li v-for="p in recent" :key="p" :title="p" @click="changeDir(p)"><Icon name="explorer" /><span class="name">{{ p.split('/').pop() || '/' }}</span><span class="tag" :class="{ green: p === path }">GOTO</span></li>
        </ul>
      </div>
      <div class="splitter" @pointerdown.prevent="dragSftp" />
      <Explorer :style="{ height: `${sftpHeight}px` }" />
    </template>

    <template v-else>
      <nav class="log-tabs"><button v-for="t in LOG_TABS" :key="t" :class="{ active: logTab === t }" @click="logTab = t">[{{ t }}]</button></nav>
      <div v-if="logTab === 'VAULT'" class="module fill scroll">
        <header>GHOST_VAULT <button class="btn small" @click="loadArchives">RESCAN</button></header>
        <ul class="list">
          <li v-for="a in archives" :key="a" @click="openArchive(a)">
            <span class="name">{{ a }}</span>
            <button class="plain" title="Copy to Clipboard" @click.stop="attempt('Copy', async () => copy(await readArchive(a), a))"><Icon name="copy" /></button>
          </li>
        </ul>
        <p v-if="!archives.length" class="empty">No archives captured yet.</p>
      </div>
      <div v-else v-stick class="log fill scroll"><div v-for="l in shownLogs" :key="l.id" :style="{ color: logColor(l.text) }">{{ l.text }}</div></div>
    </template>
  </aside>
</template>
