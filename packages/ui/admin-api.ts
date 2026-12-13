import type { AdminRequest } from './contracts.ts'
import type { AccountCleanupPage, AdminPageState, AdminSessionPage, AdminSummary, AuditPage, GrantPage, InventoryPage, RemoteHistory, ResourceChoices, UserChoices } from './models.generated.ts'
import type { AdminCreated, AdminUser, DeleteResult, GrantSummary, RemoteGrant, Resource } from './models.generated.ts'

type GrantInput = Pick<RemoteGrant, 'user_id' | 'host_id' | 'capabilities' | 'edit_token'> & { expires_at?: string }

// Keep endpoint paths, query encoding and generated response types together.
export function adminAPI(request: AdminRequest) {
  const get = <T>(route: string, signal?: AbortSignal) => request<T>('/netgo/v2/admin/' + route, 'GET', undefined, signal)
  const after = (cursor: string) => 'after=' + encodeURIComponent(cursor)
  const search = (cursor: string, q: string) => '?' + after(cursor) + '&q=' + encodeURIComponent(q)
  const item = (kind: string, id: string) => '/netgo/v2/admin/' + kind + '/' + encodeURIComponent(id)
  return {
    summary: (signal?: AbortSignal) => get<AdminSummary>('summary', signal),
    state: (section: string, cursor: string, signal: AbortSignal) => get<AdminPageState>('state?section=' + encodeURIComponent(section) + '&' + after(cursor), signal),
    audit: (before: number, signal: AbortSignal) => get<AuditPage>('audit' + (before ? '?before=' + before : ''), signal),
    sessions: (cursor: string, signal: AbortSignal) => get<AdminSessionPage>('sessions?' + after(cursor), signal),
    cleanups: (cursor: string, signal: AbortSignal) => get<AccountCleanupPage>('account-creations?' + after(cursor), signal),
    userChoices: (cursor: string, q: string, signal: AbortSignal) => get<UserChoices>('users/choices' + search(cursor, q), signal),
    resourceChoices: (cursor: string, q: string, signal: AbortSignal) => get<ResourceChoices>('resources/choices' + search(cursor, q), signal),
    inventory: (cursor: string, q: string, signal: AbortSignal) => get<InventoryPage>('remote/inventory' + search(cursor, q), signal),
    history: (before: string, signal: AbortSignal) => get<RemoteHistory>('remote/history?limit=50&before=' + encodeURIComponent(before), signal),
    grants: (host: string, filter: { user: string } | { cursor: string }, signal: AbortSignal) => get<GrantPage>('remote/grants?host_id=' + encodeURIComponent(host) + '&' + ('user' in filter ? 'user_id=' + encodeURIComponent(filter.user) : after(filter.cursor)), signal),
    saveUser: (user: AdminUser) => {
      const { status, ...input } = user
      return request<AdminUser>(item('users', user.id), 'PUT', input)
    },
    createUser: (account: { Alias: string; Email: string; Name: string }) => request<AdminCreated>('/netgo/v2/admin/users', 'POST', account),
    deleteUser: ({ id, edit_revision }: Pick<AdminUser, 'id' | 'edit_revision'>) => request<DeleteResult>(item('users', id), 'DELETE', { edit_revision }),
    saveResource: (resource: Resource) => request<Resource>(item('resources', resource.id), 'PUT', resource),
    deleteResource: ({ id, edit_token }: Pick<Resource, 'id' | 'edit_token'>) => request<{ deleted: boolean }>(item('resources', id), 'DELETE', { edit_token }),
    saveGrant: (grant: GrantInput) => request<GrantSummary>('/netgo/v2/admin/remote/grants', 'PUT', grant),
    deleteGrant: ({ id, edit_token }: Pick<RemoteGrant, 'id' | 'edit_token'>) => request<{ deleted: boolean }>(item('remote/grants', id), 'DELETE', { edit_token }),
  }
}
