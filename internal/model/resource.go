package model

import (
	"cmp"
	"slices"
)

func (r Resource) Normalized() Resource {
	r.Ports = slices.Clone(r.Ports)
	slices.Sort(r.Ports)
	r.Ports = slices.Compact(r.Ports)
	return r
}

// SameAccess deliberately excludes presentation metadata.
func (r Resource) SameAccess(other Resource) bool {
	if r.ID != other.ID || r.CIDR != other.CIDR || r.Protocol != other.Protocol || r.Enabled != other.Enabled {
		return false
	}
	if slices.Equal(r.Ports, other.Ports) {
		return true
	}
	return slices.Equal(r.Normalized().Ports, other.Normalized().Ports)
}

// ResourcePolicy is the gateway's authorization value. Labels and edit tokens
// are persistence/UI metadata and must never invalidate an installed flow.
type ResourcePolicy struct {
	ID, CIDR, Protocol string
	Ports              Array[uint16]
	Enabled            bool
}

func ResourcePolicies(resources []Resource) []ResourcePolicy {
	policies := make([]ResourcePolicy, 0, len(resources))
	for _, resource := range resources {
		r := resource.Normalized()
		policies = append(policies, ResourcePolicy{r.ID, r.CIDR, r.Protocol, r.Ports, r.Enabled})
	}
	slices.SortFunc(policies, func(a, b ResourcePolicy) int { return cmp.Compare(a.ID, b.ID) })
	return policies
}

// SameAccess ignores deadlines and presentation metadata, but keeps every
// identity fence. Only an existing authorization may take the renewal path.
func (a Lease) SameAccess(b Lease) bool {
	if a.ID != b.ID || a.UserID != b.UserID || a.DeviceID != b.DeviceID || a.PeerID != b.PeerID ||
		a.IP != b.IP || a.Generation != b.Generation {
		return false
	}
	if slices.EqualFunc(a.Resources, b.Resources, Resource.SameAccess) {
		return true
	}
	return slices.EqualFunc(ResourcePolicies(a.Resources), ResourcePolicies(b.Resources), func(a, b ResourcePolicy) bool {
		return a.ID == b.ID && a.CIDR == b.CIDR && a.Protocol == b.Protocol && a.Enabled == b.Enabled && slices.Equal(a.Ports, b.Ports)
	})
}
