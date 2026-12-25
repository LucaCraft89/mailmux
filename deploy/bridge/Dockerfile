# Proton Mail Bridge from Proton's own package, without its window
# (docs/accounts/proton.md). It updates itself in the volume; Proton signs those
# updates and Bridge checks them.
#
# The checksum was taken after checking the package's signature
# (https://proton.me/download/bridge/bridge_pubkey.gpg, key
# D51E 64D3 E63E DC3E EF78 64CE E2C7 5D68 E623 4B07).
FROM debian:bookworm-slim
ARG BRIDGE_VERSION=3.27.2-1
ARG BRIDGE_SHA256=cf08332dcc4a332c3592476855e2007e6daadbcdac11fab6af83470a3255a8dc
ADD --checksum=sha256:${BRIDGE_SHA256} https://proton.me/download/bridge/protonmail-bridge_${BRIDGE_VERSION}_amd64.deb /tmp/bridge.deb
RUN apt-get update \
    && apt-get install -y --no-install-recommends /tmp/bridge.deb ca-certificates gnupg pass socat tini \
    && rm -rf /var/lib/apt/lists/* /tmp/bridge.deb
COPY --chmod=755 entrypoint.sh /usr/local/bin/entrypoint
RUN install -d -o 65532 -g 65532 -m 700 /data
ENV HOME=/data
USER 65532:65532
VOLUME /data
EXPOSE 2143 2025
ENTRYPOINT ["tini", "-g", "--", "/usr/local/bin/entrypoint"]
CMD ["serve"]
