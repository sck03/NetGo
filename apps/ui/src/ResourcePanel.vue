<script setup lang="ts">
import ImpactPreview from './ImpactPreview.vue'
import ConfirmRemoval from './ConfirmRemoval.vue'
import NetworkSummary from './NetworkSummary.vue'
import { computed, ref, nextTick } from 'vue'
import { submitDraft } from '../../../packages/ui/editor'
import { resourceAccessChanged, resourcePayload, resourcePresets, validateResourceNetwork, type NetworkAccess, type Resource, type ResourceForm } from '../../../packages/ui/resources'
import type { AdminRequest } from '../../../packages/ui/contracts'
const props = defineProps<{ request: AdminRequest; resources: Resource[]; network: NetworkAccess; busy: boolean; save: (resource: Resource) => Promise<boolean>; remove: (resource: Resource) => Promise<boolean> }>()
const form = ref<ResourceForm | null>(null), preset = ref('web'), error = ref(''), editing = ref(false)
const editor = ref<HTMLElement>()
function focusEditor() { void nextTick(() => editor.value?.focus()) }
const latest = computed(() => props.resources.find(r => r.id === form.value?.id))
const missing = computed(() => !!form.value && editing.value && !latest.value)
const stale = computed(() => !!latest.value && (!editing.value || latest.value.edit_token !== form.value?.edit_token))
const groups = computed(() => {
  const resources = props.resources
  return [
    { id: 'lan', title: '局域网设备与服务', hint: '只开放所选设备和端口，适合 NAS、办公系统、SSH 或 RDP。', resources: resources.filter(r => r.protocol !== 'internet') },
    { id: 'internet', title: '通过旁路由访问互联网', hint: '单独授权后，用户还需在客户端主动开启互联网模式。', resources: resources.filter(r => r.protocol === 'internet') },
  ]
})
const address = (resource: Resource) => resource.protocol === 'internet' ? '旁路由互联网出口' : resource.cidr.replace(/\/32$/, '')
function add() {
  focusEditor()
  editing.value = false; error.value = ''; preset.value = 'web'
  form.value = { id: 'resource-' + crypto.randomUUID(), name: '', cidr: '', protocol: 'tcp', ports: '443', enabled: true, edit_token: '' }
}
function edit(resource: Resource) {
  focusEditor()
  editing.value = true; error.value = ''
  form.value = { ...resource, cidr: resource.cidr.endsWith('/32') ? resource.cidr.slice(0, -3) : resource.cidr, ports: resource.ports.join(',') }
  preset.value = resourcePresets.find(p => p.protocol === resource.protocol && p.ports === form.value!.ports)?.id || 'custom'
}
function applyPreset() {
  const selected = resourcePresets.find(p => p.id === preset.value)
  if (selected && form.value) { form.value.protocol = selected.protocol; form.value.ports = selected.ports }
  else if (form.value?.protocol === 'internet') { form.value.protocol = 'tcp'; form.value.ports = '' }
}
async function save() {
  if (props.busy || !form.value || missing.value || stale.value) return
  error.value = ''
  try {
    const saved = await submitDraft(() => form.value, snapshot => {
      const resource = resourcePayload(snapshot)
      validateResourceNetwork(resource, props.network)
      return props.save(resource)
    })
    if (saved) form.value = null
  } catch (e) { error.value = e instanceof Error ? e.message : String(e) }
}
async function remove(resource: Resource) {
  if (await props.remove(resource) && form.value?.id === resource.id) form.value = null
}
</script>
<template>
  <section class="card">
    <div class="panel-heading">
      <h3>网络资源</h3>
      <button class="primary" :disabled="busy" @click="add">添加资源</button>
    </div>
    <details class="route-details">
      <summary>网段、中继与出口配置</summary>
      <p>添加设备或服务后，在“账号与权限”里授权。</p>
      <NetworkSummary :network="network" />
      <p>NetGo 屏幕控制在“远程桌面”中授权。这里的 RDP 指设备上已有的 Windows 远程桌面服务。</p>
    </details>
    <section v-for="group in groups" :key="group.id" class="resource-group">
      <div class="group-heading"><h4>{{ group.title }}</h4><span class="status-pill">{{ group.resources.length }} 项</span></div>
      <p v-if="!group.resources.length">{{ group.hint }}</p>
      <div v-for="resource in group.resources" :key="resource.id" class="access-row">
        <div><strong>{{ resource.name }}</strong><small><code>{{ address(resource) }}</code></small></div>
        <div><span class="status-pill" :class="resource.enabled ? 'ready' : 'disabled'">{{ resource.enabled ? '已启用' : '已停用' }}</span><small v-if="resource.protocol !== 'internet'">{{ resource.protocol.toUpperCase() }} {{ resource.ports.join(', ') }}</small></div>
        <div class="actions">
          <button class="secondary" :disabled="busy" @click="edit(resource)">修改</button>
          <ConfirmRemoval :key="resource.edit_token" kind="resource" :name="resource.name" :target="resource.id"
            :request="request" :busy="busy" @confirm="remove(resource)" />
        </div>
      </div>
      <div v-if="!group.resources.length && resources.length" class="empty">本页没有此类资源</div>
    </section>
    <div v-if="!resources.length" class="empty">本页没有资源。请调整筛选条件或添加资源。</div>
  </section>
  <section v-if="form" class="card">
    <h3 ref="editor" tabindex="-1">{{ editing ? '修改资源' : '添加资源' }}</h3>
    <p v-if="error" class="alert error" role="alert">{{ error }}</p>
    <form @submit.prevent="save">
      <fieldset class="editor-fields resource-form" :disabled="busy">
      <label>资源名称<input v-model="form.name" required placeholder="例如：办公室文件服务器"></label>
      <label>服务类型<select v-model="preset" @change="applyPreset"><option v-for="item in resourcePresets" :key="item.id" :value="item.id">{{ item.name }}</option><option value="custom">自定义协议和端口</option></select></label>
      <label v-if="form.protocol !== 'internet'">设备 IP 或网段<input v-model="form.cidr" required placeholder="例如：192.168.18.20"><small class="muted">可用范围：{{ network.local_cidrs.join('、') }}</small></label>
      <p v-else class="muted">需要先在服务器使用 ng bypass 配置旁路由，再向账号授权。</p>
      <template v-if="preset === 'custom'"><label>协议<select v-model="form.protocol"><option value="tcp">TCP</option><option value="udp">UDP</option><option value="icmp">ICMP</option></select></label><label v-if="['tcp', 'udp'].includes(form.protocol)">端口<input v-model="form.ports" required placeholder="例如：8080,8443"></label></template>
      <p v-else-if="form.ports" class="muted">将开放 {{ form.protocol.toUpperCase() }} {{ form.ports }}。需要其他端口时选择自定义。</p>
      <label class="check"><input v-model="form.enabled" type="checkbox">启用此资源</label>
      <ImpactPreview v-if="latest && !stale && resourceAccessChanged(latest, form)"
        kind="resource" :target="form.id" :request="request">使用此资源的网络连接及其远控会话会结束。重新连接后使用新规则。</ImpactPreview>
      <p v-else-if="editing" class="muted">仅修改资源名称不影响已有连接。</p>
      <p v-if="missing" class="muted" role="status">资源不在本页，草稿已保留。请返回资源所在页核对后保存。</p>
      <p v-else-if="stale && latest" class="alert" role="status">资源已发生变化，草稿已保留。请重新载入并核对最新设置。<button type="button" class="secondary" :disabled="busy" @click="edit(latest)">载入最新设置</button></p>
      <div class="actions"><button class="primary" :disabled="busy || missing || stale">保存资源</button><button type="button" class="secondary" :disabled="busy" @click="form = null">取消</button></div>
      </fieldset>
    </form>
    <details><summary>技术信息</summary><p>资源编号：{{ form.id }}（自动生成）</p></details>
  </section>
</template>
