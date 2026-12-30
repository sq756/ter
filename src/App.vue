<script setup lang="ts">
import { computed, defineAsyncComponent, onMounted, watch, type Component } from 'vue';
import { audit, clip, flash, listenToBackend, newTab, saveTabs, type } from './actions';
import Cursor from './components/Cursor.vue';
import Explorer from './components/Explorer.vue';
import Gate from './components/Gate.vue';
import Lock from './components/Lock.vue';
import Morse from './components/Morse.vue';
import Overlays from './components/Overlays.vue';
import Procs from './components/Procs.vue';
import Settings from './components/Settings.vue';
import Sidebar from './components/Sidebar.vue';
import WebDeck from './components/WebDeck.vue';
import Workspace from './components/Workspace.vue';
import { showMenu, type MenuName } from './menus';
import {
  autoLock, autoSync, clipMode, connected, ctrlHeld, cursor, fontSize, host, keymap, loadPrefs, log, look, matrix, menu, nativeWeb, prefs,
  safeMode, show, sidebarOpen, tabs, terminalTab, type Widget,
} from './state';

const Network = defineAsyncComponent(() => import('./components/Network.vue'));
const Inspector = defineAsyncComponent(() => import('./components/Inspector.vue'));
const WIDGETS: Record<Widget, Component | null> = {
  SIDEBAR_PANEL: Sidebar, SFTP_EXPLORER: Explorer, CYBER_HUD: WebDeck, RUNNING_PROCESSES: Procs, TERMINAL_MAIN: Workspace, NONE: null,
};
const left = computed(() => (sidebarOpen.value || matrix.value.zoneLeft !== 'SIDEBAR_PANEL' ? WIDGETS[matrix.value.zoneLeft] : null));

const style = computed(() => ({
  '--glow': prefs.glow_intensity / 100,
  '--pulse': `${2 - (prefs.pulse_speed / 100) * 1.8}s`,
}));
watch(() => prefs.ui_scale, s => { document.documentElement.style.fontSize = `${10 * s}px`; }, { immediate: true });
watch(tabs, saveTabs, { deep: true });

function resize(side: 'leftRatio' | 'rightRatio') {
  const move = (e: PointerEvent) => {
    const share = (100 * e.clientX) / innerWidth;
    matrix.value[side] = Math.max(10, Math.min(50, side === 'leftRatio' ? share : 100 - share));
  };
  addEventListener('pointermove', move);
  addEventListener('pointerup', () => removeEventListener('pointermove', move), { once: true });
}

const pressed = (e: KeyboardEvent, combo: string) => {
  const keys = combo.split('+');
  // With Alt held macOS reports the produced character, so letters are compared by position.
  const key = /^Key[A-Z]$/.test(e.code) ? e.code.slice(3).toLowerCase() : e.key.toLowerCase();
  return keys.at(-1) === key && e.ctrlKey === keys.includes('ctrl') && e.altKey === keys.includes('alt')
    && e.shiftKey === keys.includes('shift') && e.metaKey === (keys.includes('cmd') || keys.includes('meta'));
};
let idle = 0;
function touched() {
  clearTimeout(idle);
  if (autoLock.value && connected.value) idle = window.setTimeout(() => { show.locked = true; }, autoLock.value * 60_000);
}
watch([autoLock, connected], touched);

// Captured before xterm turns the keys into input.
function keydown(e: KeyboardEvent) {
  touched();
  const zoom = e.ctrlKey && !e.altKey ? { '=': 1, '+': 1, '-': -1, _: -1, '0': 0 }[e.key] : undefined;
  if (e.key === 'Escape' && menu.value) menu.value = null;
  else if (!connected.value || show.locked) return;
  else if (pressed(e, keymap.value.lock)) show.locked = true;
  else if (pressed(e, keymap.value.newTab)) newTab();
  else if (zoom !== undefined) fontSize.value = zoom ? Math.max(6, Math.min(32, fontSize.value + zoom)) : 14;
  else return;
  e.preventDefault();
  e.stopPropagation();
}

