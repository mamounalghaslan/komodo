#!/bin/sh

## Tegu Core container healthcheck.
## Checks the Core `/version` route on the local server.
##
## Uses the TEGU_PORT and TEGU_SSL_ENABLED environment variables, else their
## names up to 2.4, KOMODO_PORT and KOMODO_SSL_ENABLED.
## The prefixes are those of bin/core/src/config/env.rs.
## If SSL is enabled through a mounted config file instead, the plain http
## request fails and the https request (self signed certs allowed) is tried.

port="${TEGU_PORT:-${KOMODO_PORT:-9120}}"
ssl_enabled="${TEGU_SSL_ENABLED:-$KOMODO_SSL_ENABLED}"

if [ "$ssl_enabled" = "true" ]; then
  exec curl -fsSk "https://localhost:${port}/version"
fi

curl -fs "http://localhost:${port}/version" \
  || curl -fsSk "https://localhost:${port}/version"
