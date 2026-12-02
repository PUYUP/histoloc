# histoloc-scanner: Rust worker that counts lines of code
FROM rust:1-slim-trixie AS build
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY src ./src
RUN cargo build --release --locked

# trixie ships git >= 2.45 (needed for GIT_NO_LAZY_FETCH)
FROM debian:trixie-slim
RUN apt-get update \
 && apt-get install -y --no-install-recommends git ca-certificates \
 && rm -rf /var/lib/apt/lists/* \
 && useradd --system --uid 10001 --create-home scanner \
 && mkdir /data && chown scanner /data
COPY --from=build /src/target/release/histoloc-scanner /usr/local/bin/
USER scanner
ENV DATA_DIR=/data
ENTRYPOINT ["histoloc-scanner"]
CMD ["worker"]
