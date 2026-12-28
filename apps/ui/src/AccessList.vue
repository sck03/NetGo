<script setup lang="ts">
import { computed, ref, watch } from 'vue'
import type { AdminDeviceRow, AdminSessionRow } from '../../../packages/ui/models.generated'
import ListPager from './ListPager.vue'

type Row = AdminSessionRow | AdminDeviceRow
const props = defineProps<{
  kind: 'devices' | 'sessions'
  rows: Row[]
  after: string
  next: string
  loaded: boolean
  error: string
  busy: boolean
}>()
const emit = defineEmits<{ navigate: [after: string]; revoke: [ids: string[]] }>()
const devices = computed(() => props.kind === 'devices')
const title = computed(() => devices.value ? '已登记设备' : '有效网络会话')
const operation = computed(() => devices.value ? '移除登记' : '断开会话')
const search = ref('')
const selected = ref<string[]>([])
const deviceId = (row: Row) => 'device_id' in row ? row.device_id : row.id
const visible = computed(() => {
  const text = search.value.trim().toLocaleLowerCase()
  return props.rows.filter(row => [row.owner, deviceId(row), row.ip].some(value => value.toLocaleLowerCase().includes(text)))
})
const ids = computed(() => new Set(visible.value.map(row => row.id)))
watch(ids, current => { selected.value = selected.value.filter(id => current.has(id)) })
watch(() => props.after, () => { selected.value = [] })

function confirmRevoke(rows: Row[]) {
  const current = rows.filter(row => ids.value.has(row.id))
  if (props.busy || !current.length) return
  const owner = current.length === 1 ? current[0].owner + ' 的' : '所选的'
  const message = devices.value
    ? `移除${owner} ${current.length} 台设备登记？关联网络和远程会话将断开，再次使用时需要重新登录。`
    : `断开${owner} ${current.length} 个网络会话？设备登记将保留。`
  if (window.confirm(message)) emit('revoke', current.map(row => row.id))
}
</script>

<template>
  <section class="card" :aria-label="title">
    <div class="panel-heading">
      <h3>{{ title }}</h3>
      <small>本页 {{ visible.length }} / {{ rows.length }} {{ devices ? '台 · 不含管理台登录' : '条' }}</small>
    </div>
    <p v-if="error" class="alert error" role="alert">
      {{ error }}{{ loaded ? '，正在显示上次读取的结果。' : '' }}
      <button class="secondary" :disabled="busy" @click="emit('navigate', after)">重试</button>
    </p>
    <p v-else-if="!loaded" class="muted" role="status">正在加载列表…</p>
    <template v-if="loaded">
      <div class="filter-bar">
        <label class="search-field">筛选本页<input v-model="search" type="search" placeholder="账号、设备或 IP" :disabled="busy"></label>
        <button class="secondary" :disabled="!visible.length || busy"
          @click="selected = selected.length === visible.length ? [] : [...ids]">
          {{ selected.length && selected.length === visible.length ? '取消全选' : '全选匹配项' }}
        </button>
        <button class="secondary danger" :disabled="!selected.length || busy"
          @click="confirmRevoke(visible.filter(row => selected.includes(row.id)))">{{ operation }} ({{ selected.length }})</button>
      </div>
      <div v-for="row in visible" :key="row.id" class="access-row">
        <label class="check">
          <input v-model="selected" type="checkbox" :value="row.id" :disabled="busy">
          <span><strong>{{ row.owner }}</strong><small>{{ deviceId(row) }}</small></span>
        </label>
        <div>
          <code>{{ row.ip || '待连接' }}</code>
          <small v-if="'expires_at' in row">到期 {{ new Date(row.expires_at).toLocaleString() }}</small>
          <small v-else>登记 {{ new Date(row.created_at).toLocaleString() }}</small>
        </div>
        <button class="secondary danger" :disabled="busy" @click="confirmRevoke([row])">{{ operation }}</button>
      </div>
      <div v-if="!visible.length" class="empty">
        {{ search ? '本页没有匹配项，请调整筛选条件。' : after ? '本页已空，请返回第一页。' : '当前没有' + title + '。' }}
      </div>
      <ListPager :after="after" :next="next" :busy="busy" @navigate="emit('navigate', $event)" />
    </template>
  </section>
</template>
<style scoped>
.check { margin: 0; }
</style>
