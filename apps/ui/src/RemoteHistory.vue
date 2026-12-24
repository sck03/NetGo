<script setup lang="ts">
import { onUnmounted, ref } from 'vue'
import { LatestQuery } from '../../../packages/ui/query'
import { adminAPI } from '../../../packages/ui/admin-api'
import { closeReasonLabel, remotePermissions } from '../../../packages/ui/remote'
import type { RemoteHistoryPage, AdminRequest } from '../../../packages/ui/contracts'
const props = defineProps<{ request: AdminRequest }>()
const page = ref<RemoteHistoryPage>({ sessions: [], next_before: '', users: {}, hosts: {} })
const loaded = ref(false), busy = ref(false), error = ref(''), before = ref('')
let alive = true
function duration(start: string, end: string) {
  if (!start || start.startsWith('0001-')) return '未建立连接'
  const seconds = Math.floor((Date.parse(end) - Date.parse(start)) / 1000)
  if (!Number.isFinite(seconds) || seconds < 0) return '未知'
  return seconds < 60 ? `${seconds} 秒` : `${Math.floor(seconds / 60)} 分 ${seconds % 60} 秒`
}
const api = adminAPI((...args) => props.request(...args))
const query = LatestQuery.page(before, api.history, value => { page.value=value; loaded.value=true })
async function load(cursor = '') {
  if (busy.value) return
  busy.value=true; error.value=''
  try { await query.run(cursor) } catch (e) { if (alive) error.value=e instanceof Error ? e.message : String(e) }
  finally { if (alive) busy.value=false }
}
onUnmounted(() => { alive=false; query.invalidate() })
</script>
<template>
  <section class="card" :aria-busy="busy">
    <div class="panel-heading"><div><h3>已结束的远控</h3><p>显示最近 24 小时内结束的会话，按申请时间倒序排列。更早的操作可在审计记录中查询。</p></div><button class="secondary" :disabled="busy" @click="load()">{{ loaded ? '刷新记录' : '查看记录' }}</button></div>
    <p v-if="error" class="alert error" role="alert">{{ error }}</p>
    <div v-for="session in page.sessions" :key="session.id" class="access-row">
      <div><strong>{{ page.users[session.user_id] || session.user_id }}</strong><small>主控设备：{{ session.controller_id }}</small><small>连接 {{ page.hosts[session.host_id] || session.host_id }}</small></div>
      <div><small>申请：{{ new Date(session.created_at).toLocaleString() }}</small><small>结束：{{ new Date(session.closed_at).toLocaleString() }}</small><small>{{ closeReasonLabel(session.close_reason) }}</small></div>
      <div><small>授权生效时长：{{ duration(session.activated_at, session.closed_at) }}</small><small>{{ remotePermissions.filter(p => session.capabilities & p.bit).map(p => p.name).join('、') }}</small></div>
    </div>
    <p v-if="loaded && !page.sessions.length" class="empty">没有保留的已结束会话。</p>
    <button v-if="page.next_before" class="secondary" :disabled="busy" @click="load(page.next_before)">下一页</button>
  </section>
</template>
