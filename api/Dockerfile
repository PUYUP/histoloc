# histoloc-api: Go (Gin) API with the SvelteKit build embedded. Build context: repo root.
FROM node:24-alpine AS web
WORKDIR /web
COPY web/package.json web/package-lock.json ./
RUN npm ci --no-audit --no-fund
COPY web/ ./
RUN npm run build

FROM golang:1-alpine AS api
WORKDIR /src
COPY api/go.mod api/go.sum ./
RUN go mod download
COPY api/ ./
RUN rm -rf web/dist
COPY --from=web /web/build ./web/dist
RUN CGO_ENABLED=0 go build -trimpath -ldflags="-s -w" -o /histoloc-api ./cmd/histoloc-api

FROM alpine:3
RUN adduser -D -u 10001 api
COPY --from=api /histoloc-api /usr/local/bin/histoloc-api
COPY db/migrations /migrations
ENV MIGRATIONS_DIR=/migrations LISTEN_ADDR=:8080 GIN_MODE=release
USER api
EXPOSE 8080
ENTRYPOINT ["histoloc-api"]
