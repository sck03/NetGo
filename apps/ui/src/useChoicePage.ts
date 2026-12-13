import { ref, shallowRef, watch } from 'vue'
import { LatestQuery } from '../../../packages/ui/query.ts'

// The picker owns selection and labels. Only replace its page on success.
export function useChoicePage<T>(empty: T, read: (cursor: string, search: string, signal: AbortSignal) => Promise<T>) {
  const search = ref(''), after = ref(''), busy = ref(false), error = ref('')
  const page = shallowRef(empty)
  const query = LatestQuery.page(after, (cursor, signal) => read(cursor, search.value, signal), value => { page.value = value })
  let version = 0, timer: ReturnType<typeof setTimeout> | undefined
  function cancel() {
    ++version
    query.invalidate()
    clearTimeout(timer)
  }
  async function load(cursor = '') {
    clearTimeout(timer)
    const current = ++version
    busy.value = true
    error.value = ''
    try { await query.run(cursor) }
    catch (e) { if (current === version) error.value = e instanceof Error ? e.message : String(e) }
    finally { if (current === version) busy.value = false }
  }
  watch(search, () => {
    cancel()
    after.value = ''
    page.value = empty
    busy.value = true
    error.value = ''
    timer = setTimeout(() => { void load() }, 250)
  }, { flush: 'sync' })
  return { search, after, page, busy, error, load, cancel }
}
