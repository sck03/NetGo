<script setup lang="ts">
import { computed } from 'vue'
import type { RuntimeReport } from '../../../packages/ui/models.generated'

const props = defineProps<{ report: RuntimeReport }>()
const disk = computed(() => {
  const { database_disk_total_bytes: total, database_disk_available_bytes: free } = props.report.host_resources
  if (total === null || free === null || !(total > 0 && free >= 0 && free <= total)) return '暂无采样'
  return `可用 ${(free / 2 ** 30).toFixed(1)} GiB / ${(total / 2 ** 30).toFixed(1)} GiB（${(100 * free / total).toFixed(1)}%）`
})
const acceptance: Record<string,string> = { 'NOT-RUN': '未接入实测结果，请核对验收报告', PASS: '通过', FAIL: '未通过' }
</script>
<template>
  <dl>
    <dt>运行时间</dt><dd>{{ report.uptime_seconds }} 秒</dd>
    <dt>进程驻留内存</dt><dd>{{ Math.round(report.host_resources.process_rss_bytes / 2 ** 20) }} MiB</dd>
    <dt>进行中的请求</dt><dd>{{ report.active_requests }}</dd>
    <dt>累计请求 / 错误</dt><dd>{{ report.requests }} / {{ report.request_errors }}</dd>
    <dt>累计 CPU 时间</dt><dd>{{ report.host_resources.process_cpu_seconds === null ? '暂无采样' : report.host_resources.process_cpu_seconds.toFixed(1) + ' 秒' }}</dd>
    <dt>峰值驻留内存</dt><dd>{{ Math.round(report.host_resources.process_max_rss_bytes / 2 ** 20) }} MiB</dd>
    <dt>数据库所在磁盘</dt><dd>{{ disk }}</dd>
    <dt>近一分钟认证失败</dt><dd>{{ report.authentication_failures_last_minute }}</dd>
    <dt>实际网络验收</dt><dd>{{ acceptance[report.real_network_acceptance] || '未知' }}<small v-if="report.network_report_at" class="muted"> · 报告生成于 {{ new Date(report.network_report_at).toLocaleString() }}</small></dd>
  </dl>
</template>
