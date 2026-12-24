<script setup lang="ts">
import { computed, ref } from 'vue'
import { submitDraft } from '../../../packages/ui/editor'
import { resourcePayload, resourcePresets, validateResourceNetwork, type NetworkAccess, type Resource, type ResourceForm } from '../../../packages/ui/resources'
const props = defineProps<{ resources: Resource[]; network: NetworkAccess; busy: boolean; save: (resource: Resource) => Promise<boolean>; remove: (resource: Resource) => Promise<boolean> }>()
const form = ref<ResourceForm | null>(null), preset = ref('web'), error = ref(''), editing = ref(false)
const search = ref('')
const latest = computed(() => props.resources.find(r => r.id === form.value?.id))
const missing = computed(() => !!form.value && editing.value && !latest.value)
const stale = computed(() => !!latest.value && (!editing.value || latest.value.edit_token !== form.value?.edit_token))
const groups = computed(() => {
  const text = search.value.trim().toLocaleLowerCase()
  const resources = props.resources.filter(r => (r.name + ' ' + r.cidr + ' ' + r.protocol + ' ' + r.ports.join(' ')).toLocaleLowerCase().includes(text))
  return [
    { id: 'lan', title: '局域网设备与服务', hint: '只开放所选设备和端口，适合 NAS、办公系统、SSH 或 RDP。', resources: resources.filter(r => r.protocol !== 'internet') },
    { id: 'internet', title: '通过旁路由访问互联网', hint: '单独授权后，用户还需在客户端主动开启互联网模式。', resources: resources.filter(r => r.protocol === 'internet') },
  ]
})
const address = (resource: Resource) => resource.protocol === 'internet' ? '旁路由互联网出口' : resource.cidr.replace(/\/32$/, '')
function add() {
  editing.value = false; error.value = ''; preset.value = 'web'
  form.value = { id: 'resource-' + crypto.randomUUID(), name: '', cidr: '', protocol: 'tcp', ports: '443', enabled: true, edit_token: '' }
}
function edit(resource: Resource) {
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
  if (!window.confirm('删除资源“' + resource.name + '”？相关访问权限和连接将被撤销。')) return
  if (await props.remove(resource) && form.value?.id === resource.id) form.value = null
}
</script>
<template>
  <section class="network-summary" aria-label="服务器网络配置">
    <article class="card"><div class="panel-heading"><h3>局域网访问</h3><span class="status-pill ready">按资源授权</span></div><p>设备地址需在以下网段内；只访问一台设备时填写它的 IP。</p><div class="capability-tags"><code v-for="cidr in network.local_cidrs" :key="cidr">{{ cidr }}</code></div><small class="muted">服务器网卡：{{ network.lan_interface }} · 网段在服务器菜单中设置</small></article>
    <article class="card"><div class="panel-heading"><h3>旁路由互联网出口</h3><span class="status-pill" :class="network.internet_enabled ? 'ready' : 'disabled'">{{ network.internet_enabled ? '已配置' : '未配置' }}</span></div><template v-if="network.internet_enabled"><p>网关 <code>{{ network.gateway }}</code> · {{ network.fake_ip_cidr ? 'Fake-IP DNS' : '普通 DNS' }}</p><small class="muted">DNS：{{ network.dns.join('、') }}。配置不代表连通检测通过，可在服务器运行 ng check-network。</small></template><p v-else>在服务器菜单“高级网络与证书设置 → 互联网出口”配置后，再添加并授权互联网资源。</p></article>
  </section>
  <section class="card">
    <div class="panel-heading"><div><h3>允许访问哪些设备和服务</h3><p>选择常用服务并填写目标地址，再在“账号与权限”中授权给用户。</p></div><button class="primary" :disabled="busy" @click="add">添加资源</button></div>
    <p class="muted">NetGo 自带的屏幕控制请在“远程桌面”中设置；这里的 RDP 指设备上已有的 Windows RDP 服务。</p>
    <div v-if="resources.length" class="filter-bar"><label class="search-field">查找本页资源<input v-model="search" type="search" placeholder="名称、IP、协议或端口"></label><span class="muted">本页 {{ resources.length }} 项</span></div>
    <section v-for="group in groups" :key="group.id" class="resource-group">
      <div class="group-heading"><h4>{{ group.title }}</h4><span class="status-pill">{{ group.resources.length }} 项</span></div><p>{{ group.hint }}</p>
      <div v-for="resource in group.resources" :key="resource.id" class="access-row">
        <div><strong>{{ resource.name }}</strong><small><code>{{ address(resource) }}</code></small></div>
        <div><span class="status-pill" :class="resource.enabled ? 'ready' : 'disabled'">{{ resource.enabled ? '已启用' : '已停用' }}</span><small v-if="resource.protocol !== 'internet'">{{ resource.protocol.toUpperCase() }} {{ resource.ports.join(', ') }}</small></div>
        <div class="actions"><button class="secondary" :disabled="busy" @click="edit(resource)">修改</button><button class="secondary danger-text" :disabled="busy" @click="remove(resource)">删除</button></div>
      </div>
      <div v-if="!group.resources.length && resources.length" class="empty">{{ search ? '没有匹配的资源' : '尚未添加此类资源' }}</div>
    </section>
    <div v-if="!resources.length" class="empty">尚未开放资源。添加资源后，只向指定账号授权。</div>
  </section>
  <section v-if="form" class="card">
    <h3>{{ editing ? '修改资源' : '添加资源' }}</h3>
    <p v-if="error" class="alert error" role="alert">{{ error }}</p>
    <form @submit.prevent="save">
      <fieldset class="editor-fields resource-form" :disabled="busy">
      <label>资源名称<input v-model="form.name" required placeholder="例如：办公室文件服务器"></label>
      <label>服务类型<select v-model="preset" @change="applyPreset"><option v-for="item in resourcePresets" :key="item.id" :value="item.id">{{ item.name }}</option><option value="custom">自定义协议和端口</option></select></label>
      <label v-if="form.protocol !== 'internet'">设备 IP 或网段<input v-model="form.cidr" required placeholder="例如：192.168.18.20"><small class="muted">可用范围：{{ network.local_cidrs.join('、') }}</small></label>
      <p v-else class="muted">需要先在服务器菜单“高级网络与证书设置 → 互联网出口”配置旁路由，再向账号授权。</p>
      <template v-if="preset === 'custom'"><label>协议<select v-model="form.protocol"><option value="tcp">TCP</option><option value="udp">UDP</option><option value="icmp">ICMP</option></select></label><label v-if="['tcp', 'udp'].includes(form.protocol)">端口<input v-model="form.ports" required placeholder="例如：8080,8443"></label></template>
      <p v-else-if="form.ports" class="muted">将开放 {{ form.protocol.toUpperCase() }} {{ form.ports }}。需要其他端口时选择自定义。</p>
      <label class="check"><input v-model="form.enabled" type="checkbox">启用此资源</label>
      <p v-if="missing" class="muted" role="status">资源不在本页，草稿已保留。请返回资源所在页核对后保存。</p>
      <p v-else-if="stale && latest" class="alert" role="status">资源已发生变化，草稿已保留。请重新载入并核对最新设置。<button type="button" class="secondary" :disabled="busy" @click="edit(latest)">载入最新设置</button></p>
      <div class="actions"><button class="primary" :disabled="busy || missing || stale">保存资源</button><button type="button" class="secondary" :disabled="busy" @click="form = null">取消</button></div>
      </fieldset>
    </form>
    <details><summary>技术信息</summary><p>资源编号：{{ form.id }}（自动生成）</p></details>
  </section>
</template>
