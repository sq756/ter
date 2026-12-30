<script setup lang="ts">
import { onBeforeUnmount, onMounted, ref, useTemplateRef } from 'vue';
import { call, show, stats } from '../state';

const CELL = 6;
const canvas = useTemplateRef<HTMLCanvasElement>('canvas');
const input = useTemplateRef<HTMLInputElement>('input');
const password = ref('');
const error = ref('');
const leaving = ref(false);
let cols = 0, rows = 0, cells = new Uint8Array(), frame = 0, last = 0;

function seed() {
  cols = Math.ceil(innerWidth / CELL);
  rows = Math.ceil(innerHeight / CELL);
  Object.assign(canvas.value!, { width: innerWidth, height: innerHeight });
  cells = Uint8Array.from({ length: cols * rows }, () => (Math.random() > 0.85 ? 1 : 0));
}
function step() {
  const next = new Uint8Array(cells.length);
  for (let y = 0; y < rows; y++) {
    const up = ((y + rows - 1) % rows) * cols, mid = y * cols, down = ((y + 1) % rows) * cols;
    for (let x = 0; x < cols; x++) {
      const l = (x + cols - 1) % cols, r = (x + 1) % cols;
      const n = cells[up + l]! + cells[up + x]! + cells[up + r]! + cells[mid + l]! + cells[mid + r]! + cells[down + l]! + cells[down + x]! + cells[down + r]!;
      next[mid + x] = n === 3 || (n === 2 && cells[mid + x]) ? 1 : 0;
    }
  }
  cells = next;
}
function draw(now: number) {
  frame = requestAnimationFrame(draw);
  if (now - last < 1000 / (8 + (stats.value?.cpu ?? 0) / 5)) return; // livelier while the machine is busy
  last = now;
  step();
  const g = canvas.value!.getContext('2d')!;
  g.fillStyle = 'rgba(0, 0, 0, 0.4)';
  g.fillRect(0, 0, canvas.value!.width, canvas.value!.height);
  g.fillStyle = `rgba(34, 197, 94, ${leaving.value ? 0.8 : 0.2})`;
  cells.forEach((on, i) => { if (on) g.fillRect((i % cols) * CELL, Math.floor(i / cols) * CELL, CELL - 1, CELL - 1); });
}
function stir(e: MouseEvent) {
  const x = Math.floor(e.clientX / CELL), y = Math.floor(e.clientY / CELL);
  for (let dy = 0; dy < 3; dy++) for (let dx = 0; dx < 3; dx++) if (x + dx < cols && y + dy < rows) cells[(y + dy) * cols + x + dx] = 1;
}
async function unlock() {
  try {
    await call('unlock', { password: password.value });
    leaving.value = true;
    setTimeout(() => { show.locked = false; }, 500);
  } catch (e) {
    error.value = String(e);
    password.value = '';
  }
}
onMounted(() => { seed(); addEventListener('resize', seed); frame = requestAnimationFrame(draw); input.value?.focus(); });
onBeforeUnmount(() => { removeEventListener('resize', seed); cancelAnimationFrame(frame); });
</script>

<template>
  <div class="lock" :class="{ leaving }" @mousemove="stir" @keydown.stop @mousedown.prevent="input?.focus()" @contextmenu.prevent>
    <canvas ref="canvas" />
    <form @submit.prevent="unlock">
      <h1>AUTHENTICATION REQUIRED</h1>
      <input ref="input" v-model="password" type="password" class="input" placeholder="MASTER ACCESS KEY" />
      <p class="error">{{ error }}</p>
    </form>
  </div>
</template>
