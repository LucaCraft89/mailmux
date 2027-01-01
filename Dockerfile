# syntax=docker/dockerfile:1

# 1. Flutter web app (served by the server itself, same origin).
# Flutter is fetched at a pinned release: prebuilt Flutter images lag behind.
# Keep FLUTTER_VERSION in step with the SDK constraint in app/pubspec.yaml.
FROM buildpack-deps:bookworm AS web
ARG FLUTTER_VERSION=3.50.3
RUN git clone --depth 1 --branch "$FLUTTER_VERSION" https://github.com/flutter/flutter.git /opt/flutter
# Flutter's archives name owners that do not exist where Docker runs in an
# unprivileged container: tar must not try to keep them.
ENV PATH=/opt/flutter/bin:$PATH FLUTTER_SUPPRESS_ANALYTICS=true TAR_OPTIONS=--no-same-owner
RUN flutter --disable-analytics && flutter precache --web --no-android --no-ios --no-linux --no-windows --no-macos
WORKDIR /app
COPY app/pubspec.yaml app/pubspec.lock ./
RUN flutter pub get
COPY app/ ./
# No CDN: CanvasKit and fonts are bundled so the strict CSP holds and nothing leaks to Google.
COPY Cargo.toml /
RUN flutter build web --release --no-web-resources-cdn \
    --dart-define=MAILMUX_VERSION="$(sed -n 's/^version = "\(.*\)"/\1/p' /Cargo.toml | head -1)" \
    && sh tool/web_fonts.sh build/web

# 2. Rust server
FROM rust:1-bookworm AS build
WORKDIR /src
COPY . .
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/src/target \
    cargo build --release -p mailmux-server && cp target/release/mailmux /mailmux \
    && mkdir /var-lib-mailmux

# 3. Optional runtime that also reads scans (docs/install/extras.md). Not
# distroless: Tesseract and Poppler need Debian's libraries.
FROM debian:bookworm-slim AS ocr
ARG OCR_LANGUAGES=eng+ita
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates poppler-utils tesseract-ocr \
       $(echo "$OCR_LANGUAGES" | tr '+_' '\n-' | sed 's/^/tesseract-ocr-/') \
    && rm -rf /var/lib/apt/lists/*
ENV MAILMUX_OCR=$OCR_LANGUAGES
COPY --from=build /mailmux /usr/local/bin/mailmux
COPY --from=web /app/build/web /usr/share/mailmux/web
COPY --from=build --chown=65532:65532 /var-lib-mailmux /var/lib/mailmux
USER 65532:65532
VOLUME /var/lib/mailmux
EXPOSE 8080
ENTRYPOINT ["/usr/local/bin/mailmux"]
CMD ["serve"]

# 4. Standard runtime: distroless (glibc + CA certificates, no shell, no package
# manager), matching the bookworm build stage. Runs as uid 65532 ("nonroot").
# No init needed: the server handles SIGTERM itself and reaps the children
# it starts to read attachments.
FROM gcr.io/distroless/cc-debian12:nonroot AS standard
COPY --from=build /mailmux /usr/local/bin/mailmux
COPY --from=web /app/build/web /usr/share/mailmux/web
# Created here so a fresh named volume inherits the nonroot owner.
COPY --from=build --chown=65532:65532 /var-lib-mailmux /var/lib/mailmux
VOLUME /var/lib/mailmux
EXPOSE 8080
ENTRYPOINT ["/usr/local/bin/mailmux"]
CMD ["serve"]
