<script setup lang="ts">
import { onMounted, onUnmounted, ref } from 'vue'
import { pollDelay, visiblePoll } from '../../../packages/ui/poll'
import { LatestQuery } from '../../../packages/ui/query'
import { adminAPI } from '../../../packages/ui/admin-api'
import type { AdminSessionPage, AdminDevicePage, AdminRequest, DeleteResult } from '../../../packages/ui/contracts'
import ListPager from './ListPager.vue'

const props = defineProps<{ request: AdminRequest }>()
const sessions = ref<AdminSessionPage>({ sessions: [], next_after: '' }), inventory = ref<AdminDevicePage>({ devices: [], next_after: '' })
const sessionAfter = ref(''), deviceAfter = ref(''), busy = ref(false), actionError = ref(''), notice = ref('')
const sessionError = ref(''), deviceError = ref('')
const sessionLoaded = ref(false), deviceLoaded = ref(false)
const api = adminAPI((...args) => props.request(...args))
const sessionQuery = LatestQuery.page(sessionAfter, api.sessions, value => { sessions.value = value; sessionError.value = ''; sessionLoaded.value = true })
const deviceQuery = LatestQuery.page(deviceAfter, api.devices, value => { inventory.value = value; deviceError.value = ''; deviceLoaded.value = true })
let stopPoll: (() => void) | undefined
let mounted = true
async function load(kind: 'sessions' | 'devices', cursor?: string) {
  const query = kind === 'sessions' ? sessionQuery : deviceQuery
  try { await query.run(cursor) } catch (e) {
    if (mounted) (kind === 'sessions' ? sessionError : deviceError).value = e instanceof Error ? e.message : String(e)
  }
}
async function refresh() {
  if (!mounted) return
  await Promise.all([load('sessions'), load('devices')])
}
async function navigate(kind: 'sessions' | 'devices', after: string) {
  if (busy.value) return
  busy.value = true
  try { await load(kind, after) } finally { busy.value = false }
}
function confirmRevoke(kind: 'sessions' | 'devices', id: string, owner: string) {
  const message = kind === 'devices'
    ? `移除 ${owner} 的设备登记？关联网络和远程会话将断开，再次使用时需要重新登录。`
    : `断开 ${owner} 的当前网络会话？设备登记将保留。`
  if (window.confirm(message)) void revoke(kind, id)
}
async function revoke(kind: 'sessions' | 'devices', id: string) {
  if (busy.value) return
  busy.value = true; actionError.value = ''; notice.value = ''
  sessionQuery.invalidate(); deviceQuery.invalidate()
  try {
    let result: DeleteResult | undefined
    if (kind === 'devices') result = await api.revokeDevice(id)
    else await api.revokeSession(id)
    if (!mounted) return
    sessions.value.sessions = sessions.value.sessions.filter(row => (kind === 'sessions' ? row.id : row.device_id) !== id)
    if (result) inventory.value.devices = inventory.value.devices.filter(row => row.id !== id)
    notice.value = '访问已撤销。'
  } catch (e) { if (mounted) actionError.value = e instanceof Error ? e.message : String(e) }
  finally { if (mounted) { await refresh(); busy.value = false } }
}
onMounted(() => {
  stopPoll = visiblePoll(() => busy.value ? undefined : refresh(),
    () => pollDelay(sessions.value.sessions.length > 0, !!(sessionError.value || deviceError.value)))
})
onUnmounted(() => { mounted = false; stopPoll?.(); sessionQuery.invalidate(); deviceQuery.invalidate() })
</script>
<template>
  <p v-if="actionError" class="alert error" role="alert">{{ actionError }}</p>
  <p v-if="notice" class="alert" role="status">{{ notice }}</p>
    <section class="card" aria-label="有效会话">
      <div class="panel-heading"><h3>有效网络会话</h3><small>本页 {{ sessions.sessions.length }} 条</small></div>
      <p v-if="sessionError" class="alert error" role="alert">{{ sessionError }} <button class="secondary" :disabled="busy" @click="navigate('sessions', sessionAfter)">重试会话列表</button></p>
      <p v-else-if="!sessionLoaded" class="muted" role="status">正在加载会话…</p>
      <template v-if="sessionLoaded">
      <div v-for="lease in sessions.sessions" :key="lease.id" class="resource">
        <div><strong>{{ lease.owner }}</strong><small>设备：{{ lease.device_id }}</small></div><code>{{ lease.ip }}</code>
        <span>到期 {{ new Date(lease.expires_at).toLocaleString() }}</span>
        <button class="secondary danger" :disabled="busy" @click="confirmRevoke('sessions', lease.id, lease.owner)">断开会话</button>
      </div>
      <div v-if="!sessions.sessions.length" class="empty">{{ sessionAfter ? '本页已无有效会话，请返回第一页查看。' : '当前没有有效会话。' }}</div>
      <ListPager :after="sessionAfter" :next="sessions.next_after || ''" :busy="busy" @navigate="navigate('sessions', $event)" />
      </template>
    </section>
    <section class="card" aria-label="设备登记">
      <div class="panel-heading"><h3>已登记设备</h3><small>本页 {{ inventory.devices.length }} 台 · 不含管理台登录</small></div>
      <p v-if="deviceError" class="alert error" role="alert">{{ deviceError }} <button class="secondary" :disabled="busy" @click="navigate('devices', deviceAfter)">重试设备列表</button></p>
      <p v-else-if="!deviceLoaded" class="muted" role="status">正在加载设备…</p>
      <template v-if="deviceLoaded">
      <div v-for="device in inventory.devices" :key="device.id" class="resource">
        <strong>{{ device.owner }}</strong><code>{{ device.id }}</code>
        <span>{{ device.ip || '待连接' }}</span>
        <small>登记于 {{ new Date(device.created_at).toLocaleString() }}</small>
        <button class="secondary danger" :disabled="busy" @click="confirmRevoke('devices', device.id, device.owner)">移除登记</button>
      </div>
      <div v-if="!inventory.devices.length" class="empty">{{ deviceAfter ? '本页已无设备，请返回第一页查看。' : '当前没有已登记设备。' }}</div>
      <ListPager :after="deviceAfter" :next="inventory.next_after || ''" :busy="busy" @navigate="navigate('devices', $event)" />
      </template>
    </section>
</template>
