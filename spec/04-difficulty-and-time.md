# 04. Proof of work, difficulty and time

## 1. Proof of work

The proof of work is **RandomX**, unmodified, as in `tevador/RandomX` tag `v1.2.1`
(commit `102f8acf90a7649ada410de5499a7ec62e49e1da`) with its default configuration.

```
EPOCH       = header.height // EPOCH_BLOCKS
key         = H("randomx-key", u64(EPOCH))                      (32 bytes, 01 §2)
pow_hash    = RandomX(key, header bytes)                        (32 bytes; the input is the header bytes, 01 §5)
valid work  : be(pow_hash) <= be(header.target)                 (HEADER_FORMAT 1)
valid work  : le(pow_hash) <= be(header.target)                 (HEADER_FORMAT 2)
```

- With `HEADER_FORMAT` 2 the work check is Monero's (g, 2026-12-07): the 32 bytes of `pow_hash` are
  read as one little-endian number, so its last 8 bytes are its top 64 bits. XMRig keeps a hash
  only when those 8 bytes, as a u64, are strictly below the 64-bit target it is given. A pool that
  gives it `(target >> 192) + 1` (as 8 bytes, 16 hex characters, little-endian; this cannot
  overflow, since `POW_LIMIT` is far below `MAX`) therefore sees every hash that meets the target,
  and a few that the full comparison then refuses (policy, not a rule). The target, the work of §4, the
  retarget of §2 and `POW_LIMIT` are the same in both formats.

- The key depends only on the network and the epoch number, so it is known in advance. A miner
  can prepare the next epoch's data before the epoch starts.
- RandomX gives the same result in every mode (interpreter or compiled, with or without hardware
  AES, light or full memory). Implementations may use any mode. They MUST NOT change RandomX's
  configuration values.
- The proof-of-work hash is not the block id. The block id is `H("block", header bytes)`
  (01 §5), which is cheap, so headers can be linked and indexed before any RandomX work is spent.

The test-vector network (06 §1) replaces RandomX by `pow_hash = H("pow-test", header bytes)`.
Nothing else differs.

## 2. Difficulty

A smaller target means more work. `MAX = 2^256 - 1`.

`next_target(P)` is the target the child of block `P` MUST carry. Let `h = P.height + 1`, let
`r = h - GENESIS_HEIGHT` (the number of the block counted from the first block of this chain,
06 §1), and let `T_i` and `t_i` be the target and time of the block at height `i` on `P`'s
chain.

```
A = 2 + 4 * RETARGET_WINDOW          # the anchor block, counted from the first block (242)
if r <= 2:
    next_target = START_TARGET
else if ASERT_HALF_LIFE != 0 and r > A:
    next_target = asert(T_a, t_(h-1) - t_a, (h-1) - a)    where a = GENESIS_HEIGHT + A
else:
    n    = min(r - 2, RETARGET_WINDOW)
    avg  = (T_(h-n) + ... + T_(h-1)) // n
    want = BLOCK_TIME * n
    span = t_(h-1) - t_(h-1-n)
    span = max(span, want // 2)
    span = min(span, want * 2)
    next_target = max(1, min(POW_LIMIT, avg * span // want))
```

- The product `avg * span` does not fit in 256 bits. Use 512-bit or unbounded integers for this
  rule.
- The first two mined blocks (heights `GENESIS_HEIGHT + 1` and `GENESIS_HEIGHT + 2`) both carry
  `START_TARGET`. The window never reaches back to the first block
  (`h - 1 - n >= GENESIS_HEIGHT + 1`), so neither the first block's target nor its time enters
  any difficulty. The chain can be launched any time after `GENESIS_TIME`.
- goosecoin-3 is a new chain: it starts at height 0 with fresh balances, and no target or
  time of goosecoin-2 is read by this rule.
- The target changes with every block. It can at most double or halve relative to the average
  of the window.
- `POW_LIMIT` is the easiest target allowed.

