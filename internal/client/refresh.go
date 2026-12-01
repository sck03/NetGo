package client

import (
	"net/http"
	"strconv"
	"time"
)

// nextRefresh avoids rotating on every poll when account expiry clips tokens.
// One check near expiry still observes an administrator extending the account.
func nextRefresh(now, previous, expires time.Time) time.Time {
	lead := 2 * time.Minute
	if !expires.After(previous) {
		lead = 30 * time.Second
	}
	next := expires.Add(-lead)
	if floor := now.Add(30 * time.Second); next.Before(floor) {
		next = floor
	}
	if next.After(expires) {
		next = expires
	}
	return next
}

type controlError struct {
	code       string
	retryAfter time.Duration
}

func (e *controlError) Error() string { return e.code }

func retryAfter(value string, now time.Time) time.Duration {
	if seconds, err := strconv.ParseInt(value, 10, 32); err == nil {
		return max(0, time.Duration(seconds)*time.Second)
	}
	if until, err := http.ParseTime(value); err == nil {
		return max(0, until.Sub(now))
	}
	return 0
}
