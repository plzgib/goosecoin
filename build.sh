#!/usr/bin/env bash
# Build the wallet yourself, in one command, on Linux or on Windows (Git Bash).
#
#   ./build.sh                 build the desktop wallet (goosecoin-wallet); checks "updates": "off" before outputs/
#   ./build.sh --all           also build goosenode and goosewallet (the node and the command line wallet)
#   ./build.sh --node          only goosenode and goosewallet (no web view libraries needed)
#   ./build.sh --test          after the build: node/CLI binaries run --help (the desktop wallet always runs
#                              --check) and RandomX (the mining hash) gives the chain's known answers
#   ./build.sh --package       also make an archive, named SELFBUILT-UNSIGNED so nobody takes it for a release
#   ./build.sh --check-only    only check the compiler, the tools and the pinned sources, then stop
#   ./build.sh --clean         start from an empty build folder
#   ./build.sh --strip         make the programs smaller (Linux)
#   ./build.sh --jobs N        build with N parallel jobs
#
# What you get is in outputs/<os>-x86_64/. It is a self-built, UNSIGNED copy: it never updates itself, and it is
# not an official release. Official releases are signed and in the release log; see docs/VERIFY.md to check one,
# and docs/BUILDING.md for everything this script does by hand.
#
# Based on SidGrip's community build scripts (PR #75).

set -euo pipefail

ROOT="$(cd "$(dirname "$0")" && pwd)"
NODE="$ROOT/node"
OUT="$ROOT/outputs"
WORKFLOW="$ROOT/.github/workflows/goosecoin-wallet-release.yml"
# the build folder: node/target, or CARGO_TARGET_DIR if you set one (the Docker builder keeps its own)
TARGET="${CARGO_TARGET_DIR:-$NODE/target}"
case "$TARGET" in /*|[A-Za-z]:*) ;; *) TARGET="$PWD/$TARGET" ;; esac

# A self-built wallet never updates itself: only the release workflow builds with GOOSE_UPDATES=on.
if [ -n "${GOOSE_UPDATES:-}" ]; then
    echo "[note] GOOSE_UPDATES was set; this script forces GOOSE_UPDATES=off (a self-built wallet never updates itself)." >&2
fi
export GOOSE_UPDATES=off
# Nothing else may swap the compiler or change how RandomX's C++ is built: the settings below are the release's.
unset RUSTC RUSTC_WRAPPER RUSTC_WORKSPACE_WRAPPER CARGO_BUILD_RUSTC CARGO_BUILD_RUSTC_WRAPPER \
      CARGO_BUILD_RUSTC_WORKSPACE_WRAPPER RUSTFLAGS CARGO_BUILD_RUSTFLAGS CARGO_ENCODED_RUSTFLAGS CARGO_BUILD_TARGET \
      CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_LINKER CARGO_TARGET_X86_64_UNKNOWN_LINUX_GNU_LINKER \
      CC CXX CFLAGS CXXFLAGS LDFLAGS CMAKE_GENERATOR CMAKE_TOOLCHAIN_FILE

info() { printf '[info] %s\n' "$*"; }
ok()   { printf '[ok]   %s\n' "$*"; }
die()  { printf '[stop] %s\n' "$*" >&2; exit 1; }

usage() { sed -n '2,19p' "$0" | sed 's/^# \{0,1\}//'; exit "${1:-0}"; }

WHAT=wallet TEST=0 PACKAGE=0 CHECK_ONLY=0 CLEAN=0 STRIP=0 JOBS=""
while [ $# -gt 0 ]; do
    case "$1" in
        --all) WHAT=all ;;
        --node) WHAT=node ;;
        --wallet) WHAT=wallet ;;
        --test) TEST=1 ;;
        --package) PACKAGE=1 ;;
        --check-only) CHECK_ONLY=1 ;;
        --clean) CLEAN=1 ;;
        --strip) STRIP=1 ;;
        --jobs) [ $# -ge 2 ] || die "--jobs needs a number"; JOBS="$2"; shift
                case "$JOBS" in ''|*[!0-9]*) die "--jobs needs a number, not '$JOBS'" ;; esac ;;
        -h|--help) usage 0 ;;
        *) echo "Unknown option: $1" >&2; usage 1 ;;
    esac
    shift
done

case "$(uname -s)" in
    Linux*) OS=linux EXE="" ;;
    MINGW*|MSYS*|CYGWIN*) OS=windows EXE=".exe" ;;
    Darwin*) die "macOS is not supported: there is no macOS release and nobody tests it (docs/BUILDING.md)." ;;
    *) die "Unknown system $(uname -s). This script builds on Linux and on Windows (Git Bash)." ;;
esac
[ "$(uname -m)" = x86_64 ] || [ "$(uname -m)" = amd64 ] || die "Only x86_64 is built and tested (this is $(uname -m))."

# on Windows, rustc and CMake see C:\... paths, not Git Bash's /c/...
native_path() { if [ "$OS" = windows ] && command -v cygpath >/dev/null 2>&1; then cygpath -w "$1"; else printf '%s\n' "$1"; fi; }

# ---- the compiler: exactly the one the release uses ------------------------------------------------------------
RUST="$(tr -d '\015' < "$WORKFLOW" 2>/dev/null | sed -n 's/^  RUST: "\(.*\)"$/\1/p' | head -n 1)"
[ -n "$RUST" ] || die "Could not read the release's Rust version from $WORKFLOW."
if command -v rustup >/dev/null 2>&1; then
    rustup run "$RUST" rustc -V >/dev/null 2>&1 || die "Rust $RUST is not installed. Run: rustup toolchain install $RUST --profile minimal"
    CARGO=(rustup run "$RUST" cargo)
    RUSTC_V="$(rustup run "$RUST" rustc -V)"
    RUSTC_BIN="$(rustup which --toolchain "$RUST" rustc)"
else
    command -v cargo >/dev/null 2>&1 || die "No Rust found. Install it from https://rustup.rs, then: rustup toolchain install $RUST"
    CARGO=(cargo)
    RUSTC_V="$(rustc -V)"
    RUSTC_BIN="$(command -v rustc)"
fi
case "$RUSTC_V" in
    "rustc $RUST "*) ok "compiler: $RUSTC_V" ;;
    *) die "The release is built with Rust $RUST, but this compiler is: $RUSTC_V" ;;
esac
HOST_TARGET="$("$RUSTC_BIN" -vV | tr -d '\015' | sed -n 's/^host: *//p')"
[ -n "$HOST_TARGET" ] || die "Could not read the host target triple from $RUSTC_BIN."
if [ "$OS" = windows ] && [ "$HOST_TARGET" != x86_64-pc-windows-msvc ]; then
    die "Windows builds require the x86_64-pc-windows-msvc toolchain (this compiler host is $HOST_TARGET)."
