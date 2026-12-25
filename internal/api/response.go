package api

import (
	"context"
	"encoding/json"
	"errors"
	"io"
	"net/http"
	"netgo/internal/accounts"
	"netgo/internal/gateway"
	"netgo/internal/model"
	"netgo/internal/remote"
	"netgo/internal/session"
	"netgo/internal/site"
)

// MaxRequestBytes applies to the UTF-8 wire body, including JSON escaping.
const MaxRequestBytes = 64 << 10

func reply(w http.ResponseWriter, status int, v any) {
	w.Header().Set("Content-Type", "application/json")
	w.Header().Set("Cache-Control", "no-store")
	w.WriteHeader(status)
	_ = json.NewEncoder(w).Encode(v)
}
func failure(w http.ResponseWriter, e error) {
	status := 400
	var code string
	var oversized *http.MaxBytesError
	switch {
	case errors.As(e, &oversized):
		status, code = http.StatusRequestEntityTooLarge, "request_too_large"
	case errors.Is(e, io.EOF):
		code = "invalid_request"
	case errors.Is(e, accounts.ErrCreationUncertain):
		status, code = http.StatusServiceUnavailable, accounts.ErrCreationUncertain.Error()
	case errors.Is(e, model.ErrEditConflict):
		status, code = http.StatusConflict, "edit_conflict"
	case errors.Is(e, model.ErrControlUnavailable), errors.Is(e, context.DeadlineExceeded):
		status, code = http.StatusServiceUnavailable, "control_unavailable"
	case errors.Is(e, model.ErrControlCapacity):
		status, code = http.StatusServiceUnavailable, "control_capacity_exceeded"
		w.Header().Set("Retry-After", "1")
	case errors.Is(e, context.Canceled):
		status, code = http.StatusRequestTimeout, "control_cancelled"
	case errors.Is(e, session.ErrStopped):
		status = http.StatusServiceUnavailable
		code = "session_manager_stopped"
	case errors.Is(e, model.ErrUnauthorized):
		status = 401
		code = "unauthorized"
	case errors.Is(e, model.ErrForbidden):
		status = 403
		code = "forbidden"
	case errors.Is(e, remote.ErrBusy):
		status = 409
		code = "remote_host_busy"
	case errors.Is(e, remote.ErrUnavailable):
		status = 409
		code = "remote_host_unavailable"
	case errors.Is(e, remote.ErrDisabled):
		status, code = http.StatusForbidden, remote.ErrDisabled.Error()
	case errors.Is(e, remote.ErrLimit):
		status, code = http.StatusConflict, remote.ErrLimit.Error()
	case errors.Is(e, remote.ErrCapacity):
		status, code = http.StatusServiceUnavailable, remote.ErrCapacity.Error()
		w.Header().Set("Retry-After", "1")
	case errors.Is(e, gateway.ErrCapacity):
		status = 503
		code = "gateway_capacity_exceeded"
	case errors.Is(e, model.ErrAccountConflict):
		status = http.StatusConflict
		code = model.ErrAccountConflict.Error()
	case errors.Is(e, model.ErrConflict):
		status = 409
		code = "session_conflict"
	case errors.Is(e, model.ErrNotFound):
		status = 404
		code = "not_found"
	case e.Error() == "rate_limited":
		status = http.StatusTooManyRequests
		code = "rate_limited"
	default:
		code = errorCode(e.Error())
	}
	reply(w, status, map[string]string{"error": code})
}

// Transport clients consume short machine codes. Never display raw driver,
// JSON decoder or upstream error descriptions as a protocol code.
func errorCode(message string) string {
	if len(message) == 0 || len(message) > 80 {
		return "operation_failed"
	}
	for _, c := range message {
		if !(c >= 'a' && c <= 'z' || c >= '0' && c <= '9' || c == '_') {
			return "operation_failed"
		}
	}
	return message
}

func body(w http.ResponseWriter, r *http.Request, v any) error {
	r.Body = http.MaxBytesReader(w, r.Body, MaxRequestBytes)
	err := site.Decode(r.Body, v)
	var oversized *http.MaxBytesError
	if err != nil && !errors.Is(err, io.EOF) && !errors.As(err, &oversized) {
		return errors.New("invalid_request")
	}
	return err
}
