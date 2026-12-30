<script setup lang="ts">
import { computed, ref, watch } from 'vue';
import { addPage, navigate, openMenu, pageAct, pageMenu, reconnect } from '../actions';
import {
  activePage, ask, attempt, call, grid, gridMode, host, link, log, logColor, logs, nativeWeb, noTunnel, pages, stored, type MenuItem,
} from '../state';
import Icon from './Icon.vue';
import WebFrame from './WebFrame.vue';

const logsOpen = stored('ter_deck_logs', true);
const current = computed(() => pages.value.find(p => p.id === activePage.value) ?? pages.value[0]);
const shown = computed(() => (gridMode.value ? pages.value.slice(0, grid.value.rows * grid.value.cols) : current.value ? [current.value] : []));
const address = ref('');
watch(() => current.value?.url, url => { address.value = url ?? ''; }, { immediate: true });

interface Bookmark { id: string; host_id: string; title: string; url: string }
const bookmarks = ref<Bookmark[]>([]);
const loadBookmarks = () => attempt('Bookmarks', async () => { bookmarks.value = await call<Bookmark[]>('bookmarks', { host: host.value }); });
loadBookmarks();
async function addBookmark() {
  const a = await ask('ADD BOOKMARK', [{ key: 'title', label: 'TITLE', value: current.value?.title }, { key: 'url', label: 'URL', value: address.value }]);
  if (!a?.url) return;
  await attempt('Bookmarks', () => call('save_bookmark', { bookmark: { id: crypto.randomUUID(), host_id: host.value, title: a.title || a.url, url: a.url } }));
  loadBookmarks();
}
const bookmarkMenu = (e: MouseEvent, b: Bookmark) => openMenu(e, 'BOOKMARK', [
  { label: '➕ Open in New Page', run: () => addPage(b.url, b.title) },
  { label: '🗑️ Remove', style: 'danger', run: async () => { await call('delete_bookmark', { id: b.id }); loadBookmarks(); } },
]);

function gridMenu(e: MouseEvent) {
  const layout = (rows: number, cols: number, name: string): MenuItem => ({
    label: `${rows} x ${cols} (${name})`, style: grid.value.rows === rows && grid.value.cols === cols ? 'current' : undefined,
    run: () => { grid.value = { rows, cols }; gridMode.value = true; },
  });
  openMenu(e, 'GRID_LAYOUT_PRESETS', [
    layout(2, 3, 'Classic'), layout(3, 3, 'Standard'), layout(3, 4, 'Tall'), layout(4, 4, 'Dense'), null,
    { label: 'CUSTOM_LAYOUT...', run: async () => {
      const a = await ask('GRID LAYOUT', [{ key: 'rows', label: 'ROWS', value: grid.value.rows, type: 'number' }, { key: 'cols', label: 'COLUMNS', value: grid.value.cols, type: 'number' }]);
      if (a) grid.value = { rows: Math.max(1, Math.min(8, +a.rows || 2)), cols: Math.max(1, Math.min(8, +a.cols || 3)) };
    } },
  ]);
}
async function scrapeOther() {
  const a = await ask('SCRAPE', [{ key: 'css', label: 'CSS_SELECTOR', value: 'h3' }]);
  if (a?.css) pageAct(current.value?.id, 'scrape', a.css);
}
const vStick = { updated: (el: HTMLElement) => { el.scrollTop = el.scrollHeight; }, mounted: (el: HTMLElement) => { el.scrollTop = el.scrollHeight; } };
</script>

<template>
  <div class="deck">
    <div v-if="logsOpen" class="deck-logs">
      <header class="hint click" @click="logsOpen = false">CYBER LOGS (HUD) [CLOSE]</header>
      <div v-stick class="log fill scroll"><div v-for="l in logs.slice(-50)" :key="l.id" :style="{ color: logColor(l.text) }">{{ l.text }}</div></div>
    </div>
    <div v-else class="hint click center" @click="logsOpen = true">LOGS_COLLAPSED [EXPAND]</div>

    <nav class="address">
      <button class="btn small" :class="nativeWeb ? 'purple' : 'dim'" title="Switch Engine" @click="nativeWeb = !nativeWeb">{{ nativeWeb ? '⚡ Native' : '🐢 Iframe' }}</button>
      <button class="btn small dim" :title="`PROTOCOL: ${link.protocol}\nLATENCY: ${link.latency.toFixed(1)}ms\nRELAY: ${link.relay ?? 'NONE'}\n\nClick to Reconnect`" @click="reconnect">
        <span :class="link.is_direct ? 'green' : link.relay ? 'amber' : 'blue'">{{ link.is_direct ? '● DIRECT' : link.relay ? '▲ RELAY' : '●' }}</span>
        {{ link.protocol }} <span v-if="link.latency" class="green">{{ link.latency.toFixed(0) }}ms</span>
      </button>
      <input v-model="address" class="input" @keyup.enter="navigate(address, current?.id)" />
      <button class="btn small" title="Go" @click="navigate(address, current?.id)">⚡</button>
      <button class="btn small" title="Add New Web Page" @click="addPage()">＋</button>
      <button class="btn small" title="Scrape Headings (Right Click for Other Selectors)" @click="pageAct(current?.id, 'scrape', 'h3')" @contextmenu.prevent.stop="scrapeOther">📊</button>
      <button class="btn small" :class="{ dim: !gridMode }" title="Grid Mode (Right Click for Layouts)" @click="gridMode = !gridMode" @contextmenu.prevent.stop="gridMenu"><Icon name="grid" :size="12" /></button>
      <button class="btn small" :class="{ danger: noTunnel }" :title="noTunnel ? 'Enable Remote Tunnel' : 'Disable Remote Tunnel'" @click="noTunnel = !noTunnel; log(`[NET] Tunnel ${noTunnel ? 'off' : 'on'}`)"><Icon name="tunnel" :size="12" /></button>
    </nav>
    <nav class="bookmarks">
      <a v-for="b in bookmarks" :key="b.id" :title="b.url" @click="navigate(b.url, current?.id)" @contextmenu.prevent.stop="bookmarkMenu($event, b)">{{ b.title }}</a>
      <a title="Add Bookmark" @click="addBookmark">＋★</a>
      <a v-for="p in pages.length > 1 && !gridMode ? pages : []" :key="p.id" :class="{ green: p.id === current?.id }" @click="activePage = p.id" @contextmenu.prevent.stop="pageMenu($event, p.id)">▣ {{ p.title }}</a>
    </nav>
    <div class="pages" :style="gridMode ? { gridTemplate: `repeat(${grid.rows}, 1fr) / repeat(${grid.cols}, 1fr)` } : {}">
      <WebFrame v-for="p in shown" :key="p.id" :page="p" :bare="!gridMode" />
      <p v-if="!shown.length" class="empty">NO PAGES</p>
    </div>
  </div>
</template>