**ASERT** (goosecoin-main and its rehearsal, `ASERT_HALF_LIFE` 3,600; issue 29, g 2026-12-08). The first `A`
blocks (about two hours) take the average rule above, so the anchor's target already reflects the hash power at launch.
A launch-day rush beyond about 650 times `START_TARGET`'s hash power is still not fully met by block 242;
ASERT then closes the rest at one doubling per 120 blocks ahead of the schedule. After the
anchor block `a`, the target is the anchor's target times `2^((time from a to the parent - BLOCK_TIME *
blocks from a to the parent) / ASERT_HALF_LIFE)`: every hour the chain runs behind the schedule halves the
difficulty, every hour ahead doubles it. It reads only the anchor and the parent, so a burst miner's block
times do no damage once an honestly timed block follows. This is aserti3-2d of Bitcoin Cash (2020), in
whole numbers:

```
asert(T_a, dt, dh):
    exponent = ((dt - BLOCK_TIME * dh) * 65536) // ASERT_HALF_LIFE      # floor, also when negative
    shifts   = exponent >> 16                                           # floor
    frac     = exponent - shifts * 65536                                # 0 .. 65535
    factor   = 65536 + ((195766423245049 * frac + 971821376 * frac^2
                         + 5127 * frac^3 + 2^47) >> 48)                 # 2^(frac/65536) * 65536
    if shifts >= 256: return POW_LIMIT
    t = T_a * factor
    t = t << (shifts - 16)  if shifts >= 16  else  t >> (16 - shifts)
    return max(1, min(POW_LIMIT, t))