onMounted(() => {
  addEventListener('keydown', keydown, true);
  addEventListener('pointermove', touched, { passive: true });
  listenToBackend();
  loadPrefs().catch(e => log(`[ERROR] ${e}`));
});

interface Button { label: string; menu: MenuName; run: () => unknown; on?: boolean; color?: string }
const key = (label: string, data: string): Button => ({ label, menu: 'key', run: () => type(terminalTab.value?.id, data) });
const keys = computed<Button[]>(() => [
  key('TAB', '\t'), { label: 'CTRL', menu: 'key', on: ctrlHeld.value, color: 'purple', run: () => { ctrlHeld.value = !ctrlHeld.value; } }, key('C-C', '\x03'), key('ESC', '\x1b'),
]);
const buttons = computed<Button[]>(() => [
  { label: `SAFE_MODE: ${safeMode.value ? 'ON' : 'OFF'}`, menu: 'render', on: safeMode.value, run: () => { safeMode.value = !safeMode.value; } },
  { label: `CLIP:${clipMode.value.slice(0, 4)}`, menu: 'clip', on: flash.value, color: 'green', run: clip },
  { label: 'AUDIT', menu: 'audit', run: audit },
  { label: 'SCAN', menu: 'scan', run: () => { show.scan = 'layers'; } },
  { label: `WEB_ENGINE: ${nativeWeb.value ? 'NATIVE' : 'IFRAME'}`, menu: 'render', on: nativeWeb.value, color: 'blue', run: () => { nativeWeb.value = !nativeWeb.value; } },
  { label: `AUTO_SYNC: ${autoSync.value ? 'ON' : 'OFF'}`, menu: 'sync', on: autoSync.value, color: 'purple', run: () => { autoSync.value = !autoSync.value; } },
  { label: 'SETTINGS', menu: 'settings', run: () => { show.settings = true; } },
  { label: 'SYS_LOCK', menu: 'lock', color: 'red', run: () => { show.locked = true; } },
]);
</script>

<template>
  <div class="app-shell" :style="style" :class="{ safe: safeMode, still: look.still, contrast: look.contrast, matrix: look.matrix, 'no-cursor': cursor.enabled }" @contextmenu.prevent>
    <Gate v-if="!connected" />
    <template v-else>
      <main>
        <div v-if="left" class="zone side" :style="{ width: `${matrix.leftRatio}%` }"><component :is="left" /></div>
        <div v-if="left" class="resizer" @pointerdown.prevent="resize('leftRatio')" />
        <div class="zone fill"><component :is="WIDGETS[matrix.zoneMain]" /></div>
        <template v-if="WIDGETS[matrix.zoneRight]">
          <div class="resizer" @pointerdown.prevent="resize('rightRatio')" />
          <div class="zone right" :style="{ width: `${matrix.rightRatio}%` }"><component :is="WIDGETS[matrix.zoneRight]" /></div>
        </template>
      </main>
      <footer class="status">
        <button @click="sidebarOpen = !sidebarOpen" @contextmenu.prevent.stop="showMenu($event, 'sidebar')">{{ sidebarOpen ? 'SIDE_HIDE' : 'SIDE_SHOW' }}</button>
        <button @click="show.network = true" @contextmenu.prevent.stop="showMenu($event, 'node')">{{ host }}_CORE</button>
        <Morse />
        <span class="fill" />
        <button v-for="b in keys" :key="b.label" :class="[b.on && 'on', b.on && b.color]" @click="b.run()" @contextmenu.prevent.stop="showMenu($event, b.menu)">{{ b.label }}</button>
        <span class="fill" />
        <button v-for="b in buttons" :key="b.menu + b.color" :class="[b.on && 'on', b.on && b.color]" @click="b.run()" @contextmenu.prevent.stop="showMenu($event, b.menu)">{{ b.label }}</button>
      </footer>
      <Settings />
      <Network v-if="show.network" />
      <Inspector v-if="show.scan" :key="show.scan" />
      <Lock v-if="show.locked" />
    </template>
    <Overlays />
    <Cursor v-if="cursor.enabled" />
  </div>
</template>
