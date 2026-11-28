import type { AdminRequest } from './contracts.ts'
import type { Created, DeleteResult, GrantSummary, RemoteGrant, Resource, User } from './models.generated.ts'

type GrantInput = Pick<RemoteGrant, 'user_id' | 'host_id' | 'capabilities' | 'edit_token'> & { expires_at?: string }

// Bind mutation endpoints to their wire responses once, instead of allowing
// each component to assert an unrelated response type through request<T>.
export function adminAPI(request: AdminRequest) {
  const item = (kind: string, id: string) => '/netgo/v2/admin/' + kind + '/' + encodeURIComponent(id)
  return {
    saveUser: (user: User) => request<User>(item('users', user.id), 'PUT', user),
    createUser: (account: { Alias: string; Email: string; Name: string }) => request<Created>('/netgo/v2/admin/users', 'POST', account),
    deleteUser: (id: string) => request<DeleteResult>(item('users', id), 'DELETE'),
    saveResource: (resource: Resource) => request<Resource>(item('resources', resource.id), 'PUT', resource),
    deleteResource: (id: string) => request<{ deleted: boolean }>(item('resources', id), 'DELETE'),
    saveGrant: (grant: GrantInput) => request<GrantSummary>('/netgo/v2/admin/remote/grants', 'PUT', grant),
    deleteGrant: (id: string) => request<{ deleted: boolean }>(item('remote/grants', id), 'DELETE'),
  }
}
