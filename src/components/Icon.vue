<script setup lang="ts">
const PATHS = {
  search: 'M11 3a8 8 0 1 0 0 16 8 8 0 0 0 0-16M21 21l-4.35-4.35',
  terminal: 'M4 17l6-6-6-6M12 19h8',
  webview: 'M12 2a10 10 0 1 0 0 20 10 10 0 0 0 0-20M2 12h20M12 2a15 15 0 0 1 0 20 15 15 0 0 1 0-20',
  editor: 'M14 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V8zM14 2v6h6M16 13H8M16 17H8',
  explorer: 'M22 19a2 2 0 0 1-2 2H4a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h5l2 3h9a2 2 0 0 1 2 2z',
  up: 'M3 10h10a8 8 0 0 1 8 8v2M7 14l-4-4 4-4',
  plus: 'M12 5v14M5 12h14',
  split: 'M3 3h18v18H3zM12 3v18',
  close: 'M18 6L6 18M6 6l12 12',
  down: 'M7 13l5 5 5-5M7 6l5 5 5-5',
  tmux: 'M2 3h20v14H2zM8 21h8M12 17v4',
  list: 'M4 17h16M4 7h16M4 12h16',
  tool: 'M14.7 6.3a1 1 0 0 0 0 1.4l1.6 1.6a1 1 0 0 0 1.4 0l3.77-3.77a6 6 0 0 1-7.94 7.94l-6.91 6.91a2.12 2.12 0 0 1-3-3l6.91-6.91a6 6 0 0 1 7.94-7.94z',
  copy: 'M9 9h13v13H9zM5 15H4a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2h9a2 2 0 0 1 2 2v1',
  grid: 'M3 3h7v7H3zM14 3h7v7h-7zM14 14h7v7h-7zM3 14h7v7H3z',
  tunnel: 'M5 11h14v10H5zM8 11V7a4 4 0 0 1 8 0v4',
};
export type IconName = keyof typeof PATHS;
defineProps<{ name: IconName; size?: number }>();
</script>

<template>
  <svg class="icon" viewBox="0 0 24 24" :width="size ?? 14" :height="size ?? 14" fill="none" stroke="currentColor" stroke-width="2">
    <path :d="PATHS[name]" />
  </svg>
</template>
