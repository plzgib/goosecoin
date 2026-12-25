#!/bin/bash
# Reproducible builds (R5): builds the release binaries twice, in two target folders, and compares
# their SHA-256. Paths that differ between builds are mapped away; everything else must be equal.
#   tools/repro.sh
set -euo pipefail
cd "$(dirname "$0")/.."
BINS=(goosenode goosewallet goosecoin-wallet)
W=$(mktemp -d)
trap 'rm -rf "$W"' EXIT
CARGO_H="${CARGO_HOME:-$HOME/.cargo}"
SEP="$(printf '\037')"
unset RUSTFLAGS CARGO_BUILD_RUSTFLAGS CARGO_BUILD_TARGET RUSTC_WRAPPER RUSTC_WORKSPACE_WRAPPER \
  CARGO_BUILD_RUSTC_WRAPPER CARGO_BUILD_RUSTC_WORKSPACE_WRAPPER
export CARGO_BUILD_RUSTC_WRAPPER="" CARGO_BUILD_RUSTC_WORKSPACE_WRAPPER=""
HOST_TARGET="$(rustc -vV | tr -d '\015' | sed -n 's/^host: *//p')"
[ -n "$HOST_TARGET" ] || { echo "could not read rustc host target" >&2; exit 1; }
for run in a b; do
  T="$W/$run"
  export CARGO_TARGET_DIR="$T"
  export CARGO_ENCODED_RUSTFLAGS="--remap-path-prefix=$T=/target${SEP}--remap-path-prefix=$PWD=/src${SEP}--remap-path-prefix=$CARGO_H=/cargo"
  cargo build --quiet --release --locked --target "$HOST_TARGET" -p goose-node -p goose-wallet -p goose-wallet-app
  (cd "$T/$HOST_TARGET/release" && sha256sum "${BINS[@]}") > "$W/$run.sha"
done
cat "$W/a.sha"
if diff "$W/a.sha" "$W/b.sha"; then echo "reproducible: the two builds are equal"; else echo "NOT reproducible"; exit 1; fi
