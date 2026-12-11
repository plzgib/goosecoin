#!/usr/bin/env bash
# Shared container build entrypoint for portable Linux Goosecoin binaries.
set -euo pipefail

unset GOOSE_UPDATES CARGO_BUILD_TARGET CARGO_ENCODED_RUSTFLAGS
mkdir -p /cargo /target /out

TARGET_MODE="${TARGET_MODE:-both}"
CLEAN="${CLEAN:-0}"
STRIP="${STRIP:-0}"
RUN_TEST="${RUN_TEST:-0}"
JOBS="${JOBS:-}"

if [ "$CLEAN" = "1" ]; then
    rm -rf /target/*
fi

case "$TARGET_MODE" in
    daemon)
        PKGS=(-p goose-node --bin goosenode -p goose-wallet --bin goosewallet)
        BINS=(goosenode goosewallet)
        ;;
    wallet)
        PKGS=(-p goose-wallet-app --bin goosecoin-wallet)
        BINS=(goosecoin-wallet)
        ;;
    both)
        PKGS=(-p goose-node --bin goosenode -p goose-wallet --bin goosewallet -p goose-wallet-app --bin goosecoin-wallet)
        BINS=(goosenode goosewallet goosecoin-wallet)
        ;;
    *)
        echo "Unsupported TARGET_MODE: $TARGET_MODE" >&2
        exit 1
        ;;
esac

if [ -n "$JOBS" ]; then
    export CARGO_BUILD_JOBS="$JOBS"
fi

export RUSTFLAGS="--remap-path-prefix=/src=/src --remap-path-prefix=/cargo=/cargo --remap-path-prefix=/target=/target"
cargo build --release --locked --manifest-path /src/node/Cargo.toml "${PKGS[@]}"

rm -f /out/goosenode /out/goosewallet /out/goosecoin-wallet /out/install.sh /out/goosecoin-wallet.png
for b in "${BINS[@]}"; do
    cp "/target/release/$b" "/out/$b"
    chmod 755 "/out/$b"
    if [ "$STRIP" = "1" ] && command -v strip >/dev/null 2>&1; then
        strip "/out/$b" || true
    fi
done

if [ "$TARGET_MODE" != "daemon" ] && [ -f /src/node/tools/install/install.sh ]; then
    cp /src/node/tools/install/install.sh /out/install.sh
    chmod 755 /out/install.sh
    if [ -f /src/node/crates/goose-wallet-app/icons/icon-256.png ]; then
        cp /src/node/crates/goose-wallet-app/icons/icon-256.png /out/goosecoin-wallet.png
    fi
fi

rustc -V > /out/.rustc-ver
case "$(uname -m)" in
    x86_64|amd64) echo "x86_64" > /out/.arch ;;
    aarch64|arm64) echo "arm64" > /out/.arch ;;
    *) uname -m > /out/.arch ;;
esac

check_cli_help() {
    local bin="$1"
    local expect="$2"
    local out rc=0
    set +e
    out="$("$bin" --help 2>&1)"
    rc=$?
    set -e
    if [ "$rc" -ge 126 ]; then
        echo "ERROR: $bin failed to launch (exit $rc): $out" >&2
        return 1
    fi
    case "$out" in
        *"$expect"*) echo "ok: $(basename "$bin") launched cleanly" ;;
        *) echo "ERROR: unexpected --help output from $bin (exit $rc): $out" >&2; return 1 ;;
    esac
}

if [ "$RUN_TEST" = "1" ]; then
    [ -x /out/goosenode ] && check_cli_help /out/goosenode "usage: goosenode"
    [ -x /out/goosewallet ] && check_cli_help /out/goosewallet "usage: goosewallet"
    if [ -x /out/goosecoin-wallet ]; then
        tmpd="$(mktemp -d)"
        out="$(/out/goosecoin-wallet --data "$tmpd" --light --pool http://127.0.0.1:9 --check)"
        rm -rf "$tmpd"
        echo "$out"
        echo "$out" | grep -q '"ok":true'
        echo "$out" | grep -q '"updates":"off"'
    fi
fi

if [ -n "${HOST_UID:-}" ] && [ -n "${HOST_GID:-}" ]; then
    chown -R "$HOST_UID:$HOST_GID" /out
fi
