// NetGo Rust API v3 contract. Kept in sync with crates/domain and crates/service.
export const maxRequestBytes = 65536
export const RemoteCapability = { view: 1, input: 2, audio: 4, clipboard: 8, upload: 16, download: 32, all: 63 } as const
export type NewUser = {
  operation_key?: string
  Alias: string
  Email: string
  Name: string
}
export type UpdateUserRequest = {
  name: string
  role: string
  disabled: boolean
  expires_at: string
  max_devices: number
  max_sessions: number
  max_remote_sessions: number
  resources: string[]
  edit_revision: number
}
export type AdminCreated = {
  user: AdminUser
  initial_password: string
}
export type AdminUser = {
  name: string
  role: string
  disabled: boolean
  expires_at: string
  max_devices: number
  max_sessions: number
  max_remote_sessions: number
  resources: string[]
  edit_revision: number
  id: string
  alias: string
  email: string
  status: string
}
export type DeleteUserRequest = {
  edit_revision: number
}
export type DeleteByToken = {
  edit_token: string
}
export type GrantInput = {
  user_id: string
  host_id: string
  capabilities: number
  edit_token: string
  expires_at?: string
}
export type AdminPageState = {
  resource_names: Record<string, string>
  users: Record<string, AdminUser>
  resources: Record<string, Resource>
  network?: Access
  next_after: string
}
export type AdminSummary = {
  counts: Record<string, number>
  revision: number
  observed_revision: number | null
  last_error: string
  runtime: RuntimeReport
}
export type Access = {
  overlay_cidr: string
  lan_interface: string
  local_cidrs: string[]
  internet_enabled: boolean
  gateway?: string
  dns: string[]
  fake_ip_cidr?: string
}
export type Resource = {
  edit_token: string
  id: string
  name: string
  cidr: string
  protocol: string
  ports: number[]
  enabled: boolean
}
export type User = {
  id: string
  alias: string
  name: string
  email: string
  role: string
  disabled: boolean
  expires_at: string
  max_devices: number
  max_sessions: number
  max_remote_sessions: number
  resources: string[]
  auth_revision?: number
  edit_revision: number
}
export type DeleteResult = {
  deleted: boolean
}
export type AdminDevicePage = {
  devices: AdminDeviceRow[]
  next_after: string
}
export type AdminDeviceRow = {
  id: string
  owner: string
  ip: string
  created_at: string
}
export type AdminSessionPage = {
  sessions: AdminSessionRow[]
  next_after: string
}
export type AdminSessionRow = {
  id: string
  device_id: string
  owner: string
  ip: string
  expires_at: string
}
export type AuditEntry = {
  sequence: number
  at: string
  actor: string
  action: string
  object: string
}
export type AuditPage = {
  events: AuditEntry[]
  next_before: number
}
export type RemoteGrant = {
  edit_token: string
  id: string
  user_id: string
  host_id: string
  capabilities: number
  expires_at: string
  revision: number
}
export type LiveSession = {
  id: string
  user_id: string
  controller_id: string
  host_id: string
  grant_id: string
  policy_revision: number
  capabilities: number
  state: string
}
export type HistorySession = {
  capabilities: number
  id: string
  user_id: string
  controller_id: string
  host_id: string
  close_reason: string
  created_at: string
  activated_at: string
  closed_at: string
}
export type HostSummary = {
  id: string
  name: string
  capabilities: number
  require_consent: boolean
  status: string
  desktop_scope: string
  revision: number
  platform: string
  last_seen: string
}
export type GrantSummary = {
  edit_token: string
  id: string
  user_id: string
  host_id: string
  capabilities: number
  expires_at: string
  revision: number
  active: boolean
}
export type InventoryPage = {
  hosts: HostSummary[]
  sessions: LiveSession[]
  next_after: string
  users: Record<string, string>
}
export type GrantPage = {
  grants: GrantSummary[]
  users: Record<string, string>
  next_after: string
}
export type UserChoice = {
  id: string
  alias: string
  name: string
}
export type UserChoices = {
  users: UserChoice[]
  next_after: string
}
export type ResourceChoice = {
  id: string
  name: string
  cidr: string
  enabled: boolean
}
export type ResourceChoices = {
  resources: ResourceChoice[]
  next_after: string
}
export type RemoteHistory = {
  sessions: HistorySession[]
  next_before: string
  users: Record<string, string>
  hosts: Record<string, string>
}
export type Check = {
  name: string
  status: string
  detail?: string
}
export type Alert = {
  code: string
  severity: string
  message: string
}
export type HostResources = {
  process_cpu_seconds: number | null
  process_rss_bytes: number
  process_max_rss_bytes: number
  database_disk_available_bytes: number | null
  database_disk_total_bytes: number | null
}
export type RuntimeReport = {
  generated_at: string
  sampled_at: string
  version: string
  site_id: string
  config_revision: number
  status: string
  checks: Check[]
  alerts: Alert[]
  requests: number
  request_errors: number
  authentication_failures_last_minute: number
  uptime_seconds: number
  active_requests: number
  host_resources: HostResources
  counts: Record<string, number>
  real_network_acceptance: string
  network_report_at?: string
}
