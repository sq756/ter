<script setup lang="ts">
import { ref } from 'vue';
import { connect } from '../actions';
import { call, confirmed, log, logs, newId, type Server } from '../state';

const blank = () => ({
  id: '', label: '', host: '', port: 22, user: 'root', password: '', key_path: '', proxy_id: '', pre_connect_script: '', auto_tunnel: false,
});
const unlocked = ref(false);
const password = ref('');
const servers = ref<Server[]>([]);
const draft = ref<ReturnType<typeof blank> | null>(null);
const busy = ref(false);
const error = ref('');

async function guard(job: () => Promise<unknown>) {
  error.value = '';
  busy.value = true;
  try { await job(); } catch (e) { error.value = String(e); log(`[ERROR] ${e}`); } finally { busy.value = false; }
}
const load = async () => { servers.value = await call<Server[]>('servers'); };
const unlock = () => guard(async () => {
  await call('unlock', { password: password.value });
  password.value = '';
  unlocked.value = true;
  await load();
});
const open = (s?: Server) => busy.value || guard(() => connect(s?.id ?? null, s ? s.label || s.host : 'LOCAL'));
const save = () => guard(async () => {
  const d = draft.value!;
  if (!d.host.trim() || !d.user.trim()) throw 'HOST and USER are required';
  await call('save_server', { server: {
    ...d, id: d.id || newId('node'), port: Number(d.port) || 22,
    password: d.password || null, key_path: d.key_path || null, proxy_id: d.proxy_id || null, pre_connect_script: d.pre_connect_script || null,
  } });
  draft.value = null;
  await load();
});
const edit = (s: Server) => { draft.value = { ...blank(), ...Object.fromEntries(Object.entries(s).filter(([, v]) => v !== null)) }; };
const remove = async (s: Server) => {
  if (await confirmed(`Delete node ${s.label || s.host}?`)) guard(async () => { await call('delete_server', { id: s.id }); await load(); });
};

// The window may have been reloaded while the vault stayed open.
call<boolean>('vault_unlocked').then(open => { unlocked.value = open; if (open) load(); });
</script>

<template>
  <div class="gate">
    <form v-if="!unlocked" class="card" @submit.prevent="unlock">
      <h2 class="title">SYSTEM OVERRIDE</h2>
      <p class="hint">/// AUTHENTICATION_REQUIRED</p>
      <input v-model="password" type="password" class="input" placeholder="ENTER ACCESS KEY..." autofocus />
      <p v-if="error" class="error">{{ error }}</p>
      <button class="btn" :disabled="busy || !password">{{ busy ? 'DECRYPTING...' : 'INITIALIZE' }}</button>
    </form>

    <div v-else class="card wide">
      <header class="gate-head"><h2 class="title">AUTHORIZED NODES</h2><button class="btn small" @click="draft = blank()">+</button></header>

      <form v-if="draft" class="gate-form" @submit.prevent="save">
        <input v-model="draft.label" class="input" placeholder="LABEL (e.g. PKU Internal)" />
        <div class="row">
          <input v-model="draft.host" class="input" placeholder="HOST" />
          <input v-model.number="draft.port" class="input port" placeholder="PORT" />
        </div>
        <input v-model="draft.user" class="input" placeholder="USER" />
        <input v-model="draft.password" type="password" class="input" :placeholder="draft.id ? 'PASSWORD (EMPTY = UNCHANGED)' : 'PASSWORD / KEY PASSPHRASE'" />
        <input v-model="draft.key_path" class="input" placeholder="PRIVATE KEY (e.g. ~/.ssh/id_ed25519)" />
        <p class="hint">NETWORK_ORCHESTRATION</p>
        <select v-model="draft.proxy_id" class="input">
          <option value="">NO JUMP HOST (DIRECT)</option>
          <option v-for="s in servers.filter(s => s.id !== draft!.id)" :key="s.id" :value="s.id">JUMP: {{ s.label || s.host }}</option>
        </select>
        <textarea v-model="draft.pre_connect_script" class="input" rows="2" placeholder="PRE-CONNECT SCRIPT (runs here before the next hop, e.g. pulse-login)" />
        <label class="check"><input v-model="draft.auto_tunnel" type="checkbox" /> AUTO_DYNAMIC_FORWARD (-D SOCKS5)</label>
        <div class="row"><button class="btn">SAVE</button><button type="button" class="btn danger" @click="draft = null">CANCEL</button></div>
      </form>

      <div class="nodes" :class="{ busy }">
        <div class="node" @click="open()">
          <span class="badge blue">LOCAL</span><div><b>LOCAL SHELL</b><br /><small>GUEST_MODE (NO SSH)</small></div>
        </div>
        <div v-for="s in servers" :key="s.id" class="node" @click="open(s)">
          <span class="badge">NODE</span>
          <div><b>{{ (s.label || 'UNTITLED').toUpperCase() }}</b><br /><small>{{ s.user }}@{{ s.host }}</small><br v-if="s.proxy_id" /><small v-if="s.proxy_id" class="blue">🔗 PROXY_ACTIVE</small></div>
          <button class="plain" title="Edit Node" @click.stop="edit(s)">✎</button>
          <button class="plain" title="Delete Node" @click.stop="remove(s)">✕</button>
        </div>
        <p v-if="!servers.length" class="hint">NO AUTHORIZED NODES FOUND</p>
      </div>
      <p v-if="error" class="error">{{ error }}</p>
      <div v-if="busy" class="gate-log"><div v-for="l in logs.slice(-5)" :key="l.id">&gt;&gt;&gt; {{ l.text }}</div></div>
    </div>
  </div>
</template>
