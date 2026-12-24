# chain3: the goosecoin-3 chain rules in Python

`goose3/` is a library, not a node. It implements the chain rules of `spec/` (files 01 to 06, 08 and 09; revision 3) in
plain Python, written from the rulebook text alone, so that the rulebook can be tested for gaps and
so that test vectors (work package 1.3) can be generated from it. It has no network, no disk
storage, no mempool, no pool mode and no API.

`goosenode/` is the reference node built on it (`python3 -m goosenode`); it runs test networks only. Unlike the Rust
node in `node/`, it has no built-in `CHAIN_ID` check at start, and it listens on one default port, 8470, whatever the
network (the Rust node uses 8475 for goosecoin-main and its rehearsal).

Where the rulebook is unclear, silent or contradicts itself, the code takes the most literal reading
and marks the place with a comment `SPEC-Q<n>`. `grep -rn SPEC-Q chain3/goose3` lists them. Those still open are listed under "Open questions" below.

## Layout

| path | rulebook | what it holds |
|---|---|---|
| `goose3/params.py` | 06 | every parameter per network, derived values, the constraint checks, `PARAMS_HASH`, the first block, `CHAIN_ID` |
| `goose3/hashing.py` | 01 §2, §3, 08 §2 | tagged SHA3-256 (including the kinds of the science state), the key address |
| `goose3/codec.py` | 01 §5 to §8, §10, 08 §3 | exact bytes of header, body, the snapshot and the oracle set entry, and the send and oracle set types (types 0x02 and 0x03 are not used; the blacklist went on 2026-12-02); decoding in two stages, `frame_body` (framing, `E_BODY`) and `check_content` (content, `E_CANON`) |
| `goose3/crypto.py` | 01 §3, §4 | ML-DSA-44 through `ctypes`, wallet key derivation |
| `goose3/pow.py` | 04 §1, §4 | `pow-test` hash, RandomX (light mode, over `chain/lib/librandomx.so`), target check, chain work |
| `goose3/difficulty.py` | 04 §2 | `next_target` (counted from `GENESIS_HEIGHT`), and `HeaderChain`, the view of one chain's headers |
| `goose3/state.py` | 05, 08 §2 | the state and the science state (users, oracle sets, the pile of the first payout, `ext_root`), the daily tidy-up, leaf hashes, held hash, naive and cached state root |
| `goose3/science.py` | 08 §4 to §6 | the checks of a snapshot (E_SNAP_*), what it does to the science state, bookings, oracle sets, the gains of a payout day |
| `goose3/records.py` | 08 §10.1, §10.2 | the request and the keep record a wallet signs for the oracles: exact bytes, signing, signature and address checks |
| `goose3/validity.py` | 02 | every check in the written order, each with its reason code (oracle sets and the snapshot included) |
| `goose3/transition.py` | 03, 08 §6.1 | steps A to E, including the spread of the first payout, the snapshot effects and the oracle sets |
| `goose3/block.py` | 02 §8, 01 §9 | `apply_block(params, state, parent, block_bytes)`: check everything, apply to a private copy, compare the root, return the new state; a version's one-time state change is applied first |
| `goose3/invariants.py` | 03 §5 | the invariants, for tests |
| `goose3/chain.py` | none | builds and mines blocks on goosecoin-3-test, for tests and benchmarks |
| `native/build.sh` | 01 §4 | builds `libgoose_mldsa44.so` from the pinned `mldsa-native` and the project's own shim |
| `tests/` | | pytest |
| `bench/worst_case.py` | ISSUES L1, R1, R2, V1 | the hostile block of L1 (with a full snapshot), timed |

Comments such as `# 02 §6.4` and `# 03 §4.8` stand at each check and step, so that text and code can
be read side by side.

## Build the native library

```
git submodule update --init node/vendor/mldsa-native      # once; needs the network
chain3/native/build.sh                                      # gcc; writes chain3/native/build/libgoose_mldsa44.so
```

The script refuses to build if the submodule is not at the commit in `node/vendor/PINS`. No binary
is committed. RandomX is not built here: `pow.py` loads the library the project already ships in
`chain/lib/librandomx.so` (Linux x86-64).

## Run the tests

```
pytest chain3/tests -q               # the default run, well under two minutes
pytest chain3/tests -q -m slow       # long simulations, a few minutes
python3 chain3/bench/worst_case.py   # the worst-case block and the state root timings; about 2.5 GB of memory, a few minutes
```

The default run builds the native library itself if it is missing. All tests except one known-answer
test use goosecoin-3-test, whose proof of work is the cheap `pow-test` hash. Parameters are data:
`goose3.params.get_params("goosecoin-3-test", HOLD_BLOCKS=100, ...)` makes a variant, and the
constraints of 06 §1 run again.

## Using the library

```python
from goose3 import apply_block, params_for_test
from goose3.chain import Chain, Wallet

p = params_for_test()                       # goosecoin-3-test, real values
chain = Chain(p)                            # empty state, headers up to the first block
w = Wallet.from_int(1000)
blk = chain.build(w.addr)                   # a mined block with a solo miner
new_state = apply_block(p, chain.state, chain.headers, blk)   # raises goose3.errors.BlockError on failure
```

`BlockError` carries `.code` (a reason code of 02 §9), `.outcome` (`invalid header`, `wrong body`,
`invalid block`, or `not a block` for `E_SIZE`, 02 §1) and `.has_id` (false for `E_SIZE`: input under
194 bytes is not a block and has no id, 02 §2). The state given to `apply_block` is never changed.

