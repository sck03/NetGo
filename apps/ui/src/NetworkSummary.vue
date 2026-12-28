<script setup lang="ts">
import type { Access } from '../../../packages/ui/models.generated'
defineProps<{ network: Access }>()
</script>

<template>
  <section class="network-summary" aria-label="服务器网络配置">
    <article class="card">
      <div class="panel-heading"><h3>{{ network.site_name }}</h3><span class="status-pill">站点配置</span></div>
      <dl>
        <dt>服务地址</dt><dd>{{ network.origin }}</dd>
        <dt>虚拟网段</dt><dd>{{ network.overlay_cidr }}</dd>
        <dt>站点网关</dt><dd>{{ network.gateway_ip }}</dd>
      </dl>
      <details>
        <summary>中继节点 · {{ network.relay_addresses.length }}</summary>
        <ul v-if="network.relay_addresses.length">
          <li v-for="address in network.relay_addresses" :key="address"><code>{{ address }}</code></li>
        </ul>
        <p v-else>站点尚未配置中继。</p>
        <small>这里显示已配置的地址。实时连接路径与延迟可在客户端的网络页查看。</small>
      </details>
    </article>
    <article class="card">
      <div class="panel-heading"><h3>局域网路由</h3><span class="status-pill ready">按资源授权</span></div>
      <p>设备地址需在以下网段内。只访问一台设备时填写它的 IP。</p>
      <div class="capability-tags"><code v-for="cidr in network.local_cidrs" :key="cidr">{{ cidr }}</code></div>
      <small>连接网卡 {{ network.lan_interface }} · 网段由服务器配置管理</small>
    </article>
    <article class="card">
      <div class="panel-heading"><h3>互联网出口</h3><span class="status-pill" :class="network.internet_enabled ? 'ready' : 'disabled'">{{ network.internet_enabled ? '已配置' : '未配置' }}</span></div>
      <template v-if="network.internet_enabled">
        <dl>
          <dt>旁路网关</dt><dd>{{ network.gateway }}</dd>
          <dt>DNS</dt><dd>{{ network.dns.join('、') }}</dd>
          <dt v-if="network.fake_ip_cidr">Fake-IP 网段</dt><dd v-if="network.fake_ip_cidr">{{ network.fake_ip_cidr }}</dd>
        </dl>
        <small>在服务器执行 <code>ng doctor</code> 查看配置诊断。</small>
      </template>
      <p v-else>在服务器上使用 <code>ng bypass</code> 配置旁路网关和 DNS，再添加并授权互联网资源。</p>
    </article>
  </section>
</template>
