import { computed, ref, watch, type Ref } from 'vue'
import type { Page } from './navigation.ts'
import type { adminAPI } from '../../../packages/ui/admin-api.ts'
import { emptyState, type AdminState, type AuditPage } from '../../../packages/ui/contracts.ts'
import { LatestQuery } from '../../../packages/ui/query.ts'
import { visiblePoll } from '../../../packages/ui/poll.ts'

// Sessions and remote desktop own their queries and polling lifetimes.
export function useAdminPage(api: ReturnType<typeof adminAPI>, page: Ref<Page>, logged: Ref<boolean>, busy: Ref<boolean>) {
  const independentPage = computed(() => ['sessions', 'remote'].includes(page.value))
  const state = ref<AdminState>(emptyState())
  const readError = ref(''), readLoading = ref(false), pageReady = ref(false), serverVersion = ref('')
  const audit = ref<AuditPage>({ events: [], next_before: 0 }), auditBefore = ref(0), listAfter = ref('')
  const auditQuery = LatestQuery.page(auditBefore, api.audit, data => { audit.value = data })
  const stateQuery = LatestQuery.page<string, Partial<AdminState>>(listAfter, (cursor, signal) =>
    page.value === 'users' || page.value === 'resources'
      ? api.state(page.value, cursor, signal) : api.summary(signal), data => {
    state.value = { ...emptyState(), ...data }
    pageReady.value = true
    if (data.runtime) serverVersion.value = data.runtime.version
  })
  let revision = 0
  function invalidateReads() {
    ++revision
    stateQuery.invalidate()
    auditQuery.invalidate()
    readLoading.value = false
  }
  function resetPage() {
    invalidateReads()
    readError.value = ''
    pageReady.value = false
    state.value = emptyState()
    listAfter.value = ''
    audit.value = { events: [], next_before: 0 }
    auditBefore.value = 0
  }
  async function refresh(fresh = false, cursor?: string) {
    if (!logged.value || independentPage.value) return
    if (fresh) invalidateReads()
    const version = ++revision
    readLoading.value = true
    const reads = [stateQuery.run(cursor)]
    // Historic pages stay at the operator's cursor until explicit navigation.
    if (page.value === 'diagnostics' && !auditBefore.value) reads.push(auditQuery.run())
    const results = await Promise.allSettled(reads)
    if (version !== revision) return
    const failure = results.find(result => result.status === 'rejected')
    readError.value = failure ? (failure.reason instanceof Error ? failure.reason.message : String(failure.reason)) : ''
    readLoading.value = false
  }
  watch(page, () => { resetPage(); void refresh() })
  function startPolling() {
    const read = () => { if (!document.hidden && !busy.value) return refresh() }
    const delay = () => readError.value ? 30000 : page.value === 'overview' ? 10000 : page.value === 'diagnostics' ? 15000 : 30000
    return watch([logged, page], ([active], _, cleanup) => {
      if (!active || independentPage.value) return
      const stop = visiblePoll(read, delay)
      window.addEventListener('focus', read)
      cleanup(() => { stop(); window.removeEventListener('focus', read) })
    }, { immediate: true })
  }
  return {
    independentPage, state, readError, readLoading, pageReady, serverVersion, audit, auditBefore, listAfter,
    auditPage: (before = 0) => auditQuery.run(before),
    listPage: (after = '') => refresh(true, after),
    invalidateReads, refresh, resetPage, startPolling,
  }
}