fi

# ---- tools -----------------------------------------------------------------------------------------------------
command -v cmake >/dev/null 2>&1 || die "CMake is missing (RandomX is built with it). See docs/BUILDING.md."
command -v git >/dev/null 2>&1 || die "git is missing. See docs/BUILDING.md."
if [ "$OS" = linux ]; then
    command -v cc >/dev/null 2>&1 && command -v c++ >/dev/null 2>&1 || die "A C and C++ compiler are missing (build-essential / gcc-c++)."
    if [ "$WHAT" != node ]; then
        command -v pkg-config >/dev/null 2>&1 || die "pkg-config is missing. The packages for each distro are in docs/LINUX.md."
        pkg-config --exists webkit2gtk-4.1 gtk+-3.0 \
            || die "The web view libraries (webkit2gtk-4.1, gtk3, development files) are missing. See docs/LINUX.md, or build with --node."
    fi
fi

# ---- the pinned sources ----------------------------------------------------------------------------------------
git -C "$ROOT" rev-parse --git-dir >/dev/null 2>&1 \
    || die "This is not a git clone, so the pinned sources cannot be checked. Clone with: git clone --recurse-submodules https://github.com/plzgib/goosecoin"
if [ ! -f "$NODE/vendor/randomx/CMakeLists.txt" ] || [ ! -f "$NODE/vendor/mldsa-native/mldsa/mldsa_native.c" ]; then
    info "fetching the pinned sources (git submodules)"
    git -C "$ROOT" submodule update --init --recursive
fi
(cd "$NODE" && bash ./vendor/check-pins.sh) || die "The vendored sources are not at their pinned commits (node/vendor/check-pins.sh)."
# check-pins.sh compares commits only: an edited file in a vendored source must stop the build too
while read -r name _; do
    name=${name%$'\r'}
    [ -n "$name" ] || continue
    [ -z "$(git -C "$NODE/vendor/$name" status --porcelain --untracked-files=no)" ] \
        || die "node/vendor/$name has local changes. The build uses the pinned source only: git -C node/vendor/$name checkout -- ."
