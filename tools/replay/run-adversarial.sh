#!/usr/bin/env bash
# Portable, self-contained adversarial regtest runner for Goosecoin solo-miner fast wake.
#
# Zero hardcoded hostnames, IPs, or personal paths: any user who clones the repo can run:
#   bash tools/replay/run-adversarial.sh
# or against another checkout:
#   bash tools/replay/run-adversarial.sh /path/to/goosecoin
#
# Optional environment variables:
#   PATCH_FILE       Unified diff to apply onto a clean copy at BASE_COMMIT (default: test REPO as-is)
#   BASE_COMMIT      Commit to reset the copy to when PATCH_FILE is set (default: HEAD of REPO)
#   CONTROL_MUT      Optional reverse/mutant patch to build an unpatched control binary and run A0
#   CANARY_BASE      Optional base commit for canary test A6
#   BLOCKTEXT_PATCH  Optional block-text base patch for A6
#   CANARY_PATCH     Optional post-block-text tick-wake patch for A6
#   PYTEST_ARGS      Extra flags passed to pytest (e.g. "-k A7")
#   WORK_DIR         Scratch build directory (default: mktemp -d; cleaned up if CLEANUP=1)
#   LOG_DIR          Where to store logs (default: ${TMPDIR:-/tmp}/goose-replay-logs/adv-<utc-ts>)
#   PYTHON_BIN       Python interpreter with pytest installed (default: auto-detect)
#   CARGO_HOME       Cargo home directory (default: inside WORK_DIR/cargo if unset)
#   CLEANUP          1 = remove WORK_DIR on exit (default: 1 when WORK_DIR was auto-created, else 0)
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
if [[ -n "${1:-}" ]]; then
  REPO="$1"
elif [[ -d "$SCRIPT_DIR/../../node" && -d "$SCRIPT_DIR/../../chain3/goose3" ]]; then
  REPO="$SCRIPT_DIR/../.."
else
  REPO="$(pwd)"
fi
REPO="$(cd "$REPO" && pwd)"

if [[ ! -d "$REPO/node" || ! -d "$REPO/chain3/goose3" ]]; then
  echo "Usage: $0 /path/to/goosecoin" >&2
  echo "ERROR: '$REPO' does not look like a goosecoin checkout (missing node/ or chain3/goose3/)" >&2
  exit 2
fi

AUTO_WORK=0
if [[ -z "${WORK_DIR:-}" ]]; then
  WORK_DIR="$(mktemp -d "${TMPDIR:-/tmp}/goose-adv-XXXXXX")"
  AUTO_WORK=1
else
  mkdir -p "$WORK_DIR"
  WORK_DIR="$(cd "$WORK_DIR" && pwd)"
fi
CLEANUP="${CLEANUP:-$AUTO_WORK}"
RUN_TS="${RUN_TS:-$(date -u +%Y%m%dT%H%M%SZ)}"
LOG_DIR="${LOG_DIR:-${TMPDIR:-/tmp}/goose-replay-logs/adv-$RUN_TS}"
mkdir -p "$LOG_DIR/nodes"

if [[ -z "${PYTHON_BIN:-}" ]]; then
  if [[ -x "/opt/pytest-venv/bin/python" ]]; then
    PYTHON_BIN="/opt/pytest-venv/bin/python"
  elif command -v python3 >/dev/null 2>&1; then
    PYTHON_BIN="$(command -v python3)"
  else
    echo "ERROR: python3 not found" >&2
    exit 2
  fi
fi

if ! "$PYTHON_BIN" -m pytest --version >/dev/null 2>&1; then
  echo "ERROR: '$PYTHON_BIN' does not have pytest installed (install pytest or set PYTHON_BIN)" >&2
  exit 2
fi

cleanup() {
  local rc=$?
  set +e
  if [[ "$CLEANUP" == "1" ]]; then
    rm -rf "$WORK_DIR"
  fi
  if [[ "$rc" -eq 0 ]]; then
    echo "REPLAY adversarial-regtest: PASS (logs: $LOG_DIR)"
  else
    echo "REPLAY adversarial-regtest: FAIL (rc=$rc, logs: $LOG_DIR)"
  fi
  exit "$rc"
}
trap cleanup EXIT

export CARGO_HOME="${CARGO_HOME:-$WORK_DIR/cargo}"
mkdir -p "$CARGO_HOME" "$WORK_DIR/bin"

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

