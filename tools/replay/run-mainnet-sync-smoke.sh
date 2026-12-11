#!/usr/bin/env bash
# Portable live Goosecoin mainnet sync verification runner (read-only, non-mining, loopback-only).
#
# Zero hardcoded hostnames, IPs, or personal paths. Any user who clones the repo can run:
#   bash tools/replay/run-mainnet-sync-smoke.sh
# or against another checkout:
#   bash tools/replay/run-mainnet-sync-smoke.sh /path/to/goosecoin
#
# Optional environment variables:
#   PATCH_FILE     Unified diff to apply onto a clean copy at BASE_COMMIT (default: test REPO as-is)
#   BASE_COMMIT    Commit to reset the copy to when PATCH_FILE is set (default: HEAD of REPO)
#   NET            Network name (default: goosecoin-main)
#   SYNC_TIMEOUT   Max seconds to wait for initial sync (default: 300)
#   FOLLOW_BLOCKS  Number of live new blocks to track after initial sync (default: 1)
#   FOLLOW_TIMEOUT Max seconds to wait for FOLLOW_BLOCKS new live blocks (default: 240)
#   WORK_DIR       Scratch directory (default: mktemp -d)
#   LOG_DIR        Directory for saved logs (default: ${TMPDIR:-/tmp}/goose-replay-logs/mainnet-sync-<ts>)
#   CLEANUP        1 = remove WORK_DIR on exit (default: 1 when auto-created, else 0)
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
if [[ -n "${1:-}" ]]; then
  REPO="$1"
elif [[ -d "$SCRIPT_DIR/../../node" ]]; then
  REPO="$SCRIPT_DIR/../.."
else
  REPO="$(pwd)"
fi
REPO="$(cd "$REPO" && pwd)"

if [[ ! -d "$REPO/node" ]]; then
  echo "Usage: $0 /path/to/goosecoin" >&2
  echo "ERROR: '$REPO' does not look like a goosecoin checkout (missing node/)" >&2
  exit 2
fi

AUTO_WORK=0
if [[ -z "${WORK_DIR:-}" ]]; then
  WORK_DIR="$(mktemp -d "${TMPDIR:-/tmp}/goose-sync-XXXXXX")"
  AUTO_WORK=1
else
  mkdir -p "$WORK_DIR"
  WORK_DIR="$(cd "$WORK_DIR" && pwd)"
fi
CLEANUP="${CLEANUP:-$AUTO_WORK}"
RUN_TS="${RUN_TS:-$(date -u +%Y%m%dT%H%M%SZ)}"
LOG_DIR="${LOG_DIR:-${TMPDIR:-/tmp}/goose-replay-logs/mainnet-sync-$RUN_TS}"
NET="${NET:-goosecoin-main}"
# Official public mainnet seeds from node/crates/goose-wallet-app/src/full.rs (MAIN_SEEDS)
PEERS="${PEERS:-https://seeds.plzgib.info,https://seeds.gary.is}"
SYNC_TIMEOUT="${SYNC_TIMEOUT:-300}"
FOLLOW_BLOCKS="${FOLLOW_BLOCKS:-1}"
FOLLOW_TIMEOUT="${FOLLOW_TIMEOUT:-240}"

mkdir -p "$LOG_DIR"
export CARGO_HOME="${CARGO_HOME:-$WORK_DIR/cargo}"
mkdir -p "$CARGO_HOME"

cleanup() {
  local rc=$?
  set +e
  if [[ "$CLEANUP" == "1" ]]; then
    rm -rf "$WORK_DIR"
  fi
  if [[ "$rc" -eq 0 ]]; then
    echo "REPLAY mainnet-sync: PASS (logs: $LOG_DIR)"
  else
    echo "REPLAY mainnet-sync: FAIL (rc=$rc, logs: $LOG_DIR)"
  fi
  exit "$rc"
}
trap cleanup EXIT

git config --global --add safe.directory '*' >/dev/null 2>&1 || true

copy_repo() {
  local src="$1" dst="$2"
  mkdir -p "$dst"
  if command -v rsync >/dev/null 2>&1; then
    rsync -a --exclude='node/target' "$src/" "$dst/"
  else
    tar -C "$src" --exclude='node/target' -cf - . | tar -C "$dst" -xf -
  fi
}

TEST_REPO="$WORK_DIR/repo"
if [[ -n "${PATCH_FILE:-}" ]]; then
  echo "=== [1/3] Preparing clean checkout at ${BASE_COMMIT:-HEAD} + $(basename "$PATCH_FILE") ==="
  copy_repo "$REPO" "$TEST_REPO"
  git -C "$TEST_REPO" checkout --quiet --force --detach "${BASE_COMMIT:-HEAD}"
  git -C "$TEST_REPO" clean -fdq
  git -C "$TEST_REPO" submodule update --init --recursive --quiet
  git -C "$TEST_REPO" apply --check "$PATCH_FILE"
  git -C "$TEST_REPO" apply "$PATCH_FILE"
else
  echo "=== [1/3] Copying working tree from $REPO (excluding node/target) ==="
  copy_repo "$REPO" "$TEST_REPO"
fi

echo "=== [2/3] Building release goosenode ==="
(cd "$TEST_REPO/node" && cargo build --release --locked -p goose-node) >"$LOG_DIR/01-build.log" 2>&1
BIN="$TEST_REPO/node/target/release/goosenode"

echo "=== [3/3] Starting live $NET node (non-mining, loopback-only) and verifying sync ==="
python3 "$SCRIPT_DIR/mainnet_sync_smoke.py" \
  "$BIN" "$WORK_DIR/mainnet-data" "$LOG_DIR" "$NET" "$PEERS" "$SYNC_TIMEOUT" "$FOLLOW_BLOCKS" "$FOLLOW_TIMEOUT" \
  2>&1 | tee "$LOG_DIR/02-sync-verify.log"
