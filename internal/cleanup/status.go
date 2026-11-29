// Package cleanup classifies upstream deletion failures for durable retries.
package cleanup

import (
	"errors"
	"net/http"
)

// Blocked returns the operator-facing reason for failures requiring intervention.
// Authentication refresh, rate limits and availability failures remain retryable.
func Blocked(err error) string {
	var status interface{ HTTPStatus() int }
	if errors.As(err, &status) {
		switch status.HTTPStatus() {
		case http.StatusBadRequest, http.StatusForbidden, http.StatusConflict, http.StatusUnprocessableEntity:
			return "upstream_rejected"
		}
	}
	return ""
}
