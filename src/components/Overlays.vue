<script setup lang="ts">
import { nextTick, ref, useTemplateRef, watch } from 'vue';
import { dialog, menu, preview, type MenuItem } from '../state';
import Spark from './Spark.vue';

const box = useTemplateRef<HTMLElement>('box');
const form = useTemplateRef<HTMLElement>('form');
const place = ref({ left: '0px', top: '0px' });
watch(menu, async m => {
  if (!m) return;
  place.value = { left: `${m.x}px`, top: `${m.y}px` };
  await nextTick();
  const { width = 0, height = 0 } = box.value?.getBoundingClientRect() ?? {};
  place.value = { left: `${Math.max(4, Math.min(m.x, innerWidth - width - 8))}px`, top: `${Math.max(4, Math.min(m.y, innerHeight - height - 8))}px` };
});
function pick(item: MenuItem) {
  if (!item || typeof item === 'string') return;
  menu.value = null;
  item.run();
}

const values = ref<Record<string, any>>({});
watch(dialog, async d => {
  if (!d) return;
  values.value = Object.fromEntries(d.fields.map(f => [f.key, f.value ?? '']));
  await nextTick();
  form.value?.querySelector<HTMLElement>('input, textarea, button')?.focus();
});
</script>

<template>
  <div v-if="menu" class="menu-shade" @mousedown.self="menu = null" @contextmenu.prevent.self="menu = null">
    <div ref="box" class="context-menu" :style="place">
      <header class="menu-header">{{ menu.title }}</header>
      <template v-for="(item, i) in menu.items" :key="i">
        <div v-if="!item" class="menu-divider" />
        <header v-else-if="typeof item === 'string'" class="menu-header">{{ item }}</header>
        <div v-else class="menu-item" :class="item.style" @click="pick(item)">{{ item.label }}</div>
      </template>
    </div>
  </div>

  <div v-if="preview" class="modal" @mousedown.self="preview = null">
    <div class="preview-card">
      <header><span>👁️ {{ preview.title }}</span><button class="plain" @click="preview = null">✕</button></header>
      <Spark v-if="preview.values" class="preview-chart" :values="preview.values" />
      <pre v-if="preview.text">{{ preview.text }}</pre>
    </div>
  </div>

  <div v-if="dialog" class="modal top" @keydown.esc.stop="dialog.done(null)">
    <form ref="form" class="card" @submit.prevent="dialog.done(values)">
      <h2 class="title">{{ dialog.title }}</h2>
      <p v-if="dialog.text">{{ dialog.text }}</p>
      <label v-for="f in dialog.fields" :key="f.key" class="field">
        {{ f.label }}
        <textarea v-if="f.type === 'area'" v-model="values[f.key]" class="input" rows="3" />
        <input v-else v-model="values[f.key]" class="input" :type="f.type ?? 'text'" />
      </label>
      <div class="row">
        <button class="btn" :class="{ danger: dialog.danger }">OK</button>
        <button type="button" class="btn dim" @click="dialog.done(null)">CANCEL</button>
      </div>
    </form>
  </div>
</template>
