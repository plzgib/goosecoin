#!/usr/bin/env bash
# Cross-platform build script for Goosecoin (Linux, macOS, Windows).
#
# Native-first by default: `./build.sh` detects your OS and builds goosenode,
# goosewallet, and goosecoin-wallet natively with no Docker required.
# Pass `--docker` (or cross-build flags like `--windows` on Linux) for opt-in
# containerized builds.
#
# Written to stay compatible with stock macOS Bash 3.2 as well as Bash 5+.

set -euo pipefail

CALLER_PWD="$(pwd)"
ROOT="$(cd "$(dirname "$0")" && pwd)"
NODE_DIR="$ROOT/node"
OUTPUT_ROOT="$ROOT/outputs"
RELEASE_DIR="$OUTPUT_ROOT/release"

# Self-built binaries always ship with auto-updates disabled (node/docs/RELEASES.md).
unset GOOSE_UPDATES

# Ensure common user toolchain paths are visible in non-interactive shells.
for p in "$HOME/.cargo/bin" "/opt/homebrew/bin" "/usr/local/bin"; do
    if [ -d "$p" ]; then
        case ":$PATH:" in
            *":$p:"*) ;;
            *) PATH="$p:$PATH" ;;
        esac
    fi
done
export PATH

# ----------------------------------------------------------------------------
# Logging & helpers
# ----------------------------------------------------------------------------

if [ -t 1 ] && [ -z "${NO_COLOR:-}" ]; then
    C_BOLD="$(printf '\033[1m')"
    C_RED="$(printf '\033[31m')"
    C_GREEN="$(printf '\033[32m')"
    C_YELLOW="$(printf '\033[33m')"
    C_CYAN="$(printf '\033[36m')"
    C_RESET="$(printf '\033[0m')"
else
    C_BOLD="" C_RED="" C_GREEN="" C_YELLOW="" C_CYAN="" C_RESET=""
fi

info() { printf '%s[info]%s %s\n' "$C_CYAN" "$C_RESET" "$*"; }
ok()   { printf '%s[ok]%s   %s\n' "$C_GREEN" "$C_RESET" "$*"; }
warn() { printf '%s[warn]%s %s\n' "$C_YELLOW" "$C_RESET" "$*" >&2; }
err()  { printf '%s[err]%s  %s\n' "$C_RED" "$C_RESET" "$*" >&2; }
die()  { err "$*"; exit 1; }

detect_host_os() {
    case "$(uname -s)" in
        Linux*)               echo "linux" ;;
        Darwin*)              echo "macos" ;;
        MINGW*|MSYS*|CYGWIN*) echo "windows" ;;
        *)                    echo "unknown" ;;
    esac
}

detect_host_arch() {
    case "$(uname -m)" in
        x86_64|amd64|AMD64) echo "x86_64" ;;
        arm64|aarch64)      echo "arm64" ;;
        *)                  uname -m ;;
    esac
}

detect_cores() {
    if command -v nproc >/dev/null 2>&1; then
        nproc
    elif command -v sysctl >/dev/null 2>&1; then
        sysctl -n hw.ncpu 2>/dev/null || echo 4
    elif [ -n "${NUMBER_OF_PROCESSORS:-}" ]; then
        echo "$NUMBER_OF_PROCESSORS"
    else
        echo 4
    fi
}

wallet_version() {
    sed -n 's/^version = "\(.*\)"$/\1/p' "$NODE_DIR/crates/goose-wallet-app/Cargo.toml" | head -n 1
}

workflow_rust_version() {
    local wf="$ROOT/.github/workflows/goosecoin-wallet-release.yml"
    local v=""
    if [ -f "$wf" ]; then
        v="$(sed -n 's/^  RUST: "\(.*\)"$/\1/p' "$wf" | head -n 1)"
    fi
    echo "${v:-1.100.1}"
}

sha256_file() {
    if command -v sha256sum >/dev/null 2>&1; then
        sha256sum "$1" | awk '{print $1}'
    elif command -v shasum >/dev/null 2>&1; then
        shasum -a 256 "$1" | awk '{print $1}'
    else
        python3 -c 'import hashlib,sys; print(hashlib.sha256(open(sys.argv[1],"rb").read()).hexdigest())' "$1"
    fi
}

write_checksums() {
    local dir="$1"
    local tmp="$dir/SHA256SUMS.txt.tmp"
    : > "$tmp"
    (
        cd "$dir"
        for f in *; do
            [ -f "$f" ] || continue
            case "$f" in
                SHA256SUMS.txt|SHA256SUMS.txt.tmp|build-info.txt) continue ;;
            esac
            printf '%s  %s\n' "$(sha256_file "$f")" "$f"
        done
    ) > "$tmp"
    mv "$tmp" "$dir/SHA256SUMS.txt"
}

is_git_repo() {
    command -v git >/dev/null 2>&1 && git -C "$ROOT" rev-parse --git-dir >/dev/null 2>&1
}

