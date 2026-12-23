## Builds the `komodo-core` image from this checkout: compile, then the image Komodo Core runs in.
## Used by scripts/build-release.sh.

# Compile Core, on the building machine's own architecture (see bin/compile.sh).
FROM --platform=$BUILDPLATFORM docker.io/library/rust:1.99.1-bookworm AS core-builder
WORKDIR /builder
COPY Cargo.toml Cargo.lock ./
COPY ./lib ./lib
COPY ./client/core/rs ./client/core/rs
COPY ./client/periphery ./client/periphery
COPY ./bin ./bin
ARG TARGETARCH
RUN bash ./bin/compile.sh komodo_core core

# Build UI (the same files for every architecture)
FROM --platform=$BUILDPLATFORM docker.io/library/node:26-alpine AS ui-builder
WORKDIR /builder
COPY ./ui ./ui
COPY ./client/core/ts ./client/core/ts
RUN cd client/core/ts && npm ci && npm run build
RUN cd ui && npm ci && npm run build

# Final Image
FROM docker.io/library/debian:trixie-slim

COPY ./bin/core/debian-deps.sh .
RUN bash ./debian-deps.sh && rm ./debian-deps.sh

# Setup an application directory
WORKDIR /app

# Copy
COPY ./config/core.config.toml /config/.default.config.toml
COPY --from=ui-builder /builder/ui/dist /app/ui
COPY --from=core-builder /out/core /usr/local/bin/core

COPY ./bin/entrypoint.sh /usr/local/bin/entrypoint.sh
COPY ./bin/core/healthcheck.sh /usr/local/bin/healthcheck.sh
RUN chmod +x /usr/local/bin/entrypoint.sh /usr/local/bin/healthcheck.sh

# Custom root CAs mounted to /usr/local/share/ca-certificates
ENV SSL_CERT_FILE="/etc/ssl/certs/ca-certificates.crt"
ENV SSL_CERT_DIR="/usr/local/share/ca-certificates"

# Hint at the port
EXPOSE 9120

ENTRYPOINT [ "entrypoint.sh" ]
CMD [ "core" ]

# Healthy while the Core /version route responds.
# Honors KOMODO_PORT / KOMODO_SSL_ENABLED, see ./bin/core/healthcheck.sh
HEALTHCHECK --timeout=5s --start-period=30s --start-interval=1s \
  CMD healthcheck.sh

LABEL org.opencontainers.image.description="Komodo Core"
LABEL org.opencontainers.image.licenses="GPL-3.0-or-later"
