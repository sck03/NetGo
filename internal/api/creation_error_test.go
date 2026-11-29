package api

import (
	"context"
	"encoding/json"
	"fmt"
	"net/http"
	"net/http/httptest"
	"netgo/internal/accounts"
	"testing"
)

func TestCreationUncertainPreservesOutcome(t *testing.T) {
	for _, cause := range []error{context.DeadlineExceeded, context.Canceled} {
		response := httptest.NewRecorder()
		failure(response, fmt.Errorf("%w: %w", accounts.ErrCreationUncertain, cause))
		var body map[string]string
		if err := json.Unmarshal(response.Body.Bytes(), &body); err != nil {
			t.Fatal(err)
		}
		if response.Code != http.StatusServiceUnavailable || body["error"] != "account_creation_uncertain" {
			t.Fatalf("lost creation outcome: %d %v", response.Code, body)
		}
	}
}
