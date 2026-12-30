<script setup lang="ts">
import { computed, ref } from 'vue';
import { exportText } from '../actions';
import { show } from '../state';

interface Layer { tag: string; name: string; z: number; depth: number; x: number; y: number; width: number; height: number }
/** Rapid scan shows positioned layers; deep audit shows every visible element by nesting depth. */
function collect(all: boolean): Layer[] {
  const found: Layer[] = [];
  const visit = (el: Element, depth: number) => {
    if (el.classList.contains('inspector')) return;
    const r = el.getBoundingClientRect();
    const z = Number.parseInt(getComputedStyle(el).zIndex) || 0;
    if (r.width && r.height && (all || z || depth === 0)) {
      found.push({ tag: el.tagName, name: typeof el.className === 'string' ? el.className : '', z, depth, x: r.x, y: r.y, width: r.width, height: r.height });
    }
    if (el.tagName !== 'svg') for (const child of el.children) visit(child, depth + 1);
  };
  visit(document.querySelector('.app-shell')!, 0);
  return found.slice(0, 1500);
}
const layers = collect(show.scan === 'all');
const heights = [...new Set(layers.map(l => l.z))].sort((a, b) => a - b);
const lift = (l: Layer) => (show.scan === 'all' ? l.depth * 24 : heights.indexOf(l.z) * 80);
const view = ref({ rx: 55, rz: -25, x: 0, y: 0, zoom: 0.55 });
const transform = computed(() => {
  const v = view.value;
  return `translate(${v.x}px, ${v.y}px) scale(${v.zoom}) rotateX(${v.rx}deg) rotateZ(${v.rz}deg)`;
});
function move(e: PointerEvent) {
  const v = view.value;
  if (e.buttons === 1) { v.rz += e.movementX / 3; v.rx = Math.max(0, Math.min(90, v.rx - e.movementY / 3)); }
  if (e.buttons === 2) { v.x += e.movementX; v.y += e.movementY; }
}
const zoom = (e: WheelEvent) => { view.value.zoom = Math.max(0.1, Math.min(3, view.value.zoom * (e.deltaY > 0 ? 0.92 : 1.08))); };
</script>

<template>
  <div class="inspector" @pointermove="move" @wheel.prevent="zoom" @contextmenu.prevent>
    <header>
      <h3 class="title">QUANTUM_UI_AUDIT ({{ layers.length }})</h3>
      <button class="btn small" @click="exportText('ter-ui-audit.json', JSON.stringify(layers, null, 2))">EXPORT_JSON</button>
      <button class="btn small danger" @click="show.scan = false">EXIT_AUDIT</button>
    </header>
    <div class="stage" :style="{ transform }">
      <div v-for="(l, i) in layers" :key="i" :title="`${l.tag} .${l.name} z=${l.z}`"
           :style="{ left: `${l.x}px`, top: `${l.y}px`, width: `${l.width}px`, height: `${l.height}px`, transform: `translateZ(${lift(l)}px)` }">
        <small v-if="l.z">{{ l.name.split(' ')[0] }} z={{ l.z }}</small>
      </div>
    </div>
    <p class="hint">LEFT_MOUSE: ROTATE | RIGHT_MOUSE: PAN | WHEEL: ZOOM</p>
  </div>
</template>
