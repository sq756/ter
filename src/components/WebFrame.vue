<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, useTemplateRef, watch } from 'vue';
import { navigate, openOutside, pageMenu, reachable, reloads } from '../actions';
import { call, covered, log, matrix, nativeWeb, safeMode, show, sidebarOpen, type Page, type Tab } from '../state';

const props = defineProps<{ page: Page | Tab; bare?: boolean }>();
const remoteFile = computed(() => props.page.path);
const native = computed(() => nativeWeb.value && !remoteFile.value);
const body = useTemplateRef<HTMLElement>('body');
const address = ref(props.page.url ?? '');
const frame = ref({ src: '', image: false });
const error = ref('');
const pinned = ref(false);
let opened = false;
let latest = 0;

const TYPES: Record<string, string> = {
  pdf: 'application/pdf', html: 'text/html', htm: 'text/html', svg: 'image/svg+xml', png: 'image/png', jpg: 'image/jpeg', jpeg: 'image/jpeg',
  gif: 'image/gif', webp: 'image/webp', bmp: 'image/bmp', ico: 'image/x-icon', mp4: 'video/mp4', webm: 'video/webm', mp3: 'audio/mpeg', wav: 'audio/wav',
};
const rect = () => {
  const r = body.value?.getBoundingClientRect();
  const under = covered.value || safeMode.value || (show.network && props.page.id !== 'auth-gateway');
  return r && !under ? { x: r.x, y: r.y, width: r.width, height: r.height } : null;
};
const place = () => { if (opened) call('web_place', { label: props.page.id, rect: rect() }).catch(() => {}); };
function closeNative() {
  if (opened) call('web_close', { label: props.page.id }).catch(() => {});
  opened = false;
}
const releaseFile = () => { if (frame.value.src.startsWith('blob:')) URL.revokeObjectURL(frame.value.src); };

async function load() {
  const turn = ++latest;
  error.value = '';
  address.value = props.page.url ?? '';
  if (safeMode.value) return closeNative();
  try {
    if (remoteFile.value) {
      const data = await call<ArrayBuffer>('read_bytes', { path: remoteFile.value });
      if (turn !== latest) return;
      const type = TYPES[remoteFile.value.split('.').pop()!.toLowerCase()] ?? 'text/plain;charset=utf-8';
      releaseFile();
      frame.value = { src: URL.createObjectURL(new Blob([data], { type })), image: type.startsWith('image/') };
      return;
    }
    const url = await reachable(props.page.url ?? '');
    if (turn !== latest || !url) return;
    if (native.value) {
      frame.value = { src: '', image: false };
      const r = body.value!.getBoundingClientRect();
      await call('web_open', { label: props.page.id, url, rect: { x: r.x, y: r.y, width: r.width, height: r.height } });
      opened = true;
      if (turn < latest && !body.value) closeNative();
      else place();
    } else {
      closeNative();
      frame.value = { src: url, image: false };
    }
  } catch (e) {
    error.value = String(e);
    log(`[ERROR] Page: ${e}`);
  }
}

const observer = new ResizeObserver(place);
onMounted(() => { observer.observe(body.value!); observer.observe(document.body); load(); });
onBeforeUnmount(() => { latest++; observer.disconnect(); closeNative(); releaseFile(); });
watch([() => props.page.url, remoteFile, native, safeMode], load);
watch([covered, () => show.network, matrix, sidebarOpen], place, { deep: true, flush: 'post' });
const pin = () => { pinned.value = !pinned.value; call('web_act', { label: props.page.id, act: { do: 'pin', arg: pinned.value } }).catch(e => log(`[ERROR] ${e}`)); };
</script>

<template>
  <div class="web" @contextmenu.prevent.stop="pageMenu($event, page.id)">
    <header v-if="!bare">
      <input v-if="!remoteFile" v-model="address" class="input" placeholder="Enter URL and press ENTER..." @keydown.enter="navigate(address, page.id)" />
      <span v-else class="name">{{ remoteFile }}</span>
      <button v-if="native" class="plain" :class="{ green: pinned }" title="Toggle Always on Top" @click="pin">📌</button>
      <button v-if="!remoteFile" class="plain" title="Open in Browser" @click="openOutside(page.id)">🌍</button>
      <span class="tag">{{ remoteFile ? 'FILE' : native ? 'NATIVE' : 'IFRAME' }}</span>
    </header>
    <div ref="body" class="web-body">
      <div v-if="safeMode" class="empty">🛡️<br />WEB_ENGINE_DISABLED_IN_SAFE_MODE<br /><button class="btn" @click="safeMode = false">DISABLE_SAFE_MODE</button></div>
      <div v-else-if="error" class="empty">⚠️<br />RENDERER_ERROR<br /><small>{{ error }}</small><br /><button class="btn" @click="load">RETRY</button></div>
      <img v-else-if="frame.image" :src="frame.src" />
      <iframe v-else-if="frame.src" :key="reloads[page.id]" :src="frame.src" :sandbox="remoteFile && !/\.pdf$/i.test(remoteFile) ? '' : undefined" />
      <div v-else class="empty">INITIALIZING_ENGINE...</div>
    </div>
  </div>
</template>
