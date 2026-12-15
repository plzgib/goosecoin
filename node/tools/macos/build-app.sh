#!/bin/bash
# Builds an UNSIGNED macOS test app of the wallet for this Mac's CPU (Apple Silicon or Intel):
#   outputs/macos/goosecoin-wallet-<version>-macos-<arm64|x86_64>-UNSIGNED.zip
# holding "Goosecoin Wallet UNSIGNED.app" and UNSIGNED-TEST-BUILD.txt (also inside the app).
#
# A test build only: it is not an official release. It is ad-hoc signed (not by Apple), it is never on the
# release log, and it never updates itself (GOOSE_UPDATES is unset, and the updater has no Mac package).
# It writes no SHA256SUMS.txt, no manifest and no signature, so it cannot pass for a release.
#
# The .app layout and Info.plist follow SidGrip's build script (community PR 75).
#
# Usage, on a Mac, from anywhere in the repository:  node/tools/macos/build-app.sh [--out FOLDER]
# Needs: Xcode Command Line Tools (xcode-select --install), cmake, rustup. Stock macOS Bash 3.2 is enough.
set -euo pipefail

die() { echo "build-app: $*" >&2; exit 1; }

OUT=""
while [ $# -gt 0 ]; do
    case "$1" in
        --out) [ $# -ge 2 ] || die "--out needs a folder"; OUT="$2"; shift 2 ;;
        -h|--help) sed -n '2,13p' "$0"; exit 0 ;;
        *) die "unknown option: $1 (see --help)" ;;
    esac
done

[ "$(uname -s)" = Darwin ] || die "this builds the Mac app and runs only on macOS"
for t in cargo rustup cmake clang codesign iconutil ditto git; do
    command -v "$t" >/dev/null 2>&1 || die "missing $t (Xcode Command Line Tools, cmake and rustup are needed)"
done

ROOT="$(cd "$(dirname "$0")/../../.." && pwd)"
NODE="$ROOT/node"
OUT="${OUT:-$ROOT/outputs/macos}"
mkdir -p "$OUT"
OUT="$(cd "$OUT" && pwd)"

# The wallet's version, and the Rust compiler the official releases use (read, never typed twice).
VER="$(sed -n 's/^version = "\([0-9][0-9.]*\)"$/\1/p' "$NODE/crates/goose-wallet-app/Cargo.toml" | head -n 1)"
RUST="$(sed -n 's/^ *RUST: "\([0-9][0-9.]*\)"$/\1/p' "$ROOT/.github/workflows/goosecoin-wallet-release.yml" | head -n 1)"
[ -n "$VER" ] || die "could not read the wallet version"
[ -n "$RUST" ] || die "could not read the pinned Rust version from the release workflow"

case "$(uname -m)" in
    arm64) ARCH=arm64; TRIPLE=aarch64-apple-darwin ;;
    x86_64) ARCH=x86_64; TRIPLE=x86_64-apple-darwin ;;
    *) die "unknown Mac CPU: $(uname -m)" ;;
esac
# A shell running under Rosetta on Apple Silicon says x86_64: build for the real CPU instead.
if [ "$ARCH" = x86_64 ] && [ "$(sysctl -in sysctl.proc_translated 2>/dev/null || echo 0)" = 1 ]; then
    die "this shell runs under Rosetta; open a native Terminal (arm64) and run it again"
fi

# The vendored sources (RandomX, ML-DSA) must be the pinned ones.
(cd "$NODE" && ./vendor/check-pins.sh) || die "vendored sources are not at the pinned commits (git submodule update --init --recursive)"

echo "Building the wallet $VER for macOS $ARCH with Rust $RUST (updates off)"
rustup toolchain install "$RUST" --profile minimal --no-self-update >/dev/null
rustup target add --toolchain "$RUST" "$TRIPLE" >/dev/null
cargo_home="${CARGO_HOME:-$HOME/.cargo}"
SEP="$(printf '\037')"
(
    cd "$NODE"
    unset GOOSE_UPDATES RUSTFLAGS CARGO_BUILD_TARGET CARGO_TARGET_DIR CARGO_BUILD_TARGET_DIR
    # one minimum macOS for the Rust code and the C/C++ libraries; folder names mapped away as in the release
    export MACOSX_DEPLOYMENT_TARGET=12.0
    export CARGO_ENCODED_RUSTFLAGS="--remap-path-prefix=$ROOT=/src${SEP}--remap-path-prefix=$cargo_home=/cargo"
    cargo "+$RUST" build --release --locked -p goose-wallet-app --bin goosecoin-wallet --target "$TRIPLE" --target-dir "$NODE/target"
)
BIN="$NODE/target/$TRIPLE/release/goosecoin-wallet"
[ -f "$BIN" ] || die "the build made no program at $BIN"

