package main

import (
	"context"
	"log/slog"
	"netgo/internal/engine/netbird"
	"time"
)

func maintainCredentials(ctx context.Context, m *netbird.Management) {
	ticker := time.NewTicker(time.Hour)
	defer ticker.Stop()
	for {
		attempt, cancel := context.WithTimeout(ctx, 30*time.Second)
		if err := m.MaintainCredential(attempt, time.Now()); err != nil && ctx.Err() == nil {
			slog.Error("management credential maintenance failed", "error", err)
		}
		cancel()
		select {
		case <-ctx.Done():
			return
		case <-ticker.C:
		}
	}
}
