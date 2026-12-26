# goose-rules

The Goosecoin chain rules in Rust (goosecoin-main, and the test network goosecoin-3): a module-for-module port of the Python reference
`chain3/goose3`, checked against the rulebook in `spec/` and every vector in `spec/vectors`.

| Module | Rulebook | Python |
|---|---|---|
| `hash` | 01 §2, §3 | `hashing.py` |
| `codec` | 01 §5 to §8, §10 | `codec.py` |
| `params` | 06 | `params.py` |
| `state` | 05, 08 §2, §7 | `state.py` |
| `block` | 02, 03 | `validity.py`, `transition.py`, `block.py` |
| `science` | 08 | `science.py` |
| `difficulty`, `pow`, `bigint` | 04 | `difficulty.py`, `pow.py` |
| `statefile` | 05 §6 | `statefile.py` |
| `invariants` | 03 §5 | `invariants.py` |
| `records` | 08 §10 | `records.py` |
| `offer` | 02 §9 | `offer.py` |
| `crypto` | 01 §3, §4 | `crypto.py` (over `goose-ffi`) |

Choices made for the port:

- **No floats and no wrapping arithmetic.** Products the rulebook says need more than 64 bits use
  `u128`; the target and chain work rules use the small 512-bit integer in `bigint.rs`.
- **The state given is never changed.** A block works on a `View` and only a block that passes every
  check becomes the next `State`, which shares every untouched account with the old one.
- **Few dependencies.** `sha3` (RustCrypto) and `goose-ffi`. Nothing else at run time.
- **The one-time state change of a version** (01 §9) has its place, as in Python: `STATE_CHANGES`
  and `Params::state_change_at`. The block path, the template path and the offer path read S' in
  the first block of a version that defines one (`Params::state_for_block`, `offer::next_state`).
  No version defines one, so the list is empty on every goosecoin-3 network; tests give one with
  `Params::with_state_changes` (`tests/state_change.rs`).
- **Not ported:** the test helpers of `chain.py` (block building comes with the node).

Run the vectors from `node/` with
`cargo run --release -p goose-vectors --bin goose-vectors -- ../spec/vectors`. The runner also checks
the invariants of 03 §5 after every block of every chain.
