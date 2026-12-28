// HTTP projections and edit forms composed from the generated Rust models.
export type DeleteUserRequest = {
  edit_revision: number
}
export type DeleteByToken = {
  edit_token: string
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
