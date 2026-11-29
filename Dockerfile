FROM rust:1.85-bookworm AS builder
WORKDIR /build
COPY Cargo.toml Cargo.lock ./
RUN cargo fetch --locked
COPY src ./src
COPY assets ./assets
RUN cargo build --release --locked --bin cf-vps-sub

FROM debian:bookworm-slim
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates curl \
    && rm -rf /var/lib/apt/lists/* \
    && useradd --system --uid 10001 --home-dir /var/lib/cf-vps-sub --shell /usr/sbin/nologin cf-vps-sub \
    && install -d -m 0700 -o cf-vps-sub -g cf-vps-sub /var/lib/cf-vps-sub
COPY --from=builder /build/target/release/cf-vps-sub /usr/local/bin/cf-vps-sub
COPY assets/qrcode.LICENSE /usr/share/doc/cf-vps-sub/qrcode.LICENSE
USER cf-vps-sub
ENV CF_SUB_HOST=0.0.0.0 CF_SUB_PORT=6699 RUST_LOG=info
EXPOSE 6699
HEALTHCHECK --interval=30s --timeout=3s --start-period=5s --retries=3 CMD-SHELL base="${CF_SUB_BASE_PATH:-}"; while [ "${base%/}" != "$base" ]; do base=${base%/}; done; case "$base" in /*) ;; '') ;; *) base="/$base" ;; esac; curl -fsS "http://127.0.0.1:${CF_SUB_PORT:-6699}${base}/health" || exit 1
ENTRYPOINT ["/usr/local/bin/cf-vps-sub"]
