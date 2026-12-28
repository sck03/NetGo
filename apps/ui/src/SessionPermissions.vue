<script setup lang="ts">
import type { LiveSession, HistorySession } from '../../../packages/ui/models.generated'
import { sessionPermissions } from '../../../packages/ui/remote'

defineProps<{ session: LiveSession | HistorySession }>()
</script>
<template>
  <dl class="session-permissions">
    <template v-for="[label, value] in sessionPermissions(session)" :key="label">
      <dt>{{ label }}</dt><dd>{{ value }}</dd>
    </template>
  </dl>
</template>

<style scoped>
.session-permissions { margin: 0; gap: 6px 12px; grid-template-columns: max-content minmax(0, 1fr); }
dd:last-child { font-weight: 600; }
</style>
