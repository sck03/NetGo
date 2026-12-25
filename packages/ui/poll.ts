type Poll = () => unknown

// Re-evaluate after each completed read. Older completions cannot re-arm a
// hidden, unmounted or newly resumed page.
export function visiblePoll(tick: Poll, interval: number | (() => number), resume = tick) {
  let timer: ReturnType<typeof setTimeout> | undefined
  let generation = 0, active = false
  function pause() {
    active = false
    generation++
    clearTimeout(timer)
  }
  function run(read: Poll, version: number) {
    const schedule = () => {
      if (version !== generation || !active) return
      timer = setTimeout(() => run(tick, version), typeof interval === 'number' ? interval : interval())
    }
    const pending = read()
    if (pending instanceof Promise) void pending.then(schedule, schedule)
    else schedule()
  }
  function sync() {
    if (document.hidden) return pause()
    if (active) return
    active = true
    run(resume, generation)
  }
  document.addEventListener('visibilitychange', sync)
  sync()
  return () => {
    document.removeEventListener('visibilitychange', sync)
    pause()
  }
}

export function pollDelay(active: boolean, failed: boolean) {
  return failed ? 30000 : active ? 5000 : 15000
}
