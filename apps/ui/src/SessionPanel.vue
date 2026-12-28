<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref } from 'vue'
import { pollDelay, visiblePoll } from '../../../packages/ui/poll'
import { LatestQuery } from '../../../packages/ui/query'
import { adminAPI } from '../../../packages/ui/admin-api'
import type { AdminSessionPage, AdminDevicePage, AdminRequest } from '../../../packages/ui/contracts'
import AccessList from './AccessList.vue'

const props = defineProps<{ request: AdminRequest; devicesFirst?: boolean }>()
const sessions = ref<AdminSessionPage>({ sessions: [], next_after: '' }), inventory = ref<AdminDevicePage>({ devices: [], next_after: '' })
const sessionAfter = ref(''), deviceAfter = ref(''), busy = ref(false), actionError = ref(''), notice = ref('')
const sessionError = ref(''), deviceError = ref('')
const sessionLoaded = ref(false), deviceLoaded = ref(false)
const order = props.devicesFirst ? ['devices', 'sessions'] as const : ['sessions', 'devices'] as const
const lists = computed(() => ({
  sessions: { rows: sessions.value.sessions, loaded: sessionLoaded.value, error: sessionError.value, after: sessionAfter.value, next: sessions.value.next_after },
  devices: { rows: inventory.value.devices, loaded: deviceLoaded.value, error: deviceError.value, after: deviceAfter.value, next: inventory.value.next_after },
}))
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
async function revoke(kind: 'sessions' | 'devices', selection: string[]) {
  if (busy.value || !mounted || !selection.length) return
  busy.value = true
  actionError.value = ''; notice.value = ''
  sessionQuery.invalidate(); deviceQuery.invalidate()
  const ids = new Set(selection)
  const removed = new Set<string>()
  let failure = ''
  try {
    // One outstanding mutation at a time. Stop scheduling after navigation.
    for (const id of ids) {
      if (!mounted) return
      try {
        if (kind === 'devices') await api.revokeDevice(id)
        else await api.revokeSession(id)
        removed.add(id)
      } catch (e) {
        failure ||= e instanceof Error ? e.message : String(e)
      }
    }
    if (!mounted) return
    if (removed.size) {
      sessions.value.sessions = sessions.value.sessions.filter(row => !removed.has(kind === 'sessions' ? row.id : row.device_id))
      if (kind === 'devices') inventory.value.devices = inventory.value.devices.filter(row => !removed.has(row.id))
      notice.value = '已撤销 ' + removed.size + ' 项访问。'
    }
    if (failure) actionError.value = (ids.size > 1 ? (ids.size - removed.size) + ' 项未成功。' : '') + failure
  } finally {
    if (mounted) { await refresh(); busy.value = false }
  }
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
  <AccessList v-for="kind in order" :key="kind" :kind="kind" v-bind="lists[kind]" :busy="busy"
    @navigate="navigate(kind, $event)" @revoke="revoke(kind, $event)" />
</template>