# Prepare isolated build copy (including local submodule gitdirs, offline-safe) so caller's checkout is untouched
TEST_REPO="$WORK_DIR/repo"
if [[ -n "${PATCH_FILE:-}" ]]; then
  echo "=== Preparing clean checkout at ${BASE_COMMIT:-HEAD} + $(basename "$PATCH_FILE") ==="
  copy_repo "$REPO" "$TEST_REPO"
  git -C "$TEST_REPO" checkout --quiet --force --detach "${BASE_COMMIT:-HEAD}"
  git -C "$TEST_REPO" clean -fdq
  git -C "$TEST_REPO" submodule update --init --recursive --quiet
  git -C "$TEST_REPO" apply --check "$PATCH_FILE"
  git -C "$TEST_REPO" apply "$PATCH_FILE"
else
  echo "=== Copying working tree from $REPO (excluding node/target) ==="
  copy_repo "$REPO" "$TEST_REPO"
fi

echo "=== [1/4] Building chain3 native ML-DSA-44 library ==="
(cd "$TEST_REPO" && chain3/native/build.sh) >"$LOG_DIR/01-chain3-native.log" 2>&1

echo "=== [2/4] Building release goosenode (target under test) ==="
(cd "$TEST_REPO/node" && cargo build --release --locked -p goose-node) >"$LOG_DIR/02-build-r5.log" 2>&1
cp "$TEST_REPO/node/target/release/goosenode" "$WORK_DIR/bin/goosenode-r5"

CONTROL_BIN=""
if [[ -n "${CONTROL_MUT:-}" ]]; then
  echo "=== [3/4] Building positive-control binary ($(basename "$CONTROL_MUT")) ==="
  git -C "$TEST_REPO" apply --check "$CONTROL_MUT"
  git -C "$TEST_REPO" apply "$CONTROL_MUT"
  (cd "$TEST_REPO/node" && cargo build --release --locked -p goose-node) >"$LOG_DIR/03-build-control.log" 2>&1
  cp "$TEST_REPO/node/target/release/goosenode" "$WORK_DIR/bin/goosenode-control"
  git -C "$TEST_REPO" apply -R "$CONTROL_MUT"
  CONTROL_BIN="$WORK_DIR/bin/goosenode-control"
else
  echo "=== [3/4] Skipping positive-control build (CONTROL_MUT unset) ==="
fi

CANARY_BIN=""
if [[ -n "${CANARY_PATCH:-}" && -n "${BLOCKTEXT_PATCH:-}" ]]; then
  echo "=== [3b/4] Building & unit-testing canary variant (${CANARY_BASE:-HEAD} + block-text + canary) ==="
  CANARY_REPO="$WORK_DIR/repo-canary"
  copy_repo "$REPO" "$CANARY_REPO"
  git -C "$CANARY_REPO" checkout --quiet --force --detach "${CANARY_BASE:-HEAD}"
  git -C "$CANARY_REPO" clean -fdq
  git -C "$CANARY_REPO" submodule update --init --recursive --quiet
  git -C "$CANARY_REPO" apply --check "$BLOCKTEXT_PATCH"
  git -C "$CANARY_REPO" apply "$BLOCKTEXT_PATCH"
  git -C "$CANARY_REPO" apply --check "$CANARY_PATCH"
  git -C "$CANARY_REPO" apply "$CANARY_PATCH"
  # Reuse target dir layout inside WORK_DIR/canary-target so incremental crates stay fast
  CARGO_TARGET_DIR="$WORK_DIR/canary-target" \
    cargo test --manifest-path "$CANARY_REPO/node/Cargo.toml" --locked -p goose-node --test tick_wake -- --nocapture \
    >"$LOG_DIR/03b-canary-tick-wake.log" 2>&1
  CARGO_TARGET_DIR="$WORK_DIR/canary-target" \
    cargo build --manifest-path "$CANARY_REPO/node/Cargo.toml" --release --locked -p goose-node \
    >"$LOG_DIR/03c-canary-build.log" 2>&1
  cp "$WORK_DIR/canary-target/release/goosenode" "$WORK_DIR/bin/goosenode-canary"
  CANARY_BIN="$WORK_DIR/bin/goosenode-canary"
fi

echo "=== [4/4] Running adversarial multi-process regtest suite ==="
EXTRA_PYTEST=()
if [[ -n "${PYTEST_ARGS:-}" ]]; then
  read -r -a EXTRA_PYTEST <<< "$PYTEST_ARGS"
fi
GOOSE_REPO="$TEST_REPO" \
GOOSENODE_BIN="$WORK_DIR/bin/goosenode-r5" \
GOOSENODE_CONTROL_BIN="$CONTROL_BIN" \
GOOSENODE_CANARY_BIN="$CANARY_BIN" \
ADV_LOG_DIR="$LOG_DIR/nodes" \
  "$PYTHON_BIN" -m pytest -v -s "${EXTRA_PYTEST[@]}" "$SCRIPT_DIR/adversarial_regtest.py" \
  2>&1 | tee "$LOG_DIR/04-adversarial-pytest.log"
