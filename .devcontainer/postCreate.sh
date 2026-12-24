#!/bin/sh

cargo install typeshare-cli

sudo mkdir -p /etc/tegu/keys
sudo chown -R $(whoami) /etc/tegu

sudo mkdir -p /config/keys
sudo chown -R $(whoami) /config
