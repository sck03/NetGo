import { maxRequestBytes, type AdminUser, type UpdateUserRequest } from './models.generated.ts'

// HTML pattern uses the Unicode sets flag, which requires escaping '-'.
export const idPattern = String.raw`[a-zA-Z0-9][a-zA-Z0-9_.\-]{0,62}`
export const validID = new RegExp(`^${idPattern}$`)

export function userUpdate(user: AdminUser): UpdateUserRequest {
  const { name, role, disabled, expires_at, max_devices, max_sessions, max_remote_sessions, resources, edit_revision } = user
  return { name, role, disabled, expires_at, max_devices, max_sessions, max_remote_sessions, resources, edit_revision }
}

export function userUpdateTooLarge(user: AdminUser) {
  return new Blob([JSON.stringify(userUpdate(user))]).size > maxRequestBytes
}
export function userAccessChanged(previous: AdminUser, next: AdminUser): boolean {
  const fields = ['role', 'disabled', 'expires_at', 'max_devices', 'max_sessions', 'max_remote_sessions'] as const
  if (fields.some(field => previous[field] !== next[field])) return true
  const resources = new Set(next.resources)
  return previous.resources.length !== resources.size || previous.resources.some(id => !resources.has(id))
}

// Admin drafts are JSON DTOs. Keep the submitted request independent of Vue
// proxies and close only if the same, unchanged editor is still open.
export async function submitDraft<T extends object>(read: () => T | null, write: (snapshot: T) => Promise<boolean>) {
  const draft = read()
  if (!draft) return false
  const snapshot = JSON.stringify(draft)
  return await write(JSON.parse(snapshot)) && read() === draft && JSON.stringify(draft) === snapshot
}

export function expiryInput(iso: string): string {
  if (!iso || iso.startsWith('0001-')) return ''
  const date = new Date(iso)
  if (!Number.isFinite(date.getTime())) return ''
  return new Date(date.getTime() - date.getTimezoneOffset() * 60000).toISOString().slice(0, 16)
}

export function expiryPayload(local: string, original = ''): string | undefined {
  if (!local) return undefined
  // An untouched minute-resolution input must preserve the wire timestamp.
  if (original && local === expiryInput(original)) return original
  const date = new Date(local)
  if (!Number.isFinite(date.getTime()) || expiryInput(date.toISOString()) !== local)
    throw new Error('请填写当前时区内有效的到期时间')
  return date.toISOString()
}
