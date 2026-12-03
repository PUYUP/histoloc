DB ?= postgres://histoloc:histoloc@localhost:5432/histoloc

.PHONY: all web api scanner test test-db up down dev-db dev-api dev-scanner dev-web poc-laravel poc-chromium-refs poc-chromium-head

all: web api scanner

web:                     ## build SvelteKit and copy it into the Go embed dir
	cd web && npm ci --no-audit --no-fund && npm run build
	rm -rf api/web/dist && cp -r web/build api/web/dist

api:
	cd api && go build -o ../bin/histoloc-api ./cmd/histoloc-api

scanner:
	cd scanner && cargo build --release
	mkdir -p bin && cp scanner/target/release/histoloc-scanner bin/

test:
	cd scanner && cargo test --release
	cd api && go vet ./... && go test ./...
	cd web && npm test

test-db:                 ## tests that need Postgres, in a throw-away container
	docker run -d --rm --name histoloc-test-pg -e POSTGRES_PASSWORD=test -p 127.0.0.1:55432:5432 postgres:17-alpine
	trap 'docker stop histoloc-test-pg >/dev/null' EXIT; \
	  until docker exec histoloc-test-pg psql -h 127.0.0.1 -U postgres -qc 'select 1' >/dev/null 2>&1; do sleep 1; done; \
	  cat db/migrations/*.sql | docker exec -i histoloc-test-pg psql -U postgres -q -v ON_ERROR_STOP=1 && \
	  export TEST_DATABASE_URL=postgres://postgres:test@127.0.0.1:55432/postgres; \
	  (cd api && go test -count=1 ./...) && cd scanner && cargo test --release -- --ignored

up:                      ## whole stack in docker -> http://localhost:8080
	docker compose up -d --build

down:
	docker compose down

# --- local development (4 terminals) ---------------------------------------
dev-db:
	docker run --rm --name histoloc-pg -e POSTGRES_USER=histoloc -e POSTGRES_PASSWORD=histoloc \
	  -e POSTGRES_DB=histoloc -p 5432:5432 postgres:17-alpine
dev-api: api
	DATABASE_URL=$(DB) MIGRATIONS_DIR=db/migrations WEB_DIR=web/build ./bin/histoloc-api
dev-scanner: scanner
	DATABASE_URL=$(DB) DATA_DIR=./data ./bin/histoloc-scanner worker
dev-web:
	cd web && API_URL=http://localhost:8080 npm run dev

# --- PoC measurements (no database needed) ----------------------------------
poc-laravel: scanner
	./bin/histoloc-scanner measure --url https://github.com/laravel/framework.git \
	  --rev v12.0.0 --rev v12.1.0 --component-root src/Illuminate
poc-chromium-refs: scanner
	./bin/histoloc-scanner refs --url https://github.com/chromium/chromium.git \
	  --pattern '^\d+\.0\.\d+\.0$$'
poc-chromium-head: scanner   ## ~2.4 GB download, ~8 min, ~50 MB peak disk, ~650 MB RAM
	/usr/bin/time ./bin/histoloc-scanner measure --url https://github.com/chromium/chromium.git --rev HEAD
poc-chromium-two: scanner    ## two consecutive milestones: measures the incremental (memo) cost
	/usr/bin/time ./bin/histoloc-scanner measure --url https://github.com/chromium/chromium.git \
	  --rev 159.0.8148.0 --rev 160.0.8194.0

verify:                      ## golden test: batch rescan (fresh memo) must equal stored stats; SOURCE=2
	docker compose run --rm --no-deps -e DATA_DIR=/tmp/v --entrypoint histoloc-scanner scanner \
	  verify --source-id $(or $(SOURCE),2) --limit 400 --batch 100

verify-diff: scanner         ## golden test: our line diff vs git diff --numstat on real Laravel history
	./bin/histoloc-scanner verify-diff --url https://github.com/laravel/framework.git --branch 13.x --limit 500
