<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref, watch } from 'vue'
import { useChoicePage } from './useChoicePage'
import { adminAPI } from '../../../packages/ui/admin-api'
import type { ResourceChoices } from '../../../packages/ui/models.generated'
import type { AdminRequest } from '../../../packages/ui/contracts'
import ListPager from './ListPager.vue'
const props = defineProps<{ modelValue: string[]; resources: { id: string; name: string; cidr?: string }[]; disabled: boolean; request: AdminRequest }>()
const emit = defineEmits<{ 'update:modelValue': [value: string[]] }>()
const api = adminAPI((...args) => props.request(...args))
const { search, after, page, busy, error, load, cancel } = useChoicePage<ResourceChoices>({ resources: [], next_after: '' }, api.resourceChoices)
const labels = ref<Record<string, string>>({})
watch([() => props.resources, () => props.modelValue, () => page.value.resources], () => {
  const known = { ...labels.value, ...Object.fromEntries([...props.resources, ...page.value.resources].map(r => [r.id, r.cidr ? r.name + ' · ' + r.cidr : r.name])) }
  labels.value = Object.fromEntries(props.modelValue.map(id => [id, known[id] || id]))
}, { immediate: true })
const selected = computed(() => new Set(props.modelValue))
const offPage = computed(() => {
  const visible = new Set(page.value.resources.map(r => r.id))
  return props.modelValue.filter(id => !visible.has(id))
})
const expanded = ref(false)
const previewSize = 8
function toggle(id: string, checked: boolean) {
  if (selected.value.has(id) === checked) return
  emit('update:modelValue', checked ? [...props.modelValue, id] : props.modelValue.filter(value => value !== id))
}
onMounted(() => { void load() })
onUnmounted(cancel)
</script>
<template>
  <fieldset class="permission-list">
    <legend>允许访问的资源 · 已选 {{ modelValue.length }} 项</legend>
    <label>查找资源<input v-model="search" type="search" maxlength="128" :disabled="disabled" placeholder="资源名称或 IP 地址" @keydown.enter.prevent></label>
    <button v-if="offPage.length > previewSize" type="button" class="secondary" :aria-expanded="expanded" @click="expanded = !expanded">{{ expanded ? '收起其他页已选资源' : '查看其他页已选资源（' + offPage.length + '）' }}</button>
    <label v-for="id in expanded || offPage.length <= previewSize ? offPage : []" :key="id" class="check"><input type="checkbox" checked :disabled="disabled" @change="toggle(id, false)">{{ labels[id] }} <small class="muted">已选择</small></label>
    <label v-for="resource in page.resources" :key="resource.id" class="check"><input type="checkbox" :checked="selected.has(resource.id)" :disabled="disabled" @change="toggle(resource.id, ($event.target as HTMLInputElement).checked)">{{ resource.name }} <small class="muted">{{ resource.cidr }}{{ resource.enabled ? '' : ' · 已停用' }}</small></label>
    <p v-if="!busy && !error && !page.resources.length" class="muted">{{ search ? '没有匹配的资源。' : '尚未添加资源，请先到“局域网资源”添加。' }}</p>
    <p v-if="error" class="alert error" role="alert">{{ error }} <button type="button" class="secondary" :disabled="busy || disabled" @click="load(after)">重试</button></p>
    <ListPager :after="after" :next="page.next_after" :busy="disabled || busy" @navigate="load" />
    <p class="muted">翻页和搜索保留已选资源。仅使用远程桌面时可以不选，桌面权限在“远程桌面”中单独授予。</p>
  </fieldset>
</template>