# The program starts, says its version, and does not update itself.
check="$(mktemp -d)"
info="$("$BIN" --data "$check/w" --light --pool http://127.0.0.1:9 --check)" || die "the program did not start (--check)"
rm -rf "$check"
case "$info" in *'"updates":"off"'*) ;; *) die "the program would update itself: refusing to package it" ;; esac
case "$info" in *"\"version\":\"$VER\""*) ;; *) die "the program does not say version $VER" ;; esac

NAME="goosecoin-wallet-$VER-macos-$ARCH-UNSIGNED"
STAGE="$OUT/$NAME"
APP="$STAGE/Goosecoin Wallet UNSIGNED.app"
rm -rf "$STAGE" "$OUT/$NAME.zip"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp "$BIN" "$APP/Contents/MacOS/goosecoin-wallet"
chmod 755 "$APP/Contents/MacOS/goosecoin-wallet"

# The icon, from the PNGs already in the repository (no resizing).
icons="$NODE/crates/goose-wallet-app/icons"
set_dir="$(mktemp -d)/goosecoin-wallet.iconset"
mkdir -p "$set_dir"
for pair in 16:16x16 32:16x16@2x 32:32x32 64:32x32@2x 128:128x128 256:128x128@2x 256:256x256 512:256x256@2x 512:512x512; do
    cp "$icons/icon-${pair%%:*}.png" "$set_dir/icon_${pair#*:}.png"
done
iconutil -c icns "$set_dir" -o "$APP/Contents/Resources/goosecoin-wallet.icns"
rm -rf "$(dirname "$set_dir")"

cat > "$APP/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleDevelopmentRegion</key><string>en</string>
    <key>CFBundleDisplayName</key><string>Goosecoin Wallet (unsigned test)</string>
    <key>CFBundleName</key><string>Goosecoin Wallet</string>
    <key>CFBundleExecutable</key><string>goosecoin-wallet</string>
    <key>CFBundleIconFile</key><string>goosecoin-wallet</string>
    <key>CFBundleIdentifier</key><string>org.goosecoin.wallet.unsigned-test</string>
    <key>CFBundleInfoDictionaryVersion</key><string>6.0</string>
    <key>CFBundlePackageType</key><string>APPL</string>
    <key>CFBundleShortVersionString</key><string>$VER</string>
    <key>CFBundleVersion</key><string>$VER</string>
    <key>CFBundleGetInfoString</key><string>$VER UNSIGNED test build, not an official release</string>
    <key>LSMinimumSystemVersion</key><string>12.0</string>
    <key>NSHighResolutionCapable</key><true/>
</dict>
</plist>
PLIST

commit="$(git -C "$ROOT" rev-parse --short=12 HEAD 2>/dev/null || echo unknown)"
dirty=""
[ -z "$(git -C "$ROOT" status --porcelain --untracked-files=no 2>/dev/null)" ] || dirty=" (with local changes)"
cat > "$STAGE/UNSIGNED-TEST-BUILD.txt" <<NOTE
Goosecoin Wallet $VER for macOS ($ARCH): UNSIGNED TEST BUILD

This is NOT an official Goosecoin release. It is not signed by Apple or by the Goosecoin release key,
it is not on the release log, and it never updates itself. Official releases, and how to check one,
are on the project's GitHub releases page.

Built from commit $commit$dirty with Rust $RUST.

Needs macOS 12 or newer (checked on macOS 15). To open it the first time: double-click the app, then open
System Settings > Privacy & Security (System Preferences > Security & Privacy on macOS 12) and click
"Open Anyway".
Not on Mac yet: GPU science (BOINC), the GPU dial and temperature, and pausing on battery.
NOTE

cp "$STAGE/UNSIGNED-TEST-BUILD.txt" "$APP/Contents/Resources/"

# Ad-hoc signature: Apple Silicon runs only signed programs. No hardened runtime, so RandomX's JIT works.
codesign --force --sign - --timestamp=none "$APP"
codesign --verify --strict "$APP" || die "the app's ad-hoc signature does not verify"

ditto -c -k --keepParent "$STAGE" "$OUT/$NAME.zip"
rm -rf "$STAGE"
echo "Made $OUT/$NAME.zip"
echo "SHA-256 $(shasum -a 256 "$OUT/$NAME.zip" | cut -d' ' -f1)"
