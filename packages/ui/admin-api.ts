import type { AdminRequest } from './contracts.ts'
import type { AccountCleanupPage, AdminPageState, AdminSessionPage, AdminSummary, AuditPage, GrantPage, InventoryPage, RemoteHistory, ResourceChoices, UserChoices } from './models.generated.ts'
import type { NewUser, UpdateUserRequest, AdminCreated, AdminDevicePage, AdminUser, DeleteResult, GrantSummary, RemoteGrant, Resource } from './models.generated.ts'

type GrantInput = Pick<RemoteGrant, 'user_id' | 'host_id' | 'capabilities' | 'edit_token'> & { expires_at?: string }

// Keep endpoint paths, query encoding and generated response types together.
export function adminAPI(request: AdminRequest) {
  const get = <T>(route: string, signal?: AbortSignal) => request<T>('/netgo/v2/admin/' + route, 'GET', undefined, signal)
  const after = (cursor: string) => 'after=' + encodeURIComponent(cursor)
  const search = (cursor: string, q: string) => '?' + new URLSearchParams({ after: cursor, q })
  const item = (kind: string, id: string) => '/netgo/v2/admin/' + kind + '/' + encodeURIComponent(id)
  return {
    site: () => request('/netgo/v2/site'),
    reconcile: () => request<{ applied: boolean }>('/netgo/v2/admin/reconcile', 'POST', {}),
    summary: (signal?: AbortSignal) => get<AdminSummary>('summary', signal),
    state: (section: 'users' | 'resources', cursor: string, signal: AbortSignal) => get<AdminPageState>('state?section=' + section + '&' + after(cursor), signal),
    audit: (before: number, signal: AbortSignal) => get<AuditPage>('audit' + (before ? '?before=' + before : ''), signal),
    sessions: (cursor: string, signal: AbortSignal) => get<AdminSessionPage>('sessions?' + after(cursor), signal),
    devices: (cursor: string, signal: AbortSignal) => get<AdminDevicePage>('devices?' + after(cursor), signal),
    revokeSession: (id: string) => request<{ revoked: boolean }>(item('sessions', id), 'DELETE'),
    revokeDevice: (id: string) => request<DeleteResult>(item('devices', id), 'DELETE'),
    stopRemote: (id: string) => request<{ revoked: boolean }>('/netgo/v2/remote/sessions/' + encodeURIComponent(id), 'DELETE'),
    cleanups: (cursor: string, signal: AbortSignal) => get<AccountCleanupPage>('account-creations?' + after(cursor), signal),
    manageCreation: (id: string, confirmedAbsent: boolean) => request<{ checked: boolean }>(item('account-creations', id), 'POST', { confirmed_absent: confirmedAbsent }),
    userChoices: (cursor: string, q: string, signal: AbortSignal) => get<UserChoices>('users/choices' + search(cursor, q), signal),
    resourceChoices: (cursor: string, q: string, signal: AbortSignal) => get<ResourceChoices>('resources/choices' + search(cursor, q), signal),
    inventory: (cursor: string, q: string, signal: AbortSignal) => get<InventoryPage>('remote/inventory' + search(cursor, q), signal),
    history: (before: string, signal: AbortSignal) => get<RemoteHistory>('remote/history?limit=50&before=' + encodeURIComponent(before), signal),
    grants: (host: string, filter: { user: string } | { cursor: string }, signal: AbortSignal) => get<GrantPage>('remote/grants?host_id=' + encodeURIComponent(host) + '&' + ('user' in filter ? 'user_id=' + encodeURIComponent(filter.user) : after(filter.cursor)), signal),
    saveUser: (user: AdminUser) => {
      const { name, role, disabled, expires_at, max_devices, max_sessions, max_remote_sessions, resources, edit_revision } = user
      const input: UpdateUserRequest = { name, role, disabled, expires_at, max_devices, max_sessions, max_remote_sessions, resources, edit_revision }
      return request<AdminUser>(item('users', user.id), 'PUT', input)
    },
    createUser: (account: NewUser) => request<AdminCreated>('/netgo/v2/admin/users', 'POST', account),
    deleteUser: ({ id, edit_revision }: Pick<AdminUser, 'id' | 'edit_revision'>) => request<DeleteResult>(item('users', id), 'DELETE', { edit_revision }),
    saveResource: (resource: Resource) => request<Resource>(item('resources', resource.id), 'PUT', resource),
    deleteResource: ({ id, edit_token }: Pick<Resource, 'id' | 'edit_token'>) => request<{ deleted: boolean }>(item('resources', id), 'DELETE', { edit_token }),
    saveGrant: (grant: GrantInput) => request<GrantSummary>('/netgo/v2/admin/remote/grants', 'PUT', grant),
    deleteGrant: ({ id, edit_token }: Pick<RemoteGrant, 'id' | 'edit_token'>) => request<{ deleted: boolean }>(item('remote/grants', id), 'DELETE', { edit_token }),
  }
}
