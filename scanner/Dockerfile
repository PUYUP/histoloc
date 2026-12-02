# histoloc-scanner: Rust worker that counts lines of code
FROM rust:1-slim-trixie AS build
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY src ./src
# Crates and compiled dependencies live in BuildKit caches, so a source change only rebuilds
# this crate. `touch` because cargo compares mtimes, which COPY keeps from the host. The cache
# is not part of the image: the binary has to be copied out of it.
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/src/target,sharing=locked \
    touch src/main.rs \
 && cargo build --release --locked \
 && cp target/release/histoloc-scanner /usr/local/bin/

# trixie ships git >= 2.45 (needed for GIT_NO_LAZY_FETCH)
FROM debian:trixie-slim
RUN apt-get update \
 && apt-get install -y --no-install-recommends git ca-certificates \
 && rm -rf /var/lib/apt/lists/* \
 && useradd --system --uid 10001 --create-home scanner \
 && mkdir /data && chown scanner /data
COPY --from=build /usr/local/bin/histoloc-scanner /usr/local/bin/
USER scanner
ENV DATA_DIR=/data
ENTRYPOINT ["histoloc-scanner"]
CMD ["worker"]
