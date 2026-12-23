## Builds the `komodo-agent` image from this checkout: compile, then the image Komodo Periphery runs in.
## Used by scripts/build-release.sh.

# Compile the agent, on the building machine's own architecture (see bin/compile.sh).
# On bookworm, older than the final image: this program is also installed on servers
# as it is, and needs a glibc there at least as new as the one it was linked with.
FROM --platform=$BUILDPLATFORM docker.io/library/rust:1.99.1-bookworm AS builder
WORKDIR /builder
COPY Cargo.toml Cargo.lock ./
COPY ./lib ./lib
COPY ./client/core/rs ./client/core/rs
COPY ./client/periphery ./client/periphery
COPY ./bin ./bin
ARG TARGETARCH
RUN bash ./bin/compile.sh komodo_periphery periphery

# Final Image
FROM docker.io/library/debian:trixie-slim

COPY ./bin/periphery/debian-deps.sh .
RUN bash ./debian-deps.sh && rm ./debian-deps.sh

COPY --from=builder /out/periphery /usr/local/bin/periphery

COPY ./bin/entrypoint.sh /usr/local/bin/entrypoint.sh
RUN chmod +x /usr/local/bin/entrypoint.sh

# Custom root CAs mounted to /usr/local/share/ca-certificates
ENV SSL_CERT_FILE="/etc/ssl/certs/ca-certificates.crt"
ENV SSL_CERT_DIR="/usr/local/share/ca-certificates"

EXPOSE 8120

# Config files mounted into /config are loaded when their whole name matches
# the default keyword `*config.*`, eg. /config/config.toml or /config/periphery.config.toml.
ENV PERIPHERY_CONFIG_PATHS="/config"
# Change the default in container to /config/keys to match Core.
# The environment overrides `private_key` in a config file: to change
# the key, set PERIPHERY_PRIVATE_KEY (or PERIPHERY_PRIVATE_KEY_FILE) on the container.
ENV PERIPHERY_PRIVATE_KEY="file:/config/keys/periphery.key"
# Periphery creates this file while connected to Core, and removes it on disconnect.
# Also overrides `health_file` in a config file, set PERIPHERY_HEALTH_FILE on the container instead.
ENV PERIPHERY_HEALTH_FILE="/tmp/periphery-healthy"

ENTRYPOINT [ "entrypoint.sh" ]
CMD [ "periphery" ]

# Healthy while Periphery has an active connection to Core (either direction).
# Can be disabled with `healthcheck: disable: true` in compose.
HEALTHCHECK --timeout=5s --start-period=30s --start-interval=1s \
  CMD test -f "$PERIPHERY_HEALTH_FILE"

LABEL org.opencontainers.image.description="Komodo Periphery"
LABEL org.opencontainers.image.licenses="GPL-3.0-or-later"
