<script setup lang="ts">
import { onMounted, onUnmounted, ref } from 'vue'
import { pollDelay, visiblePoll } from '../../../packages/ui/poll'
import { LatestQuery } from '../../../packages/ui/query'
import { adminAPI } from '../../../packages/ui/admin-api'
import type { AdminSessionPage, AdminDevicePage, AdminRequest, DeleteResult } from '../../../packages/ui/contracts'
import CleanupStatus from './CleanupStatus.vue'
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
    if (result) {
      const device = inventory.value.devices.find(row => row.id === id)
      if (result.cleanup_pending && device) {
        device.delete_pending = true
        device.cleanup_blocked = result.cleanup_blocked
      } else inventory.value.devices = inventory.value.devices.filter(row => row.id !== id)
    }
    notice.value = result?.cleanup_blocked ? '访问已撤销，上游拒绝清理。请检查管理身份与权限后手动重试。' : result?.cleanup_pending ? '访问已撤销，上游暂不可用，后台将自动重试清理。' : '访问已撤销。'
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
      <h3>正在授权的会话</h3>
      <p v-if="sessionError" class="alert error" role="alert">{{ sessionError }} <button class="secondary" :disabled="busy" @click="navigate('sessions', sessionAfter)">重试会话列表</button></p>
      <p v-else-if="!sessionLoaded" class="muted" role="status">正在加载会话…</p>
      <template v-if="sessionLoaded">
      <div v-for="lease in sessions.sessions" :key="lease.id" class="resource">
        <div><strong>{{ lease.owner }}</strong><small>设备：{{ lease.device_id }}</small></div><code>{{ lease.ip }}</code>
        <span>{{ new Date(lease.expires_at).toLocaleString() }}</span>
        <button class="secondary" :disabled="busy" @click="revoke('sessions', lease.id)">立即撤销</button>
      </div>
      <div v-if="!sessions.sessions.length" class="empty">{{ sessionAfter ? '本页已无有效会话，请返回第一页查看。' : '当前没有有效会话。' }}</div>
      <ListPager :after="sessionAfter" :next="sessions.next_after || ''" :busy="busy" @navigate="navigate('sessions', $event)" />
      </template>
    </section>
    <section class="card" aria-label="设备登记">
      <h3>已登记设备</h3>
      <p v-if="deviceError" class="alert error" role="alert">{{ deviceError }} <button class="secondary" :disabled="busy" @click="navigate('devices', deviceAfter)">重试设备列表</button></p>
      <p v-else-if="!deviceLoaded" class="muted" role="status">正在加载设备…</p>
      <template v-if="deviceLoaded">
      <div v-for="device in inventory.devices" :key="device.id" class="resource">
        <strong>{{ device.owner }}</strong><code :title="device.id">{{ device.id.slice(0, 12) }}</code>
        <span>{{ device.delete_pending ? '访问已撤销，等待上游清理' : (device.ip || '待连接') }}</span>
        <CleanupStatus v-if="device.delete_pending" :retry="device" />
        <small>{{ new Date(device.created_at).toLocaleString() }}</small>
        <button class="secondary" :disabled="busy" @click="revoke('devices', device.id)">{{ device.delete_pending ? '重试清理' : '撤销设备' }}</button>
      </div>
      <div v-if="!inventory.devices.length" class="empty">{{ deviceAfter ? '本页已无设备，请返回第一页查看。' : '当前没有已登记设备。' }}</div>
      <ListPager :after="deviceAfter" :next="inventory.next_after || ''" :busy="busy" @navigate="navigate('devices', $event)" />
      </template>
    </section>
</template>
