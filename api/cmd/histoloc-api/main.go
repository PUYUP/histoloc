package main

import (
	"context"
	"io/fs"
	"log"
	"os"
	"os/signal"
	"strconv"
	"syscall"
	"time"

	"net/http"

	"histoloc/api/internal/accounts"
	"histoloc/api/internal/server"
	"histoloc/api/internal/store"
	"histoloc/api/web"
)

func env(k, def string) string {
	if v := os.Getenv(k); v != "" {
		return v
	}
	return def
}

func envInt(k string, def int) int {
	if v, err := strconv.Atoi(os.Getenv(k)); err == nil {
		return v
	}
	return def
}

func envDur(k string, def time.Duration) time.Duration {
	if v, err := time.ParseDuration(os.Getenv(k)); err == nil {
		return v
	}
	return def
}

func main() {
	ctx, stop := signal.NotifyContext(context.Background(), os.Interrupt, syscall.SIGTERM)
	defer stop()

	st, err := store.Open(ctx, env("DATABASE_URL", "postgres://histoloc:histoloc@localhost:5432/histoloc"))
	if err != nil {
		log.Fatalf("db: %v", err)
	}
	if err := st.Migrate(ctx, env("MIGRATIONS_DIR", "../db/migrations")); err != nil {
		log.Fatalf("migrate: %v", err)
	}

	// frontend: embedded build, or a directory on disk while developing (WEB_DIR=../web/build)
	var webFS fs.FS = web.FS()
	if d := os.Getenv("WEB_DIR"); d != "" {
		webFS = os.DirFS(d)
	}

	srv := server.New(st, server.Config{
		MaxRepoSizeMB:   int64(envInt("MAX_REPO_SIZE_MB", 2048)),
		RefreshCooldown: envDur("REFRESH_COOLDOWN", 10*time.Minute),
		SubmitPerHour:   envInt("SUBMIT_PER_HOUR", 5),
		GitHubToken:     os.Getenv("GITHUB_TOKEN"),
	}, webFS)

	// periodic sync sweep (curated repos every CURATED_SYNC_INTERVAL, viewed user repos daily)
	go func() {
		every := envDur("CURATED_SYNC_INTERVAL", 6*time.Hour)
		t := time.NewTicker(time.Minute)
		defer t.Stop()
		for {
			if n, err := st.ScheduleSyncs(ctx, every); err != nil {
				log.Printf("schedule: %v", err)
			} else if n > 0 {
				log.Printf("schedule: queued %d sync job(s)", n)
			}
			select {
			case <-ctx.Done():
				return
			case <-t.C:
			}
		}
	}()

	go srv.KeepWarm(ctx)
	go accounts.New(st, os.Getenv("GITHUB_TOKEN")).Run(ctx)

	hs := &http.Server{Addr: env("LISTEN_ADDR", ":8080"), Handler: srv.Router(), ReadHeaderTimeout: 10 * time.Second}
	go func() {
		<-ctx.Done()
		sctx, cancel := context.WithTimeout(context.Background(), 5*time.Second)
		defer cancel()
		_ = hs.Shutdown(sctx)
	}()
	log.Printf("histoloc-api listening on %s", hs.Addr)
	if err := hs.ListenAndServe(); err != nil && err != http.ErrServerClosed {
		log.Fatal(err)
	}
}
