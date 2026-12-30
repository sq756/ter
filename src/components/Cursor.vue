<script setup lang="ts">
import { onBeforeUnmount, onMounted, useTemplateRef } from 'vue';
import { cursor } from '../state';

const dot = useTemplateRef<HTMLElement>('dot');
// Written straight to the element: going through Vue for every mouse move would cost a render each.
function move(e: PointerEvent) {
  const over = (e.target as Element | null)?.closest?.('button, a, input, select, li, label, .tab, .node, .click, .menu-item');
  dot.value!.style.cssText = `opacity:1;transform:translate(${e.clientX}px,${e.clientY}px) scale(${e.buttons ? 0.8 : over ? 1.6 : 1})`;
}
const events = ['pointermove', 'pointerdown', 'pointerup'] as const;
onMounted(() => events.forEach(e => addEventListener(e, move, { passive: true })));
onBeforeUnmount(() => events.forEach(e => removeEventListener(e, move)));
</script>

<template>
  <div ref="dot" class="cursor">
    <div :class="{ breathing: cursor.breathing }" :style="{
      width: `${cursor.size}px`, height: `${cursor.size}px`, margin: `${-cursor.size / 2}px`, background: cursor.color,
      boxShadow: `0 0 ${cursor.glow}px ${cursor.color}, 0 0 ${cursor.glow * 2}px rgba(0,0,0,.8)`,
    }" />
  </div>
</template>