done < "$NODE/vendor/PINS"
ok "vendored sources are at their pinned commits, unchanged"

COMMIT="$(git -C "$ROOT" rev-parse HEAD)"
DIRTY=""; git -C "$ROOT" diff --quiet HEAD -- 2>/dev/null || DIRTY=" (with local changes)"
VERSION="$(tr -d '\015' < "$NODE/crates/goose-wallet-app/Cargo.toml" 2>/dev/null | sed -n 's/^version = "\(.*\)"$/\1/p' | head -n 1)"
[ -n "$VERSION" ] || die "Could not read the wallet's version from node/crates/goose-wallet-app/Cargo.toml."

[ "$CHECK_ONLY" -eq 0 ] || { ok "checks passed; nothing built (--check-only)"; exit 0; }
if [ "$CLEAN" -eq 1 ]; then
    info "cleaning the build folder"
    (cd "$NODE" && CARGO_TARGET_DIR="$(native_path "$TARGET")" "${CARGO[@]}" clean)
fi

# ---- Windows: MSVC, and the 260-character path limit ------------------------------------------------------------
CMAKE_ENV=()
if [ "$OS" = windows ]; then
    # Git Bash prepends /usr/bin (GNU coreutils link.exe) ahead of MSVC's link.exe loaded by build.cmd.
    # Put MSVC's bin folder first so host build scripts and tools find MSVC link.exe instead of /usr/bin/link.
    if cl_path="$(command -v cl.exe 2>/dev/null)"; then
        export PATH="$(dirname "$cl_path"):$PATH"
    fi
    # The release is built in Visual Studio's own way (CMake finds MSVC by itself). From a long folder that way
    # can pass Windows' 260-character path limit. When this shell already has MSVC loaded (a "Developer" prompt,
    # cl.exe on PATH) and Ninja is installed, build RandomX with Ninja instead, with the static C runtime the
    # release uses (SidGrip's fix). --test then proves RandomX still gives the chain's known answers.
    # Only a 64-bit MSVC (x64 Native Tools; build.cmd loads it): with a toolchain file CMake uses the cl.exe on PATH.
    if command -v cl.exe >/dev/null 2>&1 && command -v ninja >/dev/null 2>&1 && [ "${VSCMD_ARG_TGT_ARCH:-}" = x64 ]; then
        mkdir -p "$TARGET"
        cat > "$TARGET/goose-static-crt.cmake" <<'EOF'
