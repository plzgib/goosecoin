#!/bin/sh
# Builds libgoose_mldsa44.so (ML-DSA-44, portable C backend) from the pinned mldsa-native source,
# using the project's own shim, with the include paths and defines of node/crates/goose-ffi/build.rs.
# Needs: gcc, and `git submodule update --init node/vendor/mldsa-native` done once.
set -eu
HERE="$(cd "$(dirname "$0")" && pwd)"
ROOT="$(cd "$HERE/../.." && pwd)"
MLD="$ROOT/node/vendor/mldsa-native"
SHIM="$ROOT/node/crates/goose-ffi/c/goose_mldsa44.c"
PIN="$(tr -d '\r' < "$ROOT/node/vendor/PINS" | awk '$1 == "mldsa-native" { print $2 }')"

if [ ! -f "$MLD/mldsa/mldsa_native.c" ]; then
  echo "mldsa-native is missing: run  git submodule update --init node/vendor/mldsa-native" >&2
  exit 1
fi
HAVE="$(git -C "$MLD" rev-parse HEAD 2>/dev/null || echo unknown)"
if [ "$HAVE" != "$PIN" ]; then
  echo "mldsa-native is at $HAVE but node/vendor/PINS pins $PIN" >&2
  exit 1
fi
mkdir -p "$HERE/build"
${CC:-gcc} -O2 -fPIC -shared -w \
  -I"$MLD/mldsa" -I"$MLD/mldsa/src" \
  "$SHIM" -o "$HERE/build/libgoose_mldsa44.so"
echo "built $HERE/build/libgoose_mldsa44.so"
