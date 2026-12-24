package model

import "time"

// PruneDependencies applies domain ownership invariants in the same transaction
// as the mutation. Storage adapters persist the result without owning policy.
func PruneDependencies(before, st *State) {
	// Most transactions remove no resource. Allocate only for affected users.
	removed := map[string]bool{}
	for id := range before.Resources {
		if _, exists := st.Resources[id]; !exists {
			removed[id] = true
		}
	}
	if len(removed) != 0 {
		for id, u := range st.Users {
			var resources Array[string]
			for index, rid := range u.Resources {
				if removed[rid] {
					if resources == nil {
						resources = append(make(Array[string], 0, len(u.Resources)), u.Resources[:index]...)
					}
				} else if resources != nil {
					resources = append(resources, rid)
				}
			}
			if resources != nil {
				u.Resources = resources
				st.Users[id] = u
			}
		}
	}
	// A device/user deletion revokes dependent credentials and leases in this
	// transaction, even when a caller only removes the owning entity.
	for id, d := range st.Devices {
		_, existed := before.Users[d.UserID]
		if _, ok := st.Users[d.UserID]; !ok && existed {
			delete(st.Devices, id)
		}
	}
	for key, c := range st.Credentials {
		d, ok := st.Devices[c.DeviceID]
		_, existed := before.Devices[c.DeviceID]
		if !ok && existed || ok && (d.DeletePending || d.UserID != c.UserID) {
			delete(st.Credentials, key)
		}
	}
	for key, l := range st.Leases {
		d, ok := st.Devices[l.DeviceID]
		_, existed := before.Devices[l.DeviceID]
		if !ok && existed || ok && (d.DeletePending || d.UserID != l.UserID) {
			delete(st.Leases, key)
		}
	}
	for id := range st.Hosts {
		_, existed := before.Devices[id]
		if d, ok := st.Devices[id]; !ok && existed || ok && d.DeletePending {
			delete(st.Hosts, id)
		}
	}
	for id, g := range st.RemoteGrants {
		_, u := st.Users[g.UserID]
		_, h := st.Hosts[g.HostID]
		_, oldUser := before.Users[g.UserID]
		_, oldHost := before.Hosts[g.HostID]
		if !u && oldUser || !h && oldHost {
			delete(st.RemoteGrants, id)
		}
	}
	for id, r := range st.RemoteSessions {
		_, u := st.Users[r.UserID]
		_, h := st.Hosts[r.HostID]
		d, c := st.Devices[r.ControllerID]
		_, oldUser := before.Users[r.UserID]
		_, oldHost := before.Hosts[r.HostID]
		_, oldController := before.Devices[r.ControllerID]
		if !u && oldUser || !h && oldHost || !c && oldController || c && d.DeletePending {
			r.Close(time.Now(), "dependency_changed")
			st.RemoteSessions[id] = r
		}
	}
}
