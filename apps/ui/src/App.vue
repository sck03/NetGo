<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref, watch } from 'vue'
import { AdminSession } from '../../../packages/ui/auth'
import { useAdminPage } from './useAdminPage'
import { RequestError } from '../../../packages/ui/errors'
import { adminAPI } from '../../../packages/ui/admin-api'
import { sections, useNavigation } from './navigation'
import SiteNavigation from './SiteNavigation.vue'
import SiteOverview from './SiteOverview.vue'
import RemotePanel from './RemotePanel.vue'
import DiagnosticsPanel from './DiagnosticsPanel.vue'
import ResourcePanel from './ResourcePanel.vue'
import UserPanel from './UserPanel.vue'
import SessionPanel from './SessionPanel.vue'
import ListPager from './ListPager.vue'
import type { User, AdminRequest } from '../../../packages/ui/contracts'
import type { Resource } from '../../../packages/ui/resources'
const { page, destination, heading } = useNavigation()
const alias = ref(''), password = ref(''), error = ref(''), notice = ref(''), busy = ref(false), logged = ref(false)
const initialPassword = ref(''), createdAlias = ref(''), revealed = ref(false)
const origin = window.location?.host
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
    await refresh(true); notice.value = '资源已保存，服务会自动应用策略。请到账号与权限中勾选此资源。'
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
    notice.value = '已请求重新同步，请核对网关版本。'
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
    <a v-if="logged" href="#content" class="skip">跳到主要内容</a>
    <SiteNavigation v-if="logged" v-model="page" :version="serverVersion" />
    <main id="content">
      <header v-if="logged">
        <div><small class="origin">{{ origin }}</small><h1 ref="heading" tabindex="-1">{{ sections[page].label }}</h1></div>
        <button class="secondary" :disabled="busy" @click="logout">退出登录</button>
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
        <p>使用管理员账号登录 <strong class="origin">{{ origin }}</strong></p>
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
      <SiteOverview v-else-if="page === 'overview'" :state="state" :busy="busy || readLoading"
        @navigate="destination = $event" @reconcile="reconcile" @export-site="exportSite" @refresh="refresh(true)" />
      <UserPanel v-else-if="page === 'users'" :request="request" :users="users" :resources="resourceLabels" :busy="busy" :create="createUser" :save="saveUser" :remove="deleteUser" />
      <ResourcePanel v-else-if="page === 'resources' && state.network" :resources="resources" :network="state.network" :busy="busy" :save="saveResource" :remove="deleteResource" />
      <SessionPanel v-else-if="page === 'sessions'" :request="request" :devices-first="destination === 'devices'" />
      <RemotePanel v-else-if="page === 'remote'" :request="request" :open-live="destination === 'live'" />
      <DiagnosticsPanel v-else-if="page === 'diagnostics'" :report="state.runtime" :audit="audit" :before="auditBefore" :busy="busy"
        @download="action(exportDiagnostics)" @navigate="before => action(() => auditPage(before))" />
      <ListPager v-if="logged && ['users','resources'].includes(page)" :after="listAfter" :next="state.next_after || ''" :busy="busy" @navigate="action(() => listPage($event))" />
    </main>
  </div>
</template>
