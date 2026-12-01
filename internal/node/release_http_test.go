package node

import (
	"context"
	"errors"
	"io"
	"net/http"
	"net/http/httptest"
	"strings"
	"testing"
	"time"
)

func TestReleaseRequestCancellation(t *testing.T) {
	for _, body := range []bool{false, true} {
		t.Run(map[bool]string{false: "headers", true: "body"}[body], func(t *testing.T) {
			entered := make(chan struct{})
			server := httptest.NewTLSServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
				if body {
					w.WriteHeader(http.StatusOK)
					w.(http.Flusher).Flush()
				}
				close(entered)
				<-r.Context().Done()
			}))
			defer server.Close()
			previous := releaseHTTP
			releaseHTTP = server.Client()
			defer func() { releaseHTTP = previous }()
			ctx, cancel := context.WithCancel(context.Background())
			defer cancel()
			result := make(chan error, 1)
			go func() {
				response, err := releaseRequest(ctx, server.URL)
				if err == nil {
					defer response.Body.Close()
					_, err = io.ReadAll(response.Body)
				}
				result <- err
			}()
			select {
			case <-entered:
			case <-time.After(3 * time.Second):
				t.Fatal("request did not start")
			}
			cancel()
			select {
			case err := <-result:
				if !errors.Is(err, context.Canceled) {
					t.Fatalf("expected cancellation, got %v", err)
				}
			case <-time.After(3 * time.Second):
				t.Fatal("cancelled release request stayed blocked")
			}
		})
	}
}

func TestReleaseRejectsInsecureDownloadAndRedirect(t *testing.T) {
	if _, err := releaseRequest(context.Background(), "http://localhost/release"); err == nil {
		t.Fatal("insecure URL accepted")
	}
	server := httptest.NewTLSServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		http.Redirect(w, r, "http://localhost/release", http.StatusFound)
	}))
	defer server.Close()
	previous := releaseHTTP
	client := server.Client()
	client.CheckRedirect = previous.CheckRedirect
	releaseHTTP = client
	defer func() { releaseHTTP = previous }()
	if _, err := releaseRequest(context.Background(), server.URL); err == nil || !strings.Contains(err.Error(), "下载重定向不安全") {
		t.Fatalf("insecure redirect accepted: %v", err)
	}
}
