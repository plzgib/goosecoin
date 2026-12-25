# Test vectors for the rules of goosecoin-3

Every vector is one decision that a correct implementation must reproduce exactly. The files in
this folder are written by `chain3/vecgen/gen.py` and by nothing else, and `chain3/vecgen/run.py`
runs them against the Python rules library. A check on every change makes them again and compares.
A second implementation reads the rulebook and this folder, and nothing else. This README is kept
by the lead; the generator does not write it.

Like the text they follow, the vectors are a draft until gate G0. They are made again whenever the
text or the library changes. What they do not cover is listed at the end.

    python3 chain3/vecgen/gen.py --out spec/vectors        writes everything from nothing, the same bytes every time
    python3 chain3/vecgen/run.py spec/vectors              prints the vectors that failed, then a summary; exit 0 only if all pass
    python3 chain3/vecgen/run.py spec/vectors --only cases/snap.jsonl --results out.jsonl   (--results writes every line, passed or not)
    python3 chain3/vecgen/run.py spec/vectors --state eco-days 230 [--json]    state after that block (hex, or readable JSON)
    python3 chain3/vecgen/run.py spec/vectors --trace eco-days 230             what that block did, in the order of 03
    python3 chain3/vecgen/run.py spec/vectors --allow-skip                    leaves out the RandomX vectors when the library is missing

## Layout

    README.md              this file
    MANIFEST.json          {"format":"1","seeds":[...],"files":{path:{"sha256","vectors"}},"reason_codes":{code:count},"total":n}
    nets/<name>.json       one network: every value of 06 §1, its first state as a state file, and what follows from it
    chains/<name>.jsonl    a chain of blocks, and the state it ends in
    prim/<area>.jsonl      single operations: hashes, keys, encodings, state files, targets, proof of work
    cases/<area>.jsonl     blocks offered on a chain, with the verdict; in offer.jsonl one entry
                           offered alone
    regress/               a place for vectors that come from bugs found later (README.txt only)

`MANIFEST.json` lists every other file (README.md excepted) with its SHA-256 and its number of
vectors. A file of `prim/` or `cases/` counts its lines, a chain file counts 1, a network file
counts 0. `total` is their sum. The runner also checks the manifest itself and every network as
one result each, so its own summary counts `total`, plus the number of networks, plus 1.
`reason_codes` counts the block vectors that end in each code.

### What a runner does first

A runner reads `MANIFEST.json` before anything else and fails, naming the file in a line of its
output and exiting 1, when

- a listed file is missing,
- the SHA-256 of a listed file differs,
- a `prim/` or `cases/` file has a number of vectors other than the one listed,
- a file is in the folder (under `nets/`, `chains/`, `prim/`, `cases/`, `regress/`) that the
  manifest does not list, or
- the listed numbers add up to something other than `total`.

A runner does not skip a vector silently. A vector it cannot run (a missing RandomX library, a
network that does not load) is a failure that says why; the run goes on and the summary counts it.
Only a flag given on purpose (`--allow-skip`, for the RandomX vectors) leaves vectors out. The
summary then says how many were skipped (`skipped`), and the last line of the output says so in
words and that the run is not a full pass. A CI step does not give the flag. What a runner must
print is one line for each vector that failed, `{"id","ok":false,"got"}`, and then the summary
line `{"summary":{"failed","passed","seconds","skipped","total"}}`, whose five values are decimal
strings like every other number. `got` is what the runner computed in the form of `out`, or
`{"error": text}` when it could not compute anything. It may print more lines of its own. It exits
0 only when nothing failed, also when vectors were skipped with the flag, and 1 otherwise.

## Format of a line

JSON Lines, each line `json.dumps(obj, sort_keys=True, separators=(",",":"))`, ASCII, `\n`. Every
number is a decimal string; bytes are lowercase hex; a target is 64 hex characters; booleans are
JSON booleans. No floats and no null. Every vector has `id` (unique in the folder), `op`, `in`,
`out` and `note`; the note names the rule, with its section. A vector may have one more key,
`info`, which holds what only helps a reader (the item of 05 §6 that a file broke first, as
`{"item":"4"}`) and which no runner compares. A runner compares `out` as a whole with what it
computed (key by key, every key present), except where an op below says otherwise. An id that
names a reason code, or `accept`, `unknown_parent`, `pending_parent`, as one of its `/`-separated
parts, names what the vector ends in: an id with `/accept/` ends in an accepted block.

