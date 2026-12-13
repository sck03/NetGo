//go:build linux && container_smoke

// Run only through smoke.sh. The image supplies the server, CLI and entrypoint.
package container_test

import (
	"bytes"
	"context"
	"crypto/ed25519"
	"crypto/rand"
	"encoding/json"
	"fmt"
	"io"
	"net"
	"net/http"
	"netgo/internal/protocol"
	"os"
	"os/exec"
	"regexp"
	"strings"
	"sync/atomic"
	"syscall"
	"testing"
	"time"
)

func serve(t *testing.T, network, address string, handler http.Handler) {
	t.Helper()
	l, err := net.Listen(network, address)
	if err != nil {
		t.Fatal(err)
	}
	s := &http.Server{Handler: handler, ReadHeaderTimeout: 3 * time.Second}
	t.Cleanup(func() { s.Close() })
	go func() {
		if err := s.Serve(l); err != http.ErrServerClosed {
			t.Error(err)
		}
	}()
}

func dependencies(t *testing.T) *atomic.Bool {
	token := rand.Text()
	credential := fmt.Sprintf(`{"token":%q,"token_id":"test","user_id":"demo","expires_at":%q}`, token, time.Now().AddDate(1, 0, 0).UTC().Format(time.RFC3339))
	for path, data := range map[string]string{
		"/etc/netgo/native.secret":       rand.Text() + rand.Text(),
		"/var/lib/netgo/management.json": credential,
	} {
		if err := os.WriteFile(path, []byte(data), 0600); err != nil {
			t.Fatal(err)
		}
	}
	var online atomic.Bool
	online.Store(true)
	serve(t, "tcp", "127.0.0.1:8080", http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if r.Method != http.MethodGet || r.Header.Get("Authorization") != "Token "+token {
			w.WriteHeader(http.StatusUnauthorized)
			return
		}
		w.Header().Set("Content-Type", "application/json")
		switch r.URL.Path {
		case "/api/peers/replace-with-registered-routing-peer-id":
			fmt.Fprintf(w, `{"connected":%t}`, online.Load())
		case "/api/users":
			io.WriteString(w, `[{"id":"demo","status":"active","is_blocked":false}]`)
		default:
			http.NotFound(w, r)
		}
	}))
	helper := http.NewServeMux()
	helper.HandleFunc("POST /apply", func(w http.ResponseWriter, _ *http.Request) { w.WriteHeader(http.StatusOK) })
	serve(t, "unix", "/run/netgo-helper/helper.sock", helper)
	return &online
}

func startServer(t *testing.T) {
	t.Helper()
	var logs bytes.Buffer
	cmd := exec.Command("/usr/local/bin/netgo-entrypoint", "server")
	cmd.Stdout, cmd.Stderr = &logs, &logs
	if err := cmd.Start(); err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() {
		cmd.Process.Signal(syscall.SIGTERM)
		if err := cmd.Wait(); err != nil || bytes.Contains(logs.Bytes(), []byte(`"level":"ERROR"`)) {
			t.Errorf("server exit %v\n%s", err, logs.String())
		}
	})
	deadline := time.Now().Add(10 * time.Second)
	for {
		conn, err := net.DialTimeout("tcp", "127.0.0.1:8081", time.Second)
		if err == nil {
			conn.Close()
			return
		}
		if time.Now().After(deadline) {
			t.Fatal("server did not start", err)
		}
		time.Sleep(50 * time.Millisecond)
	}
}

func checkWeb(t *testing.T) {
	client := &http.Client{Timeout: 2 * time.Second}
	get := func(path string) []byte {
		t.Helper()
		res, err := client.Get("http://127.0.0.1:8081" + path)
		if err != nil {
			t.Fatal(err)
		}
		defer res.Body.Close()
		body, err := io.ReadAll(res.Body)
		if err != nil || res.StatusCode != 200 || len(body) == 0 {
			t.Fatalf("GET %s: %s, %v", path, res.Status, err)
		}
		if path == "/netgo/v2/health" {
			var h protocol.Health
			if json.Unmarshal(body, &h) != nil || h.Validate("lab") != nil || res.Header.Get(protocol.Header) != "2" {
				t.Fatal("invalid v2 handshake")
			}
		}
		return body
	}
	get("/netgo/v2/health")
	html := get("/")
	if !bytes.Contains(html, []byte(`id="app"`)) {
		t.Fatal("missing web app")
	}
	for _, suffix := range []string{"js", "css"} {
		path := regexp.MustCompile(`/assets/[\w.-]+\.` + suffix + `"`).FindString(string(html))
		if path == "" || bytes.HasPrefix(get(strings.TrimSuffix(path, `"`)), []byte("<!doctype")) {
			t.Fatal("missing asset", suffix)
		}
	}
}

func ctl(t *testing.T, wantError string, args ...string) {
	t.Helper()
	ctx, cancel := context.WithTimeout(t.Context(), 10*time.Second)
	defer cancel()
	out, err := exec.CommandContext(ctx, "/opt/netgo/current/netgoctl", args...).CombinedOutput()
	if (err != nil) != (wantError != "") || !strings.Contains(string(out), wantError) {
		t.Fatalf("%v: %v, %s", args, err, out)
	}
}

func TestServer(t *testing.T) {
	if os.Getpid() != 1 || os.Getuid() != 991 {
		t.Fatal("run via tests/container/smoke.sh inside the isolated container")
	}
	online := dependencies(t)
	var firstKey []byte
	for i, name := range []string{"start", "restart"} {
		if !t.Run(name, func(t *testing.T) {
			startServer(t)
			checkWeb(t)
			ctl(t, "", "server", "probe")
			key, err := os.ReadFile("/var/lib/netgo/netgo.db.remote-key")
			if err != nil || len(key) != ed25519.SeedSize {
				t.Fatal("missing or invalid signing key", err)
			}
			want := ""
			if i == 0 {
				firstKey = key
				online.Store(false)
				ctl(t, "routing peer disconnected", "server", "probe")
				online.Store(true)
				ctl(t, "", "server", "probe")
			} else {
				if !bytes.Equal(key, firstKey) {
					t.Fatal("signing key changed on restart")
				}
				want = "administrator bootstrap already completed"
			}
			ctl(t, want, "init-admin", "--admin-id", "demo", "--admin-alias", "demo", "--admin-email", "demo@example.invalid")
		}) {
			return
		}
	}
}
