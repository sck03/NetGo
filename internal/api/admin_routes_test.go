package api

import (
	"encoding/json"
	"net/http"
	"os"
	"strings"
	"testing"
)

func TestAdminConsoleRoutes(t *testing.T) {
	data, err := os.ReadFile("../../tests/contracts/admin-routes.json")
	if err != nil {
		t.Fatal(err)
	}
	var calls map[string]struct{ Route string }
	if err := json.Unmarshal(data, &calls); err != nil {
		t.Fatal(err)
	}
	// The console also uses two endpoints shared with native clients.
	routes := make(map[string]bool)
	new(Server).securedRoutes(func(pattern string, admin bool, _ http.HandlerFunc) {
		_, path, _ := strings.Cut(pattern, " ")
		if admin != strings.HasPrefix(path, "/netgo/v2/admin/") {
			t.Errorf("unexpected admin flag for %s", pattern)
		}
		if admin || pattern == "GET /netgo/v2/site" || pattern == "DELETE /netgo/v2/remote/sessions/{id}" {
			routes[pattern] = true
		}
	})
	for name, call := range calls {
		pattern, _, _ := strings.Cut(call.Route, "?")
		if !routes[pattern] {
			t.Errorf("%s: unregistered or duplicate console route %s", name, pattern)
		}
		delete(routes, pattern)
	}
	for pattern := range routes {
		t.Errorf("no console method covers %s", pattern)
	}
}
