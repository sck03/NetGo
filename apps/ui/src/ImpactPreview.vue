<script setup lang="ts">
import { ref, watch } from 'vue'
import { adminAPI, type ImpactKind } from '../../../packages/ui/admin-api'
import type { AdminRequest } from '../../../packages/ui/contracts'
import type { PolicyImpact } from '../../../packages/ui/models.generated'

const props = defineProps<{ request: AdminRequest; kind: ImpactKind; target: string; removing?: boolean }>()
const impact = ref<PolicyImpact>(), unavailable = ref(false), revision = ref(0)
const api = adminAPI((...args) => props.request(...args))
watch([() => props.kind, () => props.target, revision], async ([kind, id], _, cleanup) => {
  const controller = new AbortController()
  cleanup(() => controller.abort())
  impact.value = undefined
  unavailable.value = false
  try {
    const snapshot = await api.impact(kind, id, controller.signal)
    if (!controller.signal.aborted) impact.value = snapshot
  } catch {
    if (!controller.signal.aborted) unavailable.value = true
  }
}, { immediate: true })
</script>
<template>
  <div class="alert warning impact" role="status">
    <strong>{{ removing ? '操作不可撤销' : '保存会中断相关连接' }}</strong>
    <p><slot /></p>
    <div v-if="impact" class="impact-counts">
      <span v-if="kind === 'resource'">{{ impact.accounts }} 个已授权账号</span>
      <span v-if="kind !== 'grant'">{{ impact.leases }} 条有效网络连接</span>
      <span>{{ impact.sessions }} 个远控会话（含等待确认）</span>
      <small>截至 {{ new Date(impact.at).toLocaleTimeString() }}</small>
    </div>
    <p v-else>{{ unavailable ? '暂时无法获取影响范围，请核对后再操作。' : '正在统计当前连接…' }}</p>
    <button v-if="impact || unavailable" type="button" class="secondary" @click="revision++">重新统计</button>
  </div>
</template>
