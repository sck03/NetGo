<script setup lang="ts">
import type { AuditPage, RuntimeReport } from '../../../packages/ui/models.generated'
import DiagnosticMetrics from './DiagnosticMetrics.vue'

defineProps<{ report?: RuntimeReport; audit: AuditPage; before: number; busy: boolean }>()
defineEmits<{ download: []; navigate: [before: number] }>()
const labels: Record<string, string> = { storage: '数据库', gateway: '网关', ok: '正常', unavailable: '未就绪' }
const checks = { name: '检查', status: '状态', detail: '说明' }
const events = { at: '时间', actor: '操作者', action: '操作', object: '对象' }
</script>

<template>
  <section class="card">
    <h3>运行诊断</h3>
    <p>最近检查：{{ report?.sampled_at && !report.sampled_at.startsWith('0001-') ? new Date(report.sampled_at).toLocaleString() : '等待采样' }}</p>
    <DiagnosticMetrics v-if="report" :report="report" />
    <p v-if="report?.generated_at" class="muted">报告生成于 {{ new Date(report.generated_at).toLocaleString() }} · 配置版本 {{ report.config_revision }}</p>
    <table aria-label="运行诊断">
      <thead><tr><th v-for="label in checks" :key="label" scope="col">{{ label }}</th></tr></thead>
      <tbody>
        <tr v-for="check in report?.checks" :key="check.name">
          <td :data-label="checks.name">{{ labels[check.name] ?? check.name }}</td>
          <td :data-label="checks.status"><span class="status-pill" :class="check.status === 'ok' ? 'ready' : 'busy'">{{ labels[check.status] ?? check.status }}</span></td>
          <td :data-label="checks.detail">{{ check.detail || '—' }}</td>
        </tr>
      </tbody>
    </table>
    <button class="secondary" :disabled="busy" @click="$emit('download')">导出脱敏诊断</button>
  </section>
  <section class="card">
    <h3>管理审计</h3>
    <table aria-label="管理审计">
      <thead><tr><th v-for="label in events" :key="label" scope="col">{{ label }}</th></tr></thead>
      <tbody>
        <tr v-for="event in audit.events" :key="event.sequence">
          <td :data-label="events.at">{{ new Date(event.at).toLocaleString() }}</td>
          <td :data-label="events.actor">{{ event.actor || '系统' }}</td>
          <td :data-label="events.action">{{ event.action }}</td>
          <td :data-label="events.object">{{ event.object }}</td>
        </tr>
      </tbody>
    </table>
    <div class="actions">
      <button class="secondary" :disabled="busy || !before" @click="$emit('navigate', 0)">最新记录</button>
      <button class="secondary" :disabled="busy || !audit.next_before" @click="$emit('navigate', audit.next_before)">更早记录</button>
    </div>
  </section>
</template>

<style scoped>
table { width: 100%; table-layout: fixed; text-align: left; font-size: 12px; border-collapse: collapse; }
th { font-weight: 500; color: #617881; padding: 12px 8px; }
td { padding: 14px 8px; vertical-align: top; line-height: 1.6; }
tbody tr { border-top: 1px solid #edf1f3; }
@media (max-width: 480px) {
  thead { position: absolute; width: 1px; height: 1px; clip-path: inset(50%); overflow: hidden; }
  tbody tr { display: grid; gap: 4px; padding: 12px 0; }
  td { display: grid; grid-template-columns: 4em minmax(0, 1fr); padding: 0; }
  td::before { content: attr(data-label) / ''; color: #617881; }
}
</style>