resolve_abs_dir() {
    local p="$1"
    case "$p" in
        /*|[A-Za-z]:/*|[A-Za-z]:\\*) printf '%s\n' "$p" ;;
        *) (cd "$CALLER_PWD" && mkdir -p "$p" && cd "$p" && pwd) ;;
    esac
}

write_build_info() {
    local dir="$1"
    local platform="$2"
    local mode="$3"
    local rustc_ver="$4"
    local rev="${GOOSE_SOURCE_COMMIT:-unknown}"
    if is_git_repo; then
        rev="$(git -C "$ROOT" rev-parse --short=12 HEAD 2>/dev/null || echo "$rev")"
    fi
    cat > "$dir/build-info.txt" <<EOF
project: goosecoin
version: $(wallet_version)
commit: $rev
platform: $platform
mode: $mode
targets: $TARGET_MODE
compiler: $rustc_ver
auto_updates: off
built_utc: $(date -u '+%Y-%m-%dT%H:%M:%SZ')
EOF
}

copy_outputs_if_requested() {
    local src="$1"
    local label="$2"
    if [ -n "$COPY_DIR" ]; then
        mkdir -p "$COPY_DIR/$label"
        cp -R "$src"/. "$COPY_DIR/$label/"
        ok "Copied outputs to $COPY_DIR/$label"
    fi
}

# ----------------------------------------------------------------------------
# Usage
# ----------------------------------------------------------------------------

usage() {
    cat <<'EOF'
Goosecoin cross-platform build script (native by default, Docker opt-in)

Usage:
  ./build.sh [OPTIONS]

Quick start:
  ./build.sh                         Build natively for this OS (node + CLI + wallet)
  ./build.sh --daemon                Build headless binaries only (goosenode + goosewallet)
  ./build.sh --wallet                Build desktop wallet only (goosecoin-wallet)
  ./build.sh --docker                Build for this OS inside Docker instead of natively
  ./build.sh --windows --docker      Build single-file Windows MSVC .exe via Docker
  ./build.sh --linux --docker        Build portable Ubuntu 22.04 Linux binaries via Docker
  ./build.sh --release               Also create packaged archives + SHA256SUMS.txt

Platform options (may be combined; default is --native):
  --native                Build natively for the current OS (default)
  --linux                 Build for Linux (native on Linux, Docker on host arch elsewhere)
  --ubuntu22              Build portable Linux binaries in Ubuntu 22.04 Docker (glibc 2.35)
  --ubuntu24              Build Linux binaries in Ubuntu 24.04 Docker
  --ubuntu26              Build Linux binaries in Ubuntu 26.04 Docker
  --windows, --win        Build single-file Windows MSVC .exe (native on Windows, Docker elsewhere)
  --macos, --mac          Build natively on macOS (or over SSH when MAC_HOST is set)
  --all                   Build all available platforms and print a summary table

Mode & container options:
  --docker                Use Docker container instead of native host toolchain
  --build-docker          Enable Docker mode and build/rebuild local Docker image(s) before building

Target options (default is --both):
  --both, --all-bins      Build goosenode, goosewallet, and goosecoin-wallet (default)
  --daemon, --node, --cli Build headless goosenode + goosewallet only (no WebKitGTK on Linux)
  --wallet, --gui         Build desktop goosecoin-wallet only

Build & packaging options:
  --jobs N, -j N          Limit parallel Cargo jobs (default: auto)
  --clean                 Clean build artifacts before building
  --strip                 Strip debug symbols on Linux/macOS (Windows MSVC uses /DEBUG:NONE)
  --check-only            Check submodules, vendor pins, and prerequisites without compiling
  --test                  Run quick post-build binary sanity checks (--help / --check)
  --release               Package outputs into outputs/release/ with SHA256SUMS.txt
  --copy DIR              Also copy built outputs into DIR
  --no-app                On macOS, skip creating Goose3 Wallet.app bundle
  -h, --help              Show this help

Environment variables:
  MAC_HOST                Optional SSH target for remote macOS builds from another OS
                          (example: MAC_HOST=user@mac.example.com ./build.sh --macos)
  DOCKER_PLATFORM         Optional Docker --platform for Linux Docker builds (e.g. linux/amd64)
  RUST_VERSION            Rust version for Docker builder images (default: from release workflow)
EOF
}

# ----------------------------------------------------------------------------
# Argument parsing
# ----------------------------------------------------------------------------

HOST_OS="$(detect_host_os)"
HOST_ARCH="$(detect_host_arch)"

PLAT_NATIVE=0
PLAT_LINUX=0
PLAT_UBUNTU22=0
PLAT_UBUNTU24=0
PLAT_UBUNTU26=0
PLAT_WINDOWS=0
PLAT_MACOS=0
PLAT_ALL=0

USE_DOCKER=0
BUILD_DOCKER=0
TARGET_MODE="both"
JOBS=""
CLEAN=0
STRIP=0
CHECK_ONLY=0
RUN_TEST=0
DO_RELEASE=0
COPY_DIR=""
NO_APP=0

while [ $# -gt 0 ]; do
    case "$1" in
        --native)                PLAT_NATIVE=1 ;;
        --linux)                 PLAT_LINUX=1 ;;
        --ubuntu22)              PLAT_UBUNTU22=1 ;;
        --ubuntu24)              PLAT_UBUNTU24=1 ;;
        --ubuntu26)              PLAT_UBUNTU26=1 ;;
        --windows|--win)         PLAT_WINDOWS=1 ;;
        --macos|--mac)           PLAT_MACOS=1 ;;
        --all)                   PLAT_ALL=1 ;;
        --docker)                USE_DOCKER=1 ;;
        --build-docker)          BUILD_DOCKER=1; USE_DOCKER=1 ;;
        --both|--all-bins)       TARGET_MODE="both" ;;
        --daemon|--node|--cli)   TARGET_MODE="daemon" ;;
        --wallet|--gui)          TARGET_MODE="wallet" ;;
        --jobs|-j)
            shift
            [ $# -gt 0 ] || die "--jobs requires a number"
            JOBS="$1"
            ;;
        --jobs=*)                JOBS="${1#*=}" ;;
        --clean)                 CLEAN=1 ;;
        --strip)                 STRIP=1 ;;
        --check-only)            CHECK_ONLY=1 ;;
        --test)                  RUN_TEST=1 ;;
        --release)               DO_RELEASE=1 ;;
        --copy)
            shift
            [ $# -gt 0 ] || die "--copy requires a directory path"
            COPY_DIR="$1"
            ;;
        --copy=*)                COPY_DIR="${1#*=}" ;;
        --no-app)                NO_APP=1 ;;
        -h|--help)               usage; exit 0 ;;
        *)                       die "Unknown option: $1 (try ./build.sh --help)" ;;
    esac
    shift
done

if [ -n "$JOBS" ]; then
    case "$JOBS" in
        ''|*[!0-9]*) die "--jobs must be a positive integer, got: $JOBS" ;;
    esac
    [ "$JOBS" -ge 1 ] || die "--jobs must be >= 1"
fi

if [ -n "$COPY_DIR" ]; then
    COPY_DIR="$(resolve_abs_dir "$COPY_DIR")"
fi

# Default to current host OS when no explicit platform flag was passed.
if [ "$PLAT_NATIVE" -eq 0 ] && [ "$PLAT_LINUX" -eq 0 ] && [ "$PLAT_UBUNTU22" -eq 0 ] \
   && [ "$PLAT_UBUNTU24" -eq 0 ] && [ "$PLAT_UBUNTU26" -eq 0 ] && [ "$PLAT_WINDOWS" -eq 0 ] && [ "$PLAT_MACOS" -eq 0 ] \
   && [ "$PLAT_ALL" -eq 0 ]; then
    PLAT_NATIVE=1
fi

# ----------------------------------------------------------------------------
# Submodule & vendor pin checks
# ----------------------------------------------------------------------------

ensure_submodules_and_pins() {
    local rx="$NODE_DIR/vendor/randomx/CMakeLists.txt"
    local ml="$NODE_DIR/vendor/mldsa-native/mldsa/mldsa_native.c"

    if [ ! -f "$rx" ] || [ ! -f "$ml" ]; then
        if is_git_repo; then
            info "Initializing vendored submodules (randomx, mldsa-native)..."
            git -C "$ROOT" submodule update --init --recursive
        else
            die "Vendored sources missing ($rx or $ml). Clone with: git clone --recurse-submodules"
        fi
    fi

    if is_git_repo && [ -f "$NODE_DIR/vendor/check-pins.sh" ]; then
        info "Verifying vendored submodule commits (node/vendor/check-pins.sh)..."
        (cd "$NODE_DIR" && bash ./vendor/check-pins.sh) || die "Vendor pin check failed"
    else
        warn "Skipping git submodule pin check (no git metadata in $ROOT)"
    fi
}

cargo_pkg_args() {
    case "$TARGET_MODE" in
        daemon) printf '%s\n' -p goose-node --bin goosenode -p goose-wallet --bin goosewallet ;;
        wallet) printf '%s\n' -p goose-wallet-app --bin goosecoin-wallet ;;
        both)   printf '%s\n' -p goose-node --bin goosenode -p goose-wallet --bin goosewallet -p goose-wallet-app --bin goosecoin-wallet ;;
    esac
}

selected_bins() {
    local ext="${1:-}"
    case "$TARGET_MODE" in
        daemon) printf '%s\n' "goosenode${ext}" "goosewallet${ext}" ;;
        wallet) printf '%s\n' "goosecoin-wallet${ext}" ;;
        both)   printf '%s\n' "goosenode${ext}" "goosewallet${ext}" "goosecoin-wallet${ext}" ;;
    esac
}

# ----------------------------------------------------------------------------
# Prerequisite checks
# ----------------------------------------------------------------------------

linux_distro_hint() {
    local id=""
    if [ -f /etc/os-release ]; then
        id="$(sed -n 's/^ID=//p' /etc/os-release | tr -d '"' | head -n 1)"
    fi
    case "$id" in
        ubuntu|debian|linuxmint|pop)
            if [ "$TARGET_MODE" = "daemon" ]; then
                echo "  sudo apt-get update && sudo apt-get install -y build-essential cmake pkg-config git"
            else
                echo "  sudo apt-get update && sudo apt-get install -y build-essential cmake pkg-config libwebkit2gtk-4.1-dev libgtk-3-dev libayatana-appindicator3-dev git"
            fi
            ;;
        fedora|rhel|centos|rocky|almalinux)
            if [ "$TARGET_MODE" = "daemon" ]; then
                echo "  sudo dnf install -y gcc gcc-c++ make cmake pkgconf-pkg-config git"
            else
                echo "  sudo dnf install -y gcc gcc-c++ make cmake pkgconf-pkg-config webkit2gtk4.1-devel gtk3-devel libappindicator-gtk3-devel git"
            fi
            ;;
        arch|manjaro|endeavouros)
            if [ "$TARGET_MODE" = "daemon" ]; then
                echo "  sudo pacman -Syu --needed base-devel cmake pkgconf git"
            else
                echo "  sudo pacman -Syu --needed base-devel cmake pkgconf webkit2gtk-4.1 gtk3 libayatana-appindicator git"
            fi
            ;;
        opensuse*|suse*)
            if [ "$TARGET_MODE" = "daemon" ]; then
                echo "  sudo zypper install gcc gcc-c++ make cmake pkg-config git"
            else
                echo "  sudo zypper install gcc gcc-c++ make cmake pkg-config 'pkgconfig(webkit2gtk-4.1)' gtk3-devel libayatana-appindicator3-devel git"
            fi
            ;;
        *)
            echo "  See docs/LINUX.md for package names for your distribution."
            ;;
    esac
}

check_linux_native_deps() {
    local missing=0
    if ! command -v cargo >/dev/null 2>&1 || ! command -v rustc >/dev/null 2>&1; then
        err "Missing Rust toolchain (cargo / rustc). Install from: https://rustup.rs"
        missing=1
    fi
    if ! command -v cmake >/dev/null 2>&1; then
        err "Missing cmake"
        missing=1
    fi
    if ! command -v cc >/dev/null 2>&1 && ! command -v gcc >/dev/null 2>&1 && ! command -v clang >/dev/null 2>&1; then
        err "Missing C compiler (gcc or clang)"
        missing=1
    fi
    if ! command -v c++ >/dev/null 2>&1 && ! command -v g++ >/dev/null 2>&1 && ! command -v clang++ >/dev/null 2>&1; then
        err "Missing C++ compiler (g++ or clang++)"
        missing=1
    fi
    if [ "$TARGET_MODE" != "daemon" ]; then
        if ! command -v pkg-config >/dev/null 2>&1; then
            err "Missing pkg-config (required for desktop wallet GUI)"
            missing=1
        else
            if ! pkg-config --exists webkit2gtk-4.1; then
                err "Missing webkit2gtk-4.1 development files (required for desktop wallet GUI)"
                missing=1
            fi
            if ! pkg-config --exists gtk+-3.0; then
                err "Missing gtk+-3.0 development files (required for desktop wallet GUI)"
                missing=1
            fi
        fi
    fi
    if [ "$missing" -ne 0 ]; then
        warn "Install the missing Linux prerequisites and re-run ./build.sh:"
        linux_distro_hint >&2
        warn "Or build headless binaries only with: ./build.sh --daemon"
        warn "Or build inside Docker with:          ./build.sh --linux --docker"
        return 1
    fi
    ok "Linux native prerequisites OK ($(rustc -V))"
    return 0
}

check_macos_native_deps() {
    local missing=0
    if ! command -v clang >/dev/null 2>&1 || ! command -v clang++ >/dev/null 2>&1; then
        err "Missing Xcode Command Line Tools (clang / clang++). Run: xcode-select --install"
        missing=1
    fi
    if ! command -v cmake >/dev/null 2>&1; then
        err "Missing cmake. Install via Homebrew: brew install cmake"
        missing=1
    fi
    if ! command -v cargo >/dev/null 2>&1 || ! command -v rustc >/dev/null 2>&1; then
        err "Missing Rust toolchain (cargo / rustc). Install from: https://rustup.rs"
        missing=1
    fi
    if [ "$missing" -ne 0 ]; then
        return 1
    fi
    ok "macOS native prerequisites OK ($(rustc -V), $(cmake --version | head -n 1))"
    return 0
}

check_windows_native_deps() {
    local missing=0
    if ! command -v cargo >/dev/null 2>&1 || ! command -v rustc >/dev/null 2>&1; then
        err "Missing Rust MSVC toolchain (cargo / rustc). Install from: https://rustup.rs"
        missing=1
    else
        local host_triple
        host_triple="$(rustc -vV | sed -n 's/^host: //p' | head -n 1)"
        case "$host_triple" in
            x86_64-pc-windows-msvc) ;;
            *)
                err "Rust default host is '$host_triple'; single-file Windows x86_64 builds require 'x86_64-pc-windows-msvc'."
                warn "Run: rustup default stable-x86_64-pc-windows-msvc"
                missing=1
                ;;
        esac
    fi
    if ! command -v cmake >/dev/null 2>&1; then
        err "Missing cmake. Install via: winget install Kitware.CMake (or Visual Studio C++ CMake tools)"
        missing=1
    fi
    if ! command -v cl.exe >/dev/null 2>&1 && ! command -v cl >/dev/null 2>&1; then
        err "MSVC compiler (cl.exe) not found on PATH."
        warn "Open a 'x64 Native Tools Command Prompt for VS' or run 'build.cmd' from Command Prompt/PowerShell (build.cmd auto-loads vcvars64.bat)."
        warn "Or build with Docker Desktop: ./build.sh --windows --docker"
        missing=1
    fi
    if [ "$missing" -ne 0 ]; then
        return 1
    fi
    ok "Windows native MSVC prerequisites OK ($(rustc -V))"
    return 0
}

check_docker() {
    if ! command -v docker >/dev/null 2>&1; then
        err "Docker is not installed or not on PATH."
        return 1
    fi
    if ! docker info >/dev/null 2>&1; then
        err "Docker daemon is not running or not accessible."
        return 1
    fi
    return 0
}

# ----------------------------------------------------------------------------
# Post-build sanity checks & packaging
# ----------------------------------------------------------------------------

encode_rustflags() {
    local sep out="" arg
    sep="$(printf '\037')"
    for arg in "$@"; do
        if [ -z "$out" ]; then
            out="$arg"
        else
            out="${out}${sep}${arg}"
        fi
    done
    printf '%s' "$out"
}

check_cli_help() {
    local bin="$1"
    local expect="$2"
    local out rc=0
    set +e
    out="$("$bin" --help 2>&1)"
    rc=$?
    set -e
    if [ "$rc" -ge 126 ]; then
        err "$(basename "$bin") failed to launch (exit $rc): $out"
        return 1
    fi
    case "$out" in
        *"$expect"*) ok "$(basename "$bin") launched cleanly" ;;
        *)
            err "Unexpected --help output from $(basename "$bin") (exit $rc): $out"
            return 1
            ;;
    esac
}

sanity_test_dir() {
    local dir="$1"
    local ext="${2:-}"
    local bin
    info "Running sanity checks in $dir..."
    if [ -x "$dir/goosenode${ext}" ] || [ -f "$dir/goosenode${ext}" ]; then
        check_cli_help "$dir/goosenode${ext}" "usage: goosenode" || return 1
    fi
    if [ -x "$dir/goosewallet${ext}" ] || [ -f "$dir/goosewallet${ext}" ]; then
        check_cli_help "$dir/goosewallet${ext}" "usage: goosewallet" || return 1
    fi
    bin="$dir/goosecoin-wallet${ext}"
    if [ -x "$bin" ] || [ -f "$bin" ]; then
        local tmpd out
        tmpd="$(mktemp -d)"
        out="$("$bin" --data "$tmpd" --light --pool http://127.0.0.1:9 --check)" || {
            rm -rf "$tmpd"
            err "goosecoin-wallet${ext} --check failed"
            return 1
        }
        rm -rf "$tmpd"
        echo "$out"
        case "$out" in
            *'"ok":true'*'"updates":"off"'*) ok "goosecoin-wallet${ext} --check passed (updates=off)" ;;
            *) err "Unexpected --check output from goosecoin-wallet${ext}"; return 1 ;;
        esac
    fi
}

package_release_dir() {
    local src_dir="$1"
    local slug="$2"
    local kind="$3" # tar or zip
    local ver
    ver="$(wallet_version)"
    mkdir -p "$RELEASE_DIR"
    local base="goosecoin-${ver}-${slug}"
    if [ "$kind" = "zip" ]; then
        local archive="$RELEASE_DIR/${base}.zip"
        rm -f "$archive"
        if command -v zip >/dev/null 2>&1; then
            (cd "$src_dir" && zip -qr "$archive" .)
        elif [ "$HOST_OS" = "windows" ] && command -v powershell.exe >/dev/null 2>&1; then
            PKG_SRC="$(docker_host_path "$src_dir")" PKG_OUT="$(docker_host_path "$archive")" \
                powershell.exe -NoProfile -Command '$ErrorActionPreference = "Stop"; $items = Get-ChildItem -LiteralPath $env:PKG_SRC | ForEach-Object { $_.FullName }; for ($i = 1; $i -le 5; $i++) { try { if (Test-Path -LiteralPath $env:PKG_OUT) { Remove-Item -LiteralPath $env:PKG_OUT -Force }; Compress-Archive -LiteralPath $items -DestinationPath $env:PKG_OUT -Force; break } catch { if ($i -eq 5) { throw }; Start-Sleep -Seconds 1 } }; if (-not (Test-Path -LiteralPath $env:PKG_OUT)) { throw "Archive not created" }'
        elif command -v python3 >/dev/null 2>&1 && python3 -c 'import zipfile' >/dev/null 2>&1; then
            python3 - "$src_dir" "$archive" <<'PY'
import os, sys, zipfile
src, out = sys.argv[1], sys.argv[2]
with zipfile.ZipFile(out, "w", zipfile.ZIP_DEFLATED) as zf:
    for root, _, files in os.walk(src):
        for fn in sorted(files):
            full = os.path.join(root, fn)
            zf.write(full, os.path.relpath(full, src))
PY
        elif command -v powershell.exe >/dev/null 2>&1; then
            PKG_SRC="$(docker_host_path "$src_dir")" PKG_OUT="$(docker_host_path "$archive")" \
                powershell.exe -NoProfile -Command '$ErrorActionPreference = "Stop"; $items = Get-ChildItem -LiteralPath $env:PKG_SRC | ForEach-Object { $_.FullName }; for ($i = 1; $i -le 5; $i++) { try { if (Test-Path -LiteralPath $env:PKG_OUT) { Remove-Item -LiteralPath $env:PKG_OUT -Force }; Compress-Archive -LiteralPath $items -DestinationPath $env:PKG_OUT -Force; break } catch { if ($i -eq 5) { throw }; Start-Sleep -Seconds 1 } }; if (-not (Test-Path -LiteralPath $env:PKG_OUT)) { throw "Archive not created" }'
        else
            die "Neither zip, python3, nor powershell.exe available to create $archive"
        fi
        ok "Packaged $archive"
    else
        local archive="$RELEASE_DIR/${base}.tar.gz"
        rm -f "$archive"
        tar -C "$src_dir" -czf "$archive" .
        ok "Packaged $archive"
    fi
}

# ----------------------------------------------------------------------------
# macOS .app bundle builder (uses only built-in macOS tools: sips, iconutil, codesign)
# ----------------------------------------------------------------------------

build_macos_app_bundle() {
    local out_dir="$1"
    local bin="$out_dir/goosecoin-wallet"
    [ -f "$bin" ] || return 0
    [ "$NO_APP" -eq 0 ] || return 0

    local ver app icon_png iconset icns
    ver="$(wallet_version)"
    app="$out_dir/Goose3 Wallet.app"
    rm -rf "$app"
    mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
    cp "$bin" "$app/Contents/MacOS/goosecoin-wallet"
    chmod 755 "$app/Contents/MacOS/goosecoin-wallet"

    icon_png="$NODE_DIR/crates/goose-wallet-app/icons/icon-512.png"
    icns="$app/Contents/Resources/goosecoin-wallet.icns"
    if [ -f "$icon_png" ] && command -v sips >/dev/null 2>&1 && command -v iconutil >/dev/null 2>&1; then
        iconset="$(mktemp -d)/goosecoin-wallet.iconset"
        mkdir -p "$iconset"
        local at="@" sz dbl
        for sz in 16 32 128 256; do
            dbl=$((sz * 2))
            sips -z "$sz" "$sz" "$icon_png" --out "$iconset/icon_${sz}x${sz}.png" >/dev/null
            sips -z "$dbl" "$dbl" "$icon_png" --out "$iconset/icon_${sz}x${sz}${at}2x.png" >/dev/null
        done
        cp "$icon_png" "$iconset/icon_512x512.png"
        iconutil -c icns "$iconset" -o "$icns"
        rm -rf "$(dirname "$iconset")"
    fi

    cat > "$app/Contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleDevelopmentRegion</key>
    <string>en</string>
    <key>CFBundleDisplayName</key>
    <string>Goose3 Wallet</string>
    <key>CFBundleExecutable</key>
    <string>goosecoin-wallet</string>
    <key>CFBundleIconFile</key>
    <string>goosecoin-wallet</string>
    <key>CFBundleIdentifier</key>
    <string>org.goosecoin.wallet3</string>
    <key>CFBundleInfoDictionaryVersion</key>
    <string>6.0</string>
    <key>CFBundleName</key>
    <string>Goose3 Wallet</string>
    <key>CFBundlePackageType</key>
    <string>APPL</string>
    <key>CFBundleShortVersionString</key>
    <string>${ver}</string>
    <key>CFBundleVersion</key>
    <string>${ver}</string>
    <key>LSMinimumSystemVersion</key>
    <string>12.0</string>
    <key>NSHighResolutionCapable</key>
    <true/>
</dict>
</plist>
EOF

    if command -v codesign >/dev/null 2>&1; then
        codesign --force --deep --sign - "$app" >/dev/null 2>&1 || warn "Ad-hoc codesign skipped"
    fi
    ok "Created macOS app bundle: $app"
}

# ----------------------------------------------------------------------------
# Native builders
# ----------------------------------------------------------------------------

build_linux_native() {
    local label="Linux-${HOST_ARCH}"
    local out_dir="$OUTPUT_ROOT/$label"
    info "=== Building $label (native) ==="
    check_linux_native_deps || return 1
    [ "$CHECK_ONLY" -eq 0 ] || return 0

    local cargo_home="${CARGO_HOME:-$HOME/.cargo}"
    local target_dir host_triple
    target_dir="$(resolve_abs_dir "${CARGO_TARGET_DIR:-$NODE_DIR/target}")"
    host_triple="$(rustc -vV | sed -n 's/^host: //p' | head -n 1)"

    if [ "$CLEAN" -eq 1 ]; then
        (cd "$NODE_DIR" && unset CARGO_BUILD_TARGET && CARGO_TARGET_DIR="$target_dir" cargo clean)
    fi

    local eflags
    eflags="$(encode_rustflags \
        "--remap-path-prefix=${ROOT}=/src" \
        "--remap-path-prefix=${cargo_home}=/cargo" \
        "--remap-path-prefix=${target_dir}=/target")"
    local pkg_args=()
    local line
    while IFS= read -r line; do
        pkg_args+=("$line")
    done <<EOF
$(cargo_pkg_args)
EOF

    local jobs_env=()
    [ -n "$JOBS" ] && jobs_env=("CARGO_BUILD_JOBS=$JOBS")

    info "Running cargo build --release --locked --target ${host_triple} (${TARGET_MODE})..."
    (
        cd "$NODE_DIR"
        unset CARGO_BUILD_TARGET RUSTFLAGS
        env ${jobs_env[@]+"${jobs_env[@]}"} \
            CARGO_TARGET_DIR="$target_dir" \
            CARGO_ENCODED_RUSTFLAGS="$eflags" \
            cargo build --release --locked --target "$host_triple" "${pkg_args[@]}"
    )

    rm -rf "$out_dir"
    mkdir -p "$out_dir"
    while IFS= read -r b; do
        cp "$target_dir/$host_triple/release/$b" "$out_dir/$b"
        chmod 755 "$out_dir/$b"
        if [ "$STRIP" -eq 1 ] && command -v strip >/dev/null 2>&1; then
            strip "$out_dir/$b" || true
        fi
    done <<EOF
$(selected_bins "")
EOF

    if [ "$TARGET_MODE" != "daemon" ] && [ -f "$NODE_DIR/tools/install/install.sh" ]; then
        cp "$NODE_DIR/tools/install/install.sh" "$out_dir/install.sh"
        chmod 755 "$out_dir/install.sh"
        [ -f "$NODE_DIR/crates/goose-wallet-app/icons/icon-256.png" ] && \
            cp "$NODE_DIR/crates/goose-wallet-app/icons/icon-256.png" "$out_dir/goosecoin-wallet.png"
    fi

    write_build_info "$out_dir" "$label" "native" "$(rustc -V)"
    write_checksums "$out_dir"
    ok "Built $label -> $out_dir"

    if [ "$RUN_TEST" -eq 1 ]; then
        sanity_test_dir "$out_dir" "" || return 1
    fi
    if [ "$DO_RELEASE" -eq 1 ]; then
        package_release_dir "$out_dir" "linux-${HOST_ARCH}" "tar"
    fi
    copy_outputs_if_requested "$out_dir" "$label"
}

build_macos_native() {
    if [ "$HOST_OS" != "macos" ]; then
        if [ -n "${MAC_HOST:-}" ]; then
            build_macos_remote
            return $?
        fi
        err "macOS builds must run on macOS (or set MAC_HOST=user@host.example.com to build over SSH)."
        return 1
    fi

    local label="macOS-${HOST_ARCH}"
    local out_dir="$OUTPUT_ROOT/$label"
    info "=== Building $label (native) ==="
    check_macos_native_deps || return 1
    [ "$CHECK_ONLY" -eq 0 ] || return 0

    local cargo_home="${CARGO_HOME:-$HOME/.cargo}"
    local target_dir host_triple
    target_dir="$(resolve_abs_dir "${CARGO_TARGET_DIR:-$NODE_DIR/target}")"
    host_triple="$(rustc -vV | sed -n 's/^host: //p' | head -n 1)"

    if [ "$CLEAN" -eq 1 ]; then
        (cd "$NODE_DIR" && unset CARGO_BUILD_TARGET && CARGO_TARGET_DIR="$target_dir" cargo clean)
    fi

    local eflags
    eflags="$(encode_rustflags \
        "--remap-path-prefix=${ROOT}=/src" \
        "--remap-path-prefix=${cargo_home}=/cargo" \
        "--remap-path-prefix=${target_dir}=/target")"
    local pkg_args=()
    local line
    while IFS= read -r line; do
        pkg_args+=("$line")
    done <<EOF
$(cargo_pkg_args)
EOF

    local jobs_env=()
    [ -n "$JOBS" ] && jobs_env=("CARGO_BUILD_JOBS=$JOBS")

    info "Running cargo build --release --locked --target ${host_triple} (${TARGET_MODE})..."
    (
        cd "$NODE_DIR"
        unset CARGO_BUILD_TARGET RUSTFLAGS
        env ${jobs_env[@]+"${jobs_env[@]}"} \
            CARGO_TARGET_DIR="$target_dir" \
            CARGO_ENCODED_RUSTFLAGS="$eflags" \
            cargo build --release --locked --target "$host_triple" "${pkg_args[@]}"
    )

    rm -rf "$out_dir"
    mkdir -p "$out_dir"
    while IFS= read -r b; do
        cp "$target_dir/$host_triple/release/$b" "$out_dir/$b"
        chmod 755 "$out_dir/$b"
        if [ "$STRIP" -eq 1 ] && command -v strip >/dev/null 2>&1; then
            strip -x "$out_dir/$b" || true
        fi
    done <<EOF
$(selected_bins "")
EOF

    if [ "$TARGET_MODE" != "daemon" ]; then
        build_macos_app_bundle "$out_dir"
    fi

    write_build_info "$out_dir" "$label" "native" "$(rustc -V)"
    write_checksums "$out_dir"
    ok "Built $label -> $out_dir"

    if [ "$RUN_TEST" -eq 1 ]; then
        sanity_test_dir "$out_dir" "" || return 1
    fi
    if [ "$DO_RELEASE" -eq 1 ]; then
        package_release_dir "$out_dir" "macos-${HOST_ARCH}" "tar"
    fi
    copy_outputs_if_requested "$out_dir" "$label"
}

build_macos_remote() {
    local extra_args="--native --${TARGET_MODE}"
    [ "$CLEAN" -eq 1 ] && extra_args="$extra_args --clean"
    [ "$STRIP" -eq 1 ] && extra_args="$extra_args --strip"
    [ "$CHECK_ONLY" -eq 1 ] && extra_args="$extra_args --check-only"
    [ "$RUN_TEST" -eq 1 ] && extra_args="$extra_args --test"
    [ "$DO_RELEASE" -eq 1 ] && extra_args="$extra_args --release"
    [ "$NO_APP" -eq 1 ] && extra_args="$extra_args --no-app"
    [ -n "$JOBS" ] && extra_args="$extra_args --jobs $JOBS"

    local src_commit="unknown"
    if is_git_repo; then
        src_commit="$(git -C "$ROOT" rev-parse --short=12 HEAD 2>/dev/null || echo unknown)"
    fi

    info "=== Building macOS remotely on $MAC_HOST ==="
    local remote_dir
    remote_dir="$(ssh "$MAC_HOST" 'mktemp -d "${TMPDIR:-/tmp}/goosecoin-src.XXXXXX"')"
    [ -n "$remote_dir" ] || { err "Failed to create temporary directory on $MAC_HOST"; return 1; }
    local rc=0
    set +e
    (
        set -euo pipefail
        rsync -a --exclude='node/target' --exclude='outputs' --exclude='.git' "$ROOT/" "$MAC_HOST:$remote_dir/"
        ssh "$MAC_HOST" "cd '$remote_dir' && CARGO_TARGET_DIR=\"\$HOME/.cache/goosecoin-build-target\" GOOSE_SOURCE_COMMIT='$src_commit' ./build.sh $extra_args"
        if [ "$CHECK_ONLY" -eq 0 ]; then
            mkdir -p "$OUTPUT_ROOT"
            local remote_mac_dirs dname
            remote_mac_dirs="$(ssh "$MAC_HOST" "cd '$remote_dir/outputs' && ls -d macOS-* 2>/dev/null || true")"
            for dname in $remote_mac_dirs; do
                rm -rf "$OUTPUT_ROOT/$dname"
            done
            rsync -a "$MAC_HOST:$remote_dir/outputs/" "$OUTPUT_ROOT/"
            ok "Synced remote macOS outputs into $OUTPUT_ROOT"
            for dname in $remote_mac_dirs; do
                [ -d "$OUTPUT_ROOT/$dname" ] || continue
                copy_outputs_if_requested "$OUTPUT_ROOT/$dname" "$dname"
            done
        fi
    )
    rc=$?
    set -e
    ssh "$MAC_HOST" "rm -rf '$remote_dir'" >/dev/null 2>&1 || true
    return "$rc"
}

build_windows_native() {
    local label="Windows-x86_64"
    local out_dir="$OUTPUT_ROOT/$label"
    info "=== Building $label (native MSVC, single-file .exe) ==="
    check_windows_native_deps || return 1
    [ "$CHECK_ONLY" -eq 0 ] || return 0

    local cargo_home="${CARGO_HOME:-$HOME/.cargo}"
    local target_dir
    target_dir="$(resolve_abs_dir "${CARGO_TARGET_DIR:-$NODE_DIR/target}")"

    if [ "$CLEAN" -eq 1 ]; then
        (cd "$NODE_DIR" && unset CARGO_BUILD_TARGET && CARGO_TARGET_DIR="$target_dir" cargo clean)
    fi

    local eflags
    eflags="$(encode_rustflags \
        "--remap-path-prefix=${ROOT}=/src" \
        "--remap-path-prefix=${cargo_home}=/cargo" \
        "--remap-path-prefix=${target_dir}=/target" \
        "-C" "target-feature=+crt-static" \
        "-C" "linker=rust-lld" \
        "-C" "link-arg=/Brepro" \
        "-C" "link-arg=/OPT:NOICF" \
        "-C" "link-arg=/DEBUG:NONE")"

    local pkg_args=()
    local line
    while IFS= read -r line; do
        pkg_args+=("$line")
    done <<EOF
$(cargo_pkg_args)
EOF

    local jobs_env=()
    [ -n "$JOBS" ] && jobs_env=("CARGO_BUILD_JOBS=$JOBS")

    # Prefer Ninja or NMake Makefiles over MSBuild when the MSVC env is loaded so
    # deep checkout paths do not hit MSBuild's 260-char MAX_PATH limit.
    local cmake_gen_env=()
    local auto_cmake_gen=""
    if [ -z "${CMAKE_GENERATOR:-}" ] && [ -z "${HOST_CMAKE_GENERATOR:-}" ] \
        && [ -z "${CMAKE_GENERATOR_x86_64_pc_windows_msvc:-}" ] \
        && [ -z "$(printenv 'CMAKE_GENERATOR_x86_64-pc-windows-msvc' 2>/dev/null || true)" ] \
        && [ -z "${CMAKE_GENERATOR_PLATFORM:-}" ] \
        && [ -z "${CMAKE_GENERATOR_TOOLSET:-}" ] \
        && [ -z "${CMAKE_GENERATOR_INSTANCE:-}" ] \
        && [ -z "${CMAKE_TOOLCHAIN_FILE:-}" ] \
        && [ -z "${HOST_CMAKE_TOOLCHAIN_FILE:-}" ] \
        && [ -z "${CMAKE_TOOLCHAIN_FILE_x86_64_pc_windows_msvc:-}" ] \
        && [ -z "$(printenv 'CMAKE_TOOLCHAIN_FILE_x86_64-pc-windows-msvc' 2>/dev/null || true)" ] \
        && [ -n "${INCLUDE:-}" ] && [ -n "${LIB:-}" ]; then
        if command -v ninja.exe >/dev/null 2>&1 || command -v ninja >/dev/null 2>&1; then
            auto_cmake_gen="Ninja"
            cmake_gen_env=("CMAKE_GENERATOR=Ninja")
        elif command -v nmake.exe >/dev/null 2>&1 || command -v nmake >/dev/null 2>&1; then
            auto_cmake_gen="NMake Makefiles"
            cmake_gen_env=("CMAKE_GENERATOR=NMake Makefiles")
        fi
    fi

    if [ "$CLEAN" -eq 0 ] && [ -n "$auto_cmake_gen" ]; then
        local cache_file cached_gen cached_c cached_cxx need_ffi_clean=0
        for cache_file in "$target_dir"/x86_64-pc-windows-msvc/release/build/goose-ffi-*/out/build/CMakeCache.txt; do
            [ -f "$cache_file" ] || continue
            cached_gen="$(sed -n 's/^CMAKE_GENERATOR:INTERNAL=//p' "$cache_file" | head -n 1 | tr -d '\r')"
            cached_c="$(sed -n 's/^CMAKE_C_FLAGS_RELEASE:STRING=//p' "$cache_file" | head -n 1 | tr -d '\r')"
            cached_cxx="$(sed -n 's/^CMAKE_CXX_FLAGS_RELEASE:STRING=//p' "$cache_file" | head -n 1 | tr -d '\r')"
            if [ "$cached_gen" != "$auto_cmake_gen" ]; then
                need_ffi_clean=1
                break
            fi
            case " $cached_c " in
                *[[:space:]][/-]MT[[:space:]]*) ;;
                *) need_ffi_clean=1; break ;;
            esac
            case " $cached_c " in
                *[[:space:]][/-]MD[[:space:]]*|*[[:space:]][/-]MDd[[:space:]]*) need_ffi_clean=1; break ;;
            esac
            case " $cached_cxx " in
                *[[:space:]][/-]MT[[:space:]]*) ;;
                *) need_ffi_clean=1; break ;;
            esac
            case " $cached_cxx " in
                *[[:space:]][/-]MD[[:space:]]*|*[[:space:]][/-]MDd[[:space:]]*) need_ffi_clean=1; break ;;
            esac
        done
        if [ "$need_ffi_clean" -eq 1 ]; then
            info "Resetting cached goose-ffi CMake build for generator '${auto_cmake_gen}' (/MT)..."
            (cd "$NODE_DIR" && unset CARGO_BUILD_TARGET && CARGO_TARGET_DIR="$target_dir" \
                cargo clean -p goose-ffi --target x86_64-pc-windows-msvc --release)
        fi
    fi

    # Single-config CMake generators (Ninja / NMake Makefiles) default CMAKE_*_FLAGS_RELEASE
    # to /MD on older CMakeLists (CMP0091 OLD), overriding cmake-rs's -MT. Force /MT via a
    # target-scoped toolchain file inside the target directory.
    if [ -n "$auto_cmake_gen" ]; then
        mkdir -p "$target_dir"
        local crt_cmake="$target_dir/goose-static-crt.cmake"
        cat > "$crt_cmake" <<'EOF'
