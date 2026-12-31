#!/bin/sh
# linux-test-in-docker.sh: builds and tests Flockbar on Linux, from a Mac
# (or any computer with Docker).
#
# WHAT IT DOES
#   Most of Flockbar's Linux code can't run on a Mac. This builds a small
#   Linux (Debian) container with Rust and the tray app's libraries, then
#   runs the same checks as CI's Linux job inside it:
#     1. cargo fmt --check (the code is formatted)
#     2. cargo clippy, with and without the tray app (no warnings)
#     3. cargo test, with and without the tray app
#     4. a release build, and scripts/smoke-test.sh against it
#     5. ShellCheck on install.sh and scripts/*.sh
#   It uses Rust 1.95, the oldest version Flockbar supports, so it also
#   catches code that needs a newer Rust. CI uses the newest Rust, whose
#   clippy has newer lints, so CI can still flag something this run
#   doesn't (and the other way round).
#
# WHAT YOU NEED FIRST
#   Docker running (Docker Desktop on a Mac). Run it from the top folder of
#   the Flockbar code. On an Apple Silicon Mac the container is 64-bit ARM
#   Linux, which is fine: the Linux code is the same.
#
# HOW TO RUN IT
#   sh scripts/linux-test-in-docker.sh          # build and run the checks
#   sh scripts/linux-test-in-docker.sh --clean  # remove what it made
#
# WHAT IT ASKS / PRODUCES
#   Asks nothing. Prints each step and ends with "all Linux checks passed",
#   or stops at the first check that fails. Your code is mounted read-only,
#   so nothing in your folder changes. It leaves behind, for speed next
#   time: the image flockbar-test:linux and two Docker volumes
#   (flockbar-test-target for the build, flockbar-test-cargo for
#   downloaded libraries). The first run takes several minutes.
#
# WHAT NEXT
#   If a check fails, fix it and run the script again. When you're done,
#   run it with --clean to free the disk space (a few GB).

set -eu

IMAGE=flockbar-test:linux
TARGET_VOLUME=flockbar-test-target
CARGO_VOLUME=flockbar-test-cargo

# --clean: remove the image and volumes this script makes, then stop.
if [ "${1:-}" = "--clean" ]; then
  docker image rm "$IMAGE" 2> /dev/null || true
  docker volume rm "$TARGET_VOLUME" "$CARGO_VOLUME" 2> /dev/null || true
  echo "removed $IMAGE and its volumes"
  exit 0
fi

# Stop early with a clear message, rather than a confusing Docker error.
if ! docker info > /dev/null 2>&1; then
  echo "Error: Docker isn't running. Start Docker Desktop and try again." >&2
  exit 1
fi
if [ ! -f Cargo.toml ] || [ ! -f scripts/smoke-test.sh ]; then
  echo "Error: run this from the top folder of the Flockbar code." >&2
  exit 1
fi

# 1. The container image: Rust plus the libraries the tray app builds
#    against (the same list as CONTRIBUTING.md), and ShellCheck. The
#    recipe is given on standard input, so no extra file is needed.
echo "== building the test image ($IMAGE)"
docker build -q -t "$IMAGE" - << 'DOCKERFILE' > /dev/null
FROM rust:1.95
RUN apt-get update \
 && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends \
      libgtk-3-dev libayatana-appindicator3-dev libxdo-dev shellcheck \
 && rm -rf /var/lib/apt/lists/*
RUN rustup component add rustfmt clippy
DOCKERFILE

# 2. Run the checks. The code is mounted read-only at /src; the build goes
#    to a Docker volume instead of target/, so the Linux build never mixes
#    with your Mac one. `set -e` inside stops at the first failure.
echo "== running the checks"
docker run --rm \
  -v "$(pwd):/src:ro" \
  -v "$TARGET_VOLUME:/target" \
  -v "$CARGO_VOLUME:/usr/local/cargo/registry" \
  -e CARGO_TARGET_DIR=/target \
  -w /src \
  "$IMAGE" sh -euc '
    echo "-- cargo fmt --check"
    cargo fmt --check
    echo "-- cargo clippy"
    cargo clippy --locked --all-targets -- -D warnings
    echo "-- cargo clippy (tray app)"
    cargo clippy --locked --all-targets --features menubar -- -D warnings
    echo "-- cargo test"
    cargo test --locked
    echo "-- cargo test (tray app)"
    cargo test --locked --features menubar
    echo "-- release build and smoke test"
    cargo build --locked --release --features menubar
    sh scripts/smoke-test.sh /target/release/flockbar
    echo "-- shellcheck"
    shellcheck install.sh scripts/*.sh
  '
echo "all Linux checks passed"
