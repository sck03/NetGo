<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref, watch } from 'vue'
import { pollDelay, visiblePoll } from '../../../packages/ui/poll'
import { cap, permissionLabel, remoteCapabilities, remotePermissions as permissions } from '../../../packages/ui/remote'
import { expiryInput, expiryPayload } from '../../../packages/ui/editor'
import { LatestQuery } from '../../../packages/ui/query'
import { GrantDrafts } from '../../../packages/ui/grant-drafts'
import { adminAPI } from '../../../packages/ui/admin-api'
import type { AdminRequest, RemoteHost as Host, RemoteGrant as Grant } from '../../../packages/ui/contracts'
import type { GrantPage } from '../../../packages/ui/models.generated'
import ListPager from './ListPager.vue'
import UserPicker from './UserPicker.vue'
import ImpactPreview from './ImpactPreview.vue'
import ConfirmRemoval from './ConfirmRemoval.vue'
const props = defineProps<{ request: AdminRequest; hosts: Host[]; hostId: string; active: boolean }>()
const api = adminAPI((...args) => props.request(...args))
const emit = defineEmits<{ 'update:hostId': [value: string]; changed: [grantID: string, revision?: number] }>()
const selectedHost = computed(() => props.hosts.find(h => h.id === props.hostId))
const page = ref<GrantPage>({ grants: [], users: {}, next_after: '' }), after = ref('')
const form = ref({ user_id: '', capabilities: Number(cap.view), expiry: '', edit_token: '' })
const drafts = new GrantDrafts()
const selectedGrant = ref<Grant>(), selectionReady = ref(false)
const supported = computed(() => selectedHost.value?.capabilities ?? 0)
const configured = computed(() => selectedGrant.value?.capabilities ?? 0)
const availablePermissions = computed(() => permissions.filter(p => (supported.value | configured.value | form.value.capabilities) & p.bit))
const selectedLabel = ref('')
const error = ref(''), actionError = ref(''), notice = ref(''), busy = ref(false), loading = ref(false)
const stale = computed(() => selectionReady.value && form.value.edit_token !== (selectedGrant.value?.edit_token ?? ''))
const query = LatestQuery.page(after, (cursor, signal) => api.grants(props.hostId, { cursor }, signal), value => { page.value = value })
const selection = new LatestQuery(signal => api.grants(props.hostId, { user: form.value.user_id }, signal), value => {
  acceptSelection(value.grants[0], value.users[form.value.user_id] || '')
})
function acceptSelection(grant: Grant | undefined, label: string) {
  selectedGrant.value = grant
  selectedLabel.value = label
  if (!selectionReady.value) {
    const draft = drafts.take(props.hostId, form.value.user_id)
    reloadGrant()
    if (draft) {
      Object.assign(form.value, draft)
      notice.value = '已恢复本页未保存的授权草稿，请核对后保存。'
    }
  }
  selectionReady.value = true
}
let alive = true, revision = 0
function reloadGrant() {
  form.value.capabilities = selectedGrant.value?.capabilities ?? cap.view
  form.value.expiry = expiryInput(selectedGrant.value?.expires_at ?? '')
  form.value.edit_token = selectedGrant.value?.edit_token ?? ''
  drafts.loaded(form.value)
}
async function refresh(cursor?: string) {
  if (props.active === false || !props.hostId || busy.value || !alive || document.hidden) return
  const version = ++revision
  loading.value = true
  try {
    await query.run(cursor)
    if (!alive || version !== revision) return
    if (form.value.user_id) {
      const grant = page.value.grants.find(g => g.user_id === form.value.user_id)
      if (grant) {
        selection.invalidate()
        acceptSelection(grant, page.value.users[form.value.user_id] || '')
      } else await selection.run()
    }
    if (alive && version === revision) error.value = ''
  }
  catch (e) { if (alive && version === revision) error.value = e instanceof Error ? e.message : String(e) }
  finally { if (alive && version === revision) loading.value = false }
}
function toggle(bit: number, checked: boolean) { form.value.capabilities = checked ? form.value.capabilities | bit : form.value.capabilities & ~bit }
function preset(bits: number) { form.value.capabilities = remoteCapabilities(bits, selectedHost.value?.capabilities ?? 0) }
function editGrant(grant: Grant) {
  form.value.user_id = grant.user_id
  document.getElementById('remote-grant')?.scrollIntoView({ behavior: 'smooth', block: 'start' })
}
async function change(write: () => Promise<Grant | undefined>, removed?: Grant) {
  if (busy.value) return false
  busy.value = true; ++revision; loading.value = false; query.invalidate(); selection.invalidate(); actionError.value = ''; notice.value = ''
  let changed = false
  const selected = form.value.user_id, host = props.hostId, version = revision, removedID = removed?.id
  try {
    const saved = await write()
    drafts.take(host, removed?.user_id ?? selected)
    changed = true
    if (alive && version === revision) {
      // Apply acknowledged writes even when the following list request fails.
      if (saved) {
        const index = page.value.grants.findIndex(grant => grant.id === saved.id)
        if (index >= 0) page.value.grants[index] = saved
        else if (!after.value) page.value.grants.unshift(saved)
      } else page.value.grants = page.value.grants.filter(grant => grant.id !== removedID)
      if (selected === form.value.user_id) {
        if (saved) { selectedGrant.value = saved; reloadGrant() }
        else if (selectedGrant.value?.id === removedID) {
          selectedGrant.value = undefined; reloadGrant()
        }
      }
      notice.value = saved ? '桌面授权已保存。' : '桌面授权已撤销，相关远控会话已结束。'
    }
    if (alive) emit('changed', saved?.id ?? removedID ?? '', saved?.revision)
  }
  catch (e) { if (alive && version === revision) actionError.value = e instanceof Error ? e.message : String(e) }
  finally {
    if (alive) {
      busy.value = false
      await refresh()
    }
  }
  return changed
}
async function save() {
  if (!selectionReady.value || stale.value || loading.value || !form.value.user_id || !selectedHost.value) return
  try {
    const { user_id, expiry, edit_token } = form.value
    const capabilities = form.value.capabilities
    if (capabilities & ~(supported.value | configured.value)) throw new Error('主机能力已变化，请取消当前不可用的新增权限。')
    if (capabilities) await change(() => api.saveGrant({ user_id, host_id: props.hostId, capabilities, expires_at: expiryPayload(expiry, selectedGrant.value?.expires_at), edit_token }))
  } catch (e) { actionError.value = e instanceof Error ? e.message : String(e) }
}
async function revoke(grant: Grant) {
  await change(async () => { await api.deleteGrant(grant) }, grant)
}
watch(() => [props.hostId, form.value.user_id], ([host], [oldHost, oldUser]) => {
  if (selectionReady.value) drafts.leave(oldHost, oldUser, form.value)
  ++revision; loading.value = false; actionError.value = ''; error.value = ''; notice.value = ''
  selection.invalidate(); selectedGrant.value = undefined; selectionReady.value = false; selectedLabel.value = ''
  if (host !== oldHost) { query.invalidate(); after.value = ''; page.value = { grants: [], users: {}, next_after: '' } }
  reloadGrant(); void refresh()
}, { flush: 'sync' })
onMounted(() => {
  watch(() => props.active, (active, _, cleanup) => {
    if (active) cleanup(visiblePoll(refresh, () => pollDelay(false, !!error.value)))
  }, { immediate: true })
})
onUnmounted(() => { alive = false; query.invalidate(); selection.invalidate() })
</script>
<template>
  <section id="remote-grant" class="card">
    <div class="panel-heading"><div><h3>桌面访问授权</h3><p>先选账号和电脑，再选择可执行的操作。仅观看适合演示和问题排查。</p></div><span v-if="selectedGrant" class="status-pill" :class="selectedGrant.active ? 'ready' : 'offline'">{{ selectedGrant.active ? '正在修改已有授权' : '原授权已到期' }}</span></div>
    <p v-if="error" class="alert error" role="alert">{{ error }}</p>
    <p v-if="actionError" class="alert error" role="alert">{{ actionError }}</p>
    <p v-if="notice" class="alert" role="status">{{ notice }}</p>
    <form class="grant-form" @submit.prevent="save">
      <p v-if="stale" class="alert" role="status">授权已发生变化，草稿已保留。请载入最新设置并核对权限。<button type="button" class="secondary" :disabled="busy" @click="reloadGrant">载入最新设置</button></p>
      <div class="form-columns"><UserPicker v-model="form.user_id" :label="page.users[form.user_id] || selectedLabel" :request="request" :disabled="busy" /><label>电脑<select :value="hostId" @change="emit('update:hostId', ($event.target as HTMLSelectElement).value)" :disabled="busy" required><option value="" disabled>选择本页电脑</option><option v-for="host in hosts" :key="host.id" :value="host.id">{{ host.name }}</option></select></label></div>
      <template v-if="selectedHost">
        <div class="preset-bar"><span>快捷选择</span><button type="button" class="secondary" :disabled="busy || !selectionReady" @click="preset(cap.view)">仅观看</button><button v-if="supported & cap.input" type="button" class="secondary" :disabled="busy || !selectionReady" @click="preset(cap.view | cap.input)">观看并操作</button></div>
        <fieldset class="permission-list"><legend>允许的操作</legend>
          <label v-for="permission in availablePermissions" :key="permission.bit" class="check">
            <input type="checkbox" :checked="!!(form.capabilities & permission.bit)" :disabled="busy || !selectionReady || permission.bit === cap.view" @change="toggle(permission.bit, ($event.target as HTMLInputElement).checked)">{{ permission.name }}{{ supported & permission.bit ? '' : '（暂不可用）' }}
          </label>
        </fieldset>
        <small v-if="configured & ~supported" class="muted">主机恢复支持后，保留的权限会重新生效。取消勾选并保存会移除该权限。</small>
      </template>
      <ImpactPreview v-if="active && selectedGrant && !stale && selectionReady &&
        (form.capabilities !== selectedGrant.capabilities || form.expiry !== expiryInput(selectedGrant.expires_at))"
        kind="grant" :target="selectedGrant.id" :request="request">
        更改操作权限或到期时间都会结束此账号在这台电脑上的远控会话。重新连接后使用新授权。
      </ImpactPreview>
      <div class="form-columns"><label>到期时间（可留空）<input v-model="form.expiry" type="datetime-local" :disabled="busy || !selectionReady"><small class="muted">按当前浏览器时区填写，留空表示不设到期时间。</small></label><div class="actions"><button class="primary" :disabled="busy || loading || !selectionReady || stale || !form.user_id || !selectedHost || !(selectedHost.capabilities & cap.view)">{{ busy ? '处理中…' : '保存桌面授权' }}</button></div></div>
    </form>
    <div class="access-list">
      <div v-for="grant in page.grants" :key="grant.id" class="access-row">
        <div><strong>{{ page.users[grant.user_id] || grant.user_id }}</strong><small>访问 {{ selectedHost?.name || grant.host_id }}</small></div>
        <div>
          <span>{{ permissionLabel(grant.capabilities) }}</span>
          <small>{{ grant.active ? (expiryInput(grant.expires_at) ? '到期 ' + expiryInput(grant.expires_at).replace('T', ' ') : '不设到期时间') : '授权已到期' }}</small>
        </div>
        <div class="actions">
          <button class="secondary" :disabled="busy" @click="editGrant(grant)">修改</button>
          <ConfirmRemoval :key="grant.edit_token" kind="grant" :name="page.users[grant.user_id] || grant.user_id"
            :target="grant.id" :request="request" :busy="busy" @confirm="revoke(grant)" />
        </div>
      </div>
      <p v-if="hostId && !loading && !page.grants.length" class="empty">尚未授予桌面访问权限。</p>
    </div>
    <ListPager :after="after" :next="page.next_after" :busy="busy || loading" @navigate="refresh" />
  </section>
</template>
