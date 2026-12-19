#!/bin/bash
# Reproducible builds (R5): builds the release binaries twice, in two target folders, and compares
# their SHA-256. Paths that differ between builds are mapped away; everything else must be equal.
#   tools/repro.sh [OUT_FILE]
set -euo pipefail
cd "$(dirname "$0")/.."
BINS=(goosenode goosewallet goosecoin-wallet)
W=$(mktemp -d)
trap 'rm -rf "$W"' EXIT
CARGO_H="${CARGO_HOME:-$HOME/.cargo}"
SEP="$(printf '\037')"
unset RUSTFLAGS CARGO_BUILD_RUSTFLAGS CARGO_BUILD_TARGET RUSTC_WRAPPER RUSTC_WORKSPACE_WRAPPER
for run in a b; do
  T="$W/$run"
  export CARGO_TARGET_DIR="$T"
  export CARGO_ENCODED_RUSTFLAGS="--remap-path-prefix=$T=/target${SEP}--remap-path-prefix=$PWD=/src${SEP}--remap-path-prefix=$CARGO_H=/cargo"
  if ! cargo build --release --locked -p goose-node -p goose-wallet -p goose-wallet-app >"$W/$run.log" 2>&1; then
    tail -n 40 "$W/$run.log" >&2
    exit 1
  fi
  (cd "$T/release" && sha256sum "${BINS[@]}") > "$W/$run.sha"
done
cat "$W/a.sha"
if diff "$W/a.sha" "$W/b.sha"; then echo "reproducible: the two builds are equal"; else echo "NOT reproducible"; exit 1; fi
