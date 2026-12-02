import type { AdminRequest } from './contracts.ts'
import type { AdminCreated, AdminUser, DeleteResult, GrantSummary, RemoteGrant, Resource } from './models.generated.ts'

type GrantInput = Pick<RemoteGrant, 'user_id' | 'host_id' | 'capabilities' | 'edit_token'> & { expires_at?: string }

// Bind mutation endpoints to their wire responses once, instead of allowing
// each component to assert an unrelated response type through request<T>.
export function adminAPI(request: AdminRequest) {
  const item = (kind: string, id: string) => '/netgo/v2/admin/' + kind + '/' + encodeURIComponent(id)
  return {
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
