<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref, watch } from 'vue'
import { AdminSession } from '../../../packages/ui/auth'
import { useAdminPage } from './useAdminPage'
import { RequestError } from '../../../packages/ui/errors'
import { adminAPI } from '../../../packages/ui/admin-api'
import SiteNavigation from './SiteNavigation.vue'
import RemotePanel from './RemotePanel.vue'
import DiagnosticsPanel from './DiagnosticsPanel.vue'
import ResourcePanel from './ResourcePanel.vue'
import UserPanel from './UserPanel.vue'
import SessionPanel from './SessionPanel.vue'
import ListPager from './ListPager.vue'
import type { User, AdminRequest } from '../../../packages/ui/contracts'
import type { Resource } from '../../../packages/ui/resources'
const page = ref('overview'), alias = ref(''), password = ref(''), error = ref(''), notice = ref(''), busy = ref(false), logged = ref(false)
const initialPassword = ref(''), createdAlias = ref(''), revealed = ref(false)
const titles: Record<string, string> = {
  overview: '站点概览', users: '账号与权限', resources: '局域网资源',
  sessions: '设备与会话', remote: '远程桌面', diagnostics: '诊断与审计',
}
let sessionEpoch = 0
const showPassword = computed(() => logged.value && page.value === 'users' && revealed.value && !!initialPassword.value)
function dismissPassword() {
  initialPassword.value = ''; createdAlias.value = ''; revealed.value = false
}
const admin = new AdminSession((active, reason) => {
  logged.value = active
  if (!active) clearSession()
  if (reason) error.value = reason.message
})
const request: AdminRequest = (path, method, body, signal) => admin.request(path, method, body, signal)
const api = adminAPI(request)
const {
  independentPage, state, readError, readLoading, pageReady, serverVersion, audit, auditBefore, listAfter,
  auditPage, listPage, invalidateReads, refresh, resetPage, startPolling,
} = useAdminPage(api, page, logged, busy)
async function exportDiagnostics() {
  const summary = await api.summary()
  download(summary.runtime, 'netgo-diagnostics.json')
}
const users = computed(() => Object.values(state.value.users))
const resourceLabels = computed(() => Object.entries(state.value.resource_names).map(([id, name]) => ({ id, name })))
const resources = computed(() => Object.values(state.value.resources))
async function action(fn: () => Promise<void>) {
  if (busy.value) return false
  invalidateReads()
  busy.value = true; error.value = ''; notice.value = ''
  try { await fn(); return true } catch (e) { error.value = e instanceof Error ? e.message : String(e); if (logged.value && !admin.active) logout(); return false } finally { busy.value = false }
}
async function login() {
  await action(async () => {
    try {
      await admin.login('', alias.value, password.value); logged.value = true; await refresh(true)
    } finally { password.value = '' }
  })
}
function clearSession() {
  ++sessionEpoch
  resetPage(); serverVersion.value = ''
  dismissPassword(); notice.value = ''; password.value = ''; error.value = ''; page.value = 'overview'
}
function logout() { admin.logout() }
async function checkedEdit<T>(write: Promise<T>): Promise<T> {
  try { return await write } catch (e) {
    if (e instanceof RequestError && e.code === 'edit_conflict') await refresh(true)
    throw e
  }
}
async function saveUser(u: User) {
  return action(async () => {
    const saved = await checkedEdit(api.saveUser(u))
    if (page.value === 'users') state.value.users[saved.id] = saved
    await refresh(true); notice.value = '账号设置已保存；权限变更需重新连接，仅修改显示名称不影响已有连接。'
  })
}
async function createUser(account: { Alias: string; Email: string; Name: string }) {
  if (initialPassword.value) { error.value = '请先保存并关闭上一个账号的初始密码。'; return false }
  const epoch = sessionEpoch
  return action(async () => {
    const result = await api.createUser(account)
    if (!logged.value || epoch !== sessionEpoch) return
    if (page.value === 'users') state.value.users[result.user.id] = result.user
    if (result.initial_password) {
      createdAlias.value = result.user?.alias || account.Alias
      initialPassword.value = result.initial_password
    } else notice.value = '账号已创建。'
    await refresh(true)
  })
}
async function deleteUser(user: User) {
  if (!window.confirm('删除账号 ' + user.alias + ' 及其设备登记？所有连接将被撤销。')) return false
  return action(async () => {
    await checkedEdit(api.deleteUser(user))
    if (page.value === 'users') delete state.value.users[user.id]
    await refresh(true); notice.value = '账号及其设备已删除。'
  })
}
async function saveResource(resource: Resource) {
  return action(async () => {
    const saved = await checkedEdit(api.saveResource(resource))
    if (page.value === 'resources') state.value.resources[saved.id] = saved
    await refresh(true); notice.value = '资源已保存，服务会自动应用策略；请到账号与权限中勾选此资源。'
  })
}
async function deleteResource(resource: Resource) {
  return action(async () => {
    await checkedEdit(api.deleteResource(resource))
    if (page.value === 'resources') delete state.value.resources[resource.id]
    await refresh(true); notice.value = '资源已删除，服务会自动更新策略。'
  })
}
function exportSite() { return action(async () => download(await api.site(), 'netgo-site.json')) }
function reconcile() {
  return action(async () => {
    await api.reconcile()
    await refresh(true)
    notice.value = '资源策略已应用。'
  })
}
function download(value: unknown, name: string) {
  const a = document.createElement('a'), url = URL.createObjectURL(new Blob([JSON.stringify(value, null, 2)], { type: 'application/json' }))
  a.href = url; a.download = name; a.click(); setTimeout(() => URL.revokeObjectURL(url), 1000)
}
watch(page, () => { revealed.value = false })
onMounted(() => { startPolling() })
onUnmounted(() => admin.logout())
</script>
<template>
  <div class="shell" :class="{ welcome: !logged }">
    <SiteNavigation v-if="logged" v-model="page" :version="serverVersion" />
    <main>
      <header v-if="logged">
        <h1>{{ titles[page] }}</h1>
        <button class="secondary" @click="logout">退出登录</button>
      </header>
      <div v-if="error" class="alert error" role="alert">{{ error }}</div><div v-if="logged && notice" class="alert" role="status">{{ notice }}</div>
      <div v-if="readError && readError !== error" class="alert error" role="alert">{{ readError }}</div>
      <div v-if="logged && ['users', 'resources'].includes(page)" class="panel-heading">
        <p class="muted">列表会自动更新，未保存的编辑会保留。</p>
        <button class="secondary" :disabled="busy || readLoading" @click="refresh(true)">{{ readLoading ? '刷新中…' : '刷新列表' }}</button>
      </div>
      <div v-if="logged && initialPassword" class="alert">
        <template v-if="page === 'users'">
          <span role="status">账号 {{ createdAlias }} 已创建。初始密码仅在本次登录期间可查看。</span>
          <template v-if="showPassword"><code>{{ initialPassword }}</code> <button class="secondary" @click="dismissPassword">已保存，清除密码</button></template>
          <button v-else class="secondary" @click="revealed = true">查看初始密码</button>
        </template>
        <button v-else class="secondary" @click="page = 'users'">账号已创建，返回账号页保存初始密码</button>
      </div>
      <section v-if="!logged" class="card login-card">
        <div class="brand"><img src="../../../assets/netgo.svg" width="40" height="40" alt="">NetGo</div>
        <h1>登录站点管理</h1>
        <p>使用本站点的管理员账号登录。</p>
        <form @submit.prevent="login">
          <label>账号<input v-model="alias" required autocomplete="username" autocapitalize="none" spellcheck="false"></label>
          <label>密码<input v-model="password" type="password" required autocomplete="current-password"></label>
          <button class="primary" :disabled="busy">{{ busy ? '正在登录…' : '登录' }}</button>
        </form>
        <p class="muted">本次认证信息保存在浏览器内存，退出管理或关闭页面后清除。</p>
      </section>
      <section v-else-if="!pageReady && !independentPage" class="card" role="status">
        <p>{{ error || readError ? '页面尚未加载，请重试。' : '正在加载页面…' }}</p>
        <button v-if="error || readError" class="secondary" @click="action(() => refresh(true))">重新加载</button>
      </section>
      <template v-else-if="page === 'overview'">
        <div class="stats overview-stats">
          <section class="card"><span>账号</span><strong>{{ state.counts?.users ?? '—' }}</strong></section>
          <section class="card"><span>设备</span><strong>{{ state.counts?.devices ?? '—' }}</strong></section>
          <section class="card"><span>局域网资源</span><strong>{{ state.counts?.resources ?? '—' }}</strong></section>
          <section class="card"><span>有效租约</span><strong>{{ state.counts?.leases ?? '—' }}</strong></section>
        </div>
        <div class="health">
        <section class="card"><h3>访问策略</h3><p>{{ state.last_error ? '策略应用遇到问题，请查看诊断或重试。' : state.revision === state.observed_revision ? '当前策略已生效。' : '设置已保存，正在自动应用策略。' }}</p>
          <button v-if="state.last_error" class="secondary" :disabled="busy" @click="reconcile">重试应用</button>
          <details><summary>技术信息</summary><dl><dt>配置版本</dt><dd>{{ state.revision }}</dd><dt>已应用版本</dt><dd>{{ state.observed_revision }}</dd><dt>最近结果</dt><dd>{{ state.last_error || '正常' }}</dd></dl></details>
          <p class="muted">新增账号默认无访问权限。修改权限会撤销相关连接，用户重新连接后获取新权限。</p>
        </section>
        <section class="card" aria-live="polite"><h3>服务检查与告警</h3>
          <p>{{ state.runtime?.status === 'healthy' ? '最近服务检查通过，外部网络可达性需单独验证。' : '有待处理或尚未完成的检查，请查看诊断。' }}</p>
          <p v-for="alert in (state.runtime?.alerts || [])" :key="alert.code" class="alert" :class="{ error: alert.severity === 'critical' }">{{ alert.message }}</p>
          <button class="secondary" @click="page = 'diagnostics'">查看运行诊断</button>
        </section>
        </div>
        <section class="card"><h3>常用操作</h3><div class="quick-start">
          <button class="secondary" @click="page = 'resources'">添加资源</button>
          <button class="secondary" @click="page = 'users'">创建账号与授权</button>
          <button class="secondary" :disabled="busy" @click="exportSite">导出站点文件</button>
          <button class="secondary" @click="page = 'remote'">管理远程桌面</button>
        </div></section>
      </template>
      <template v-else-if="page === 'users'">
      <UserPanel :request="request" :users="users" :resources="resourceLabels" :busy="busy" :create="createUser" :save="saveUser" :remove="deleteUser" />
      </template>
      <ResourcePanel v-else-if="page === 'resources' && state.network" :resources="resources" :network="state.network" :busy="busy" :save="saveResource" :remove="deleteResource" />
      <SessionPanel v-else-if="page === 'sessions'" :request="request" />
      <RemotePanel v-else-if="page === 'remote'" :request="request" />
      <DiagnosticsPanel v-else-if="page === 'diagnostics'" :report="state.runtime" :audit="audit" :before="auditBefore" :busy="busy"
        @download="action(exportDiagnostics)" @navigate="before => action(() => auditPage(before))" />
      <ListPager v-if="logged && ['users','resources'].includes(page)" :after="listAfter" :next="state.next_after || ''" :busy="busy" @navigate="action(() => listPage($event))" />
    </main>
  </div>
</template>
