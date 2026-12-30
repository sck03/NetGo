<script setup lang="ts">
import { computed } from 'vue'
import type { RuntimeReport } from '../../../packages/ui/models.generated'
import { authFailures, residentMemory } from '../../../packages/ui/metrics'

const props = defineProps<{ report: RuntimeReport }>()
const disk = computed(() => {
  const { database_disk_total_bytes: total, database_disk_available_bytes: free } = props.report.host_resources
  if (total === null || free === null || !(total > 0 && free >= 0 && free <= total)) return '暂无采样'
  return `可用 ${(free / 2 ** 30).toFixed(1)} GiB / ${(total / 2 ** 30).toFixed(1)} GiB（${(100 * free / total).toFixed(1)}%）`
})
</script>
<template>
  <dl>
    <dt>运行时间</dt><dd>{{ report.uptime_seconds }} 秒</dd>
    <dt>进程驻留内存</dt><dd>{{ residentMemory(report.host_resources.process_rss_bytes) }}</dd>
    <dt>进行中的请求</dt><dd>{{ report.active_requests }}</dd>
    <dt>累计请求 / 错误</dt><dd>{{ report.requests }} / {{ report.request_errors }}</dd>
    <dt>累计 CPU 时间</dt><dd>{{ report.host_resources.process_cpu_seconds === null ? '暂无采样' : report.host_resources.process_cpu_seconds.toFixed(1) + ' 秒' }}</dd>
    <dt>驻留内存采样峰值</dt><dd>{{ residentMemory(report.host_resources.process_max_rss_bytes) }}</dd>
    <dt>数据库所在磁盘</dt><dd>{{ disk }}</dd>
    <dt>近一分钟认证失败</dt><dd>{{ authFailures(report.authentication_failures_last_minute) }}</dd>
  </dl>
</template>
