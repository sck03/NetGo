// Account deadlines can clip a rotated credential. Reserve one final check for
// an administrator extending that deadline, then let the credential expire.
export function nextRefresh(now: number, previous: number, expires: number): number {
  const lead = expires <= previous ? 30000 : 120000
  return Math.min(expires, Math.max(now + 30000, expires - lead))
}

export function retryDelay(value: string | null, now: number): number {
  if (!value) return 0
  const seconds = Number(value)
  const delay = Number.isFinite(seconds) ? seconds * 1000 : Date.parse(value) - now
  return Number.isFinite(delay) ? Math.max(0, delay) : 0
}
