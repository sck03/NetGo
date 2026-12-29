<script setup lang="ts">
import { computed, ref } from 'vue'
import type { RemoteHost } from '../../../packages/ui/contracts'
import { hostAccessLabel, hostStatusLabel, remotePermissions } from '../../../packages/ui/remote'

const props = defineProps<{ hosts: RemoteHost[] }>()
defineEmits<{ manage: [host: RemoteHost] }>()
const selectedID = ref('')
const selected = computed(() => props.hosts.find(host => host.id === selectedID.value) ?? props.hosts[0])
const hints: Record<string, string> = {
  ready: '主机与 VPN 在线。连接时还需核对账号授权、配额和系统权限。',
  busy: '已有远控会话，可在活动会话中查看连接详情。',
  offline: '请在对方电脑上重新开启远程桌面共享。',
  disabled: '请在对方电脑的「共享本机」中选择「通过站点」，再点击「开启共享」。',
  vpn_disconnected: '请让对方先登录站点并连接 VPN。',
}
function lastSeen(host: RemoteHost) {
  const date = new Date(host.last_seen)
  return host.last_seen && !host.last_seen.startsWith('0001-') && Number.isFinite(date.getTime())
    ? date.toLocaleString() : '暂无记录'
}
</script>

<template>
  <div v-if="selected" class="host-directory">
    <div class="host-list" role="group" aria-label="选择远程主机">
      <button v-for="host in hosts" :key="host.id" class="host-choice" :aria-pressed="selected.id === host.id" @click="selectedID = host.id">
        <span class="computer-symbol" aria-hidden="true"><svg viewBox="0 0 24 24"><rect x="2" y="4" width="20" height="13" rx="2"/><path d="M12 17v4m-5 0h10"/></svg></span>
        <span class="host-label"><strong>{{ host.name }}</strong><small>{{ host.platform }}</small></span>
        <span class="status-pill" :class="host.status">{{ hostStatusLabel(host.status) }}</span>
      </button>
    </div>
    <section class="host-detail" aria-label="主机详情">
      <div class="detail-heading"><span class="computer-symbol large" aria-hidden="true"><svg viewBox="0 0 24 24"><rect x="2" y="4" width="20" height="13" rx="2"/><path d="M12 17v4m-5 0h10"/></svg></span><span class="status-pill" :class="selected.status">{{ hostStatusLabel(selected.status) }}</span></div>
      <h4>{{ selected.name }}</h4>
      <p class="detail-platform">{{ selected.platform }} · 站点远程主机</p>
      <p class="connection-hint">{{ hints[selected.status] || '请刷新状态，或检查客户端版本。' }}</p>
      <dl><div><dt>最近在线</dt><dd>{{ lastSeen(selected) }}</dd></div><div><dt>访问方式</dt><dd>{{ hostAccessLabel(selected.require_consent, selected.desktop_scope) }}</dd></div></dl>
      <span class="detail-caption">主机支持的能力</span>
      <div class="capability-tags"><span v-for="permission in remotePermissions.filter(p => selected!.capabilities & p.bit)" :key="permission.bit">{{ permission.name }}</span></div>
      <div class="detail-action"><button class="primary" @click="$emit('manage', selected)">设置访问授权</button><small>使用桌面或移动客户端发起连接</small></div>
    </section>
  </div>
</template>

<style scoped>
.host-directory { display: grid; grid-template-columns: minmax(0, 1.15fr) minmax(280px, 1fr); gap: 24px; align-items: start; }
.host-list { display: grid; gap: 8px; min-width: 0; }
.host-choice { display: flex; align-items: center; gap: 12px; width: 100%; min-height: 78px; padding: 14px; text-align: start; background: var(--surface); border: 1px solid var(--line); border-radius: 10px; }
.host-choice:hover { background: var(--bg); }
.host-choice[aria-pressed="true"] { background: var(--selected); border-color: var(--accent); }
.computer-symbol { display: grid; place-items: center; flex-shrink: 0; width: 40px; height: 40px; border-radius: 10px; background: var(--bg); color: var(--accent); }
.computer-symbol svg { width: 24px; height: 24px; }
.computer-symbol.large { width: 56px; height: 56px; background: var(--selected); }
.computer-symbol.large svg { width: 32px; height: 32px; }
.host-label { display: grid; gap: 4px; min-width: 0; flex: 1; }
.host-label strong { overflow-wrap: anywhere; font-size: 14px; }
.host-label small { font-size: 12px; }
.host-detail { padding: 24px; background: var(--bg); border: 1px solid var(--line); border-radius: 12px; min-width: 0; }
.detail-heading { display: flex; justify-content: space-between; align-items: center; gap: 12px; margin-bottom: 18px; }
.host-detail h4 { font-size: 20px; }
.detail-platform { margin: 4px 0 20px; }
.connection-hint { padding: 12px; border-left: 3px solid var(--accent); background: var(--surface); border-radius: 0 6px 6px 0; font-size: 13px; }
dl { display: grid; gap: 16px; margin: 20px 0; font-size: 13px; }
dl div { display: grid; gap: 5px; }
dt, .detail-caption { font-size: 12px; color: var(--muted); }
.capability-tags { margin-top: 8px; }
.capability-tags span { background: var(--surface); }
.detail-action { display: grid; justify-items: start; gap: 10px; margin-top: 24px; padding-top: 20px; border-top: 1px solid var(--line); }
.detail-action small { font-size: 12px; }
@media (max-width: 1080px) { .host-directory { grid-template-columns: minmax(0, 1fr); gap: 16px; } }
@media (max-width: 440px) { .host-choice { flex-wrap: wrap; } .host-choice > .status-pill { margin-left: 52px; } .host-detail { padding: 16px; } }
</style>
