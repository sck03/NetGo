package model

// AdvanceEditRevision rejects overflow so an old edit token cannot become current again.
func (u *User) AdvanceEditRevision() error {
	if u.EditRevision == ^uint64(0) {
		return ErrEditConflict
	}
	u.EditRevision++
	return nil
}

// AdvanceUserRevisions also covers dependency cleanup and password/device
// administration, so an old editor cannot restore removed access.
func AdvanceUserRevisions(before, after *State) error {
	for id, user := range after.Users {
		old, exists := before.Users[id]
		if !exists {
			continue
		}
		user.EditRevision = old.EditRevision
		if !old.Equal(user) {
			if err := user.AdvanceEditRevision(); err != nil {
				return err
			}
		}
		after.Users[id] = user
	}
	return nil
}
