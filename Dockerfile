# syntax=docker/dockerfile:1
FROM rust:1-bookworm AS build
WORKDIR /src
COPY . .
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/src/target \
    cargo build --release -p mailmux-server && cp target/release/mailmux /mailmux

FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates tini && rm -rf /var/lib/apt/lists/* \
    && useradd --system --uid 10001 --home /var/lib/mailmux mailmux && mkdir -p /var/lib/mailmux && chown mailmux /var/lib/mailmux
COPY --from=build /mailmux /usr/local/bin/mailmux
USER 10001
VOLUME /var/lib/mailmux
EXPOSE 8080
ENTRYPOINT ["/usr/bin/tini", "--", "/usr/local/bin/mailmux"]
CMD ["serve"]
