# GOOSECOIN node (Rust)

This is the Rust code of the live coin, goosecoin-main. The Python library in `chain3/goose3` is the reference
and the test oracle: every Rust piece must give its answer on every vector in `spec/vectors`.

| Crate | What |
|---|---|
| `crates/goose-ffi` | Safe wrappers over RandomX and ML-DSA-44, built from pinned source (below). |
| `crates/goose-rules` | The chain rules (spec 01 to 08, and 08a): blocks, sends, payouts, science records, difficulty, state root, state files. A module-for-module port of `chain3/goose3`, plus the two-project rules of 08a, which only Rust has. |
| `crates/goose-vectors` | Three programs: `goose-vectors` runs a vector folder against `goose-rules` and prints the same lines as `chain3/vecgen/run.py`; `core-vectors` drives the same folder through the node's core; `gen-two-projects` writes `spec/vectors-2proj` (spec 08a). |
| `crates/goose-node` | The node (`goosenode`): storage, choosing a chain, the waiting list, peers, the API, mining alone and the goose pool. A port of `chain3/goosenode`. With `--explorer` it also keeps an index of every address in `explorer.sqlite3` and answers `/api/explorer/` ([INTERFACE](../chain3/goosenode/INTERFACE.md) §3). |
| `crates/goose-wallet` | The wallet core (`goosewallet` on the command line): keys, `goose1` addresses, recovery words, the key file, sends, pool sign-ins, signed messages ([docs/SIGNED-MESSAGES.md](docs/SIGNED-MESSAGES.md)). |
| `crates/goose-wallet-app` | The wallet app (`goosecoin-wallet`): one window, light mode or its own node, the screens in `ui/` behind `UI-CONTRACT.md`. |
| `crates/goose-update` | The wallet's update rules: the public release log (signed, append-only), the one-day wait, the download checks ([docs/RELEASES.md](docs/RELEASES.md)). |
| `crates/goose-fuzz` | A fuzzer for every decoder that takes bytes from outside, seeded by `spec/vectors`. |

From `node/`:

    cargo run --release -p goose-vectors --bin goose-vectors -- ../spec/vectors     # every vector against the rules
    cargo run --release -p goose-vectors --bin core-vectors -- ../spec/vectors      # the chains, block cases and offers through the node core
    cargo run --release -p goose-fuzz -- ../spec/vectors --seconds 60 --seed 1      # fuzz the decoders for a minute

## goose-ffi

`crates/goose-ffi` proves that the two C/C++ libraries the node needs build from pinned source and
can be called safely from Rust:

- **RandomX** (proof of work), v1.2.1: `goose_ffi::randomx` (`Cache`, `Vm`, `hash`; `Dataset` and `Vm::new_fast`
  for mining). Block and share checks use light mode (256 MiB); the miner uses fast mode (a 2 GiB dataset built
  once per key) and falls back to light mode when the memory is not there or `GOOSE_RANDOMX=light`. The dataset
  tries huge pages first and falls back to normal memory (`GOOSE_RANDOMX_LARGE_PAGES=off` skips them); see
  `docs/HUGE-PAGES.md`.
- **ML-DSA-44** (post-quantum signatures) from mldsa-native: `goose_ffi::mldsa44`
  (`keypair_from_seed`, `sign`, `verify`).

Both are compared against what the Python chain uses today, byte for byte.

## Build and test

You need Rust (stable; release builds pin one exact version, see [docs/RELEASES.md](docs/RELEASES.md)),
cmake and a C/C++ compiler (gcc/clang, or Visual Studio on Windows). On Linux the wallet app also needs
the WebKitGTK and GTK 3 development files (`libwebkit2gtk-4.1-dev libgtk-3-dev` on Debian and Ubuntu);
Windows brings its webview with it. CI builds and tests everything on Linux and Windows.

    git submodule update --init      # fetches node/vendor/randomx and node/vendor/mldsa-native
    cd node
    vendor/check-pins.sh             # checks the sources are the pinned ones
    cargo build --locked
    cargo test --locked

