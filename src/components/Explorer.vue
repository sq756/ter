<script setup lang="ts">
import { computed } from 'vue';
import { changeDir, fileMenu, files, loading, parentDir, path } from '../actions';
import { bytes, host, isLocal } from '../state';
import Icon from './Icon.vue';

const crumbs = computed(() => {
  const parts = path.value.split('/').filter(Boolean);
  return [{ name: host.value || 'ROOT', path: '/' }, ...parts.map((name, i) => ({ name: name.toUpperCase(), path: `/${parts.slice(0, i + 1).join('/')}` }))];
});
</script>

<template>
  <div class="explorer">
    <header>
      <span class="hint">SFTP_EXPLORER {{ loading ? '...' : '' }}</span>
      <div class="crumbs">
        <template v-for="(c, i) in crumbs" :key="c.path"><i v-if="i">&gt;</i><a @click="changeDir(c.path)">{{ c.name }}</a></template>
      </div>
    </header>
    <p v-if="isLocal" class="empty">SFTP NEEDS A REMOTE NODE</p>
    <ul v-else class="list scroll">
      <li v-if="path !== '/'" @click="changeDir(parentDir)" @contextmenu.prevent.stop="fileMenu($event, { name: '..', path: parentDir, is_dir: true, size: 0 })">
        <Icon name="up" /><span class="name">..</span>
      </li>
      <li v-for="f in files" :key="f.name" :title="f.path" :draggable="!f.is_dir"
          @dragstart="$event.dataTransfer!.setData('text/ter-path', f.path)"
          @click="f.is_dir && changeDir(f.path)" @contextmenu.prevent.stop="fileMenu($event, f)">
        <Icon :name="f.is_dir ? 'explorer' : 'editor'" /><span class="name">{{ f.name }}</span>
        <small v-if="!f.is_dir">{{ bytes(f.size) }}</small>
      </li>
    </ul>
  </div>
</template>
