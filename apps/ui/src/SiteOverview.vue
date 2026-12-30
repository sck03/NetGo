<script setup lang="ts">
import { computed } from 'vue'
import type { Destination } from './navigation'
import type { AdminState } from '../../../packages/ui/contracts'
import { requestError } from '../../../packages/ui/errors'
import { policyApplied } from '../../../packages/ui/policy'
import { authFailures, residentMemory } from '../../../packages/ui/metrics'

const props = defineProps<{ state: AdminState; busy: boolean }>()
defineEmits<{ navigate: [destination: Destination]; reconcile: []; exportSite: []; refresh: [] }>()
const counters = [
  ['vpn_leases', '有效网络会话', 'sessions'],
  ['devices', '已登记设备', 'devices'],
  ['remote_sessions', '已激活远控', 'live'],
  ['users', '站点账号', 'users'],
] as const
const healthy = computed(() => props.state.runtime?.status === 'healthy')
const applied = computed(() => policyApplied(props.state))
</script>

<template>
  <section class="card overview-head" aria-label="站点状态">
    <div>
      <div class="site-health">
        <span class="status-pill" :class="healthy ? 'ready' : 'busy'">{{ healthy ? '服务正常' : '需要检查' }}</span>
        <small v-if="state.runtime">更新于 {{ new Date(state.runtime.generated_at).toLocaleTimeString() }}</small>
      </div>
      <h2>{{ state.runtime?.site_id }}</h2>
      <small v-if="state.runtime">NetGo {{ state.runtime.version }} · 站点配置版本 {{ state.runtime.config_revision }}</small>
    </div>
    <div class="actions">
      <button class="secondary" :disabled="busy" @click="$emit('refresh')">刷新</button>
      <button class="primary" :disabled="busy" @click="$emit('exportSite')">导出站点配置</button>
    </div>
  </section>
  <div class="stats overview-stats">
    <button v-for="[key, label, destination] in counters" :key="key" class="card metric" @click="$emit('navigate', destination)">
      <span>{{ label }} <b aria-hidden="true">↗</b></span>
      <strong>{{ state.counts?.[key] ?? '—' }}</strong>
    </button>
  </div>
  <div class="health">
    <section class="card">
      <div class="panel-heading">
        <h3>网关策略</h3>
        <span class="status-pill" :class="applied ? 'ready' : 'busy'">{{ state.gateway_recovering ? '恢复中' : applied ? '已生效' : '待同步' }}</span>
      </div>
      <div class="revisions" aria-label="策略版本">
        <div><small>目标版本</small><strong>{{ state.revision ?? '—' }}</strong></div>
        <span aria-hidden="true">→</span>
        <div><small>网关实际版本</small><strong>{{ state.observed_revision ?? '未获取' }}</strong></div>
      </div>
      <p v-if="state.last_error" class="alert warning" role="status">{{ requestError(state.last_error) }}</p>
      <p v-else-if="!applied">正在等待网关确认。访问权限以网关实际应用的版本为准。</p>
      <p v-else>已同步访问规则。站点共配置 {{ state.counts?.resources ?? '—' }} 项网络资源。</p>
      <div class="actions">
        <button v-if="!applied && !state.gateway_recovering" class="primary" :disabled="busy" @click="$emit('reconcile')">重新同步</button>
        <button class="secondary" @click="$emit('navigate', 'resources')">管理资源</button>
        <button class="secondary" @click="$emit('navigate', 'users')">账号授权</button>
      </div>
    </section>
    <section class="card">
      <div class="panel-heading"><h3>运行诊断</h3><small v-if="state.runtime">采样于 {{ new Date(state.runtime.sampled_at).toLocaleTimeString() }}</small></div>
      <dl v-if="state.runtime" class="runtime-stats">
        <dt>进程驻留内存</dt><dd>{{ residentMemory(state.runtime.host_resources.process_rss_bytes) }}</dd>
        <dt>进行中的请求</dt><dd>{{ state.runtime.active_requests }}</dd>
        <dt>累计请求 / 错误</dt><dd>{{ state.runtime.requests }} / {{ state.runtime.request_errors }}</dd>
        <dt>近一分钟认证失败</dt><dd>{{ authFailures(state.runtime.authentication_failures_last_minute) }}</dd>
      </dl>
      <p v-for="alert in state.runtime?.alerts" :key="alert.code" class="alert" :class="{ error: alert.severity === 'critical' }">
        {{ requestError(alert.message) }}
      </p>
      <button class="secondary" @click="$emit('navigate', 'diagnostics')">查看诊断与审计</button>
    </section>
  </div>
</template>

<style scoped>
.site-health, .revisions { display: flex; gap: 12px; align-items: center; flex-wrap: wrap; }
.revisions { justify-content: space-between; background: var(--bg); width: 100%; padding: 16px; border-radius: 8px; }
.revisions strong { display: block; font-size: 1.5rem; font-variant-numeric: tabular-nums; }
.revisions span { color: var(--muted); }
.runtime-stats { margin-top: 0; grid-template-columns: 1fr auto; gap: 8px; }
.runtime-stats dd { text-align: right; font-variant-numeric: tabular-nums; }
</style>