set(CMAKE_POLICY_DEFAULT_CMP0091 NEW CACHE STRING "" FORCE)
set(CMAKE_MSVC_RUNTIME_LIBRARY "MultiThreaded" CACHE STRING "" FORCE)
set(CMAKE_C_FLAGS_RELEASE "/MT /O2 /Ob2 /DNDEBUG" CACHE STRING "" FORCE)
set(CMAKE_CXX_FLAGS_RELEASE "/MT /EHsc /O2 /Ob2 /DNDEBUG" CACHE STRING "" FORCE)
EOF
        local crt_cmake_win="$crt_cmake"
        if command -v cygpath >/dev/null 2>&1; then
            crt_cmake_win="$(cygpath -w "$crt_cmake")"
        fi
        cmake_gen_env+=("CMAKE_TOOLCHAIN_FILE_x86_64-pc-windows-msvc=$crt_cmake_win")
    fi

    info "Running cargo build --release --locked --target x86_64-pc-windows-msvc (${TARGET_MODE}, static CRT)..."
    (
        cd "$NODE_DIR"
        unset CARGO_BUILD_TARGET RUSTFLAGS
        env ${jobs_env[@]+"${jobs_env[@]}"} \
            ${cmake_gen_env[@]+"${cmake_gen_env[@]}"} \
            CARGO_TARGET_DIR="$target_dir" \
            CARGO_ENCODED_RUSTFLAGS="$eflags" \
            cargo build --release --locked --target x86_64-pc-windows-msvc "${pkg_args[@]}"
    )

    rm -rf "$out_dir"
    mkdir -p "$out_dir"
    while IFS= read -r b; do
        cp "$target_dir/x86_64-pc-windows-msvc/release/$b" "$out_dir/$b"
    done <<EOF
