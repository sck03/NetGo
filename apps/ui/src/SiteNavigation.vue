<script setup lang="ts">
const page = defineModel<string>({ required: true })
defineProps<{ version: string }>()
const sections = [
  ['overview', '站点概览', 'M3 3h7v10H3z M14 3h7v6h-7z M3 17h7v4H3z M14 13h7v8h-7z'],
  ['users', '账号与权限', 'M15 21v-2a4 4 0 0 0-4-4H7a4 4 0 0 0-4 4v2 M13 7a4 4 0 1 1-8 0 4 4 0 1 1 8 0 M17 4a4 4 0 0 1 0 7 M18 15q3 1 3 5'],
  ['resources', '局域网资源', 'M9 3h6v6H9z M3 16h6v5H3z M15 16h6v5h-6z M12 9v4 M6 16v-3h12v3'],
  ['sessions', '设备与会话', 'M9 17H3V4h15v4 M5 21h4 M13 11h8v10h-8z M17 18h.1'],
  ['remote', '远程桌面', 'M2 4h20v13H2z M12 17v4 M7 21h10 M8 13l4-5 4 5'],
  ['diagnostics', '诊断与审计', 'M2 12h5l3-9 4 18 3-9h5'],
]
</script>
<template>
  <aside>
    <div class="brand"><img src="../../../assets/netgo.svg" alt="" width="36" height="36">NetGo</div>
    <nav aria-label="站点管理">
      <button v-for="[id, label, icon] in sections" :key="id" type="button"
        :aria-current="page === id ? 'page' : undefined" @click="page = id">
        <svg viewBox="0 0 24 24" width="18" height="18" aria-hidden="true"><path :d="icon" /></svg>
        {{ label }}
      </button>
    </nav>
    <small v-if="version" class="aside-bottom">NetGo {{ version }}</small>
  </aside>
</template>
