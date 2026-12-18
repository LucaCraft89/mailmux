# syntax=docker/dockerfile:1

# 1. Flutter web app (served by the server itself, same origin)
FROM ghcr.io/cirruslabs/flutter:stable AS web
WORKDIR /app
COPY app/pubspec.yaml app/pubspec.lock ./
RUN flutter pub get
COPY app/ ./
# No CDN: CanvasKit and fonts are bundled so the strict CSP holds and nothing leaks to Google.
RUN flutter build web --release --no-web-resources-cdn

# 2. Rust server
FROM rust:1-bookworm AS build
WORKDIR /src
COPY . .
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/src/target \
    cargo build --release -p mailmux-server && cp target/release/mailmux /mailmux

# 3. Runtime
FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates tini && rm -rf /var/lib/apt/lists/* \
    && useradd --system --uid 10001 --home /var/lib/mailmux mailmux && mkdir -p /var/lib/mailmux && chown mailmux /var/lib/mailmux
COPY --from=build /mailmux /usr/local/bin/mailmux
COPY --from=web /app/build/web /usr/share/mailmux/web
USER 10001
VOLUME /var/lib/mailmux
EXPOSE 8080
ENTRYPOINT ["/usr/bin/tini", "--", "/usr/local/bin/mailmux"]
CMD ["serve"]