$(selected_bins ".exe")
EOF

    if [ "$TARGET_MODE" != "daemon" ] && [ -f "$NODE_DIR/tools/install/install.cmd" ]; then
        cp "$NODE_DIR/tools/install/install.cmd" "$out_dir/install.cmd"
    fi

    write_build_info "$out_dir" "$label" "native-msvc" "$(rustc -V)"
    write_checksums "$out_dir"
    ok "Built $label (standalone .exe, zero DLLs) -> $out_dir"

    if [ "$RUN_TEST" -eq 1 ]; then
        sanity_test_dir "$out_dir" ".exe" || return 1
    fi
    if [ "$DO_RELEASE" -eq 1 ]; then
        package_release_dir "$out_dir" "windows-x86_64" "zip"
    fi
    copy_outputs_if_requested "$out_dir" "$label"
}

# ----------------------------------------------------------------------------
# Docker builders (opt-in; works on Linux, Windows Docker Desktop, macOS Docker)
# ----------------------------------------------------------------------------

docker_host_path() {
    if [ "$HOST_OS" = "windows" ] && command -v cygpath >/dev/null 2>&1; then
        cygpath -w "$1"
    else
        printf '%s\n' "$1"
    fi
}

ensure_docker_image() {
    local image="$1"
    local dockerfile="$2"
    shift 2
    if [ "$BUILD_DOCKER" -eq 1 ] || ! docker image inspect "$image" >/dev/null 2>&1; then
        info "Building Docker image $image from $dockerfile..."
        docker build -f "$ROOT/$dockerfile" -t "$image" "$@" "$ROOT/docker" || return 1
        ok "Built Docker image $image"
    fi
}

