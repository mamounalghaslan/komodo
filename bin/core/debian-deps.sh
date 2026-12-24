#!/bin/bash

## Core deps installer.
## Run with bash: any failing step fails the image build,
## rather than shipping an image without its dependencies.

set -euo pipefail

apt-get update
apt-get install -y curl ca-certificates iproute2

rm -rf /var/lib/apt/lists/*

# Fail the build if a dependency is missing.
curl --version
ip -V
