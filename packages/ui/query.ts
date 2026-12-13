// Keep a response only while it belongs to the current view/mutation epoch.
// Invalidating permits an immediate fresh read without waiting for a stale one.
export class LatestQuery<T> {
  // A navigation supersedes pending reads. Polls join it. Only an accepted
  // response advances the cursor displayed with the rows.
  static page<C, V>(cursor: { value: C }, load: (at: C, signal: AbortSignal) => Promise<V>, accept: (value: V, at: C) => void) {
    const read = (at: C) => new LatestQuery(signal => load(at, signal), value => {
      accept(value, at)
      cursor.value = at
    })
    let query: LatestQuery<V> | undefined
    function invalidate() { query?.invalidate(); query = undefined }
    return {
      invalidate,
      run(at?: C) {
        if (at !== undefined) invalidate()
        const current = query ??= read(at ?? cursor.value)
        return current.run().finally(() => { if (query === current) query = undefined })
      },
    }
  }
  private revision = 0
  private pending: Promise<void> | undefined
  private controller: AbortController | undefined
  private load: (signal: AbortSignal) => Promise<T>
  private accept: (value: T) => void
  constructor(load: (signal: AbortSignal) => Promise<T>, accept: (value: T) => void) { this.load = load; this.accept = accept }
  invalidate() { this.revision++; this.controller?.abort(); this.controller = undefined; this.pending = undefined }
  run(): Promise<void> {
    if (this.pending) return this.pending
    const revision = this.revision
    const controller = this.controller = new AbortController()
    const pending = Promise.resolve().then(() => { controller.signal.throwIfAborted(); return this.load(controller.signal) }).then(value => {
      if (revision === this.revision) this.accept(value)
    }, error => {
      if (revision === this.revision) throw error
    }).finally(() => { if (this.pending === pending) { this.pending = undefined; this.controller = undefined } })
    this.pending = pending
    return pending
  }
}