verify_expected_outputs() {
    local dir="$1"
    local ext="${2:-}"
    local b
    while IFS= read -r b; do
        if [ ! -f "$dir/$b" ]; then
            err "Expected built binary missing: $dir/$b"
            return 1
        fi
    done <<EOF
$(selected_bins "$ext")
EOF
}

build_linux_docker() {
    local variant="${1:-ubuntu22}" # ubuntu22, ubuntu24, or ubuntu26
    local base_img="ubuntu:22.04"
    case "$variant" in
        ubuntu22) base_img="ubuntu:22.04" ;;
        ubuntu24) base_img="ubuntu:24.04" ;;
        ubuntu26) base_img="ubuntu:26.04" ;;
        *) err "Unknown Linux Docker variant: $variant"; return 1 ;;
    esac
    local rust_ver="${RUST_VERSION:-$(workflow_rust_version)}"
    local plat_args=()
    local target_arch="$HOST_ARCH"
    if [ -n "${DOCKER_PLATFORM:-}" ]; then
        plat_args=(--platform "$DOCKER_PLATFORM")
        case "$DOCKER_PLATFORM" in
            *amd64*|*x86_64*) target_arch="x86_64" ;;
            *arm64*|*aarch64*) target_arch="arm64" ;;
        esac
    fi
    local image="goosecoin-build-linux:${variant}-${target_arch}"
    local label="Linux-${variant}-${target_arch}"
    local out_dir="$OUTPUT_ROOT/$label"

    info "=== Building $label (Docker: $base_img, rustc $rust_ver) ==="
    check_docker || return 1
    if [ "$CHECK_ONLY" -eq 1 ]; then
        ok "Docker is available for $label"
        return 0
    fi

    ensure_docker_image "$image" "docker/Dockerfile.linux" \
        ${plat_args[@]+"${plat_args[@]}"} \
        --build-arg "BASE_IMAGE=$base_img" \
        --build-arg "RUST_VERSION=$rust_ver" || return 1

    mkdir -p "$out_dir"
    local uid_args=()
    if [ "$HOST_OS" = "linux" ]; then
        uid_args=(-e "HOST_UID=$(id -u)" -e "HOST_GID=$(id -g)")
    fi

    MSYS_NO_PATHCONV=1 MSYS2_ARG_CONV_EXCL="*" docker run --rm \
        ${plat_args[@]+"${plat_args[@]}"} \
        -v "$(docker_host_path "$ROOT"):/src:ro" \
        -v "$(docker_host_path "$out_dir"):/out" \
        -v "goosecoin-cargo-registry:/cargo/registry" \
        -v "goosecoin-target-linux-${variant}-${target_arch}:/target" \
        -e "CARGO_HOME=/cargo" \
        -e "CARGO_TARGET_DIR=/target" \
        -e "TARGET_MODE=$TARGET_MODE" \
        -e "CLEAN=$CLEAN" \
        -e "STRIP=$STRIP" \
        -e "RUN_TEST=$RUN_TEST" \
        -e "JOBS=$JOBS" \
        ${uid_args[@]+"${uid_args[@]}"} \
        "$image" \
        /opt/build-linux.sh || return 1

    verify_expected_outputs "$out_dir" "" || return 1

    local actual_arch="$target_arch"
    if [ -f "$out_dir/.arch" ]; then
        actual_arch="$(cat "$out_dir/.arch")"
        rm -f "$out_dir/.arch"
    fi
    if [ "$actual_arch" != "$target_arch" ]; then
        label="Linux-${variant}-${actual_arch}"
        local new_out="$OUTPUT_ROOT/$label"
        rm -rf "$new_out"
        mv "$out_dir" "$new_out"
        out_dir="$new_out"
    fi

    local rver="docker"
    if [ -f "$out_dir/.rustc-ver" ]; then
        rver="$(cat "$out_dir/.rustc-ver")"
        rm -f "$out_dir/.rustc-ver"
    fi
    write_build_info "$out_dir" "$label" "docker-$variant" "$rver"
    write_checksums "$out_dir"
    ok "Built $label -> $out_dir"

    if [ "$DO_RELEASE" -eq 1 ]; then
        package_release_dir "$out_dir" "linux-${variant}-${actual_arch}" "tar"
    fi
    copy_outputs_if_requested "$out_dir" "$label"
}

