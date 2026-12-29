<script setup lang="ts">
const query = defineModel<string>('query', { required: true })
const status = defineModel<string>('status', { required: true })
defineProps<{ accounts: boolean; count: number; busy: boolean; loading: boolean; stale: boolean }>()
defineEmits<{ refresh: [] }>()
function clear() { query.value = ''; status.value = '' }
</script>

<template>
  <form class="filter-bar catalog-filter" role="search" @submit.prevent="$emit('refresh')">
    <label class="search-field">{{ accounts ? '搜索全部账号' : '搜索全部资源' }}
      <input v-model="query" type="search" :disabled="busy" maxlength="256"
        :placeholder="accounts ? '用户名、显示名称或邮箱' : '名称、IP、协议或端口'">
    </label>
    <label>状态
      <select v-model="status" :disabled="busy">
        <option value="">全部</option>
        <option v-if="accounts" value="active">正常</option>
        <option v-else value="enabled">已启用</option>
        <option value="disabled">已停用</option>
        <option v-if="accounts" value="expired">已到期</option>
      </select>
    </label>
    <div class="actions">
      <button v-if="query || status" type="button" class="secondary" :disabled="busy" @click="clear">清空筛选</button>
      <button class="secondary" :disabled="busy || loading">{{ loading ? '刷新中…' : '刷新' }}</button>
    </div>
    <small role="status">{{ stale ? '筛选尚未更新，保留上次结果' : '本页 ' + count + ' 项' }}</small>
  </form>
</template>
