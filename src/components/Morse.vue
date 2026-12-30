<script setup lang="ts">
import { computed, ref } from 'vue';
import { type } from '../actions';
import { macroMenu } from '../menus';
import { terminalTab } from '../state';

const LETTERS = '.- -... -.-. -.. . ..-. --. .... .. .--- -.- .-.. -- -. --- .--. --.- .-. ... - ..- ...- .-- -..- -.-- --..'.split(' ');
const DIGITS = '----- .---- ..--- ...-- ....- ..... -.... --... ---.. ----.'.split(' ');
const CODES = new Map([...LETTERS.map((c, i) => [c, String.fromCharCode(65 + i)] as const), ...DIGITS.map((c, i) => [c, String(i)] as const)]);

const code = ref('');
let timer = 0;
const next = computed(() => [...CODES].filter(([c]) => c.startsWith(code.value)).slice(0, 5).map(([c, l]) => `${l}(${c})`).join(' '));
function press(e: MouseEvent) {
  if (e.button === 1) return macroMenu(e);
  code.value += e.button === 0 ? '.' : '-';
  clearTimeout(timer);
  timer = window.setTimeout(() => {
    const char = CODES.get(code.value);
    if (char) type(terminalTab.value?.id, char);
    code.value = '';
  }, 800);
}
const wheel = (e: WheelEvent) => type(terminalTab.value?.id, e.deltaY < 0 ? '\r' : '\x7f');
</script>

<template>
  <button class="morse" title="Morse: left = dot, right = dash, middle = macros, wheel = Enter / Backspace" @mousedown.prevent="press" @contextmenu.prevent.stop @wheel.prevent="wheel">
    ●<span v-if="code">{{ code }} {{ next || '?' }}</span>
  </button>
</template>
