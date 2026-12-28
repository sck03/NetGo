<script setup lang="ts">
import { onMounted, onUnmounted, ref, watch } from 'vue'
import { adminAPI, type LiveScope } from '../../../packages/ui/admin-api'
import type { AdminRequest } from '../../../packages/ui/contracts'
import type { RemoteLivePage } from '../../../packages/ui/models.generated'
import { pollDelay, visiblePoll } from '../../../packages/ui/poll'
import { LatestQuery } from '../../../packages/ui/query'
import { sessionStates } from '../../../packages/ui/remote'
import ListPager from './ListPager.vue'
import SessionPermissions from './SessionPermissions.vue'

const props = defineProps<{ request: AdminRequest; activeOnly?: boolean }>()
const emit = defineEmits<{ stopped: [id: string] }>()
const api = adminAPI((...args) => props.request(...args))
const scope = ref<LiveScope>(props.activeOnly ? 'active' : 'all')
const after = ref(''), page = ref<RemoteLivePage>()
const busy = ref(false), loading = ref(false)
const loadError = ref(''), actionError = ref(''), notice = ref('')
const query = LatestQuery.page(after, (cursor, signal) => api.liveSessions(cursor, scope.value, signal), value => {
  page.value = value
  loadError.value = ''
})
let alive = true, revision = 0
let stopPoll: (() => void) | undefined

async function refresh(cursor?: string) {
  if (!alive || busy.value || document.hidden) return
  const version = ++revision
  loading.value = true
  try { await query.run(cursor) }
  catch (e) { if (alive && version === revision) loadError.value = e instanceof Error ? e.message : String(e) }
  finally { if (alive && version === revision) loading.value = false }
}
watch(scope, () => {
  query.invalidate()
  page.value = undefined
  after.value = loadError.value = actionError.value = notice.value = ''
  void refresh()
}, { flush: 'sync' })
async function stopSession(id: string) {
  if (!alive || busy.value || !window.confirm('停止此远控会话？已有的桌面授权将保留。')) return
  busy.value = true
  ++revision
  query.invalidate()
  loading.value = false
  actionError.value = notice.value = ''
  try {
    await api.stopRemote(id)
    if (!alive) return
    if (page.value) page.value.sessions = page.value.sessions.filter(row => row.id !== id)
    notice.value = '远控会话已停止，桌面授权仍然保留。'
    emit('stopped', id)
  } catch (e) {
    if (alive) actionError.value = e instanceof Error ? e.message : String(e)
  } finally {
    busy.value = false
    await refresh()
  }
}
onMounted(() => { stopPoll = visiblePoll(refresh, () => pollDelay(!!page.value?.sessions.length, !!loadError.value)) })
onUnmounted(() => { alive = false; stopPoll?.(); query.invalidate() })
</script>
<template>
  <section class="card" :aria-busy="loading || busy">
    <div class="panel-heading">
      <h3>全站活动会话</h3>
      <button class="secondary" :disabled="busy || loading" @click="refresh()">{{ loading ? '刷新中…' : '刷新状态' }}</button>
    </div>
    <div class="filter-bar">
      <label>会话状态<select v-model="scope" :disabled="busy">
        <option value="all">全部活动会话</option>
        <option value="active">已激活</option>
        <option value="pending">等待接入或确认</option>
      </select></label>
      <span v-if="page" class="muted">本页 {{ page.sessions.length }} 条</span>
    </div>
    <p v-if="loadError" class="alert error" role="alert">{{ loadError }}<span v-if="page"> · 当前显示上次成功获取的数据。</span></p>
    <p v-if="actionError" class="alert error" role="alert">{{ actionError }}</p>
    <p v-if="notice" class="alert" role="status">{{ notice }}</p>
    <template v-if="page">
      <div v-for="session in page.sessions" :key="session.id" class="access-row">
        <div>
          <span class="status-pill" :class="session.state === 'active' ? 'ready' : 'busy'">{{ sessionStates[session.state] }}</span>
          <h4>{{ page.users[session.user_id] || session.user_id }} → {{ page.hosts[session.host_id] || session.host_id }}</h4>
          <small>主控设备 {{ session.controller_id }}</small>
          <small>申请于 {{ new Date(session.created_at).toLocaleString() }}</small>
        </div>
        <SessionPermissions :session="session" />
        <button class="secondary danger" :disabled="busy" @click="stopSession(session.id)">停止会话</button>
      </div>
      <p v-if="!page.sessions.length && !loadError" class="empty">{{ after ? '本页已无会话，请返回第一页。' : '当前没有符合条件的远控会话。' }}</p>
      <ListPager :after="after" :next="page.next_after" :busy="busy || loading" @navigate="refresh" />
    </template>
  </section>
</template>
