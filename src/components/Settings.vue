<script setup lang="ts">
import { cursor, LAYOUTS, macros, matrix, nativeWeb, prefs, safeMode, show, slots, triggers, type View, type Widget } from '../state';
import { version } from '../../package.json';

const ZONES: { key: 'zoneLeft' | 'zoneMain' | 'zoneRight'; widgets: Widget[] }[] = [
  { key: 'zoneLeft', widgets: ['SIDEBAR_PANEL', 'SFTP_EXPLORER', 'CYBER_HUD', 'RUNNING_PROCESSES', 'NONE'] },
  { key: 'zoneMain', widgets: ['TERMINAL_MAIN', 'CYBER_HUD', 'RUNNING_PROCESSES'] },
  { key: 'zoneRight', widgets: ['CYBER_HUD', 'SFTP_EXPLORER', 'SIDEBAR_PANEL', 'RUNNING_PROCESSES', 'NONE'] },
];
const VIEWS: View[] = ['OPS', 'ARS', 'NAV', 'LOGS'];
function toggleSlot(v: View) {
  const rest = slots.value.filter(s => s !== v);
  if (rest.length === slots.value.length) slots.value = [...rest, v].slice(-3);
  else if (rest.length) slots.value = rest;
}
const autoDetect = () => { prefs.ui_scale = innerWidth < 600 ? 0.8 : innerWidth < 1024 ? 1 : innerWidth < 1440 ? 1.1 : 1.2; };
</script>

<template>
  <div v-if="show.settings" class="shade" @mousedown.self="show.settings = false">
    <div class="drawer">
      <header><h3 class="title">SYSTEM_SETTINGS</h3><button class="plain" @click="show.settings = false">×</button></header>
      <div class="scroll fill">
        <section>
          <h4>🐍 BACKEND_ECOSYSTEM (Conda/Python)</h4>
          <label class="field">CONDA_EXECUTABLE_PATH<input v-model.lazy="prefs.conda_path" class="input" placeholder="/path/to/conda (on the server)" /></label>
          <p class="hint">Used by DUMP_TO_TERMINAL, e.g. for pdftotext.</p>
        </section>
        <section>
          <h4>📐 WORKSPACE MATRIX (Zone Allocation)</h4>
          <label v-for="z in ZONES" :key="z.key" class="line">{{ z.key.replace('zone', 'ZONE_').toUpperCase() }}
            <select v-model="matrix[z.key]" class="input"><option v-for="w in z.widgets" :key="w" :value="w">{{ w === 'NONE' ? '-- HIDDEN --' : w }}</option></select>
          </label>
          <div class="row">
            <button class="btn small" @click="matrix = { ...LAYOUTS.classic }">CLASSIC</button>
            <button class="btn small" @click="matrix = { ...LAYOUTS.developer }">WEB_DEV</button>
            <button class="btn small" @click="matrix = { ...LAYOUTS.ops }">OPS_DUAL</button>
          </div>
        </section>
        <section>
          <h4>📐 SIDEBAR_DECK SLOTS (Select 3)</h4>
          <div class="row"><button v-for="v in VIEWS" :key="v" class="btn small" :class="{ dim: !slots.includes(v) }" @click="toggleSlot(v)">{{ v }}</button></div>
          <p class="hint">Downloads show LOGS in the 3rd slot for a while.</p>
        </section>
        <section>
          <h4>🛡️ STABILITY AND WEB ENGINE</h4>
          <label class="line">SAFE_MODE (No Web, GPU or Glow)<input v-model="safeMode" type="checkbox" /></label>
          <label class="line">USE_NATIVE_ENGINE (Google/GitHub Login)<input v-model="nativeWeb" type="checkbox" /></label>
        </section>
        <section>
          <h4>⌨️ QUICK MACROS (Morse Light Middle-Click)</h4>
          <div v-for="(m, i) in macros" :key="i" class="row">
            <input v-model="m.name" class="input port" placeholder="Label" /><input v-model="m.cmd" class="input" placeholder="Command" />
            <button class="plain" @click="macros.splice(i, 1)">🗑️</button>
          </div>
          <button class="btn small" @click="macros.push({ name: 'New Macro', cmd: '' })">+ Add New Macro</button>
        </section>
        <section>
          <h4>🤖 AUTO_SYNC TRIGGERS</h4>
          <div v-for="(_, i) in triggers" :key="i" class="row"><input v-model="triggers[i]" class="input" /><button class="plain" @click="triggers.splice(i, 1)">🗑️</button></div>
          <button class="btn small" @click="triggers.push('')">+ Add Trigger</button>
          <p class="hint">While AUTO_SYNC is on, Enter is pressed when a terminal prints one of these.</p>
        </section>
        <section>
          <h4>🎨 UI_PREFERENCES_MATRIX</h4>
          <label class="line">UI_SCALE<input v-model.number="prefs.ui_scale" type="range" min="0.5" max="2" step="0.1" /><em>{{ prefs.ui_scale }}x</em></label>
          <label class="line">GLOW<input v-model.number="prefs.glow_intensity" type="range" min="0" max="100" /><em>{{ prefs.glow_intensity }}%</em></label>
          <label class="line">PULSE<input v-model.number="prefs.pulse_speed" type="range" min="0" max="100" /><em>{{ prefs.pulse_speed }}%</em></label>
          <button class="btn small" @click="autoDetect">AUTO_DETECT</button>
        </section>
        <section>
          <h4>🖱️ CYBER_CURSOR</h4>
          <label class="line">ENABLE_CUSTOM_CURSOR<input v-model="cursor.enabled" type="checkbox" /></label>
          <template v-if="cursor.enabled">
            <label class="line">CURSOR_SIZE<input v-model.number="cursor.size" type="range" min="4" max="24" /><em>{{ cursor.size }}px</em></label>
            <label class="line">GLOW_RADIUS<input v-model.number="cursor.glow" type="range" min="0" max="40" /><em>{{ cursor.glow }}px</em></label>
            <label class="line">BREATHING_EFFECT<input v-model="cursor.breathing" type="checkbox" /></label>
            <label class="line">CURSOR_COLOR<input v-model="cursor.color" type="color" /></label>
          </template>
        </section>
      </div>
      <footer class="hint">TER_CORE v{{ version }}</footer>
    </div>
  </div>
</template>
