<script setup lang="ts">
import { computed, nextTick, ref } from 'vue'
import { expiryInput, expiryPayload, idPattern, validID, submitDraft, userUpdateTooLarge } from '../../../packages/ui/editor'
import type { User, AdminRequest } from '../../../packages/ui/contracts'
import ResourcePicker from './ResourcePicker.vue'
type Account = { Alias: string; Email: string; Name: string }
const props = defineProps<{ users: User[]; resources: { id: string; name: string }[]; request: AdminRequest; busy: boolean; create: (account: Account) => Promise<boolean>; save: (user: User) => Promise<boolean>; remove: (user: User) => Promise<boolean> }>()
const draft = ref<User | null>(null), creating = ref(false)
const validationError = ref('')
const statusLabels: Record<string, string> = { active: '正常', disabled: '已停用', expired: '已到期' }
const search = ref(''), filter = ref(''), editor = ref<HTMLElement>()
const visibleUsers = computed(() => {
  const text = search.value.trim().toLocaleLowerCase()
  return props.users.filter(u => (!filter.value || u.status === filter.value) &&
    [u.alias, u.name, u.email].some(value => value?.toLocaleLowerCase().includes(text)))
})
function validateName(name: string) {
  const bytes = new Blob([name.trim()]).size
  validationError.value = bytes > 256 ? '显示名称过长，请缩短后重试（最多 256 字节，约 85 个汉字）。' : ''
  return !validationError.value
}
const account = ref<Account>({ Alias: '', Email: '', Name: '' })
const latest = computed(() => props.users.find(user => user.id === draft.value?.id))
const missing = computed(() => !!draft.value && !latest.value)
const stale = computed(() => !!latest.value && latest.value.edit_revision !== draft.value?.edit_revision)
const expiry = ref('')
function edit(user: User) {
  validationError.value = ''
  expiry.value = expiryInput(user.expires_at)
  draft.value = { ...user, resources: [...user.resources] }
  void nextTick(() => editor.value?.focus())
}
const prepared = computed(() => {
  if (!draft.value) return { user: null, error: '' }
  try {
    const expires_at = expiryPayload(expiry.value, draft.value.expires_at) ?? '0001-01-01T00:00:00Z'
    const user = { ...draft.value, expires_at }
    const error = userUpdateTooLarge(user) ? '权限设置超出单次请求大小限制，请减少所选资源。' : ''
    return { user, error }
  } catch (e) { return { user: null, error: e instanceof Error ? e.message : String(e) } }
})
const aliasHint = '用户名为 1–63 个字符，以英文字母或数字开头，可用英文字母、数字、下划线、点和短横线。'
async function create() {
  if (props.busy) return
  if (!validID.test(account.value.Alias)) { validationError.value = aliasHint; return }
  if (!validateName(account.value.Name)) return
  if (await submitDraft(() => account.value, a => props.create({ ...a, Name: a.Name.trim() || a.Alias }))) {
    account.value = { Alias: '', Email: '', Name: '' }
    creating.value = false
  }
}
async function save() {
  if (props.busy || !draft.value || missing.value || stale.value || prepared.value.error || !validateName(draft.value.name)) return
  if (await submitDraft(() => prepared.value.user, props.save)) draft.value = null
}
async function remove(user: User) { if (await props.remove(user) && draft.value?.id === user.id) draft.value = null }
</script>
<template>
  <p v-if="validationError" role="alert" class="error">{{ validationError }}</p>
  <section class="card">
    <div class="panel-heading"><div><h3>谁可以访问</h3><p>先创建账号，再勾选允许访问的资源。设备限额和到期时间可按需调整。</p></div><button class="primary" :disabled="busy" @click="creating = !creating">{{ creating ? '收起' : '创建账号' }}</button></div>
    <form v-if="creating" class="create-user" @submit.prevent="create">
      <fieldset class="editor-fields" :disabled="busy">
        <label>用户名<input v-model="account.Alias" required :pattern="idPattern" :title="aliasHint" placeholder="用于登录" aria-describedby="alias-rule"></label>
        <label>邮箱<input v-model="account.Email" type="email" required></label>
        <label>显示名称<input v-model="account.Name" placeholder="可留空，使用用户名"></label>
        <button class="primary">创建账号</button>
      </fieldset>
      <small id="alias-rule" class="muted">{{ aliasHint }}</small>
    </form>
    <div class="filter-bar">
      <label class="search-field">查找本页账号<input v-model="search" type="search" placeholder="用户名、显示名称或邮箱"></label>
      <label>账号状态<select v-model="filter"><option value="">全部</option><option v-for="(label, key) in statusLabels" :key="key" :value="key">{{ label }}</option></select></label>
      <span class="muted">本页 {{ visibleUsers.length }} / {{ users.length }}</span>
    </div>
    <div v-for="user in visibleUsers" :key="user.id" class="access-row">
      <div><strong>{{ user.name || user.alias }}</strong><small>{{ user.alias }} · {{ user.email }}</small></div>
      <div>
        <span class="status-pill" :class="user.status === 'active' ? 'ready' : 'disabled'">{{ user.role === 'admin' ? '管理员' : '用户' }} · {{ statusLabels[user.status] || '状态未知' }}</span>
        <small>{{ user.resources.length }} 项资源 · VPN 上限 {{ user.max_sessions }} · 远控上限 {{ user.max_remote_sessions }}</small>
      </div>
      <div class="actions">
        <button class="secondary" :disabled="busy" @click="edit(user)">修改权限</button>
        <button class="secondary danger" :disabled="busy" @click="remove(user)">删除</button>
      </div>
    </div>
    <p v-if="!visibleUsers.length" class="empty">本页没有符合条件的账号。请调整筛选条件或翻页。</p>
  </section>
  <section v-if="draft" class="card">
    <h3 ref="editor" tabindex="-1">{{ draft.alias }} 的访问权限</h3>
    <details><summary>重置密码</summary><p>请管理员在服务端执行以下维护命令，按提示输入新密码。操作会中断当前连接。</p><code>ng password --user-id {{ draft.id }}</code></details>
    <form @submit.prevent="save">
      <fieldset class="editor-fields" :disabled="busy">
      <label>用户名<input :value="draft.alias" readonly><small>登录名固定；可修改下方显示名称。</small></label><label>显示名称<input v-model="draft.name" placeholder="可留空，使用用户名"></label><label>角色<select v-model="draft.role"><option value="user">用户</option><option value="admin">管理员</option></select></label>
      <label class="check"><input v-model="draft.disabled" type="checkbox">停用账号</label>
      <ResourcePicker :key="draft.id" v-model="draft.resources" :resources="resources" :request="request" :disabled="busy || stale" />
      <details><summary>设备限额和到期时间</summary><div class="account-limits"><label>最多登记设备<input v-model.number="draft.max_devices" type="number" min="1" max="100" required></label><label>最多同时连接 VPN<input v-model.number="draft.max_sessions" type="number" min="1" max="100" required></label><label>最多同时发起远控<input v-model.number="draft.max_remote_sessions" type="number" min="0" max="100" required><small>0 表示禁止发起远控；同账号两台设备互控需要至少 2 个 VPN 连接。</small></label><label>到期时间（留空为不限）<input v-model="expiry" type="datetime-local"></label></div></details>
      <p v-if="prepared.error" role="alert" class="error">{{ prepared.error }}</p>
      <p class="muted">修改权限会撤销此账号已有连接，重新连接后生效；仅修改显示名称不会断开连接。必须保留至少一个启用且不过期的管理员。</p>
      <p v-if="missing" class="muted" role="status">账号不在本页，草稿已保留。请返回账号所在页核对后保存。</p>
      <p v-else-if="stale && latest" class="muted" role="status">账号已发生变化，请重新载入并核对最新权限。<button type="button" class="secondary" :disabled="busy" @click="edit(latest)">载入最新设置</button></p>
      <div class="actions"><button class="primary" :disabled="busy || missing || stale || !!prepared.error">保存权限</button><button type="button" class="secondary" :disabled="busy" @click="draft = null">取消</button></div>
      </fieldset>
    </form>
  </section>
</template>
