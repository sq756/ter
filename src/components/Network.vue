<script setup lang="ts">
import { ref } from 'vue';
import { openMenu, reconnect } from '../actions';
import { ask, attempt, call, isLocal, link, log, online, prefs, serverId, show, terminalTab, type Page, type Server } from '../state';
import Term from './Term.vue';
import WebFrame from './WebFrame.vue';

const chain = ref<Server[]>([]);
const mihomo = ref(false);
const reverse = ref<{ remote: number; local: number }[]>([]);
const socks = ref<number | null>(null);
const refresh = () => attempt('Topology', async () => {
  chain.value = serverId.value ? await call<Server[]>('server_chain', { id: serverId.value }) : [];
  mihomo.value = await call<boolean>('mihomo_running');
  socks.value = await call<number | null>('socks_port');
});
refresh();

async function toggleMihomo() {
  if (mihomo.value) await call('mihomo_stop');
  else {
    const a = await ask('START_MIHOMO', [
      { key: 'bin', label: 'PROGRAM ON THIS MACHINE', value: prefs.mihomo_bin }, { key: 'config', label: 'CONFIG FILE', value: prefs.mihomo_config },
    ]);
    if (!a) return;
    prefs.mihomo_bin = a.bin;
    prefs.mihomo_config = a.config;
    await attempt('Mihomo', () => call('mihomo_start', { bin: a.bin, config: a.config }));
  }
  refresh();
}
/** Puts another saved server behind the current one. */
async function addHop(e: MouseEvent) {
  const servers = (await attempt('Nodes', () => call<Server[]>('servers'))) ?? [];
  const inChain = new Set(chain.value.map(s => s.id));
  openMenu(e, 'SELECT_NEXT_HOP', servers.filter(s => !inChain.has(s.id)).map(s => ({
    label: (s.label || s.host).toUpperCase(),
    run: () => attempt('Next hop', async () => {
      await call('save_server', { server: { ...s, proxy_id: serverId.value } });
      log(`[NET] ${s.label || s.host} is now reached through ${chain.value.at(-1)?.label}. Connect to it from the start screen.`);
    }),
  })));
}
async function reverseTunnel() {
  const a = await ask('REVERSE_TUNNEL_SETUP', [
    { key: 'remote', label: 'REMOTE PORT', value: 8888, type: 'number' }, { key: 'local', label: 'LOCAL PORT', value: 9999, type: 'number' },
  ], 'Programs on the server reach this machine through the remote port.');
  if (!a) return;
  const ports = { remote: Number(a.remote), local: Number(a.local) };
  await attempt('Reverse tunnel', async () => {
    await call('reverse_tunnel', ports);
    reverse.value = [...reverse.value.filter(r => r.remote !== ports.remote), ports];
    log(`[NET] Reverse tunnel: server port ${ports.remote} -> this machine ${ports.local}`);
  });
}

const auth = ref<Page | null>(null);
const authUrl = ref('https://vpn.pku.edu.cn');
const LINKS = { PKU_VPN: 'https://vpn.pku.edu.cn', SZ_VPN: 'https://vpn.pkusz.edu.cn', MIHOMO_UI: 'http://127.0.0.1:9090/ui' };
const openAuth = (url: string) => {
  authUrl.value = /^https?:\/\//.test(url) ? url : `https://${url}`;
  auth.value = { id: 'auth-gateway', title: 'AUTH', url: authUrl.value };
};
</script>

<template>
  <div class="network">
    <header>
      <h3 class="title">NETWORK_COMMAND_CENTER</h3>
      <button class="btn small" :class="{ dim: !mihomo }" @click="toggleMihomo">{{ mihomo ? 'MIHOMO: ONLINE' : 'START_MIHOMO' }}</button>
      <button class="btn small" @click="refresh">REFRESH_PATH</button>
      <button class="btn small" :disabled="isLocal" @click="reconnect">RECONNECT</button>
      <button class="plain" @click="show.network = false">✕</button>
    </header>
    <div class="network-body">
      <section>
        <h4>ACTIVE_PTY_STREAM</h4>
        <Term v-if="terminalTab" :id="terminalTab.id" :key="terminalTab.id" />
        <p v-else class="empty">NO_ACTIVE_PTY_SESSION</p>
      </section>
      <section>
        <h4>CONNECTION_PATH_VISUALIZER</h4>
        <div class="path scroll fill">
          <div class="hop green">LOCALHOST<small v-if="socks">SOCKS5 127.0.0.1:{{ socks }}</small></div>
          <template v-if="mihomo"><i class="wire" /><div class="hop blue">MIHOMO_PROXY</div></template>
          <template v-for="(s, i) in chain" :key="s.id">
            <i class="wire" :class="{ off: !online }" />
            <div class="hop click" :class="i === chain.length - 1 ? 'purple' : 'blue'" title="Set up a reverse tunnel" @click="reverseTunnel">
              {{ (s.label || s.host).toUpperCase() }}<small>{{ s.user }}@{{ s.host }}:{{ s.port }}</small>
            </div>
          </template>
          <div v-for="r in reverse" :key="r.remote" class="hint red">↑ REVERSE :{{ r.remote }} → LOCAL :{{ r.local }}</div>
          <template v-if="!isLocal"><i class="wire off" /><div class="hop dashed click" @click.stop="addHop">+ ADD_NEXT_HOP</div></template>
        </div>
        <p class="hint">STATUS: {{ isLocal ? 'LOCAL' : online ? 'SECURE' : 'OFFLINE' }} | {{ link.protocol }} | {{ link.latency.toFixed(0) }}ms</p>
      </section>
      <section>
        <h4>AUTHENTICATION_GATEWAY</h4>
        <div class="row">
          <input v-model="authUrl" class="input" @keyup.enter="openAuth(authUrl)" /><button class="btn small" @click="openAuth(authUrl)">OPEN</button>
        </div>
        <div class="row"><button v-for="(url, name) in LINKS" :key="name" class="btn small dim" @click="openAuth(url)">{{ name }}</button></div>
        <WebFrame v-if="auth" :page="auth" bare />
      </section>
    </div>
  </div>
</template>
