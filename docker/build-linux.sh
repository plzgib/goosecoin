#!/usr/bin/env bash
# Build the Linux wallet inside Docker, with only Docker installed:
#
#   docker/build-linux.sh [--ubuntu24] [build.sh options]      e.g.  docker/build-linux.sh --test --package
#
# It builds the image in docker/Dockerfile.linux (pinned Ubuntu, pinned rustup, the release's compiler), then runs
# ../build.sh in it as your own user, so the files it makes are yours. Your clone is shared with the container;
# its build folder and downloaded crates stay in node/target/docker-*, apart from a build on your own PC.
# The result is the same self-built, UNSIGNED copy as build.sh makes, in outputs/linux-x86_64/.
#
# Based on SidGrip's community build scripts (PR #75).
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"

BASE=ubuntu:22.04@sha256:b000e69a50ff940390233025e7a337fb8469b509e2334fa4d018ac30f3e18cdb NAME=ubuntu22
if [ "${1:-}" = --ubuntu24 ]; then
    BASE=ubuntu:24.04@sha256:168a88cc61bdd95c8f871e3903d4e0a525e340c2b28a70dadd6d1503ecc7c391 NAME=ubuntu24
    shift
fi
[ -x "$ROOT/build.sh" ] || { echo "[stop] build.sh is missing from $ROOT" >&2; exit 1; }
command -v docker >/dev/null 2>&1 || { echo "[stop] Docker is not installed." >&2; exit 1; }

RUST="$(tr -d '\015' < "$ROOT/.github/workflows/goosecoin-wallet-release.yml" | sed -n 's/^  RUST: "\(.*\)"$/\1/p' | head -n 1)"
[ -n "$RUST" ] || { echo "[stop] Could not read the release's Rust version." >&2; exit 1; }
IMAGE="goosecoin-builder:$NAME-rust$RUST"

echo "[info] building the image $IMAGE"
docker build -q --platform linux/amd64 -t "$IMAGE" --build-arg "BASE=$BASE" --build-arg "RUST_VERSION=$RUST" \
    -f "$ROOT/docker/Dockerfile.linux" "$ROOT/docker" >/dev/null

mkdir -p "$ROOT/node/target/docker-$NAME" "$ROOT/node/target/docker-cargo"
# build.sh asks git about the clone; with rootless Docker or user namespaces the files can look owned by someone
# else, and git then refuses the folder unless told it is safe (this setting lives only in the container)
exec docker run --rm --platform linux/amd64 --user "$(id -u):$(id -g)" \
    -v "$ROOT:/src" -w /src \
    -e HOME=/tmp -e CARGO_HOME=/src/node/target/docker-cargo -e "CARGO_TARGET_DIR=/src/node/target/docker-$NAME" \
    -e GIT_CONFIG_COUNT=1 -e GIT_CONFIG_KEY_0=safe.directory -e GIT_CONFIG_VALUE_0='*' \
    "$IMAGE" ./build.sh "$@"
