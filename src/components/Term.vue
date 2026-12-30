<script setup lang="ts">
import { onBeforeUnmount, onMounted, useTemplateRef } from 'vue';
import { tabMenu } from '../menus';
import { attach, scrolledUp, terminal } from '../term';
import Icon from './Icon.vue';

const props = defineProps<{ id: string }>(); // Give it a `key`: one component shows one terminal.
const box = useTemplateRef<HTMLElement>('box');
let detach = () => {};
onMounted(() => { detach = attach(props.id, box.value!); });
onBeforeUnmount(() => detach());
</script>

<template>
  <div class="term" @contextmenu.prevent.stop="tabMenu($event, id)">
    <div ref="box" class="fill" />
    <button v-if="scrolledUp.has(id)" class="btn jump" @click="terminal(id)?.scrollToBottom()"><Icon name="down" /> JUMP_TO_BOTTOM</button>
  </div>
</template>
