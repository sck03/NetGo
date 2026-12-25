import type { AdminPageState, AdminSummary } from './models.generated'
export type { AdminUser as User, AdminSessionPage, AdminDevicePage, DeleteResult, CleanupRetry } from './models.generated'
export type AdminRequest = <T = unknown>(path: string, method?: string, body?: unknown, signal?: AbortSignal) => Promise<T>
export type { AuditEntry, AuditPage } from './models.generated'
// The view keeps empty collections while either generated response is loading.
export type AdminState = Partial<AdminPageState & AdminSummary> & Pick<AdminPageState, 'users' | 'resources' | 'resource_names'>
export const emptyState = (): AdminState => ({ users: {}, resources: {}, resource_names: {} })

export type { HostSummary as RemoteHost, GrantSummary as RemoteGrant, InventoryPage as RemoteInventory, UserChoice, UserChoices, RemoteHistory as RemoteHistoryPage } from './models.generated'