build_windows_docker() {
    local rust_ver="${RUST_VERSION:-$(workflow_rust_version)}"
    local image="goosecoin-build-windows:msvc"
    local label="Windows-x86_64"
    local out_dir="$OUTPUT_ROOT/$label"

    info "=== Building $label (Docker MSVC cross-compile, single-file .exe) ==="
    check_docker || return 1
    if [ "$CHECK_ONLY" -eq 1 ]; then
        ok "Docker is available for $label"
        return 0
    fi

    ensure_docker_image "$image" "docker/Dockerfile.windows" \
        --build-arg "RUST_VERSION=$rust_ver" || return 1

    mkdir -p "$out_dir"
    local uid_args=()
    if [ "$HOST_OS" = "linux" ]; then
        uid_args=(-e "HOST_UID=$(id -u)" -e "HOST_GID=$(id -g)")
    fi

    MSYS_NO_PATHCONV=1 MSYS2_ARG_CONV_EXCL="*" docker run --rm \
        -v "$(docker_host_path "$ROOT"):/src:ro" \
        -v "$(docker_host_path "$out_dir"):/out" \
        -v "goosecoin-cargo-registry:/cargo/registry" \
        -v "goosecoin-target-windows-msvc:/target" \
        -e "CARGO_HOME=/cargo" \
        -e "CARGO_TARGET_DIR=/target" \
        -e "TARGET_MODE=$TARGET_MODE" \
        -e "CLEAN=$CLEAN" \
        -e "RUN_TEST=$RUN_TEST" \
        -e "JOBS=$JOBS" \
        ${uid_args[@]+"${uid_args[@]}"} \
        "$image" \
        /opt/build-windows.sh || return 1

    verify_expected_outputs "$out_dir" ".exe" || return 1

    local rver="docker-msvc"
    if [ -f "$out_dir/.rustc-ver" ]; then
        rver="$(cat "$out_dir/.rustc-ver")"
        rm -f "$out_dir/.rustc-ver"
    fi
    write_build_info "$out_dir" "$label" "docker-msvc" "$rver"
    write_checksums "$out_dir"
    ok "Built $label (standalone .exe, zero DLLs) -> $out_dir"

    if [ "$DO_RELEASE" -eq 1 ]; then
        package_release_dir "$out_dir" "windows-x86_64" "zip"
    fi
    copy_outputs_if_requested "$out_dir" "$label"
}

