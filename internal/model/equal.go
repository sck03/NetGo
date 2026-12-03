package model

import (
	"bytes"
	"maps"
	"slices"
)

// Equality follows persisted values. Array serializes nil and empty as [], so
// that representation difference must not churn edit tokens or database rows.
func (a User) Equal(b User) bool {
	return a.CleanupRetry == b.CleanupRetry && a.DeletePending == b.DeletePending &&
		a.ID == b.ID && a.Alias == b.Alias && a.Name == b.Name && a.Email == b.Email &&
		a.Role == b.Role && a.Disabled == b.Disabled && a.ExpiresAt == b.ExpiresAt &&
		a.MaxDevices == b.MaxDevices && a.MaxSessions == b.MaxSessions && a.MaxRemoteSessions == b.MaxRemoteSessions &&
		a.AuthRevision == b.AuthRevision && a.EditRevision == b.EditRevision && slices.Equal(a.Resources, b.Resources)
}
func (a Resource) Equal(b Resource) bool {
	return a.EditToken == b.EditToken && a.ID == b.ID && a.Name == b.Name && a.CIDR == b.CIDR &&
		a.Protocol == b.Protocol && a.Enabled == b.Enabled && slices.Equal(a.Ports, b.Ports)
}
func (a Lease) Equal(b Lease) bool {
	return a.ID == b.ID && a.UserID == b.UserID && a.DeviceID == b.DeviceID && a.PeerID == b.PeerID &&
		a.IP == b.IP && a.Generation == b.Generation && a.ExpiresAt == b.ExpiresAt && slices.EqualFunc(a.Resources, b.Resources, Resource.Equal)
}
func (a Credential) Equal(b Credential) bool {
	if a.TokenHash != b.TokenHash || a.UserID != b.UserID || a.DeviceID != b.DeviceID || a.ExpiresAt != b.ExpiresAt {
		return false
	}
	if a.Recovery == nil || b.Recovery == nil {
		return a.Recovery == b.Recovery
	}
	return a.Recovery.PreviousHash == b.Recovery.PreviousHash && a.Recovery.Until == b.Recovery.Until && bytes.Equal(a.Recovery.Response, b.Recovery.Response)
}
func (a Device) Equal(b Device) bool                   { return a == b }
func (a Operation) Equal(b Operation) bool             { return a == b }
func (a Host) Equal(b Host) bool                       { return a == b }
func (a RemoteGrant) Equal(b RemoteGrant) bool         { return a == b }
func (a RemoteSession) Equal(b RemoteSession) bool     { return a == b }
func (a RemoteOperation) Equal(b RemoteOperation) bool { return a == b }

func (a State) Equal(b State) bool {
	return a.Schema == b.Schema && a.Revision == b.Revision && a.ObservedRevision == b.ObservedRevision && a.LastError == b.LastError &&
		maps.EqualFunc(a.Users, b.Users, User.Equal) && maps.EqualFunc(a.Resources, b.Resources, Resource.Equal) &&
		maps.Equal(a.Devices, b.Devices) && maps.EqualFunc(a.Leases, b.Leases, Lease.Equal) &&
		maps.EqualFunc(a.Credentials, b.Credentials, Credential.Equal) && maps.Equal(a.Operations, b.Operations) &&
		maps.Equal(a.Hosts, b.Hosts) && maps.Equal(a.RemoteGrants, b.RemoteGrants) &&
		maps.Equal(a.RemoteSessions, b.RemoteSessions) && maps.Equal(a.RemoteOperations, b.RemoteOperations) && slices.Equal(a.Audit, b.Audit)
}