The names of the keys of `in` and `out` are the rulebook's wherever the rulebook has one: 01 §5
for a header, 01 §7 for a transaction (a send has `from`, `to`, `amount`, `fee`, `nonce`, `pk`,
`sig`), 08 §3.2 for a snapshot (`confirms` are `{user_id, addr, how}`, `entries` are `{user_id,
milli, team}`), 08 §10 for a request and a keep record, 08 §2 and §7 for a science user
(`user_id`, `addr`, `since`, `move_to`, `move_at`, `milli`, `team`, `at`, `elig`, `booked`), 05 §3
for a leaf. Where a name is not the rulebook's, the table of the op says why.

## Networks

`nets/<name>.json` holds `name`, `note`, `net_id`, `params` (the numbers of 06 §1 as decimal
strings, and START_TARGET, POW_LIMIT, ADMIN_PK as hex), `genesis_height`,
`genesis_time`, `version_schedule` (a list of [height, version]), `first_state` (a state file,
hex) and `out`: `params_hash`, `first_state_root`, `first_block` (the 194-byte first header) and
`chain_id` (06 §2, §3). The oracle set of a variant is the one in its first state file (05 §5);
`ORACLE_K` and `ORACLE_KEYS` are not stated. A network whose NET_ID is not goosecoin-3-test also
has `launch_oracles` {k, keys}. The runner builds the parameters from the object, reads
the first state with the rules of 05 §6 (and, on goosecoin-3 and rehearsal networks, requires the
starting science state and an admin_nonce of 0), and compares `out`. That comparison is the
pseudo-vector `net/<name>`; a network that does not load fails it, and every vector that uses the
network fails with that reason.

`params` holds `DEV_SHARE` (a decimal string) only when it is not 1; a network without it has
DEV_SHARE 1 (06 §1), and `"DEV_SHARE": "1"` written out means the same. `main-rehearsal`,
`short-no-dev-share` and the `main-values*` networks have DEV_SHARE 0: no dev part of the reward
and no dev part of a fee (03 §3.1, §4.1).

The network `rehearsal` has NET_ID `goosecoin-3-rehearsal` and exactly the goosecoin-3 column of
06 §1: the public test keys where the table says "set at launch", EPOCH_BLOCKS 4,096, START_TARGET
= MAX // 60,000, the RandomX proof of work, and the empty first state. The RandomX vectors
(`prim/pow-randomx.jsonl`) use it and `goosecoin-main` at the heights around multiples of 4,096.

Two networks have NET_ID `goosecoin-main`, with every value of its column. `goosecoin-main` is the main chain itself:
its launch keys (public keys only), GENESIS_TIME and LAUNCH_SEED, so its `chain_id` is the real one. `main-own-keys`
has other keys, whose secrets the generator knows, another time and another seed, so that entries signed for it can be
accepted. goosecoin-main takes no first state (05 §5): a runner whose rules refuse one, even the empty one, compares
the bytes of `first_state` with the state file of the empty first state, and gives any other to the rules, which
refuse it.

`main-values-long` has every number of goosecoin-main on goosecoin-3-test, from 10 blocks below the eighth payout day:
its chain of 2,894 blocks holds the end of a vault hold, a whole vault drip of 2,880 blocks and two payout days.
`main-values-spread-end` crosses the 24th and final day of the first-payout spread at D = 2,880 (`pile.days` 1 to 0).
`main-values-rounding` rounds the split of the reward and of a fee without a dev share at every size.

## Chains (their own kind of file)

A file of `chains/` is not a list of vectors: its lines have no `id`, `op`, `in` or `out`. Line 1
is `{"chain","net","blocks","note"}` (and, for the economy chains, `"covers"`: a map from the name
of a thing the chain exercises to the number of times it happened, decimal strings, counted by the
generator as it built the chain). Then one `{"h","block"}` line per block (`h` is the height of
the block, `block` the hex of the whole block), and last
`{"end":{height,tip,state_root,state_sha3,work}}`.

A runner starts from the first state of the network `net`, applies every block in order with the
full check of 02 (so the `state_root` in every header is compared with the root the runner
computes after the block, and a block that does not apply fails the chain), and compares what it
has reached with the `end` line: `height` of the last block, `tip` (its id), `state_root` (the
root of the state after it), `state_sha3` (the SHA3-256 of the state file of 05 §6 written for it)
and `work` (the total work of the chain, the sum of the work of the targets, 04 §4). This is the
pseudo-vector `chain/<name>`. A chain with `"blocks":"0"` has only the first line and the end
line: it names the first state of the network, and the block vectors that offer a block on it use
it. `--state` and `--trace` of this repository's runner print the state and the steps of one block
of a chain.

