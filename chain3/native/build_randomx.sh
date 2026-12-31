#!/bin/sh
# Builds chain/lib/librandomx.so (used only by the chain3 test reference, goose3/pow.py) from the pinned RandomX
# source in node/vendor/randomx, so no prebuilt binary is kept in the repository. The Rust node builds the same
# source itself (node/crates/goose-ffi/build.rs). Needs: cmake, a C++ compiler, and
# `git submodule update --init node/vendor/randomx` done once.
set -eu
HERE="$(cd "$(dirname "$0")" && pwd)"
ROOT="$(cd "$HERE/../.." && pwd)"
RX="$ROOT/node/vendor/randomx"
PIN="$(tr -d '\r' < "$ROOT/node/vendor/PINS" | awk '$1 == "randomx" { print $2 }')"
if [ ! -f "$RX/CMakeLists.txt" ]; then
  echo "RandomX is missing: run  git submodule update --init node/vendor/randomx" >&2
  exit 1
fi
HAVE="$(git -C "$RX" rev-parse HEAD 2>/dev/null || echo unknown)"
if [ "$HAVE" != "$PIN" ]; then
  echo "RandomX is at $HAVE but node/vendor/PINS pins $PIN" >&2
  exit 1
fi
cmake -S "$RX" -B "$HERE/build/randomx" -DCMAKE_BUILD_TYPE=Release -DBUILD_SHARED_LIBS=ON >/dev/null
cmake --build "$HERE/build/randomx" --config Release -j "$(nproc 2>/dev/null || echo 2)" >/dev/null
mkdir -p "$ROOT/chain/lib"
cp "$HERE/build/randomx/librandomx.so" "$ROOT/chain/lib/librandomx.so"
echo "built $ROOT/chain/lib/librandomx.so from RandomX $PIN"
