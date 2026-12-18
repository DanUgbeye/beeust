#!/usr/bin/env bash
# Run a packaging script inside a container on a clean copy of this checkout,
# so the container's root-owned build never lands in your own target/ or
# node_modules/. Whatever the script writes to dist/ is copied back to dist/.
#
#   packaging/in-container.sh fedora:43 packaging/build-rpm.sh
#   packaging/in-container.sh debian:trixie packaging/build-deb.sh
#
# Set CONTAINER=podman to use podman instead of docker.
set -euo pipefail

image=${1:?usage: in-container.sh IMAGE SCRIPT}
script=${2:?usage: in-container.sh IMAGE SCRIPT}
engine=${CONTAINER:-docker}
root=$(git rev-parse --show-toplevel)
mkdir -p "$root/dist"

"$engine" run --rm \
  -v "$root":/src:ro \
  -v "$root/dist":/out \
  "$image" bash -euo pipefail -c "
    mkdir /build && cd /src
    tar --exclude=./target --exclude=./dist --exclude='*/node_modules' --exclude=./.git -cf - . | tar -xf - -C /build
    cd /build && $script
    cp dist/* /out/
    chown $(id -u):$(id -g) /out/*
  "
