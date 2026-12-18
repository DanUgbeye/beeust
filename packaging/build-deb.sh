#!/usr/bin/env bash
# Build the Beeust .deb. Run from the repo root on Debian 13 (trixie), as root
# (the release workflow runs it in a debian:trixie container). Locally:
#
#   docker run --rm -v "$PWD":/src -w /src debian:trixie packaging/build-deb.sh
#
# Depends comes from the symbols the binaries actually use (dpkg-shlibdeps),
# not from the build system's versions: as of 0.3.0 that is glibc 2.39, GTK 4.12
# and libadwaita 1.5, so the package installs on Ubuntu 24.04 or newer and
# Debian 13 (tested in containers). If a change starts using newer symbols, the
# Depends line printed below goes up and 24.04 stops installing it, so check it
# when bumping dependencies. Writes dist/beeust_amd64.deb.
set -euo pipefail

export DEBIAN_FRONTEND=noninteractive
apt-get update -qq
apt-get install -y -qq --no-install-recommends \
  build-essential ca-certificates curl pkg-config clang dpkg-dev git \
  libpipewire-0.3-dev libadwaita-1-dev libgtk-4-dev nodejs npm >/dev/null

if ! command -v cargo >/dev/null; then
  curl -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal --default-toolchain stable
fi
export PATH="$HOME/.cargo/bin:$PATH"
command -v cargo-deb >/dev/null || cargo install cargo-deb --locked

(cd gnome-extension && npm ci --no-audit --no-fund && npm run build)

cargo build --release --locked -p beeust -p beeust-settings -p beeust-overlay
mkdir -p dist
cargo deb -p beeust --no-build --output dist/beeust_amd64.deb
for deb in dist/*.deb; do
  dpkg-deb --info "$deb"
  dpkg-deb --contents "$deb"
done
