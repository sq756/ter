<script setup lang="ts">
import { getCurrentWindow } from '@tauri-apps/api/window';
import { closeTab, newTab, openTab, toggleSplit } from '../actions';
import { showMenu, tabMenu } from '../menus';
import { active, host, link, log, online, show, split, splitVertical, tabs, visibleTabs } from '../state';
import { terminal } from '../term';
import Editor from './Editor.vue';
import Explorer from './Explorer.vue';
import Icon from './Icon.vue';
import Term from './Term.vue';
import WebFrame from './WebFrame.vue';

const appWindow = getCurrentWindow();
const PANES = ['primary', 'secondary'] as const;
const tabIn = (pane: (typeof PANES)[number]) => visibleTabs.value.find(t => t.id === active[pane]);

function wheel(e: WheelEvent) {
  const list = visibleTabs.value;
  if (!e.shiftKey || list.length < 2) return;
  e.preventDefault();
  // macOS turns shift+wheel into horizontal scrolling.
  const step = (e.deltaY || e.deltaX) > 0 ? 1 : -1;
  const at = list.findIndex(t => t.id === active[split.value ? active.pane : 'primary']);
  openTab(list[(at + step + list.length) % list.length]!.id);
}
function focus(pane: (typeof PANES)[number]) {
  active.pane = pane;
  const id = active[pane];
  if (id) terminal(id)?.focus();
}
const report = () => log(`[INFO] HOST: ${host.value} | STATUS: ${online.value ? 'CONNECTED' : 'DISCONNECTED'} | ${link.value.protocol} | TABS: ${tabs.value.length}`);
</script>

<template>
  <div class="workspace">
    <nav class="tabs" @wheel="wheel">
      <span class="dot" :class="{ online, busy: tabs.some(t => t.busy) }" title="Click: status, double click: network, right click: new tab"
            @click="report" @dblclick="show.network = true" @contextmenu.prevent.stop="showMenu($event, 'tab')" />
      <button class="plain" title="Settings" @click="show.settings = true"><Icon name="search" /></button>
      <div class="tab-strip">
        <div v-for="t in visibleTabs" :key="t.id" class="tab" :class="{ primary: t.id === active.primary, secondary: split && t.id === active.secondary }"
             @click="openTab(t.id)" @click.middle="closeTab(t.id)" @contextmenu.prevent.stop="tabMenu($event, t.id)">
          <Icon :name="t.kind" :size="12" /><span>{{ t.title }}{{ t.dirty ? ' •' : '' }}</span>
          <button class="plain" title="Close" @click.stop="closeTab(t.id)"><Icon name="close" :size="10" /></button>
        </div>
      </div>
      <button class="plain" title="New Tab" @click="newTab()" @contextmenu.prevent.stop="showMenu($event, 'tab')"><Icon name="plus" /></button>
      <button class="plain" :class="{ green: split }" title="Split (Right Click: Direction)" @click="toggleSplit" @contextmenu.prevent.stop="splitVertical = !splitVertical"><Icon name="split" /></button>
      <div class="fill drag" data-tauri-drag-region />
      <button class="plain" @click="appWindow.minimize()">_</button>
      <button class="plain" @click="appWindow.toggleMaximize()">□</button>
      <button class="plain close" @click="appWindow.close()">×</button>
    </nav>
    <div class="panes" :class="{ vertical: splitVertical }">
      <section v-for="(pane, i) in split ? PANES : PANES.slice(0, 1)" :key="pane" class="pane" :class="[pane, { focused: split && active.pane === pane }]" @mousedown="active.pane = pane" @mouseup="tabIn(pane)?.kind === 'terminal' && focus(pane)">
        <template v-for="t in tabIn(pane) ? [tabIn(pane)!] : []" :key="t.id">
          <template v-if="t.kind === 'terminal'"><Term v-if="!show.network" :id="t.id" /></template>
          <Editor v-else-if="t.kind === 'editor'" :tab="t" />
          <Explorer v-else-if="t.kind === 'explorer'" class="fill" />
          <WebFrame v-else :page="t" />
        </template>
        <p v-if="!tabIn(pane)" class="empty">SELECT_TAB_FOR_DECK_{{ i + 1 }}</p>
      </section>
    </div>
  </div>
</template>