## Operations (`op`)

For each op: what a runner does with `in`, and what it compares with `out`. Types: text (a JSON
string, as is), hex (lowercase hex, the number of bytes in the table), number (a decimal string),
bool, list, object.

### Primitives

| op | `in` key: type | `out` key: type | rulebook |
|---|---|---|---|
| `hex` | `text`: text | `ok`: bool; `bytes`: hex (only when ok) | 01 §10: lowercase hex, an even number of digits, no prefix, no blanks; anything else is refused, not repaired |
| `hash` | `net_id`: text, `kind`: text, `data`: hex | `hash`: hex 32 | 01 §2: H(kind, data) = SHA3-256(u8(len(tag)) \|\| tag \|\| data) with tag = NET_ID/kind |
| `address` | `pk`: hex 1,312 | `addr`: hex 32 | 01 §3: A(pk) |
| `addr_class` | `addr`: hex 32 | `class`: "reserved" or "plain" | 01 §3 (an address with the old `goosecoin-2/` prefix is plain) |
| `wallet_keys` | `secret`: hex 32 | `pk`: hex 1,312; `addr`: hex 32 | 01 §4 (wallet key derivation) |
| `mldsa_sign` | `secret`: hex 32, `msg`: hex, `ctx`: hex | `sig`: hex 2,420 | 01 §4: the deterministic form, the 32 bytes of randomness are zero |
| `mldsa_verify` | `pk`: hex, `msg`: hex, `ctx`: hex, `sig`: hex | `ok`: bool | 01 §4 |
| `work` | `target`: hex 32 | `work`: number | 04 §4: floor(2^256 / (target + 1)) |
| `next_target` | `net`: text, `height`: number (the block whose target is wanted), `blocks`: list of [height, time, target] of the blocks before it | `target`: hex 32 | 04 §2 (the target that check 2.7 of 02 requires) |
| `pow` | `net`: text, `header`: hex 194, `target`: hex 32, `height`: number (only on a RandomX network) | `pow_hash`: hex 32, `meets`: bool | 04 §1: the work hash under the network's POW_ALGO and whether be(pow_hash) <= be(target) |

`mldsa_sign` is the deterministic form of 01 §4: the signature is made with the 32 bytes of
randomness set to zero, so it can be reproduced. A library that cannot sign in that way may check
the signature of the vector with `mldsa_verify` instead (`in` pk of `secret`, `msg`, `ctx`, `sig`
of the vector); it must say in its report that it did, and that it did not compare the bytes.

### Encodings