set(CMAKE_POLICY_DEFAULT_CMP0091 NEW CACHE STRING "" FORCE)
set(CMAKE_MSVC_RUNTIME_LIBRARY "MultiThreaded" CACHE STRING "" FORCE)
set(CMAKE_C_FLAGS_RELEASE "/MT /O2 /Ob2 /DNDEBUG" CACHE STRING "" FORCE)
set(CMAKE_CXX_FLAGS_RELEASE "/MT /EHsc /O2 /Ob2 /DNDEBUG" CACHE STRING "" FORCE)
EOF
        CMAKE_ENV=("CMAKE_GENERATOR=Ninja" "CMAKE_TOOLCHAIN_FILE_x86_64-pc-windows-msvc=$(native_path "$TARGET/goose-static-crt.cmake")")
        # CMake refuses to switch generators in a build folder it has used: drop an earlier Visual Studio one
        for cache in "$TARGET"/release/build/goose-ffi-*/out/build/CMakeCache.txt \
                     "$TARGET"/release/build/goose-ffi/*/out/build/CMakeCache.txt; do
            [ -f "$cache" ] || continue
            grep -q '^CMAKE_GENERATOR:INTERNAL=Ninja' "$cache" || rm -rf "${cache%/out/build/CMakeCache.txt}"
        done
        info "MSVC is loaded and Ninja is installed: RandomX is built with Ninja (short paths)"
    elif [ "${#ROOT}" -gt 40 ]; then
        printf '[warn] %s\n' "This folder's path is long ($ROOT). If the build fails with 'path too long' or 'file not found'," \
            "       clone into a short folder such as C:/src/goosecoin, or run build.cmd with Ninja installed." >&2
    fi
fi

# ---- the build: the release's own flags ------------------------------------------------------------------------
# Folder names that differ between machines are mapped away, as in the release. The flags go in
# CARGO_ENCODED_RUSTFLAGS (one per line, split on \x1f), so a folder with a space in its name still works.
FLAGS=("--remap-path-prefix=$(native_path "$ROOT")=/src" "--remap-path-prefix=$(native_path "${CARGO_HOME:-$HOME/.cargo}")=/cargo")
[ "$TARGET" = "$NODE/target" ] || FLAGS+=("--remap-path-prefix=$(native_path "$TARGET")=/target")
if [ "$OS" = windows ]; then
    FLAGS+=(-C target-feature=+crt-static -C link-arg=/Brepro -C link-arg=/PDBALTPATH:goosecoin_wallet.pdb
            -C linker=rust-lld -C link-arg=/OPT:NOICF -C link-arg=/DEBUG:NONE)
    CMAKE_ENV+=("CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_LINKER=rust-lld")
fi
ENCODED="$(IFS=$'\x1f'; printf '%s' "${FLAGS[*]}")"

case "$WHAT" in
    wallet) PKGS=(-p goose-wallet-app --bin goosecoin-wallet); BINS=(goosecoin-wallet) ;;
    node)   PKGS=(-p goose-node --bin goosenode -p goose-wallet --bin goosewallet); BINS=(goosenode goosewallet) ;;
    all)    PKGS=(-p goose-wallet-app --bin goosecoin-wallet -p goose-node --bin goosenode -p goose-wallet --bin goosewallet)
            BINS=(goosecoin-wallet goosenode goosewallet) ;;
esac
BUILD_ENV=("GOOSE_UPDATES=off" "CARGO_TARGET_DIR=$(native_path "$TARGET")" "CARGO_ENCODED_RUSTFLAGS=$ENCODED"
           "CARGO_BUILD_RUSTC=$RUSTC_BIN" "CARGO_BUILD_RUSTC_WRAPPER=" "CARGO_BUILD_RUSTC_WORKSPACE_WRAPPER="
           ${CMAKE_ENV[@]+"${CMAKE_ENV[@]}"})
[ -z "$JOBS" ] || BUILD_ENV+=("CARGO_BUILD_JOBS=$JOBS")

cd "$NODE"
TARGET_ARGS=(--target "$HOST_TARGET")
BUILT="$TARGET/$HOST_TARGET/release"
if [ "$OS" = windows ]; then
    # An explicit host triple adds a directory to RandomX's already deep CMake paths.
    # Ask Cargo from the same working directory whether its effective config still
    # writes to the unqualified release directory. The environment target was unset above.
    (
        probe="$(mktemp -d)"
        trap 'rm -rf "$probe"' EXIT
        printf '%s\n' '[package]' 'name = "goose-target-probe"' 'version = "0.0.0"' \
            'edition = "2021"' '[lib]' 'path = "lib.rs"' '[workspace]' > "$probe/Cargo.toml"
        : > "$probe/lib.rs"
        probe_target="$(native_path "$probe/target")"
        if ! env "${BUILD_ENV[@]}" "CARGO_TARGET_DIR=$probe_target" "CARGO_BUILD_BUILD_DIR=$probe_target" \
                "${CARGO[@]}" build --release --offline --quiet --manifest-path "$(native_path "$probe/Cargo.toml")" \
            || [ ! -f "$probe/target/release/libgoose_target_probe.rlib" ]; then
            die "Windows self-builds need Cargo's implicit host target. Remove [build] target from Cargo config."
        fi
    )
    TARGET_ARGS=()
    BUILT="$TARGET/release"
fi
info "building $WHAT ($VERSION, commit ${COMMIT:0:12}$DIRTY, target $HOST_TARGET)"
env "${BUILD_ENV[@]}" "${CARGO[@]}" build --release --locked "${TARGET_ARGS[@]}" "${PKGS[@]}"

# Always verify a self-built wallet reports updates off and the expected version before copying to outputs/.
if [ "$WHAT" != node ]; then
    tmp="$(mktemp -d)"
    out="$("$BUILT/goosecoin-wallet$EXE" --data "$(native_path "$tmp")" --light --pool http://127.0.0.1:9 --check)" \
        || { rm -rf "$tmp"; die "goosecoin-wallet --check failed: $out"; }
    rm -rf "$tmp"
    echo "$out"
    echo "$out" | grep -Eq '"ok": ?true' || die "the wallet's --check did not say ok"
    echo "$out" | grep -Eq '"updates": ?"off"' || die "the wallet would update itself; a self-built wallet must not"
    echo "$out" | grep -Fq "\"$VERSION\"" || die "the wallet does not say version $VERSION"
    ok "the wallet starts, says $VERSION and \"updates\": \"off\""
fi

# ---- --test: before anything goes to outputs/ ------------------------------------------------------------------
if [ "$TEST" -eq 1 ]; then
    for b in "${BINS[@]}"; do
        [ "$b" != goosecoin-wallet ] || continue
        out="$("$BUILT/$b$EXE" --help 2>&1 || true)"
        case "$out" in *"usage: $b"*) ok "$b starts" ;; *) die "$b did not start: $out" ;; esac
    done
    # RandomX is the mining hash and the block check. Built with these settings it must give RandomX's own known
    # answers and the chain's golden vectors, in the interpreter and the JIT, or this wallet would fork.
    info "RandomX known answers (built the same way as the programs)"
    env "${BUILD_ENV[@]}" "${CARGO[@]}" test --release --locked "${TARGET_ARGS[@]}" -p goose-ffi --test randomx \
        || die "RandomX did not give the chain's known answers: do not use this build. Nothing was put in outputs/."
    ok "RandomX gives the chain's known answers"
fi

DEST="$OUT/$OS-x86_64"
rm -rf "$DEST"
mkdir -p "$DEST"
for b in "${BINS[@]}"; do
    cp "$BUILT/$b$EXE" "$DEST/"
    if [ "$STRIP" -eq 1 ] && [ "$OS" = linux ]; then strip "$DEST/$b"; fi
done
if [ "$WHAT" != node ]; then
    if [ "$OS" = linux ]; then
        cp tools/install/install.sh "$DEST/"; chmod 755 "$DEST/install.sh"
        cp crates/goose-wallet-app/icons/icon-256.png "$DEST/goosecoin-wallet.png"
    else
        cp tools/install/install.cmd "$DEST/"
    fi
fi
{
    echo "SELF-BUILT, UNSIGNED. This is not an official Goosecoin release: it is not signed and not in the release log."
    echo "It never updates itself. To check an official download, see docs/VERIFY.md in the source."
    echo
    echo "version:  $VERSION"
    echo "commit:   $COMMIT$DIRTY"
    echo "compiler: $RUSTC_V"
    echo "system:   $OS x86_64"
    echo "built:    $WHAT, cargo build --release --locked, release flags (build.sh)"
    [ "$WHAT" = node ] || echo "checked:  wallet starts, version $VERSION, updates off (build.sh)"
    if [ "$TEST" -eq 1 ]; then
        if [ "$WHAT" = wallet ]; then
            echo "tested:   RandomX known answers (build.sh --test)"
        else
            echo "tested:   node/CLI programs start, RandomX known answers (build.sh --test)"
        fi
    fi
} > "$DEST/BUILD-INFO.txt"
ok "built: $DEST"

# ---- --package -------------------------------------------------------------------------------------------------
if [ "$PACKAGE" -eq 1 ]; then
    # Never the release names (goosecoin-wallet-<version>-..., SHA256SUMS.txt): people look for exactly those.
    name="goosecoin-SELFBUILT-UNSIGNED-$VERSION-$OS-x86_64"
    mkdir -p "$OUT/package"
    if [ "$OS" = linux ]; then
        archive="$OUT/package/$name.tar.gz"
        tar -C "$OUT" --transform "s|^$OS-x86_64|$name|" -czf "$archive" "$OS-x86_64"
    else
        archive="$OUT/package/$name.zip"
        rm -f "$archive"
        if command -v python >/dev/null 2>&1 && python -c 'import zipfile' >/dev/null 2>&1; then
            python -I -c 'import os,sys,zipfile
src,out,top=sys.argv[1:]
with zipfile.ZipFile(out,"w",zipfile.ZIP_DEFLATED) as z:
    for f in sorted(os.listdir(src)): z.write(os.path.join(src,f), top+"/"+f)' "$(native_path "$DEST")" "$(native_path "$archive")" "$name"
        else
            SRC="$(native_path "$DEST")" ZIP="$(native_path "$archive")" powershell.exe -NoProfile -Command \
                '$ErrorActionPreference="Stop"; Compress-Archive -Path (Join-Path $env:SRC "*") -DestinationPath $env:ZIP -Force'
        fi
    fi
    (cd "$OUT/package" && for f in goosecoin-SELFBUILT-UNSIGNED-*; do sha256sum "$f" 2>/dev/null || shasum -a 256 "$f"; done \
        > SHA256SUMS-selfbuilt-unsigned.txt)
    ok "package: $archive (self-built, unsigned: not an official release)"
fi
