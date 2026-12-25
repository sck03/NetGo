<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref, watch } from 'vue'
import { useChoicePage } from './useChoicePage'
import { adminAPI } from '../../../packages/ui/admin-api'
import type { UserChoice, UserChoices, AdminRequest } from '../../../packages/ui/contracts'
import ListPager from './ListPager.vue'
const props = defineProps<{ modelValue: string; label?: string; disabled: boolean; request: AdminRequest }>()
const emit = defineEmits<{ 'update:modelValue': [value: string] }>()
const api = adminAPI((...args) => props.request(...args))
const { search, after, page, busy, error, load, cancel } = useChoicePage<UserChoices>({ users: [], next_after: '' }, api.userChoices)
const selectedOnPage = computed(() => page.value.users.some(user => user.id === props.modelValue))
const selectedUser = ref<UserChoice>()
const userLabel = (user: UserChoice) => (user.name && user.name !== user.alias ? user.name + ' · ' : '') + user.alias
const selectedLabel = computed(() => props.label || (selectedUser.value ? userLabel(selectedUser.value) : props.modelValue))
watch([() => props.modelValue, () => page.value.users], () => {
  selectedUser.value = page.value.users.find(user => user.id === props.modelValue) || (selectedUser.value?.id === props.modelValue ? selectedUser.value : undefined)
}, { immediate: true })
onMounted(() => { void load() })
onUnmounted(cancel)
</script>
<template>
  <div>
    <label>查找账号<input v-model="search" type="search" maxlength="128" :disabled="disabled" placeholder="用户名或显示名称" @keydown.enter.prevent></label>
    <label>账号<select :value="modelValue" :disabled="disabled || busy" required @change="emit('update:modelValue', ($event.target as HTMLSelectElement).value)">
      <option value="" disabled>选择可用账号</option>
      <option v-if="modelValue && !selectedOnPage" :value="modelValue">{{ selectedLabel }}</option>
      <option v-for="user in page.users" :key="user.id" :value="user.id">{{ userLabel(user) }}</option>
    </select></label>
    <small v-if="modelValue && search" class="muted" role="status">当前授权对象为 {{ selectedLabel }}，搜索不会改变选择。</small>
    <small v-else class="muted">仅列出启用且未到期的账号；已有授权仍保留原账号名称。</small>
    <p v-if="error" class="alert error" role="alert">{{ error }} <button type="button" class="secondary" :disabled="busy || disabled" @click="load(after)">重试</button></p>
    <ListPager :after="after" :next="page.next_after" :busy="disabled || busy" @navigate="load" />
  </div>
</template>
