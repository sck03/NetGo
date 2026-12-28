<script setup lang="ts">
import { groups, sections, type Page } from './navigation'
const page = defineModel<Page>({ required: true })
defineProps<{ version: string }>()
</script>
<template>
  <aside>
    <div class="brand"><img src="../../../assets/netgo.svg" alt="" width="36" height="36">NetGo</div>
    <nav aria-label="站点管理">
      <div v-for="group in groups" :key="group.title" class="nav-group">
        <small v-if="group.title">{{ group.title }}</small>
        <button v-for="id in group.pages" :key="id" type="button"
          :aria-current="page === id ? 'page' : undefined" @click="page = id">
          <svg viewBox="0 0 24 24" width="18" height="18" aria-hidden="true"><path :d="sections[id].icon" /></svg>
          {{ sections[id].label }}
        </button>
      </div>
    </nav>
    <small v-if="version" class="aside-bottom">NetGo {{ version }}</small>
  </aside>
</template>
