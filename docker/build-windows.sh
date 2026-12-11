#!/usr/bin/env bash
# Shared container build entrypoint for single-file Windows x86_64 MSVC binaries.
set -euo pipefail

unset GOOSE_UPDATES CARGO_BUILD_TARGET CARGO_ENCODED_RUSTFLAGS
mkdir -p /cargo /target /out /work

TARGET_MODE="${TARGET_MODE:-both}"
CLEAN="${CLEAN:-0}"
RUN_TEST="${RUN_TEST:-0}"
JOBS="${JOBS:-}"

if [ "$CLEAN" = "1" ]; then
    rm -rf /target/*
fi

# Copy node/ into writable /work/node (excluding host target/). RandomX's MSVC
# CMakeLists.txt always invokes `powershell ... h2inc.ps1` even though the
# generated src/asm/configuration.asm is already checked into the submodule;
# provide a narrow shim that verifies the checked-in file exists.
rm -rf /work/node /work/bin
tar -C /src --exclude='node/target' -cf - node | tar -C /work -xf -
mkdir -p /work/bin
cat > /work/bin/powershell <<'SHIM'
#!/usr/bin/env sh
case "$*" in
    *h2inc.ps1*)
        test -s ../src/asm/configuration.asm || { echo "Missing ../src/asm/configuration.asm" >&2; exit 1; }
        exit 0
        ;;
    *)
        echo "Unexpected powershell invocation during cross-build: $*" >&2
        exit 1
        ;;
esac
SHIM
# llvm-ml does not support all MASM directives used in RandomX's
# jit_compiler_x86_static.asm, whereas RandomX's sibling
# jit_compiler_x86_static.S already supports the Win64 ABI (-D__WIN32__) and
# assembles cleanly to COFF-x86-64 via clang.
cat > /work/bin/masm-wrapper <<'SHIM'
#!/usr/bin/env bash
set -euo pipefail
out=""
src=""
args=("$@")
i=0
while [ "$i" -lt "${#args[@]}" ]; do
    a="${args[$i]}"
    case "$a" in
        -Fo|/Fo)
            i=$((i + 1))
            out="${args[$i]}"
            ;;
        -Fo*|/Fo*)
            out="${a#?Fo}"
            ;;
        *.asm)
            src="$a"
            ;;
    esac
    i=$((i + 1))
done
if [ -n "$src" ] && [ -n "$out" ]; then
    gas="${src%.asm}.S"
    if [ -f "$gas" ]; then
        clang_bin="$(dirname "$(readlink -f /usr/bin/clang-cl)")/clang"
        exec "$clang_bin" --target=x86_64-pc-windows-msvc -D__WIN32__ -I"$(dirname "$gas")" -c "$gas" -o "$out"
    fi
fi
exec /usr/bin/llvm-ml "$@"
SHIM
chmod 755 /work/bin/powershell /work/bin/masm-wrapper
export PATH="/work/bin:$PATH"

case "$TARGET_MODE" in
    daemon)
        PKGS=(-p goose-node --bin goosenode -p goose-wallet --bin goosewallet)
        BINS=(goosenode.exe goosewallet.exe)
        ;;
    wallet)
        PKGS=(-p goose-wallet-app --bin goosecoin-wallet)
        BINS=(goosecoin-wallet.exe)
        ;;
    both)
        PKGS=(-p goose-node --bin goosenode -p goose-wallet --bin goosewallet -p goose-wallet-app --bin goosecoin-wallet)
        BINS=(goosenode.exe goosewallet.exe goosecoin-wallet.exe)
        ;;
    *)
        echo "Unsupported TARGET_MODE: $TARGET_MODE" >&2
        exit 1
        ;;
esac

if [ -n "$JOBS" ]; then
    export CARGO_BUILD_JOBS="$JOBS"
fi

XWIN="/xwin"
MSVC_INC="/imsvc ${XWIN}/crt/include /imsvc ${XWIN}/sdk/include/ucrt /imsvc ${XWIN}/sdk/include/um /imsvc ${XWIN}/sdk/include/shared"

export CMAKE_TOOLCHAIN_FILE=/opt/windows-msvc.cmake
export CMAKE_GENERATOR=Ninja
export CC_x86_64_pc_windows_msvc=clang-cl
export CXX_x86_64_pc_windows_msvc=clang-cl
export AR_x86_64_pc_windows_msvc=llvm-lib
export CFLAGS_x86_64_pc_windows_msvc="-m64 --target=x86_64-pc-windows-msvc /MT ${MSVC_INC}"
export CXXFLAGS_x86_64_pc_windows_msvc="-m64 --target=x86_64-pc-windows-msvc /MT /EHsc ${MSVC_INC}"
export CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_LINKER=lld-link
export RUSTFLAGS="--remap-path-prefix=/work=/src --remap-path-prefix=/cargo=/cargo --remap-path-prefix=/target=/target -C target-feature=+crt-static -C link-arg=/Brepro -C link-arg=/OPT:NOICF -C link-arg=/DEBUG:NONE -L native=${XWIN}/crt/lib/x86_64 -L native=${XWIN}/sdk/lib/um/x86_64 -L native=${XWIN}/sdk/lib/ucrt/x86_64"

cd /work/node
cargo build --release --locked --target x86_64-pc-windows-msvc "${PKGS[@]}"

rm -f /out/goosenode.exe /out/goosewallet.exe /out/goosecoin-wallet.exe /out/install.cmd
for b in "${BINS[@]}"; do
    cp "/target/x86_64-pc-windows-msvc/release/$b" "/out/$b"
done

if [ "$TARGET_MODE" != "daemon" ] && [ -f /work/node/tools/install/install.cmd ]; then
    cp /work/node/tools/install/install.cmd /out/install.cmd
fi

# Verify single-file PE invariants (no non-system DLL imports, embedded icon+version on wallet).
if [ "$RUN_TEST" = "1" ] && command -v llvm-readobj >/dev/null 2>&1; then
    for b in "${BINS[@]}"; do
        imports="$(llvm-readobj --coff-imports "/out/$b" | grep 'Name:' || true)"
        echo "=== PE imports: $b ==="
        echo "$imports"
        if echo "$imports" | grep -iE 'vcruntime|msvcp|ucrtbase|libstdc\+\+|libgcc|libwinpthread|webview2loader'; then
            echo "ERROR: unexpected non-system DLL dependency in $b" >&2
            exit 1
        fi
    done
    if [ -f /out/goosecoin-wallet.exe ]; then
        res="$(llvm-readobj --coff-resources /out/goosecoin-wallet.exe)"
        echo "$res" | grep -q 'Type: VERSION' || { echo "ERROR: missing RT_VERSION resource" >&2; exit 1; }
        echo "$res" | grep -q 'Type: GROUP_ICON' || { echo "ERROR: missing RT_GROUP_ICON resource" >&2; exit 1; }
    fi
fi

rustc -V > /out/.rustc-ver

if [ -n "${HOST_UID:-}" ] && [ -n "${HOST_GID:-}" ]; then
    chown -R "$HOST_UID:$HOST_GID" /out
fi
