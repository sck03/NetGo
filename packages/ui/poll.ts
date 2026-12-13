// Each mounted view owns one subscription. Stop the timer while hidden and
// refresh once on return, without waiting for the next scheduled tick.
export function visiblePoll(tick: () => void, interval: number, resume = tick) {
  let timer: ReturnType<typeof setInterval> | undefined
  function pause() {
    clearInterval(timer)
    timer = undefined
  }
  function sync() {
    if (document.hidden) return pause()
    if (timer !== undefined) return
    timer = setInterval(tick, interval)
    resume()
  }
  document.addEventListener('visibilitychange', sync)
  sync()
  return () => {
    document.removeEventListener('visibilitychange', sync)
    pause()
  }
}
