#!/bin/bash

## Installs what the agent needs.
## Run with bash: any failing step fails the image build,
## rather than shipping an image without its dependencies.

set -euo pipefail

apt-get update
# openssl makes the self signed certificate the agent serves with.
apt-get install -y curl ca-certificates openssl

rm -rf /var/lib/apt/lists/*

# Fail the build if a dependency is missing.
curl --version
openssl version