Two statuses are not reason codes and are raised as exceptions (02 §2): `UnknownParent` (the parent
is not known) and `PendingParent` (the parent's header is known and passed 02 §2 and §3, but the
parent is not fully checked; give `state=None`, and checks 2.1 to 5.5 run before it is raised).

A version's one-time change to the state (01 §9) is a function from a `State` to a `State`, carried
in `Params.STATE_CHANGES` as pairs `(version, function)`. It is not hashed (like `VERSION_SCHEDULE`)
and is empty on every goosecoin-3 network. In the first block of that version `apply_block` replaces
`S` by `S'` before 02 §6 and 03; `state.map_accounts` helps to write one.

## State file and test vectors

`goose3/statefile.py` writes and reads the state file of 05 §6 (`write_state`, `read_state`, `check_first_state`); a
bad file raises `StateFileError` with the item of 05 §6 that fails.

`vecgen/` makes the test vectors of `spec/vectors/` (format: `spec/vectors/README.md`):

    python3 chain3/vecgen/gen.py --out spec/vectors     # from nothing, the same bytes every time, about 10 s
    python3 chain3/vecgen/run.py spec/vectors           # one JSON line per vector, then a summary; exit 0 if all pass

The runner reads only the folder. `tests/test_vectors.py` runs it, checks the manifest, and (slow) generates again
and compares.

## Design notes

* Whole numbers only. A test parses every file in `goose3/` and fails on a float literal, a true
  division, `float()`, `round()`, or an import of `math`, `decimal`, `fractions`, `random`, `time`.
* States are persistent. A block works on a `View`, an overlay that copies an account when it first
  touches it; `View.build()` makes the next `State` and shares every untouched account with the old
  one. Lists inside an account are `array('Q')` values and are replaced, never changed in place.
* The state root has two forms. `state_root_naive` hashes every leaf from nothing and is the
  reference. `state_root` caches each account's leaf hash (and, inside it, the held hash, validated by
  content) and so re-hashes only what a block touched. The tests compare them after
  every block of the random simulations.
* Held vault tranches are `(gross, release)` and nothing else. What has been paid is never stored: it
  is `due(t, h)` of 03 §4.8, so the drip pays `due(t, h) - due(t, h - 1)`.
* `widths.py` and `tests/test_widths.py` write down the bit widths the rulebook states, for a later
  port to a language with fixed-width integers.
* `apply_block(..., verify_sigs=False)` exists for the benchmark only.

## Not done

* The oracles' behaviour (08 §9), and the rest of 08 §10 (limits, queues, set-aside). goosecoin-3 starts with fresh balances from the empty first state (05 §5); a test network can still be given a state file as `Params.FIRST_STATE`.
* Reorg handling, checkpoints, the future-time hold and everything else in 07.
* RandomX in full mode, and mining with RandomX: only verification (light mode) is wrapped. The
  wrapper keeps the data of the three most recently used keys (07 §5) and frees an evicted key's VM and
  cache; one lock covers each hash, so RandomX hashing is not parallel.

### Not implemented yet, owed with the node and the snapshot loader

* The built-in `CHAIN_ID` check at start (06 §2): `Params.CHAIN_ID` is computed, but nothing compares it
  with a constant compiled in.
* The checks on a state loaded from a file (05 §1). Until the loader exists, **any state built with
  `State.from_accounts` must be passed through `invariants.check_state` before use.** The benchmark does
  this, and so does the test helper `chain_at` (with items 1 and 2 left out, since a hand-built test
  state rarely has a `mined` that matches its balances; a test that builds a broken state on purpose
  says `check=False`).
* The from-scratch fingerprint every 1,000 blocks (05 §4): `state.drop_caches` and `state_root_naive`
  exist and the tests use them, but no code schedules them.
* A function that judges one waiting transaction against the tip (02 §9): the checks of 02 §5.4, §5.5,
  §6.4 and §6.5 exist as separate functions in `validity.py` (`_check_send_stateless`,
  `_check_and_apply_send`, ...), but there is no public entry that takes one transaction and a tip.

## Open questions (SPEC-Q)

* **SPEC-Q2** (`params.py`): the launch values ADMIN_PK, GENESIS_TIME and the three ORACLE_KEYS of goosecoin-3 are
  "set at launch", so they must be passed in; the rehearsal network's GENESIS_TIME defaults to the test
  network's.
* **SPEC-Q3** (`validity.py`): "if P is known to be invalid, the code is E_PARENT" needs the node's
  memory of bad blocks, so the caller says so (`parent_invalid=True`).
* **SPEC-Q6** (`params.py`): how the first state is handed to the library: `Params.FIRST_STATE`.

Answered by the text and removed: SPEC-Q7 (08 §10, the last column of a record table is part of the layout), SPEC-Q8 (08 §4.1, an entry for user 0 fails check f), SPEC-Q9 (03 §4.10, the bar test reads the state after steps A to C of this block), SPEC-Q10 (03 §3.4, what a claim brings is visited once by this block's drips); and, from commit ff5586f: SPEC-Q4 (a header version that says nothing keeps
the science and transaction layouts of the version before it, 01 §9) and SPEC-Q5 (the smallest framed
entries are listed in 01 §8; a transaction is 2,433 bytes).
