#!/usr/bin/env bash

## Builds everything there is to install, from this checkout:
##
##   scripts/build-release.sh [--arch amd64|arm64]
##
## Needs podman, or docker with buildx. Rust and Node are not needed: everything compiles in
## containers. Nothing is published: the files are copied to the servers by hand.
##
## Writes release/<version>/ (release/<version>-<arch> for another architecture than amd64),
## once everything is built. It takes the place of an earlier build of the same version:
##   komodo-core.tar                       the image of Core, for 'podman load -i' / 'docker load -i'
##   komodo-agent.tar                      the image of the agent, the same way
##   periphery                             the agent as a program, to install with systemd
##   setup-periphery.py, periphery.config.toml   what installs that program (see scripts/readme.md)
##   SHA256SUMS                            check the copied files with 'sha256sum -c SHA256SUMS'
##
## The images are named komodo-core:<version> and komodo-agent:<version>, as the compose files
## name them, with -<arch> behind the version for another architecture than amd64. The last
## built ones also stay in the podman / docker of this machine.

set -euo pipefail

usage="usage: scripts/build-release.sh [--arch amd64|arm64]"

case "$(uname -m)" in
  x86_64) machine=amd64 ;;
  aarch64 | arm64) machine=arm64 ;;
  *) machine="$(uname -m)" ;;
esac
arch="${machine}"

while [ $# -gt 0 ]; do
  case "$1" in
    --arch) arch="${2:-}"; shift 2 || { echo "${usage}" >&2; exit 1; } ;;
    --arch=*) arch="${1#--arch=}"; shift ;;
    -h | --help) echo "${usage}"; exit 0 ;;
    *) echo "${usage}" >&2; exit 1 ;;
  esac
done
case "${arch}" in
  amd64 | arm64) ;;
  *) echo "Can't build for the architecture '${arch}'. ${usage}" >&2; exit 1 ;;
esac

cd "$(dirname "${BASH_SOURCE[0]}")/.."

version="$(sed -n '/^\[workspace\.package\]/,/^\[/ s/^version *= *"\([^"]*\)".*$/\1/p' Cargo.toml)"
[ -n "${version}" ] || { echo "No version found in [workspace.package] of Cargo.toml" >&2; exit 1; }

command -v sha256sum >/dev/null || { echo "Building needs sha256sum (GNU coreutils)" >&2; exit 1; }

if command -v podman >/dev/null; then
  engine=podman
  # The docker format, as the other one podman has drops the images' health checks.
  # Without layers, a build leaves only its image behind, not gigabytes of compile stages.
  build=(podman build --format docker --layers=false)
elif command -v docker >/dev/null; then
  engine=docker
  # Without provenance, as that makes an image an index some 'load' commands can't read.
  build=(docker buildx build --load --provenance=false)
else
  echo "Building needs podman or docker" >&2
  exit 1
fi

# The programs compile on this machine's own architecture, but the last steps
# of the images run commands of the architecture they are for.
if [ "${arch}" != "${machine}" ] && ! "${engine}" run --rm --platform "linux/${arch}" \
  docker.io/library/debian:trixie-slim true; then
  echo "This machine can't run ${arch} containers. Install QEMU's user emulation for it" \
    "(Fedora: qemu-user-static, Debian and Ubuntu: qemu-user-static and binfmt-support), then try again." >&2
  exit 1
fi

# Of the folder and of the images: those of one architecture don't replace the other's.
tag="${version}"
[ "${arch}" = amd64 ] || tag="${tag}-${arch}"
out="release/${tag}"

# Everything is written to a folder beside it, renamed at the end: a build which fails
# leaves an earlier release as it was, and nothing half done to mistake for a release.
mkdir -p release
work="$(mktemp -d "${out}.building.XXXXXX")"
container=""
clean_up() {
  [ -z "${container}" ] || "${engine}" rm "${container}" >/dev/null || true
  # Stopped before the new release took the place of the earlier one.
  if [ -e "${work}/earlier" ] && [ ! -e "${out}" ] && ! mv -T "${work}/earlier" "${out}"; then
    echo "The earlier release is in ${work}/earlier" >&2
    return
  fi
  rm -rf "${work}"
}
trap clean_up EXIT
new="${work}/new"
mkdir "${new}"

# build <image> <Dockerfile>
build() {
  # The full name is what docker shortens to komodo-core. Podman would name
  # it localhost/komodo-core otherwise, which docker doesn't find after a load.
  local image="docker.io/library/$1:${tag}"
  echo "== Building $1:${tag} for ${arch} with ${engine}"
  "${build[@]}" --platform "linux/${arch}" -f "$2" -t "${image}" .
  "${engine}" save -o "${new}/$1.tar" "${image}"
}
build komodo-core bin/core/aio.Dockerfile
build komodo-agent bin/periphery/aio.Dockerfile

# The program is the one in the agent image. The container is only created, never started.
container="$("${engine}" create --platform "linux/${arch}" "docker.io/library/komodo-agent:${tag}")"
"${engine}" cp "${container}:/usr/local/bin/periphery" "${new}/periphery"

cp scripts/setup-periphery.py config/periphery.config.toml "${new}/"
(cd "${new}" && sha256sum komodo-core.tar komodo-agent.tar periphery setup-periphery.py periphery.config.toml >SHA256SUMS)

if [ -e "${out}" ]; then
  mv "${out}" "${work}/earlier"
fi
# -T: fails, rather than moves into it, when another run just wrote its release there.
mv -T "${new}" "${out}"

echo "== Built ${out}"
ls -l "${out}"