| op | `in` key: type | `out` key: type | rulebook |
|---|---|---|---|
| `header` | `net_id`: text, `bytes`: hex | `ok`: bool; when ok: `block_id`: hex 32 (H("block", bytes), 01 §2), `version`, `height`, `time`, `extranonce`, `nonce`: number, `prev`, `target`, `miner`, `body_root`, `state_root`: hex 32 | 01 §5 (the names are the rulebook's) |
| `tx` | `net`: text, `bytes`: hex (one transaction) | see below | 01 §7, §8 |
| `snapshot` | `net`: text, `bytes`: hex (one snapshot) | see below | 08 §3.2 |
| `body` | `net`: text, `version`: number, `bytes`: hex | `ok`: bool; `code`: "E_BODY" (framing failed) or "E_CANON" (it framed and breaks a content rule of 01 §8); `body_root`: hex 32 (when it framed) | 01 §6 to §8, 02 §4, §5.0 |
| `request` | `net`: text, `bytes`: hex, `current_addr`: hex 32 | `layout_ok`: bool; when true: `ver`, `project`, `user_id`, `made`, `agreed`: number, `addr`: hex 32, `sig_ok`: bool, `agreement_ok`: bool, `agreement_counts`: bool | 08 §10.1 |
| `keep` | `net`: text, `bytes`: hex | `layout_ok`: bool; when true: `ver`, `project`, `user_id`, `made`: number, `addr`: hex 32, `sig_ok`: bool | 08 §10.2 |
| `leaf` | `net`: text, `addr`: hex 32, `balance`, `nonce`: number, `vesting`, `held`: lists of [number, number] ([orig, left], [gross, release]), `presence`: list of numbers | `held_hash`, `leaf_bytes`, `leaf_hash`: hex | 05 §3. There is no flags byte since 2026-12-02 (no blacklist) |
| `user_hash` | `net`: text, `user`: object with `user_id`, `since`, `move_at`, `milli`, `team`, `at`, `elig`: number, `addr`, `move_to`: hex 32, `booked`: list of [height, elig] | `bytes`: hex (the serialization under H("sci-user", ...)), `hash`: hex 32 | 08 §7 |

`tx` and `snapshot` frame the bytes of the single entry in a minimal body: for a transaction the
body `00 00 00 00` (no split entries), `01` (science version 1), `00 00 00 00` (no snapshots), `01
00 00 00` (one transaction), then the entry; for a snapshot `00 00 00 00`, `01`, `01 00 00 00`
(one snapshot), the entry, `00 00 00 00` (no transactions). **`ok` means that the bytes
frame**: they are read as that one entry, and writing it again gives the same bytes. It is the
framing of 01 §7 and §8 for a transaction (a type that exists, the layout of its length, a note or
a key list within its bounds) and of 08 §3.2 for a snapshot. It does not mean that a block may
carry the entry: the content rules of 02 §5 (the stateless ones) and §6 (against the state) are
not applied by these two ops, and a signature is not checked. The vectors `tx/framed-*` and
`snapshot/framed-*` are entries that frame (ok true) and that a block refuses; each note names the
vector of `cases/framed.jsonl` that offers the block, with its reason code. When ok is false the
other keys are absent.

`tx` out when ok: `tx_hash`: hex 32 (H("tx", bytes), 01 §2), `txid`: hex 32 (H("txid", core), 01
§7), `type`: "send" or "oracle_set", and the fields of the type under the
rulebook's names (01 §7): send `from`, `to`: hex 32, `amount`, `fee`, `nonce`: number, `pk`: hex
1,312 (only when `nonce` is 0), `sig`: hex 2,420;
oracle_set `n`, `k`: number, `keys`: list of hex 1,312, `sig`. (A send's `from` is the rulebook's
name; the generator's own code calls it `sender`, which is not used here.)

`snapshot` out when ok: `ver`, `kind`, `project`, `export_time`, `base_height`: number,
`file_hash`: hex 32, `confirms`: list of `{user_id, addr, how}` (numbers, hex 32, number),
`entries`: list of `{user_id, milli, team}` (numbers), `signers`: number, `sigs`: list of hex
2,420 (one for each set bit).

### Networks and state

| op | `in` key: type | `out` key: type | rulebook |
|---|---|---|---|
| `net` | `net`: text (a name in `nets/`) | the `out` of that net object, recomputed: `params_hash`, `first_state_root`, `first_block`, `chain_id`: hex 32 (`first_block`: hex 194) | 06 §2, §3 |
| `net_same_id` | `a`, `b`: text (names) | `same_chain_id`, `same_params_hash`, `same_first_state_root`, `same_version_schedule`: bool | 06 §1 (VERSION_SCHEDULE is in no hash) |
| `net_bad` | `net`: object (a whole net object without `out`) | `ok`: bool | 06 §1, 05 §6 |
| `state_file` | `net`: text, `bytes`: hex, `expect_root`: hex 32 (optional) | `ok`: bool; when ok: `height`: number, `root`, `ext_root`: hex 32, `leaves`: list of hex 32 | 05 §6, 05 §4, 08 §7 |

`net_bad`: the runner builds the parameters of the object and reads its first state. `ok` is true
if every constraint of 06 §1 and every item of 05 §6 holds, false if any is broken. Every refused
constraint of 06 §1 has a twin, an accepted vector at the edge: the id of the twin is the id of
the refused vector and `-twin`, and its value is the one at the limit (or one before the refused
value); the constraint is named in the note of both. A network refused for its first state (05 §6)
has no twin of that kind; its accepted controls are `net_bad/control-ok` and
`net_bad/rehearsal-control-ok`. What goosecoin-main refuses has one control, `net_bad/goosecoin-main-control-ok`.

`state_file`: the runner reads the file under 05 §6 (against `expect_root` when it is given). If
it is accepted, `leaves` are the leaf hashes of every account in ascending order of address (05
§3). If it is refused, `out` is `{"ok":false}`; the item of 05 §6 (1 to 6) that the library found
first is in the top-level key `info` (`{"item":"4"}`), which no runner compares: a file can break
several items, and the order of the checks is not the rulebook's business. A file refused for item
4 breaks exactly one thing: one invariant of 03 §5, or one of the 32-bit bounds of condition 4
itself (the sum, `mined`, is right in every file that is not about the sum), so that a runner that
stops at its first fault and one that counts them agree.

### Blocks

| op | `in` key: type | `out` key: type | rulebook |
|---|---|---|---|
| `block` | `net`: text, `chain`: text (a file of `chains/`), `height`: number, `block`: hex, `parent`: "known", "pending" or "invalid" | `verdict`: "accept", "reject", "unknown_parent" or "pending_parent"; see below | 02 |

out by verdict:

- `accept`: `block_id`: hex 32, `state_root`: hex 32 (the state after the block), `state_sha3`:
  hex 32 (SHA3-256 of its state file).
- `reject`: `code`: a reason code of 02 §9; `outcome`: "invalid header", "wrong body", "invalid
  block" or "not a block" (02 §1; "not a block" is `E_SIZE` only); `block_id` when the first 194
  bytes give one (not for `E_SIZE`); and, for `E_STATE_ROOT`, `expected_root`: hex 32, the root
  the header should have carried (the root of the state after the block's own transition), so that
  a runner can tell a wrong root from a wrong state.
- `unknown_parent`, `pending_parent`: `block_id`. These are not reason codes (02 §2).

The block is offered to a node that has applied the blocks of `chain` up to `height` and holds the
state after the block of that height; that block is the tip it knows, and the offered block's
`prev` is expected to be its id. `chain` with `height` equal to the network's GENESIS_HEIGHT is
the first state alone. `parent` says what the node knows of the block named by `prev` (the block
at `height` of `chain`):

- "known": it is valid and its state is held. The normal case.
- "pending": its header passed the checks of 02 §2 and §3 and the node holds its header chain, but
  it is not fully checked and no state is held for it (02 §2). Before the case a runner applies
  the blocks of `chain` up to `height - 1` as usual, takes the header of the block at `height` as
  known, and holds no state for it. The checks of 02 §2.4 to §5 that need no state run, and a
  block that passes them gets `pending_parent`; one that fails them gets that code.
- "invalid": the block at `height` is known to be invalid. Before the case a runner applies the
  chain up to `height` and marks that block invalid. A block that passes 02 §2.1 to §2.3 gets
  `E_PARENT`.

A case whose `prev` is not the tip of `chain` at `height`: either `height` is below the last
height of the chain (the offered block is a sibling or a fork of a later block: the node is at the
earlier block and holds only its state), or `prev` is the id of no block the node knows (a random
id, or the id of a block of another network): `unknown_parent` when the checks of 02 §2.1 to §2.3
pass. A runner applies only the blocks up to `height` and nothing after them.

### One entry offered alone

| op | `in` key: type | `out` key: type | rulebook |
|---|---|---|---|
| `offer_tx` | `net`: text, `chain`: text, `height`: number, `tip`: hex 32 (the id of the block at `height` of `chain`; a runner checks it), `bytes`: hex (what is offered as one transaction) | `verdict`: "accept", "reject" or "not_an_entry"; `code`: a reason code (only when reject) | 02 §9 (the last two paragraphs), 02 §5 and §6 |
| `offer_snapshot` | the same, `bytes`: hex (what is offered as one snapshot) | the same | 02 §9, 08 §4 |

A runner applies the blocks of `chain` up to `height` as for a block vector, so that the node
stands on the block `tip`. It then judges the bytes alone against that state. Nothing else waits:
every vector starts from the state itself, so a send whose nonce is one ahead of the state's ends
in `E_TX_NONCE`.

- `not_an_entry`: the bytes are not exactly one entry. They are put into the minimal body that
  `tx` and `snapshot` use (above). That body must not be longer than `MAX_BODY_BYTES`, it must
  frame, the content rules of 01 §8 are applied to it, and it must hold one entry and nothing
  more, which writes the same bytes. A failure of any of these is `not_an_entry`. It is not a
  reason code: `E_BODY_SIZE`, `E_BODY` and `E_CANON` are verdicts on a block's body (02 §9).
- `offer_tx`: the checks of 02 §5.4 and §6.4 for a send, or §6.7 for an oracle set entry,
  against the state of `tip`, as for a block at the height of `tip` plus 1.
- `offer_snapshot`: 08 §4 (4.1 included, which a block meets as check 5.7 of 02), with `h` = the
  height of `tip` plus 1 wherever a check reads the height (`oracles(h)`, `SNAP_AGE_BLOCKS`,
  `REBIND_BLOCKS`, a user's `move_at`) and the time of `tip` in the place of `header.time`.
- `reject` carries the code that a block with that entry would end in. An id part that names a
  code, `accept` or `not_an_entry` names what the vector ends in, as for blocks.

The chains `offer-*` exist for these vectors. What a node does with an entry that passes
(the waiting list, its limits, which of two it keeps) is policy (07 §4) and is in no vector.

## What the economy chains are

`chains/eco-*.jsonl`, `chains/edge-reward.jsonl` and `chains/fam-*.jsonl` are long chains of small
blocks on networks with the 2-of-3 public oracle set (short days, a deep first state of twelve science users and
tranches). They are scripted: splits of 0, 1, 2, 3, 7 and many members, weights that do
not divide the reward, snapshots that raise, lower and keep totals,
payout days with gains at the floor and the cap, locked payouts at the thresholds of 03 §4.3,
vault tranches of gross 1, 99, 100, 101 and larger, sends of a whole balance, the first
payout spread over `SPREAD_DAYS` from 1 to 254,
oracle set entries. Line 1 of each carries `covers`, the counts of what really
happened; the generator stops if a count it requires is not reached. See `chain3/vecgen/eco.py`
for the names. `fam-*` chains also have mutated copies of their blocks in `cases/family.jsonl`.

`cases/hole.jsonl`, `cases/framed.jsonl` and their chains (`hole-*`, `framed`) are single blocks
offered on a deep first state: many cases on one state, so that one network serves them all. Each
case is a block on the first state of its network; a payout day or an admin entry that a
wrong implementation computes in a different way shows in the verdict or in the root the block
carries.

### What the `covers` names mean

Each count is of an effect that happened, not of an entry that was present:

- `drip_n0`, `drip_n1`, `drip_nfew`, `drip_nD`: addresses with vesting in the parent state, by
  the number of presence heights in the last DAY_BLOCKS.
- `gain_user_booking_dropped_by_tidy`: users that have a gain in a payout day and lose a booking
  to the tidy-up (05 §2); users with no gain are not counted.
- `held_last_drip`: tranches whose last drip is paid in the block.
- `miner_share_rounds_to_zero`: members of the split whose share of the miners' 20% is 0 in
  step C1 (03 §4.1); a share of the pool is a different thing.
- `pile_taken`, `pile_part_paid`, `pile_last_part`, `pile_waits_on_a_day_without_gains`,
  `pile_paid_out_payout_day`: payout days on which `pile` (08 §6.1) is filled; on which it pays
  a part after it was filled; on which it reaches 0 days; on which it stays as it was, because
  there are no gains; and payout days with gains after it reached 0.
- the other names (split_*, gain_*, payout_days, and so on) count the block events the
  name says; see `chain3/vecgen/eco.py`.

## Choices of the format

- A network whose `NET_ID` is not goosecoin-3-test states its launch oracle set as
  `launch_oracles` `{k, keys}`, because the starting science state of 05 §5 is checked against it.
- `tx` and `snapshot` take the bytes of one entry, and the runner frames them in a minimal body
  (the exact bytes are given above), because the rulebook defines an entry's bytes only inside a
  body (01 §6 to §8). `offer_tx` and `offer_snapshot` use the same framing.
- The network `rehearsal` has the real `START_TARGET`, which no test can mine under RandomX. So no
  block is mined on it: the RandomX vectors are single headers with the target given.
- The folder is kept under 28,000,000 bytes. Long chains of small blocks are the cheap form: every
  header carries its `state_root`, so a replay checks the whole state after every block.

## Not covered

- A transaction offered while others of the same sender wait (07 §4). The `offer_*` vectors
  judge every entry against the state alone.
- A state file at its largest size. (The first state of goosecoin-3 is the empty state of 05 §5;
  goosecoin-3 starts with fresh balances, file 09.)
- The one-time change to the state of 01 §9. No version defines one.
- A whole block mined under RandomX (see above).
- File 07 and what the oracles do (08 §9). They are not rules on blocks. Of 08 §10 the two record
  layouts and their signatures are covered, by `request` and `keep`.
