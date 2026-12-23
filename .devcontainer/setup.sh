#!/usr/bin/env bash
set -e

# The bind-mounted workspace is owned by a different uid than the container user.
git config --global --add safe.directory /workspaces/spin-wheel
git config --global core.autocrlf false

cd /workspaces/spin-wheel
if [ -f Cargo.toml ]; then
	cargo fetch
fi
