#!/bin/bash

## Compiles one program of the workspace, for the architecture its image
## is built for (TARGETARCH). Used by bin/*/aio.Dockerfile, whose compile
## stage always runs on the building machine's own architecture:
## for another one, this installs a cross compiler.
##
##   compile.sh <package> <program>    writes /out/<program>

set -euo pipefail

package="$1"
program="$2"

case "${TARGETARCH}" in
  amd64) arch=x86_64 gcc=x86-64-linux-gnu ;;
  arm64) arch=aarch64 gcc=aarch64-linux-gnu ;;
  *)
    echo "Komodo isn't built for the architecture '${TARGETARCH}', only for amd64 and arm64" >&2
    exit 1
    ;;
esac
target="${arch}-unknown-linux-gnu"

if [ "${TARGETARCH}" != "$(dpkg --print-architecture)" ]; then
  apt-get update
  apt-get install -y --no-install-recommends "gcc-${gcc}" "libc6-dev-${TARGETARCH}-cross"
  rustup target add "${target}"
  export "CARGO_TARGET_${arch^^}_UNKNOWN_LINUX_GNU_LINKER=${gcc}-gcc"
fi

# The programs are installed without their symbols.
export CARGO_PROFILE_RELEASE_STRIP=symbols

cargo build --locked --release --target "${target}" -p "${package}"

install -D "target/${target}/release/${program}" "/out/${program}"
