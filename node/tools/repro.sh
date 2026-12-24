#!/bin/bash
# Reproducible builds (R5): builds the release binaries twice, in two target folders, and compares
# their SHA-256. Paths that differ between builds are mapped away; everything else must be equal.
#   tools/repro.sh [OUT_FILE]
set -euo pipefail
cd "$(dirname "$0")/.."
BINS=(goosenode goosewallet goosecoin-wallet)
W=$(mktemp -d)
trap 'rm -rf "$W"' EXIT
for run in a b; do
  T="$W/$run"
  export CARGO_TARGET_DIR="$T"
  export RUSTFLAGS="--remap-path-prefix=$T=/target --remap-path-prefix=$PWD=/src --remap-path-prefix=$HOME/.cargo=/cargo"
  cargo build --quiet --release --locked -p goose-node -p goose-wallet -p goose-wallet-app
  (cd "$T/release" && sha256sum "${BINS[@]}") > "$W/$run.sha"
done
cat "$W/a.sha"
if diff "$W/a.sha" "$W/b.sha"; then echo "reproducible: the two builds are equal"; else echo "NOT reproducible"; exit 1; fi
