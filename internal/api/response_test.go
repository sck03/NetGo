package api

import (
	"encoding/json"
	"fmt"
	"net/http"
	"net/http/httptest"
	"netgo/internal/model"
	"netgo/internal/remote"
	"os"
	"strings"
	"testing"
)

func TestRequestByteLimit(t *testing.T) {
	for _, size := range []int{MaxRequestBytes, MaxRequestBytes + 1} {
		req := httptest.NewRequest(http.MethodPut, "/", strings.NewReader("{}"+strings.Repeat(" ", size-2)))
		w := httptest.NewRecorder()
		err := body(w, req, &struct{}{})
		if size == MaxRequestBytes {
			if err != nil {
				t.Fatal(err)
			}
			continue
		}
		if err == nil {
			t.Fatal("oversized body accepted")
		}
		failure(w, err)
		if w.Code != http.StatusRequestEntityTooLarge || strings.TrimSpace(w.Body.String()) != `{"error":"request_too_large"}` {
			t.Fatal(w.Code, w.Body.String())
		}
	}
}

func TestConflictResponsePreservesDomain(t *testing.T) {
	data, err := os.ReadFile("../../tests/contracts/errors.json")
	if err != nil {
		t.Fatal(err)
	}
	var contracts []struct {
		Code   string
		Status int
	}
	if err = json.Unmarshal(data, &contracts); err != nil {
		t.Fatal(err)
	}
	domains := map[string]error{"account_conflict": model.ErrAccountConflict, "session_conflict": model.ErrConflict, "edit_conflict": model.ErrEditConflict}
	domains["remote_access_disabled"] = remote.ErrDisabled
	domains["remote_session_limit"] = remote.ErrLimit
	domains["remote_capacity_exceeded"] = remote.ErrCapacity
	for _, contract := range contracts {
		code, ok := domains[contract.Code]
		if !ok {
			t.Fatalf("unmapped domain error: %s", contract.Code)
		}
		w := httptest.NewRecorder()
		failure(w, fmt.Errorf("operation: %w", code))
		var body map[string]string
		if err := json.Unmarshal(w.Body.Bytes(), &body); err != nil {
			t.Fatal(err)
		}
		if w.Code != contract.Status || body["error"] != contract.Code {
			t.Fatalf("domain error lost: %d %v", w.Code, body)
		}
		if w.Code == http.StatusServiceUnavailable && w.Header().Get("Retry-After") != "1" {
			t.Fatal("missing capacity retry advice")
		}
	}
}
