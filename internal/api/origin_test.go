package api

import (
	"net/http"
	"net/http/httptest"
	"netgo/internal/site"
	"testing"
)

func TestBrowserOriginNormalizationAndRejection(t *testing.T) {
	s := &Server{Config: site.Config{Site: site.Profile{Origin: "https://SITE.EXAMPLE:443"}}}
	h := s.Handler()
	for _, tc := range []struct {
		values []string
		status int
	}{
		{nil, 200}, {[]string{"https://site.example"}, 200},
		{[]string{"https://other.example"}, 403}, {[]string{"https://site.example:10443"}, 403},
		{[]string{"null"}, 403}, {[]string{""}, 403},
		{[]string{"https://site.example", "https://site.example"}, 403},
	} {
		r := httptest.NewRequest(http.MethodGet, "/netgo/v2/health", nil)
		for _, value := range tc.values {
			r.Header.Add("Origin", value)
		}
		w := httptest.NewRecorder()
		h.ServeHTTP(w, r)
		if w.Code != tc.status {
			t.Fatalf("Origin %v: %d", tc.values, w.Code)
		}
	}
}
