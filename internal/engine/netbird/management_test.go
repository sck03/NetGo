package netbird

import (
	"context"
	"errors"
	"net/http"
	"net/http/httptest"
	"testing"
	"time"
)

type failedTransport struct{}

func (failedTransport) RoundTrip(*http.Request) (*http.Response, error) {
	return nil, errors.New("response lost")
}

func TestRequestFailureCertainty(t *testing.T) {
	server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		conn, _, err := w.(http.Hijacker).Hijack()
		if err != nil {
			t.Error(err)
			return
		}
		conn.Close()
	}))
	management := Management{URL: server.URL, Client: &http.Client{Timeout: time.Second}}
	_, err := management.Request(context.Background(), "POST", "/users", map[string]string{"name": "New"}, nil)
	var failure *RequestFailure
	if !errors.As(err, &failure) || !failure.RequestMayHaveCommitted() {
		t.Fatal("lost response treated as unsent", err)
	}
	server.Close()
	_, err = management.Request(context.Background(), "POST", "/users", nil, nil)
	if !errors.As(err, &failure) || failure.RequestMayHaveCommitted() {
		t.Fatal("connection failure treated as committed", err)
	}
	management.Client.Transport = failedTransport{}
	_, err = management.Request(context.Background(), "POST", "/users", nil, nil)
	if !errors.As(err, &failure) || !failure.RequestMayHaveCommitted() {
		t.Fatal("custom transport certainty inferred without evidence", err)
	}
}

func TestRequestCancellationPreservesCauseAndCertainty(t *testing.T) {
	server := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		<-r.Context().Done()
	}))
	defer server.Close()
	management := Management{URL: server.URL, Client: server.Client()}
	ctx, cancel := context.WithCancel(context.Background())
	cancel()
	_, err := management.Request(ctx, "POST", "/users", nil, nil)
	var failure *RequestFailure
	if !errors.Is(err, context.Canceled) || !errors.As(err, &failure) || failure.RequestMayHaveCommitted() {
		t.Fatalf("cancelled unsent request lost cause/certainty: %v", err)
	}
	ctx, cancel = context.WithTimeout(context.Background(), 100*time.Millisecond)
	defer cancel()
	_, err = management.Request(ctx, "POST", "/users", nil, nil)
	if !errors.Is(err, context.DeadlineExceeded) || !errors.As(err, &failure) || !failure.RequestMayHaveCommitted() {
		t.Fatalf("sent request timeout lost cause/uncertainty: %v", err)
	}
}
