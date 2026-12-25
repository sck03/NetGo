package api

import (
	"errors"
	"io"
	"net/http"
	"netgo/internal/accounts"
	"netgo/internal/authorization"
	"netgo/internal/model"
	"netgo/internal/site"
	"slices"
	"time"
)

func (s *Server) putUser(w http.ResponseWriter, r *http.Request) {
	var edit accounts.UpdateUserRequest
	if e := body(w, r, &edit); e != nil {
		failure(w, e)
		return
	}
	u, e := s.Accounts.Update(r.Context(), r.PathValue("id"), edit)
	if e != nil {
		failure(w, e)
		return
	}
	reply(w, 200, adminUser(u, time.Now()))
}
func (s *Server) createUser(w http.ResponseWriter, r *http.Request) {
	var b accounts.NewUser
	if e := body(w, r, &b); e != nil {
		failure(w, e)
		return
	}
	created, e := s.Accounts.Create(r.Context(), b)
	if e != nil {
		failure(w, e)
		return
	}
	reply(w, 201, AdminCreated{User: adminUser(created.User, time.Now()), Password: created.Password})
}
func (s *Server) putResource(w http.ResponseWriter, r *http.Request) {
	var v model.Resource
	if e := body(w, r, &v); e != nil {
		failure(w, e)
		return
	}
	if v.ID != r.PathValue("id") {
		failure(w, errors.New("resource_id_mismatch"))
		return
	}
	if e := s.Config.ValidateResource(v); e != nil {
		switch {
		case errors.Is(e, site.ErrInternetNotConfigured):
			e = errors.New("internet_not_configured")
		case errors.Is(e, site.ErrResourceOutsideLAN):
			e = errors.New("resource_outside_lan")
		default:
			e = errors.New("invalid_resource")
		}
		failure(w, e)
		return
	}
	v = v.Normalized()
	e := s.Sessions.MutateResource(r.Context(), v.ID, func(st *model.State) error {
		if err := authorization.CheckAdmin(r.Context(), st); err != nil {
			return err
		}
		old, exists := st.Resources[v.ID]
		if err := model.CheckEditToken(old.EditToken, v.EditToken, exists); err != nil {
			return err
		}
		if exists && old.Name == v.Name && old.SameAccess(v) && slices.Equal(old.Ports, v.Ports) {
			return nil
		}
		v.EditToken = model.ID()
		st.Resources[v.ID] = v
		st.Record(authorization.Actor(r.Context()), "resource.update", v.ID)
		return nil
	})
	if e != nil {
		failure(w, e)
		return
	}
	reply(w, 200, v)
}

// The signed body binds each delete to the version the operator saw.
func deleteCondition(w http.ResponseWriter, r *http.Request, input any) error {
	err := body(w, r, input)
	if errors.Is(err, io.EOF) {
		return model.ErrEditConflict
	}
	return err
}

type DeleteByToken struct {
	EditToken string `json:"edit_token"`
}

type DeleteUserRequest struct {
	// The decoder must distinguish a missing revision from a valid zero.
	EditRevision *uint64 `json:"edit_revision" contract:"required"`
}

func deleteToken(w http.ResponseWriter, r *http.Request) (string, error) {
	var input DeleteByToken
	if err := deleteCondition(w, r, &input); err != nil {
		return "", err
	}
	if input.EditToken == "" {
		return "", model.ErrEditConflict
	}
	return input.EditToken, nil
}

func (s *Server) deleteResource(w http.ResponseWriter, r *http.Request) {
	token, err := deleteToken(w, r)
	if err != nil {
		failure(w, err)
		return
	}
	id := r.PathValue("id")
	err = s.Sessions.DeleteResource(r.Context(), id, func(st *model.State) error {
		if err := authorization.CheckAdmin(r.Context(), st); err != nil {
			return err
		}
		if st.Resources[id].EditToken != token {
			return model.ErrEditConflict
		}
		st.Record(authorization.Actor(r.Context()), "resource.delete", id)
		return nil
	})
	if err != nil {
		failure(w, err)
		return
	}
	reply(w, 200, map[string]bool{"deleted": true})
}

func (s *Server) deleteUser(w http.ResponseWriter, r *http.Request) {
	var input DeleteUserRequest
	if err := deleteCondition(w, r, &input); err != nil {
		failure(w, err)
		return
	}
	if input.EditRevision == nil {
		failure(w, model.ErrEditConflict)
		return
	}
	result, e := s.Accounts.Delete(r.Context(), r.PathValue("id"), *input.EditRevision)
	if e != nil {
		failure(w, e)
		return
	}
	status := http.StatusOK
	if result.CleanupPending {
		status = http.StatusAccepted
	}
	reply(w, status, result)
}

func (s *Server) deleteDevice(w http.ResponseWriter, r *http.Request) {
	result, err := s.Devices.Delete(r.Context(), r.PathValue("id"))
	if err != nil {
		failure(w, err)
		return
	}
	status := http.StatusOK
	if result.CleanupPending {
		status = http.StatusAccepted
	}
	reply(w, status, result)
}
