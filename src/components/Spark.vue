<script setup lang="ts">
import { computed } from 'vue';
const props = defineProps<{ values: number[]; max?: number; color?: string }>();
const points = computed(() => {
  const low = Math.min(0, ...props.values), high = props.max ?? Math.max(1, ...props.values);
  const step = 100 / Math.max(1, props.values.length - 1);
  return props.values.map((v, i) => `${i * step},${30 - (28 * (v - low)) / (high - low || 1)}`).join(' ');
});
</script>

<template>
  <svg class="spark" viewBox="0 0 100 31" preserveAspectRatio="none">
    <polyline :points="points" fill="none" :stroke="color ?? '#22c55e'" stroke-width="1.5" vector-effect="non-scaling-stroke" />
  </svg>
</template>