# ----------------------------------------------------------------------------
# Dispatcher & summary
# ----------------------------------------------------------------------------

SUMMARY_NAMES=()
SUMMARY_RESULTS=()
PASSES=0
FAILURES=0

# Called as a plain statement (never inside if/||/&&) so errexit remains active
# inside the subshell and any failing command aborts that target immediately.
run_step() {
    local name="$1"
    shift
    local rc=0
    set +e
    ( set -euo pipefail; "$@" )
    rc=$?
    set -e
    if [ "$rc" -eq 0 ]; then
        SUMMARY_NAMES+=("$name")
        SUMMARY_RESULTS+=("PASS")
        PASSES=$((PASSES + 1))
    else
        SUMMARY_NAMES+=("$name")
        SUMMARY_RESULTS+=("FAIL")
        FAILURES=$((FAILURES + 1))
    fi
}

main() {
    ensure_submodules_and_pins

    if [ "$PLAT_ALL" -eq 1 ]; then
        if [ "$HOST_OS" = "linux" ] && [ "$USE_DOCKER" -eq 0 ]; then
            run_step "Linux (native)" build_linux_native
        elif check_docker >/dev/null 2>&1; then
            run_step "Linux (Docker ubuntu22)" build_linux_docker ubuntu22
        else
            warn "Skipping Linux in --all (Docker is not available)"
        fi

        if [ "$HOST_OS" = "windows" ] && [ "$USE_DOCKER" -eq 0 ]; then
            run_step "Windows (native MSVC)" build_windows_native
        elif check_docker >/dev/null 2>&1; then
            run_step "Windows (Docker MSVC)" build_windows_docker
        else
            warn "Skipping Windows in --all (Docker is not available)"
        fi

        if [ "$HOST_OS" = "macos" ] || [ -n "${MAC_HOST:-}" ]; then
            run_step "macOS" build_macos_native
        else
            warn "Skipping macOS in --all (not running on macOS and MAC_HOST is unset)"
        fi
    else
        if [ "$PLAT_NATIVE" -eq 1 ]; then
            case "$HOST_OS" in
                linux)
                    if [ "$USE_DOCKER" -eq 1 ]; then
                        run_step "Linux (Docker ubuntu22)" build_linux_docker ubuntu22
                    else
                        run_step "Linux (native)" build_linux_native
                    fi
                    ;;
                macos)
                    [ "$USE_DOCKER" -eq 0 ] || die "macOS containers are not supported; run ./build.sh natively on macOS (or --linux --docker / --windows --docker)."
                    run_step "macOS (native)" build_macos_native
                    ;;
                windows)
                    if [ "$USE_DOCKER" -eq 1 ]; then
                        run_step "Windows (Docker MSVC)" build_windows_docker
                    else
                        run_step "Windows (native MSVC)" build_windows_native
                    fi
                    ;;
                *)
                    die "Unsupported host OS: $(uname -s)"
                    ;;
            esac
        fi

        if [ "$PLAT_LINUX" -eq 1 ]; then
            if [ "$USE_DOCKER" -eq 1 ] || [ "$HOST_OS" != "linux" ]; then
                run_step "Linux (Docker ubuntu22)" build_linux_docker ubuntu22
            else
                run_step "Linux (native)" build_linux_native
            fi
        fi

        if [ "$PLAT_UBUNTU22" -eq 1 ]; then
            run_step "Linux (Docker ubuntu22)" build_linux_docker ubuntu22
        fi

        if [ "$PLAT_UBUNTU24" -eq 1 ]; then
            run_step "Linux (Docker ubuntu24)" build_linux_docker ubuntu24
        fi

        if [ "$PLAT_UBUNTU26" -eq 1 ]; then
            run_step "Linux (Docker ubuntu26)" build_linux_docker ubuntu26
        fi

        if [ "$PLAT_WINDOWS" -eq 1 ]; then
            if [ "$USE_DOCKER" -eq 1 ] || [ "$HOST_OS" != "windows" ]; then
                run_step "Windows (Docker MSVC)" build_windows_docker
            else
                run_step "Windows (native MSVC)" build_windows_native
            fi
        fi

        if [ "$PLAT_MACOS" -eq 1 ]; then
            run_step "macOS" build_macos_native
        fi
    fi

    if [ "$DO_RELEASE" -eq 1 ] && [ "$PASSES" -gt 0 ] && [ -d "$RELEASE_DIR" ]; then
        write_checksums "$RELEASE_DIR"
        ok "Wrote $RELEASE_DIR/SHA256SUMS.txt"
    fi

    echo ""
    printf '%s=== Build Summary ===%s\n' "$C_BOLD" "$C_RESET"
    local i=0
    local n=0
    if [ -n "${SUMMARY_NAMES[@]+x}" ]; then
        n="${#SUMMARY_NAMES[@]}"
    fi
    while [ "$i" -lt "$n" ]; do
        if [ "${SUMMARY_RESULTS[$i]}" = "PASS" ]; then
            printf '  %sPASS%s  %s\n' "$C_GREEN" "$C_RESET" "${SUMMARY_NAMES[$i]}"
        else
            printf '  %sFAIL%s  %s\n' "$C_RED" "$C_RESET" "${SUMMARY_NAMES[$i]}"
        fi
        i=$((i + 1))
    done

    if [ "$FAILURES" -ne 0 ]; then
        exit 1
    fi
}

main