```

- `T_a * factor` needs up to 273 bits, and `t << (shifts - 16)` up to 512.
- Every goosecoin-3 network has `ASERT_HALF_LIFE` 0 and keeps the average rule for every block.
- One difference from Bitcoin Cash: the exponent's division here is a floor, where Bitcoin Cash's C code
  truncates toward zero. They differ by one unit of 1/65,536 only when the chain is ahead of the schedule
  by an amount that does not divide evenly; Rust and Python both floor.
- A node keeps the anchor block's time and target beside the last `RETARGET_WINDOW` headers it holds,
  for every chain view: the rule reads it for every block after it (07).
- The target eases only when a block is found (it reads the parent's time). After a fall to 1/10,000 of
  the hash power, the next block takes days; no difficulty rule that reads only finished blocks avoids that.

## 3. Time

The only chain rule on time is 02 §2.6: **a block's time MUST be greater than its parent's
time.**

- This replaces the old "greater than the median of the last 11 blocks" rule, which let a miner
  with most of the hash power step times backwards and forwards and pull the difficulty down to
  nothing within hours (16,805 blocks a day in simulation, against 1,440 honest). With strictly
  increasing times the best pattern found for a miner with **all** the hash power gains about 20%
  (1,714 blocks a day). A miner with more than about half the hash power that also refuses to
  build on anyone else's blocks gets close to that: about 12% more blocks a day at 60% of the
  hash power, about 19% at 75% or more. A majority miner that builds on everyone's blocks, and
  any minority miner, gains nothing measurable from choosing times. (These figures were measured
  with 60-second blocks and a 30-block window. With the 30-second blocks and 60-block window of
  2026-12-02 they have not been measured yet.) They are for the average rule; on goosecoin-main after block 242 ASERT applies, and §5 says what
  choosing times gains there.
- "Not too far in the future" is not a chain rule, because clocks differ. It is node policy, and
  every node MUST apply it (07 §1).
- A block with the largest possible time, `2^64 - 1`, passes the rule and can never have a
  child. No chain rule is needed against it: such a time is far ahead of every clock, so by
  07 §1 no node keeps that block or builds on it.

## 4. Work and the best chain

```
work(block)  = 2^256 // (be(target) + 1)                (at least 1)
chain work   = sum of work(block) over heights GENESIS_HEIGHT + 1 .. tip
```

A node follows the valid chain with the most chain work. Between chains of equal work it keeps
the one it saw first (policy, 07 §2). Chain work is kept as an unbounded integer (or at least 320
bits).

## 5. What these rules do and do not protect against

Stated so that nobody reads more into the rules than they give.

**Nobody, with any amount of hash power, can** create coins beyond the schedule, or move coins
without the owner's signature.

**A miner with most of the hash power can:**

- rewrite recent history (a reorg) up to the reorg limit in 07 §2, and split the network with a
  deeper one (nodes that were online refuse it, nodes that start later may follow it);
- leave transactions out, including admin entries, and leave out snapshots.
  Leaving snapshots out delays science pay, sign-ups and moves for everyone listed in them,
  and it costs the people who earn close to the cap. Review 3 measured it in a model with the
  12-hour window the test chain had then (48 hours since 2026-12-02, not measured): snapshots held back for 6 of every 8 hours, or for 12 of
  every 14, cost earners at 35 credit per second and above between 1% and 9% of their science
  pay, and 24 of every 26 hours cost them 24% to 34% (REVIEW-LOG E3-15). It cannot send
  anyone's pay to another address, and it cannot push a move through that the current wallet
  has cancelled, because the oracles then sign the keep and not the move (08 §9);
- mine about 20% more blocks per day than the schedule by choosing times (§3), under the average rule of
  the goosecoin-3 networks. Under ASERT (goosecoin-main after block 242) the target follows the time from
  the anchor, so stamping times gains once at most the 120 seconds a node accepts ahead (07 §1), and
  whoever mines the first 242 blocks alone can stamp them early, which leaves later blocks easier by
  2^(seconds early / 3,600) until the chain catches up (it needs more work than the honest miners to win).

**Anyone with a burst of hash power can slow the chain for hours.** On goosecoin-main (ASERT, §2),
simulated with 30-second blocks (issue 29, a model, not a measured chain): after a hundredfold burst of
one hour the chain is back to normal speed in about 6 hours (median of 60 random runs; longest gap between
two blocks about 40 minutes median, 2 hours at worst), whether the burst stamps its blocks honestly or one
second apart. The rest of this paragraph is the average rule, which every goosecoin-3 network keeps.
The difficulty rule is a plain 60-block (30-minute) average that moves by at most a factor of two per block. The recovery
times below were measured with 60-second blocks and a 30-block window, also 30 minutes; with
30-second blocks they have not been measured yet.

- A burst that stamps its blocks honestly leaves the difficulty too high by its own factor. After
  ten times the usual hash power for three hours the chain needs about 2 hours to recover; after
  a hundredfold burst of one hour, about 20 hours.
- A burst that stamps every block one second after its parent does more damage. Ten times the
  usual hash power for three hours leaves the difficulty 86 times too high (about 10 hours to
  recover); a hundredfold burst of one hour leaves it 257 times too high (about 33 hours).
- A natural hundredfold drop in miners takes about 20 hours to recover from.

This is a property of the average rule. For goosecoin-main g chose ASERT with a one-hour half-life (ISSUES T2,
issue 29, 2026-12-08); simulated, the same hundredfold burst costs about 18 hours (honest times) or 27 hours
(one second apart) under the average rule at 30-second blocks.

**A block finder can** add a bounded amount of state per block (ISSUES R1) and choose the split.
It can no longer write anyone's science credit: the numbers come only from snapshots signed by
the oracle keys (08). By choosing the split it still decides whose credit is booked in its
block, as it decides whose credit report is written today. It cannot book credit that an
account has not earned.

**Whoever holds enough oracle keys can** sign false credit totals, link or move any science
account to any address, and so steer the science
payouts, which are 79.2% of every reward (80% of what is left after the 1% dev share, 03 §4.1; 80% on goosecoin-main, which has no dev share), until the admin replaces the keys, which takes 7 days
(08 §5, ISSUES O1). The chain rules do not check a snapshot against the science project.
