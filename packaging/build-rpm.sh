#!/usr/bin/env bash
# Build the Beeust .rpm (Fedora, RHEL-family, openSUSE). Run from the repo
# root on Fedora 43, as root (the release workflow runs it in a fedora:43
# container). Locally, without touching your own target/ folder:
#
#   packaging/in-container.sh fedora:43 packaging/build-rpm.sh
#
# Requires come from the sonames and glibc symbol versions the binaries
# actually use, not from package names, so one .rpm serves every RPM distro
# that has new enough libraries. The script prints them; check the highest
# GLIBC_ version against the oldest distro we list (docs/linux-support.md)
# when bumping dependencies. Writes dist/beeust.x86_64.rpm.
set -euo pipefail

dnf install -y --setopt=install_weak_deps=False --setopt=max_parallel_downloads=10 \
  --disablerepo=fedora-cisco-openh264 \
  gcc clang pkgconf-pkg-config rpm-build git curl ca-certificates \
  pipewire-devel libadwaita-devel gtk4-devel nodejs npm

if ! command -v cargo >/dev/null; then
  curl -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal --default-toolchain stable
fi
export PATH="$HOME/.cargo/bin:$PATH"
command -v cargo-generate-rpm >/dev/null || cargo install cargo-generate-rpm --locked

(cd gnome-extension && npm ci --no-audit --no-fund && npm run build)

cargo build --release --locked -p beeust -p beeust-settings -p beeust-overlay
mkdir -p dist
cargo generate-rpm -p crates/beeust --output dist/beeust.x86_64.rpm
for rpm in dist/*.rpm; do
  rpm -qpi "$rpm"
  echo "--- requires"
  rpm -qpR "$rpm"
  echo "--- files"
  rpm -qpl "$rpm"
done
