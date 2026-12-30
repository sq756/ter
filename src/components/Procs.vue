<script setup lang="ts">
import { attachTmux, killProcess, killTmux } from '../actions';
import { online, stats, tabs } from '../state';
const linked = (name: string) => tabs.value.some(t => t.id === name);
</script>

<template>
  <div class="module fill scroll">
    <header>RUNNING PROCESSES</header>
    <p v-if="!online" class="empty">DISCONNECTED</p>
    <template v-else>
      <ul class="list">
        <li v-for="s in stats?.tmux" :key="s" @click="attachTmux(s)">
          <span class="name">{{ tabs.find(t => t.id === s)?.title ?? s }}</span>
          <span class="tag" :class="linked(s) ? 'green' : 'amber'">{{ linked(s) ? 'LINKED' : 'DETACHED' }}</span>
          <button class="plain" title="Terminate" @click.stop="killTmux(s)">✕</button>
        </li>
      </ul>
      <p v-if="!stats?.tmux.length" class="empty">NO ACTIVE SESSIONS</p>
      <header>TOP</header>
      <ul class="list">
        <li v-for="p in stats?.processes" :key="p.pid" :title="`PID ${p.pid}`">
          <span class="name">{{ p.name }}</span><small>{{ p.cpu.toFixed(0) }}% / {{ p.mem.toFixed(1) }}%</small>
          <button class="plain" title="Terminate" @click.stop="killProcess(p.pid, p.name)">✕</button>
        </li>
      </ul>
    </template>
  </div>
</template>
