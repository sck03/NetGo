<script setup lang="ts">
import { computed, ref } from 'vue'
import { requestError } from '../../../packages/ui/errors'
import type { AuditPage, RuntimeReport } from '../../../packages/ui/models.generated'
import DiagnosticMetrics from './DiagnosticMetrics.vue'

const props = defineProps<{ report?: RuntimeReport; audit: AuditPage; before: number; busy: boolean }>()
defineEmits<{ download: []; navigate: [before: number] }>()
const labels: Record<string, string> = { storage: '数据库', gateway: '网关', ok: '正常', unavailable: '未就绪' }
const checks = { name: '检查', status: '状态' }
const events = { at: '时间', actor: '操作者', action: '操作', object: '对象' }
const search = ref('')
const visibleEvents = computed(() => {
  const text = search.value.trim().toLocaleLowerCase()
  return props.audit.events.filter(event =>
    [event.actor || '系统', event.action, event.object].some(value => value.toLocaleLowerCase().includes(text)))
})
</script>

<template>
  <section class="card">
    <div class="panel-heading">
      <div><h3>服务状态</h3><p v-if="report">采样于 {{ new Date(report.sampled_at).toLocaleString() }} · 配置版本 {{ report.config_revision }}</p></div>
      <button class="secondary" :disabled="busy || !report" @click="$emit('download')">导出脱敏诊断</button>
    </div>
    <p v-for="alert in report?.alerts" :key="alert.code" class="alert" :class="{ error: alert.severity === 'critical' }" role="status">
      {{ requestError(alert.message) }} · {{ alert.code }}
    </p>
    <div class="health">
    <DiagnosticMetrics v-if="report" :report="report" />
    <table aria-label="运行诊断">
      <thead><tr><th v-for="label in checks" :key="label" scope="col">{{ label }}</th></tr></thead>
      <tbody>
        <tr v-for="check in report?.checks" :key="check.name">
          <td :data-label="checks.name">{{ labels[check.name] ?? check.name }}</td>
          <td :data-label="checks.status"><span class="status-pill" :class="check.status === 'ok' ? 'ready' : 'busy'">{{ labels[check.status] ?? check.status }}</span></td>
        </tr>
      </tbody>
    </table>
    </div>
  </section>
  <section class="card">
    <div class="panel-heading">
      <h3>操作日志</h3>
      <small>{{ before ? '历史记录 · 暂停自动更新' : '最新记录' }}</small>
    </div>
    <label>筛选本页日志<input v-model="search" type="search" placeholder="操作者、操作或对象"></label>
    <p v-if="!visibleEvents.length" class="empty">{{ search ? '没有符合条件的操作，请调整筛选条件。' : '本页没有操作记录。' }}</p>
    <table v-else aria-label="管理审计">
      <thead><tr><th v-for="label in events" :key="label" scope="col">{{ label }}</th></tr></thead>
      <tbody>
        <tr v-for="event in visibleEvents" :key="event.sequence">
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
table { width: 100%; table-layout: fixed; text-align: left; font-size: 13px; align-self: start; margin-bottom: 16px; border-collapse: collapse; }
th { font-weight: 500; color: var(--muted); padding: 12px 8px; }
td { padding: 14px 8px; vertical-align: top; line-height: 1.6; }
tbody tr { border-top: 1px solid var(--line); }
@media (max-width: 480px) {
  thead { position: absolute; width: 1px; height: 1px; clip-path: inset(50%); overflow: hidden; }
  tbody tr { display: grid; gap: 4px; padding: 12px 0; }
  td { display: grid; grid-template-columns: 4em minmax(0, 1fr); padding: 0; }
  td::before { content: attr(data-label) / ''; color: var(--muted); }
}
</style>
