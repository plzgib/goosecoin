# Replayable Multi-Process Regtest & Mainnet Sync Scripts

Portable, self-contained verification scripts that any contributor can run directly from a fresh clone — zero hardcoded paths, hostnames, or credentials.

## Prerequisites

- Rust stable (`cargo`), `cmake`, and a C/C++ compiler (`gcc`/`g++` or `clang`)
- Submodules initialized (`git submodule update --init --recursive`)
- Python 3 with `pytest` installed (`pip install pytest`, or set `PYTHON_BIN=/path/to/python`)

## 1. Adversarial Multi-Process Regtest Suite (`run-adversarial.sh`)

Spins up real multi-process `goosenode` clusters over loopback (`127.0.0.1`–`127.0.0.4`), builds the native ML-DSA-44 helper for signing real transactions, and exercises mining scheduling, hostile P2P traffic, reorgs, wall-clock rollbacks, pool/member isolation, crash/reconfig thrashing, and seed-peer discovery + seed outage resilience.

```bash
bash tools/replay/run-adversarial.sh
```

Run a single scenario (for example, `A7` seed discovery + outage):

```bash
PYTEST_ARGS="-k A7" bash tools/replay/run-adversarial.sh
```

### Scenarios covered (`adversarial_regtest.py`)

| Case | What it verifies |
|---|---|
| `A0` | *(Optional, when `CONTROL_MUT` is set)* Positive control proving an ungated build floods `held` errors under an easy target. |
| `A1` | Fast wallet/own-node mining burst under `MAX >> 7` + future-horizon pause + continuous API liveness (`p99`) + real ML-DSA-44 transaction inclusion. |
| `A2` | Horizon peer block (`+120 s`), 100 hostile malformed P2P requests, and deterministic multi-hop reorg (`2 -> 6 -> 7`) with matching state roots. |
| `A3` | Wall-clock rollbacks (`-300 s` past `future_limit` and `-8000 s` past `future_keep`) hold cleanly with 0 own-block errors, then recover cleanly. |
| `A4` | 4-node cluster (`seed`, `pool`, `member`, `solo`): concurrent pool + solo mining, full tip/state-root convergence, and zero solo-mining wakeups on non-solo nodes. |
| `A5` | 40 rapid `/local/mining` start/stop/thread reconfigs + 5 mid-burst `SIGTERM` clean shutdowns and chain convergence. |
| `A6` | *(Optional, when `CANARY_PATCH` and `BLOCKTEXT_PATCH` are set)* Header-extension canary compatibility test. |
| `A7` | Real `GET /p2p/peers` seed discovery across distinct loopback IPs (`127.0.0.1`–`.4`), followed by `SIGKILL` of the seed node, proving surviving peers keep propagating mined blocks and signed transactions cleanly. |

## 2. Live Mainnet Sync Smoke Check (`run-mainnet-sync-smoke.sh`)

Builds a release `goosenode` from the current checkout, runs a read-only, non-mining loopback node against the live `goosecoin-main` network (default seeds from `node/crates/goose-wallet-app/src/full.rs`), waits for initial RandomX sync (`ready == true`), cross-checks the synced tip and raw header bytes against a healthy live peer, tracks live new blocks arriving on mainnet, verifies clean `SIGTERM` shutdown, and reopens the database to confirm persisted height.

```bash
bash tools/replay/run-mainnet-sync-smoke.sh
```

## Useful environment overrides

- `WORK_DIR`: Custom scratch directory (defaults to `mktemp -d`, auto-cleaned on exit when auto-created).
- `LOG_DIR`: Custom log destination (defaults to `${TMPDIR:-/tmp}/goose-replay-logs/...`, keeping your git working tree clean).
- `CARGO_HOME`: Reuse an existing Cargo cache to speed up repeated runs.
- `CLEANUP=0`: Keep `WORK_DIR` after exit for post-mortem inspection.
- `PATCH_FILE` / `BASE_COMMIT`: Test a unified diff applied cleanly on top of a named commit inside the isolated scratch copy without touching your checkout.
