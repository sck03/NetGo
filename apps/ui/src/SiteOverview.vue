<script setup lang="ts">
import { computed } from 'vue'
import type { Destination } from './navigation'
import type { AdminState } from '../../../packages/ui/contracts'
import { requestError } from '../../../packages/ui/errors'

const props = defineProps<{ state: AdminState; busy: boolean }>()
defineEmits<{ navigate: [destination: Destination]; reconcile: []; exportSite: []; refresh: [] }>()
const counters = [
  ['vpn_leases', '有效网络会话', 'sessions'],
  ['devices', '已登记设备', 'devices'],
  ['remote_sessions', '已激活远控', 'live'],
  ['users', '站点账号', 'users'],
] as const
const healthy = computed(() => props.state.runtime?.status === 'healthy')
const applied = computed(() => healthy.value && !props.state.gateway_recovering && !props.state.last_error && props.state.observed_revision === props.state.revision)
</script>

<template>
  <section class="card overview-head" aria-label="站点状态">
    <div>
      <span class="status-pill" :class="healthy ? 'ready' : 'busy'">{{ healthy ? '服务正常' : '需要检查' }}</span>
      <h2>{{ state.runtime?.site_id }}</h2>
      <small v-if="state.runtime">更新于 {{ new Date(state.runtime.generated_at).toLocaleTimeString() }} · 配置版本 {{ state.runtime.config_revision }}</small>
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
        <h3>访问策略</h3>
        <span class="status-pill" :class="applied ? 'ready' : 'busy'">{{ state.gateway_recovering ? '恢复中' : applied ? '已生效' : '待同步' }}</span>
      </div>
      <dl>
        <dt>局域网资源</dt><dd>{{ state.counts?.resources ?? '—' }}</dd>
        <dt>网关 / 目标版本</dt><dd>{{ state.observed_revision ?? '—' }} / {{ state.revision }}</dd>
      </dl>
      <p v-if="state.last_error" role="status">{{ requestError(state.last_error) }}</p>
      <p v-else>新账号默认无访问权限。修改权限会撤销相关会话，用户需重新连接。</p>
      <div class="actions">
        <button v-if="!applied && !state.gateway_recovering" class="primary" :disabled="busy" @click="$emit('reconcile')">重新同步</button>
        <button class="secondary" @click="$emit('navigate', 'resources')">管理资源</button>
        <button class="secondary" @click="$emit('navigate', 'users')">账号授权</button>
      </div>
    </section>
    <section class="card">
      <div class="panel-heading"><h3>服务检查</h3><small v-if="state.runtime">采样于 {{ new Date(state.runtime.sampled_at).toLocaleTimeString() }}</small></div>
      <dl>
        <dt>累计请求 / 错误</dt><dd>{{ state.runtime?.requests }} / {{ state.runtime?.request_errors }}</dd>
        <dt>近一分钟认证失败</dt><dd>{{ state.runtime?.authentication_failures_last_minute }}</dd>
      </dl>
      <p v-if="healthy">存储与网关检查已通过。外部网络可达性需在客户端确认。</p>
      <p v-for="alert in state.runtime?.alerts" :key="alert.code" class="alert" :class="{ error: alert.severity === 'critical' }">
        {{ requestError(alert.message) }}
      </p>
      <button class="secondary" @click="$emit('navigate', 'diagnostics')">查看诊断与审计</button>
    </section>
  </div>
</template>
