import type { AdminRequest } from './contracts.ts'
import type { PolicyImpact, AdminPageState, AdminSessionPage, AdminSummary, AuditPage, GrantPage, InventoryPage, RemoteHistory, RemoteLivePage, ResourceChoices, UserChoices } from './models.generated.ts'
import type { NewUser, AdminCreated, AdminDevicePage, AdminUser, DeleteByToken, DeleteUserRequest, GrantSummary, GrantInput, Resource } from './models.generated.ts'
import { userUpdate } from './editor.ts'

export type LiveScope = 'all' | 'active' | 'pending'
export type CatalogFilter = { q: string; status: string }
export type ImpactKind = 'user' | 'resource' | 'grant'
type DeleteResult = { deleted: boolean }

// Keep endpoint paths, query encoding and generated response types together.
export function adminAPI(request: AdminRequest) {
  const creations = new Map<string, string>()
  const get = <T>(route: string, signal?: AbortSignal) => request<T>('/netgo/v5/admin/' + route, 'GET', undefined, signal)
  const after = (cursor: string) => 'after=' + encodeURIComponent(cursor)
  const search = (cursor: string, q: string) => '?' + new URLSearchParams({ after: cursor, q })
  const item = (kind: string, id: string) => '/netgo/v5/admin/' + kind + '/' + encodeURIComponent(id)
  return {
    site: () => request('/netgo/v5/site'),
    reconcile: () => request<{ reconciled: boolean }>('/netgo/v5/admin/reconcile', 'POST', {}),
    summary: (signal?: AbortSignal) => get<AdminSummary>('summary', signal),
    state: (section: 'users' | 'resources', cursor: string, signal: AbortSignal, filter?: CatalogFilter) => {
      const query = new URLSearchParams({ section, after: cursor })
      if (filter?.q.trim()) query.set('q', filter.q.trim())
      if (filter?.status) query.set('status', filter.status)
      return get<AdminPageState>('state?' + query, signal)
    },
    impact: (kind: ImpactKind, id: string, signal?: AbortSignal) => get<PolicyImpact>('impact?' + new URLSearchParams({ kind, id }), signal),
    audit: (before: number, signal: AbortSignal) => get<AuditPage>('audit' + (before ? '?before=' + before : ''), signal),
    sessions: (cursor: string, signal: AbortSignal) => get<AdminSessionPage>('sessions?' + after(cursor), signal),
    devices: (cursor: string, signal: AbortSignal) => get<AdminDevicePage>('devices?' + after(cursor), signal),
    revokeSession: (id: string) => request<{ revoked: boolean }>(item('sessions', id), 'DELETE'),
    revokeDevice: (id: string) => request<DeleteResult>(item('devices', id), 'DELETE'),
    stopRemote: (id: string) => request<{ closed: boolean }>('/netgo/v5/remote/sessions/' + encodeURIComponent(id), 'DELETE'),
    userChoices: (cursor: string, q: string, signal: AbortSignal) => get<UserChoices>('users/choices' + search(cursor, q), signal),
    resourceChoices: (cursor: string, q: string, signal: AbortSignal) => get<ResourceChoices>('resources/choices' + search(cursor, q), signal),
    inventory: (cursor: string, q: string, signal: AbortSignal) => get<InventoryPage>('remote/inventory' + search(cursor, q), signal),
    liveSessions: (cursor: string, scope: LiveScope, signal: AbortSignal) => get<RemoteLivePage>('remote/sessions?' + after(cursor) + '&scope=' + scope, signal),
    history: (before: string, signal: AbortSignal) => get<RemoteHistory>('remote/history?before=' + encodeURIComponent(before), signal),
    grants: (host: string, filter: { user: string } | { cursor: string }, signal: AbortSignal) => get<GrantPage>('remote/grants?host_id=' + encodeURIComponent(host) + '&' + ('user' in filter ? 'user_id=' + encodeURIComponent(filter.user) : after(filter.cursor)), signal),
    saveUser: (user: AdminUser) => request<AdminUser>(item('users', user.id), 'PUT', userUpdate(user)),
    createUser: (account: NewUser) => {
      const draft = JSON.stringify([account.Alias, account.Email, account.Name])
      let operation_key = creations.get(draft)
      if (!operation_key) {
        operation_key = Array.from(crypto.getRandomValues(new Uint8Array(32)), byte => byte.toString(16).padStart(2, '0')).join('')
        if (creations.size >= 128) creations.clear()
        creations.set(draft, operation_key)
      }
      return request<AdminCreated>('/netgo/v5/admin/users', 'POST', { ...account, operation_key }).then(result => { creations.delete(draft); return result })
    },
    deleteUser: ({ id, edit_revision }: Pick<AdminUser, 'id' | 'edit_revision'>) => request<DeleteResult>(item('users', id), 'DELETE', { edit_revision } satisfies DeleteUserRequest),
    saveResource: (resource: Resource) => request<Resource>(item('resources', resource.id), 'PUT', resource),
    deleteResource: ({ id, edit_token }: DeleteByToken & { id: string }) => request<DeleteResult>(item('resources', id), 'DELETE', { edit_token }),
    saveGrant: (grant: GrantInput) => request<GrantSummary>('/netgo/v5/admin/remote/grants', 'PUT', grant),
    deleteGrant: ({ id, edit_token }: DeleteByToken & { id: string }) => request<DeleteResult>(item('remote/grants', id), 'DELETE', { edit_token }),
  }
}
