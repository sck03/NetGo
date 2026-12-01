<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref } from 'vue'
import { LatestQuery } from '../../../packages/ui/query'
import { emptyState, type AdminState, type AdminRequest, type DeleteResult } from '../../../packages/ui/contracts'
import CleanupStatus from './CleanupStatus.vue'
import ListPager from './ListPager.vue'

const props = defineProps<{ request: AdminRequest }>()
const sessions = ref<AdminState>(emptyState()), inventory = ref<AdminState>(emptyState())
const sessionAfter = ref(''), deviceAfter = ref(''), busy = ref(false), actionError = ref(''), notice = ref('')
const sessionError = ref(''), deviceError = ref('')
const sessionLoaded = ref(false), deviceLoaded = ref(false)
const leases = computed(() => Object.values(sessions.value.leases))
const devices = computed(() => Object.values(inventory.value.devices))
const sessionQuery = new LatestQuery(signal => props.request<Partial<AdminState>>('/netgo/v2/admin/state?section=sessions&after=' + encodeURIComponent(sessionAfter.value), 'GET', undefined, signal), value => { sessions.value = { ...emptyState(), ...value }; sessionError.value = ''; sessionLoaded.value = true })
const deviceQuery = new LatestQuery(signal => props.request<Partial<AdminState>>('/netgo/v2/admin/state?section=devices&after=' + encodeURIComponent(deviceAfter.value), 'GET', undefined, signal), value => { inventory.value = { ...emptyState(), ...value }; deviceError.value = ''; deviceLoaded.value = true })
let timer: ReturnType<typeof setInterval> | undefined
let mounted = true
async function load(kind: 'sessions' | 'devices') {
  const query = kind === 'sessions' ? sessionQuery : deviceQuery
  try { await query.run() } catch (e) {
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
  const query = kind === 'sessions' ? sessionQuery : deviceQuery
  query.invalidate()
  if (kind === 'sessions') sessionAfter.value = after
  else deviceAfter.value = after
  try { await load(kind) } finally { busy.value = false }
}
async function revoke(kind: 'sessions' | 'devices', id: string) {
  if (busy.value) return
  busy.value = true; actionError.value = ''; notice.value = ''
  sessionQuery.invalidate(); deviceQuery.invalidate()
  try {
    const result = await props.request<Partial<DeleteResult>>('/netgo/v2/admin/' + kind + '/' + encodeURIComponent(id), 'DELETE')
    if (!mounted) return
    if (kind === 'sessions') delete sessions.value.leases[id]
    else {
      for (const [key, lease] of Object.entries(sessions.value.leases)) {
        if (lease.device_id === id) delete sessions.value.leases[key]
      }
      if (result.cleanup_pending && inventory.value.devices[id]) {
        inventory.value.devices[id].delete_pending = true
        inventory.value.devices[id].cleanup_blocked = result.cleanup_blocked || ''
      }
      else delete inventory.value.devices[id]
    }
    notice.value = result.cleanup_blocked ? '访问已撤销，上游拒绝清理。请检查管理身份与权限后手动重试。' : result.cleanup_pending ? '访问已撤销，上游暂不可用，后台将自动重试清理。' : '访问已撤销。'
  } catch (e) { if (mounted) actionError.value = e instanceof Error ? e.message : String(e) }
  finally { if (mounted) { await refresh(); busy.value = false } }
}
onMounted(() => {
  void refresh()
  timer = setInterval(() => { if (!document.hidden && !busy.value) void refresh() }, 5000)
})
onUnmounted(() => { mounted = false; if (timer) clearInterval(timer); sessionQuery.invalidate(); deviceQuery.invalidate() })
</script>
<template>
  <p v-if="actionError" class="alert error" role="alert">{{ actionError }}</p>
  <p v-if="notice" class="alert" role="status">{{ notice }}</p>
    <section class="card" aria-label="有效会话">
      <h3>正在授权的会话</h3>
      <p v-if="sessionError" class="alert error" role="alert">{{ sessionError }} <button class="secondary" :disabled="busy" @click="navigate('sessions', sessionAfter)">重试会话列表</button></p>
      <p v-else-if="!sessionLoaded" class="muted" role="status">正在加载会话…</p>
      <template v-if="sessionLoaded">
      <div v-for="lease in leases" :key="lease.id" class="resource">
        <strong>{{ sessions.users[lease.user_id]?.alias || lease.user_id }}</strong><code>{{ lease.ip }}</code>
        <span>{{ new Date(lease.expires_at).toLocaleString() }}</span>
        <button class="secondary" :disabled="busy" @click="revoke('sessions', lease.id)">立即撤销</button>
      </div>
      <div v-if="!leases.length" class="empty">{{ sessionAfter ? '本页已无有效会话，请返回第一页查看。' : '当前没有有效会话。' }}</div>
      <ListPager :after="sessionAfter" :next="sessions.next_after || ''" :busy="busy" @navigate="navigate('sessions', $event)" />
      </template>
    </section>
    <section class="card" aria-label="设备登记">
      <h3>已登记设备</h3>
      <p v-if="deviceError" class="alert error" role="alert">{{ deviceError }} <button class="secondary" :disabled="busy" @click="navigate('devices', deviceAfter)">重试设备列表</button></p>
      <p v-else-if="!deviceLoaded" class="muted" role="status">正在加载设备…</p>
      <template v-if="deviceLoaded">
      <div v-for="device in devices" :key="device.id" class="resource">
        <strong>{{ inventory.users[device.user_id]?.alias || device.user_id }}</strong><code>{{ device.id.slice(0, 12) }}</code>
        <span>{{ device.delete_pending ? '访问已撤销，等待上游清理' : (device.ip || '待连接') }}</span>
        <CleanupStatus v-if="device.delete_pending" :retry="device" />
        <small>{{ new Date(device.created_at).toLocaleString() }}</small>
        <button class="secondary" :disabled="busy" @click="revoke('devices', device.id)">{{ device.delete_pending ? '重试清理' : '撤销设备' }}</button>
      </div>
      <div v-if="!devices.length" class="empty">{{ deviceAfter ? '本页已无设备，请返回第一页查看。' : '当前没有已登记设备。' }}</div>
      <ListPager :after="deviceAfter" :next="inventory.next_after || ''" :busy="busy" @navigate="navigate('devices', $event)" />
      </template>
    </section>
</template>
