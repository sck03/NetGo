import { computed, ref, watch, type Ref } from 'vue'
import type { Page } from './navigation.ts'
import type { adminAPI } from '../../../packages/ui/admin-api.ts'
import { emptyState, type AdminState, type AuditPage } from '../../../packages/ui/contracts.ts'
import { LatestQuery } from '../../../packages/ui/query.ts'
import { visiblePoll } from '../../../packages/ui/poll.ts'
import { policyApplied } from '../../../packages/ui/policy.ts'
import type { AdminSummary } from '../../../packages/ui/models.generated.ts'
const emptyFilters = () => ({ users: { q: '', status: '' }, resources: { q: '', status: '' } })

// Sessions and remote desktop own their queries and polling lifetimes.
export function useAdminPage(api: ReturnType<typeof adminAPI>, page: Ref<Page>, logged: Ref<boolean>, busy: Ref<boolean>) {
  const independentPage = computed(() => ['sessions', 'remote'].includes(page.value))
  const state = ref<AdminState>(emptyState())
  const readError = ref(''), readLoading = ref(false), pageReady = ref(false), serverVersion = ref('')
  const audit = ref<AuditPage>({ events: [], next_before: 0 }), auditBefore = ref(0), listAfter = ref('')
  const filters = ref(emptyFilters())
  const filter = computed(() => filters.value[page.value === 'resources' ? 'resources' : 'users'])
  const appliedFilter = ref('')
  const filterKey = computed(() => JSON.stringify([filter.value.q.trim(), filter.value.status]))
  const catalog = computed(() => page.value === 'users' || page.value === 'resources')
  const changingFilter = computed(() => catalog.value && pageReady.value && appliedFilter.value !== filterKey.value)
  const pendingRevision = ref(0), restoredRevision = ref(0)
  function observePolicy(summary: Partial<AdminSummary>) {
    if (pendingRevision.value && policyApplied(summary, pendingRevision.value)) {
      restoredRevision.value = summary.observed_revision!
      pendingRevision.value = 0
    }
  }
  const policyQuery = new LatestQuery(api.summary, observePolicy)
  function resetPolicy() {
    policyQuery.invalidate()
    pendingRevision.value = restoredRevision.value = 0
  }
  function trackPolicy(revision: number) {
    restoredRevision.value = 0
    pendingRevision.value = Math.max(revision, pendingRevision.value)
  }
  async function checkPolicy() {
    policyQuery.invalidate()
    await policyQuery.run()
  }
  const auditQuery = LatestQuery.page(auditBefore, api.audit, data => { audit.value = data })
  const stateQuery = LatestQuery.page<string, Partial<AdminState>>(listAfter, (cursor, signal) =>
    page.value === 'users' || page.value === 'resources'
      ? api.state(page.value, cursor, signal, filter.value) : api.summary(signal), data => {
    appliedFilter.value = filterKey.value
    state.value = { ...emptyState(), ...data }
    pageReady.value = true
    if (data.runtime) serverVersion.value = data.runtime.version
    observePolicy(data)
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
    appliedFilter.value = ''
    if (!logged.value) filters.value = emptyFilters()
    audit.value = { events: [], next_before: 0 }
    auditBefore.value = 0
  }
  async function refresh(fresh = false, cursor?: string) {
    if (!logged.value || independentPage.value) return
    if (fresh) invalidateReads()
    const version = ++revision
    readLoading.value = true
    const reads = [stateQuery.run(changingFilter.value ? '' : cursor)]
    // Historic pages stay at the operator's cursor until explicit navigation.
    if (page.value === 'diagnostics' && !auditBefore.value) reads.push(auditQuery.run())
    const results = await Promise.allSettled(reads)
    if (version !== revision) return
    const failure = results.find(result => result.status === 'rejected')
    readError.value = failure ? (failure.reason instanceof Error ? failure.reason.message : String(failure.reason)) : ''
    readLoading.value = false
  }
  watch([page, filterKey], ([section], [previous], cleanup) => {
    if (section !== previous) {
      resetPage()
      void refresh()
    } else if (logged.value && catalog.value) {
      invalidateReads()
      readLoading.value = true
      const timer = setTimeout(() => { void refresh(true, '') }, 250)
      cleanup(() => clearTimeout(timer))
    }
  }, { flush: 'sync' })
  function startPolling() {
    const read = () => { if (!document.hidden && !busy.value && !readLoading.value) return refresh() }
    const delay = () => readError.value ? 30000 : page.value === 'overview' ? 10000 : page.value === 'diagnostics' ? 15000 : 30000
    const stopPolicy = watch([logged, page, pendingRevision], ([active, section, pending], _, cleanup) => {
      if (!active || !pending || section === 'overview' || section === 'diagnostics') return
      const stop = visiblePoll(() => policyQuery.run(), 10000)
      cleanup(() => { stop(); policyQuery.invalidate() })
    }, { immediate: true })
    const stopPage = watch([logged, page], ([active], _, cleanup) => {
      if (!active || independentPage.value) return
      const stop = visiblePoll(read, delay)
      window.addEventListener('focus', read)
      cleanup(() => { stop(); window.removeEventListener('focus', read) })
    }, { immediate: true })
    return () => { stopPage(); stopPolicy() }
  }
  return {
    independentPage, state, readError, readLoading, pageReady, serverVersion, audit, auditBefore, listAfter,
    pendingRevision, restoredRevision, trackPolicy, resetPolicy, checkPolicy,
    filter, catalog, changingFilter,
    auditPage: (before = 0) => auditQuery.run(before),
    listPage: (after = '') => refresh(true, after),
    invalidateReads, refresh, resetPage, startPolling,
  }
}
