<script setup lang="ts">
import { ref } from 'vue';
import { saveEditor } from '../actions';
import { ask, type Tab } from '../state';

const props = defineProps<{ tab: Tab }>();
const saving = ref(false);
async function save(path?: string) {
  saving.value = true;
  await saveEditor(props.tab, path);
  saving.value = false;
}
async function saveAs() {
  const a = await ask('SAVE AS', [{ key: 'path', label: 'REMOTE PATH', value: props.tab.path }]);
  if (a?.path) save(a.path);
}
</script>

<template>
  <div class="editor" @keydown.ctrl.s.prevent="save()" @keydown.meta.s.prevent="save()">
    <header>
      <span class="name" :title="tab.path">{{ tab.path }}</span>
      <span v-if="tab.dirty" class="amber">MODIFIED</span>
      <button class="btn small dim" :disabled="saving" @click="saveAs">SAVE AS</button>
      <button class="btn small" :disabled="!tab.dirty || saving" @click="save()">{{ saving ? 'SAVING...' : 'SAVE [CTRL+S]' }}</button>
    </header>
    <textarea v-model="tab.content" spellcheck="false" @input="tab.dirty = true" />
  </div>
</template>
