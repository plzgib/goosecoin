#!/bin/bash
# Rebuild the goosecoin-3 wallet's Linux program from source the way its release build does
# (.github/workflows/goosecoin-wallet-release.yml: the same pinned compiler, flags and update switch, all read
# from that workflow at the release's tag) and compare it with the program on the release (docs/VERIFY.md).
#
#   bash rebuild-release.sh 1.0.0                       # the release goosecoin-wallet-1.0.0
#   bash rebuild-release.sh --ref COMMIT --expect SHA   # any commit, against a SHA-256 you already have
#
# Needs git, curl, rustup and the webview libraries (Ubuntu or Debian: libwebkit2gtk-4.1-dev libgtk-3-dev).
# Releases are built on GitHub's Ubuntu 22.04 image: a system with another linker or C compiler can give other
# bytes. "DIFFERENT" then means "look closer", not "bad release"; checks 1 to 4 in docs/VERIFY.md still hold.
set -euo pipefail
REPO=https://github.com/plzgib/goosecoin
REF="" EXPECT=""
case "${1:-}" in
  --ref) REF="${2:?--ref COMMIT}"; [ "${3:-}" = --expect ] && EXPECT="${4:?--expect SHA256}" ;;
  [0-9]*) [[ "$1" =~ ^[0-9]{1,6}\.[0-9]{1,6}\.[0-9]{1,6}$ ]] || { echo "not a version: $1" >&2; exit 2; }
          REF="goosecoin-wallet-$1" ;;
  *) sed -n '2,12s/^# \{0,1\}//p' "$0"; exit 2 ;;
esac

W=$(mktemp -d)
git clone --quiet "$REPO.git" "$W/src"
cd "$W/src"
git -c advice.detachedHead=false checkout --quiet "$REF"
git submodule update --quiet --init --recursive
WF=.github/workflows/goosecoin-wallet-release.yml
RUST=$(sed -n 's/^  RUST: "\(.*\)"$/\1/p' "$WF")
UPDATES=$(sed -n 's/^  UPDATES: "\(.*\)"$/\1/p' "$WF")
[ -n "$RUST" ] && [ -n "$UPDATES" ] || { echo "the release workflow at $REF names no compiler or update switch" >&2; exit 1; }
echo "Building $REF ($(git rev-parse HEAD)) with rustc $RUST, GOOSE_UPDATES=$UPDATES, in $W/src"
rustup toolchain install "$RUST" --profile minimal --no-self-update >/dev/null
cd node
./vendor/check-pins.sh
cargo_home="${CARGO_HOME:-$HOME/.cargo}"
RUSTFLAGS="--remap-path-prefix=$W/src=/src --remap-path-prefix=$cargo_home=/cargo" GOOSE_UPDATES="$UPDATES" \
  cargo +"$RUST" build --release --locked -p goose-wallet-app --bin goosecoin-wallet
got=$(sha256sum target/release/goosecoin-wallet | cut -d' ' -f1)

if [ -z "$EXPECT" ]; then
  EXPECT=$(curl -fsSL "$REPO/releases/download/$REF/SHA256SUMS.txt" | awk '$2 == "goosecoin-wallet-linux-x86_64" { print $1 }')
  [ -n "$EXPECT" ] || { echo "the release $REF lists no goosecoin-wallet-linux-x86_64" >&2; exit 1; }
fi
echo "built:   $got"
echo "release: $EXPECT"
if [ "$got" = "$EXPECT" ]; then
  echo "SAME: the program on the release is the one this source builds."
else
  echo "DIFFERENT (see the note at the top of this script about the build system)."
  exit 1
fi