Without the webview libraries, leave the wallet app out:
`cargo test --locked --workspace --exclude goose-wallet-app`.

The build needs no network (apart from fetching crates the first time) and uses no prebuilt or
system-installed copies. RandomX is built with cmake as a portable x86-64 library (never
`-march=native`); it picks JIT, hardware AES and SIMD at run time. ML-DSA-44 is the portable C
backend, compiled with `cc` through our own small shim, `crates/goose-ffi/c/goose_mldsa44.c`.
It uses the same construction as the Python side's library, which `chain3/native/build.sh` builds
from the same shim (seed key pair, `0x00 || len(ctx) || ctx` prefix, caller-supplied 32 random bytes), with internals namespaced `goose_mldsa44_impl_*`.

## How the pins work

`vendor/PINS` lists `name full-commit-hash`, one per line. The two directories under `vendor/` are git
submodules, so the superproject also records the same commits. `vendor/check-pins.sh` fails if a
submodule's HEAD differs from PINS, and CI runs it first. To update a pin, change the submodule, then
PINS, in the same commit.

## Tests and where the expected values come from

The tests of `goose-ffi` are in `crates/goose-ffi/tests/`, their expected values in `tests/vectors/` there.

- `tests/randomx.rs`: RandomX's own known answers (`src/tests/tests.cpp`), plus
  `vectors/randomx_golden.json`, made with the shipped `chain/lib/librandomx.so` by
  `tools/gen_randomx_vectors.py` (keys include the real `seed_key` derivation; inputs of 0, 1, 76, 194
  and 1000 bytes). Every case is run in the interpreter and with the CPU's recommended flags (JIT, hardware AES).
- `tests/mldsa44.rs`: mldsa-native's own known answer (`vectors/mldsa44_native_kat.json`), NIST ACVP
  vectors for ML-DSA-44 (`vectors/mldsa44_acvp.json`: keygen, deterministic signing, verification
  including must-reject cases), must-reject checks (flipped bit, wrong context, wrong message, wrong
  key, truncated or extended signature), and `vectors/mldsa44_golden.json`, made by
  `tools/gen_mldsa_golden.py` with `libmldsa44.so` from an earlier goosecoin-2 branch, not in this repo (needs byte-for-byte equal keys and signatures).

The `tools/` scripts say at the top how to regenerate each file.

## Running a public node

A node that anyone on the internet can reach should sit behind a reverse proxy that limits connections and
requests (nginx, Caddy, a hosting platform's edge): the node keeps its own limits per address, and drops
the longest idle connection when its table is full, but a proxy in front stops a flood before it reaches
the node. Name the proxy to the node with `--proxy ADDRESS_OR_RANGE` (repeatable; `TRUSTED_PROXY` in
`deploy/start.sh`), so the node counts connections, rate limits and penalty points per visitor, read
from the proxy's `X-Forwarded-For` header, not per proxy address. Only name a proxy you run: the node
believes the header from the addresses named and from no other. A proxy on the same machine counts too:
without `--proxy 127.0.0.1` every visitor looks like one address, and the node says so in its log.

## Public services

goosecoin-main's seed nodes are https://seeds.plzgib.info and https://seeds.gary.is (each name served by hosts at different providers; both are built into the wallet) and its goose pool https://pool.plzgib.info (the
wallet's default pool; backup https://pool2.plzgib.info); the three fetchers are https://fetcher-a.plzgib.info, `fetcher-b` and `fetcher-c`.
They are started with `deploy/start.sh` and `../fetchers/deploy/start.py`.

## Deliberately not here yet

Large pages for RandomX. Any native ML-DSA assembly backend; ML-DSA-65/87.

## Licences of what is vendored

RandomX: BSD-3-Clause. mldsa-native: Apache-2.0 OR ISC OR MIT (dual or triple; each file carries its SPDX line).
