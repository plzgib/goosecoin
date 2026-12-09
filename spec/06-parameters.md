# 06. Parameters and the first block

## 1. Parameters

Three columns:

- **goosecoin-3**: the test chain these rules are written for.
- **goosecoin-3-test**: used only for test vectors and fuzzing. Identical to goosecoin-3 except
  for a cheap proof of work, its targets, fixed public keys, and a first block at height 0 with
  an empty state. A released program MUST NOT be
  able to join or create this network without an explicit developer option.
- **goosecoin-main**: the main chain (g, 2026-12-05 and 2026-12-07): a fresh chain with fresh
  balances (09), its own launch keys and the goosecoin-3 values except a payout day of one real day,
  a 7-day credit window and at least 3 science accounts for a payout. Its `GENESIS_TIME` is set at
  launch. Its rehearsal network, `goosecoin-main-rehearsal`, has the same values with the public test
  keys and a short payout day and vault (below).

**Variants for tests.** The test vectors and the tests of both nodes also use variants of
goosecoin-3-test: the same `NET_ID` and the same `POW_ALGO`, with other values from the
table below, another `GENESIS_HEIGHT`, `GENESIS_TIME` or `VERSION_SCHEDULE`, or a first
state given as a state file (05 §6), which is then used as written, its oracle set
included. A variant states every value in full (with a state file all but `ORACLE_K` and
`ORACLE_KEYS`, which the file replaces) and must pass the constraints below. Its
`CHAIN_ID` (§2) differs from that of goosecoin-3-test unless only its `VERSION_SCHEDULE`
differs, which no hash covers (§3). So a test must not count on a signature failing
between two networks that differ in nothing else. This text defines version 1 only. A
variant's `VERSION_SCHEDULE` may still name later versions, to test the rule of 01 §9 on
`header.version`. Such a version changes nothing else: it knows what version 1 knows,
follows the rules of version 1, and has no one-time change to the state. Variants exist
only under this `NET_ID`, behind the developer option that goosecoin-3-test itself needs
(above); goosecoin-3 starts from the empty first state at height 0 (05 §5) and takes no state
file and no other `GENESIS_HEIGHT`.

| name | goosecoin-3 | goosecoin-3-test | goosecoin-main | meaning |
|---|---|---|---|---|
| `NET_ID` | `goosecoin-3` | `goosecoin-3-test` | `goosecoin-main` | network name, part of every hash tag |
| `GENESIS_HEIGHT` | 0 | 0 | 0 | height of the first block; goosecoin-3 starts with fresh balances at height 0 (g, 2026-12-02) |
| `COIN` | 100,000,000 | same | same | base units per GOOSE |
| `MAX_SUPPLY` | 1,000,000,000,000,000 | same | same | 10,000,000 GOOSE in base units (g, 2026-12-02) |
| `EMISSION_K` | 4,549,684 | same | same | reward = coins not yet mined `// EMISSION_K`: 2.1980 GOOSE in block 1 and a half-life of about 3 years with 30-second blocks (g, 2026-12-02) |
| `BLOCK_TIME` | 30 | same | same | seconds (g, 2026-12-02) |
| `RETARGET_WINDOW` | 60 | same | same | blocks averaged for the difficulty (30 minutes) |
| `DAY_BLOCKS` | 120 | same | 2,880 | blocks per payout "day" (the test chain's day is one hour; goosecoin-main's is one real day, g, 2026-12-05) |
| `WINDOW_DAYS` | 48 | same | 7 | science credit window, in payout days: 48 hours on goosecoin-3 and its test chain, so that one window always holds two of Kessler's daily files and a second science project fits (08a; g, 2026-12-02); 7 days on goosecoin-main (g, 2026-12-05; ISSUES O2) |
| `MIN_ACCOUNTS` | 1 | same | 3 | fewest science accounts for a payout to happen (goosecoin-main: g, 2026-12-07, lowered from the 25 of the plan) |
| `SPREAD_DAYS` | 24 | same | same | payout days with gains over which the first payout's pile is paid (08 §6.1; g, 2026-11-30) |
| `CAP_MILLI_PER_SEC` | 40,000 | same | same | most credit counted, in thousandths per second (40 credit per second) |
| `FLOOR_MILLI` | 1,000 | same | same | least credit gain that counts (1 credit) |
| `HOLD_BLOCKS` | 1,440 | same | same | vault hold, 12 hours, the same for everyone (g, 2026-12-04; was 1 day) |
| `VAULT_DRIP_BLOCKS` | 2,880 | same | same | vault drip, 24 more hours (g, 2026-12-04; was 3 days) |
| `MIN_FEE` | 1,000,000 | same | same | 0.01 GOOSE (g, 2026-12-02); a fee is split 40% goose pool, 30% dev wallet, 30% burned; with `DEV_SHARE` 0 (goosecoin-main) 70% goose pool, 30% burned (03 §3.1) |
| `MAX_TXS` | 80 | same | same | transactions per block |
| `MAX_SPLIT` | 1,024 | same | same | pool members paid per block (ISSUES L1) |
| `MAX_NEW_MEMBERS` | 16 | same | same | addresses among a block's members that are not yet in the state (02 §6.1, ISSUES N1) |
| `MAX_BODY_BYTES` | 524,288 | same | same | 512 KiB |
| `MAX_WEIGHT` | 1,000,000,000 | same | same | largest split weight |
| `SCI_TEAM` | 79 | same | same | the GOOSECOIN team at Kessler@Home; credit counts only while a user is on it (08 §2, §5) |
| `MAX_SNAP_ENTRIES` | 2,048 | same | same | users in one snapshot |
| `MAX_SNAP_CONFIRMS` | 2,048 | same | same | links, moves and keeps confirmed by one snapshot (08 §3.2) |
| `MAX_ORACLES` | 8 | same | same | the most keys an oracle set could have; every set has exactly 3 (01 §7.4), so this only has to be at least 3 |
| `ORACLE_DELAY_BLOCKS` | 20,160 | same | same | notice before a new oracle set signs, about 7 days |
| `REBIND_BLOCKS` | 20,160 | same | same | how long a science user's move to another address waits unless the address it pays now agreed, the least time between two such waits of one user, and the least time between two moves that address agreed to; about 7 days (08 §4.2, §5) |
| `SNAP_AGE_BLOCKS` | 240 | same | same | how long after its `base_height` a snapshot can be included, about 2 hours (08 §4.2) |
| `EPOCH_BLOCKS` | 4,096 | same | same | blocks per RandomX key, about 34 hours |
| `POW_ALGO` | 1 (RandomX) | 2 (`pow-test`) | 1 | 04 §1 |
| `START_TARGET` | `MAX // 60,000` | `MAX >> 11` | `MAX // 60,000` | target of the first block and of the two blocks after it (goosecoin-main: as goosecoin-3, g, 2026-12-05) |
| `POW_LIMIT` | `MAX >> 8` | `MAX >> 8` | `MAX >> 8` | easiest target allowed |
| `VERSION_SCHEDULE` | `[(GENESIS_HEIGHT, 1)]` | same | same | 01 §9 |
| `HEADER_FORMAT` | 1 | 1 (a variant may use 2) | 1 | the header layout and work check of the whole chain: 1 is the 194-byte header, 2 the 190-byte layout that stock XMRig mines with the Monero-style work check (01 §5, 04 §1; g, 2026-12-07). Only goosecoin-3-xmrig (below) and test variants use 2; goosecoin-main launches with 1 (g, 2026-12-07) |
| `ADMIN_PK` | set at launch: `admin_pk` of [launch-keys.json](launch-keys.json) | fixed test key | `admin_pk` of [launch-keys-mainnet.json](launch-keys-mainnet.json): one offline key (g, 2026-12-05; ISSUES A1) | admin public key, 1,312 bytes; its only power is the oracle set (01 §7.4), a temporary stopgap (g, 2026-12-02, 08 §3.3) |
| `DEV_ADDR` | set at launch: `dev_addr_hex` of [launch-keys.json](launch-keys.json) | fixed test address | `dev_addr_hex` of [launch-keys-mainnet.json](launch-keys-mainnet.json); gets no share (`DEV_SHARE` 0) | the dev wallet, 32 bytes: 1% of every block reward and 30% of every fee when `DEV_SHARE` is 1 (03 §3.1, §4.1; g, 2026-12-02) |
| `DEV_SHARE` | 1 | 1 (a variant may use 0) | 0 | whether the dev wallet takes its share: 1, 1% of every block reward and 30% of every fee; 0, none, so the reward is split 20% / 30% / 50% and a fee 70% goose pool, 30% burned (03 §3.1, §4.1; g, 2026-12-08: no dev fee on the main chain) |
| `ORACLE_K` | 2 | same | 2 under the current rules; open (ISSUES O1) | how many oracle keys must sign a snapshot; fixed in the rules at 2 (01 §7.4) |
| `ORACLE_KEYS` | set at launch: the 3 `oracle_keys` of [launch-keys.json](launch-keys.json) | 3 fixed test keys | the 3 `oracle_keys` of [launch-keys-mainnet.json](launch-keys-mainnet.json) under the current rules; open (ISSUES O1) | the launch oracle set, exactly 3 keys in ascending byte order (08 §2) |
| `GENESIS_TIME` | set at launch | 1,800,000,000 | set at launch | time of the first block |
| `ASERT_HALF_LIFE` | 0 | 0 | 3,600 | seconds; 0 means the 60-block average rule for every block; otherwise, after the anchor block (block 242), the ASERT rule with this half-life sets the target (04 §2; issue 29, g 2026-12-08). goosecoin-main-rehearsal has 3,600 too |
| `LAUNCH_SEED` | none (all zero; also on goosecoin-3-rehearsal and goosecoin-3-xmrig) | none (a variant may have one) | set at launch: the hash of a Bitcoin block named in advance, the 32 bytes in the order block explorers show them | 32 bytes nobody knew before launch day, hashed into `PARAMS_HASH` (§3) and so carried by the first block: no block of the chain can be mined before it is known (issue 28, g 2026-12-08). goosecoin-main-rehearsal has none |

`MAX = 2^256 - 1`. `START_TARGET` for goosecoin-3 assumes 2,000 hashes per second at launch (60,000 hashes for one block in 30 seconds).

**Derived values**, used in 03 and 05:

```
WINDOW_BLOCKS = DAY_BLOCKS * WINDOW_DAYS                         (5,760 on goosecoin-3)
CAP_MILLI     = CAP_MILLI_PER_SEC * BLOCK_TIME * WINDOW_BLOCKS   (6,912,000,000 on goosecoin-3)
```

The fixed fractions of the reward (one hundredth to the dev wallet first when `DEV_SHARE` is 1; then of the rest one fifth
to the miners and three tenths to the goose pool, 03 §4.1), of the fee (three tenths to the dev wallet when `DEV_SHARE` is 1,
three tenths burned, 03 §3.1) and of the science drip (one fifth base, four fifths by presence, 03 §4.3) are written into the
formulas and are not parameters.

`ORACLE_DELAY_BLOCKS`, `REBIND_BLOCKS` and `SNAP_AGE_BLOCKS` are counted
in blocks of real time, like the vault hold. They are not payout days. When `BLOCK_TIME` went from 60 to 30
seconds (g, 2026-12-02) every value counted in blocks was doubled, so that its real time stayed the same;
`EMISSION_K` was not, so the half-life went from about 6 years to about 3 (g's pick).

**Constraints.** A node MUST refuse to start with parameters that break any of these. They are
checked in the order written, and the derived values are worked out in 128 bits, so that a check
cannot itself overflow.

- Every number in the table except the two targets and the keys fits in 64 bits. That includes
  `POW_ALGO`, `GENESIS_TIME`, `GENESIS_HEIGHT` and every height in `VERSION_SCHEDULE`.
- `HOLD_BLOCKS`, `DAY_BLOCKS`, `WINDOW_DAYS`, `VAULT_DRIP_BLOCKS`, `EMISSION_K`,
  `RETARGET_WINDOW`, `EPOCH_BLOCKS`, `MIN_ACCOUNTS`, `FLOOR_MILLI`, `BLOCK_TIME`,
  `COIN`, `MAX_SUPPLY`, `SCI_TEAM`, `ORACLE_DELAY_BLOCKS`, `REBIND_BLOCKS`
  and `SNAP_AGE_BLOCKS` are at least 1, and `SPREAD_DAYS` is 1 to 254. (For example, a drip of
  0 blocks would divide by zero in 03 §4.8, and team 0 means "no team". `SPREAD_DAYS` 255 is the
  mark of a pile not yet filled, 08 §6.1.)
- Upper bounds, so that every width stated in this text holds (01 §1): `MAX_SUPPLY <= 2^56`;
  `DAY_BLOCKS <= 2^20`; `HOLD_BLOCKS`, `WINDOW_DAYS`, `VAULT_DRIP_BLOCKS`,
  `RETARGET_WINDOW`, `EPOCH_BLOCKS`, `MIN_ACCOUNTS`, `BLOCK_TIME`,
  `CAP_MILLI_PER_SEC`, `SCI_TEAM`, `ORACLE_DELAY_BLOCKS`, `REBIND_BLOCKS`,
  `SNAP_AGE_BLOCKS` and `GENESIS_HEIGHT` fit in 32 bits; `WINDOW_BLOCKS` fits in 32 bits; `CAP_MILLI <= 2^63 - 1`.
  Every value in the table is far inside these bounds.
- `1 <= START_TARGET <= POW_LIMIT <= MAX`.
- `FLOOR_MILLI <= CAP_MILLI`.
- `MAX_NEW_MEMBERS <= MAX_SPLIT`; `MAX_SPLIT`, `MAX_TXS`, `MAX_WEIGHT`,
  `MAX_SNAP_ENTRIES` and `MAX_SNAP_CONFIRMS` fit in 32 bits; `3 <= MAX_ORACLES <= 8`.
- `ORACLE_KEYS` holds exactly 3 keys of 1,312 bytes each, in strictly ascending byte order,
  and `ORACLE_K` is 2: every oracle set is 2 of 3 keys, on every network and from the first
  block (01 §7.4, g 2026-12-03). For a variant with a first state file the set in the file is
  the one checked (05 §5, 03 §5 item 14).
- `POW_ALGO` is 1 or 2.
- `HEADER_FORMAT` is 1 or 2. It is 1 on goosecoin-3, goosecoin-3-rehearsal, goosecoin-main and
  goosecoin-main-rehearsal and 2 on goosecoin-3-xmrig.
- `NET_ID` is not empty, every byte of it is between `0x21` and `0x7E`, and every hash tag
  (01 §2) is shorter than 256 bytes.
- `ADMIN_PK` is 1,312 bytes.
- `DEV_ADDR` is 32 bytes and is not a reserved address (01 §3).
- `DEV_SHARE` is 0 or 1. It is 1 on goosecoin-3, goosecoin-3-rehearsal and goosecoin-3-xmrig and 0 on
  goosecoin-main and goosecoin-main-rehearsal.
- `ASERT_HALF_LIFE` is 0 or from `BLOCK_TIME` to 2^32. It is 0 on goosecoin-3, goosecoin-3-rehearsal and
  goosecoin-3-xmrig and 3,600 on goosecoin-main and goosecoin-main-rehearsal.
- `LAUNCH_SEED` is 32 bytes. It is all zero (none) on goosecoin-3, goosecoin-3-rehearsal, goosecoin-3-xmrig and
  goosecoin-main-rehearsal, and not all zero on goosecoin-main.
- `VERSION_SCHEDULE` has the form of 01 §9 (its first pair is at `GENESIS_HEIGHT`), and every
  version in it fits in 16 bits.
- `REORG_LIMIT < EPOCH_BLOCKS` (07 §5). With `REORG_LIMIT` at 2,880 this is the stronger bound on
  `EPOCH_BLOCKS`: no value below 2,881 is accepted.

**Policy constants.** These are shared by both nodes but are not chain rules, so they are not
part of the parameter hash (§3). They are defined in 07 and listed here so that every number is
in one file.

| name | value | where |
|---|---|---|
| default port | 8470 on the goosecoin-3 networks, 8475 on goosecoin-main and goosecoin-main-rehearsal (g, 2026-12-07: the main chain has a port of its own) | goosenode `--listen`; in strict mode a host has at most a few peers on other ports |
| `FUTURE_LIMIT` | 120 seconds | 07 §1 |
| hold list | 64 blocks, none more than 2 hours ahead | 07 §1 |
| `REORG_LIMIT` | 2,880, counted in the work of the block at the fork (about one day) | 07 §2 |
| waiting sends | 5,000 in all, 16 MiB (16,777,216 bytes), 16 per sender, 24 hours | 07 §4 |
| waiting admin entries | 8, no expiry | 07 §4, §7 |
| waiting snapshot | the one with the latest export time that passes 08 §4; then the highest `base_height`; then the first seen. One more, later than the tip's time, is kept aside | 07 §4 |
| side branches | a bound of the node's own on what is kept off its chain; the weakest leaf goes first | 07 §2 |
| headers with an unknown parent | 8 per peer, 64 in all | 07 §5 |
| missing bodies | asked from 3 peers at a time, dropped after 24 hours | 07 §5 |
| RandomX data | epochs `e - 1`, `e`, `e + 1` of the tip | 07 §5 |

**Oracle constants.** Shared by the oracles and the wallets, not by the nodes, and not chain
rules either. They are defined in 08 §9 and §10.

| name | value | where |
|---|---|---|
| code length | 16 characters after `goose:` | 08 §9 |
| clock margin for an export time | 600 seconds | 08 §9 |
| an oracle looks for a new file | at least every 2 minutes | 08 §9 |
| wait for requests before building | 20 minutes after the `Last-Modified` time of `user.gz` | 08 §9 |
| grid of `base_height` | multiples of 120, at least 12 blocks below the tip, and not below the newest block with a snapshot that took effect | 08 §9 |
| a turn to propose | 5 minutes; turn `t` belongs to position `(export_time / 14400 + t) mod n`; the turns of an export are never counted again from 0; an oracle builds from one fixed set of records per turn; a signer keeps one set for each proposer and drops it after 5 minutes | 08 §9 |
| `REQUEST_LIFE_BLOCKS` | 40,320 blocks, about 14 days | 08 §10 |
| a record's `made` may be ahead of an oracle's tip by | 12 blocks; it is set aside until the tip gets there | 08 §10 |
| a wallet sends a waiting request again, and signs and sends a new keep record | every 5 minutes | 08 §10 |
| a wallet signs a new request | when the old one is 20,160 blocks old | 08 §10 |
| a sender, for an oracle's limits | one IPv4 address or one IPv6 `/48` | 08 §10 |

**Sizes.** A block with 80 first-time sends (305,684 bytes), 1,024 split members (36,868 bytes)
and the largest snapshot that can be valid (115,864 bytes: 2,048 confirms, 2,048 entries and
the 3 signatures of a full oracle set, 08 §3.2), plus the 5 bytes of the science section's version and snapshot count, comes to
458,421 bytes, about 448 KiB. A snapshot with `signers` = 0xFF still frames, at 127,964 bytes
(470,521 for that block), and is then refused with `E_SNAP_SIGNERS` (08 §4.2 d). Every valid admin
entry is an oracle set of exactly 6,367 bytes (01 §7.4), larger than a send; `MAX_BODY_BYTES` is
what bounds a block that carries many of them.
The smallest transaction that can be framed is an oracle set with no keys, 2,431 bytes (01 §8).

**Keys.**

- `ADMIN_PK` and the three `ORACLE_KEYS` for goosecoin-3 are g's, made on g's own machines. An
  oracle key is used for nothing else: it is not the admin key and not the key of any address
  (08 §9). `DEV_ADDR` is g's dev wallet, an ordinary address with a key of g's; it gets 1% of every
  block reward and 30% of every fee and nothing else (g, 2026-12-02, which takes back the "no dev fund"
  of 2026-12-01). On goosecoin-main (`DEV_SHARE` 0, g 2026-12-08) it gets neither. It has no other
  power: no rule reads it except those two payments. There is no
  treasury key.
- On goosecoin-3-test `ADMIN_PK` comes from the 32-byte wallet secret `00...01` (31 zero bytes,
  then `0x01`) by the derivation in 01 §4: `ADMIN_PK` is its public key. The three
  `ORACLE_KEYS` are the public keys of the secrets `00...02`, `00...03` and `00...04` (31 zero
  bytes, then the last byte), put in ascending byte order. These three public keys happen to be in ascending order already, so the test vectors
  (work package 1.3) also carry an oracle set whose keys are not, to catch a node that forgets
  to sort. `DEV_ADDR` is the address (01 §3) of the key of the secret of 24 zero bytes followed by the
  8 ASCII bytes `goosedev`; it is not a small number, so no test wallet made from a counter has it. All
  five secrets are public.
- Rehearsals of the launch run on their own network, `NET_ID = goosecoin-3-rehearsal`, with the
  goosecoin-3 values, the same public test keys, and a `GENESIS_TIME` chosen for each
  rehearsal. A rehearsal's time is part of the values a program has built in for
  goosecoin-3-rehearsal, not a start option, so a new time is a new program and the constants
  of §2 change with it. A rehearsal starts from the empty first state like goosecoin-3, unless it is given
  a `GENESIS_HEIGHT` and a state file to test loading one. A node MUST refuse to run `goosecoin-3` if
  any of the five public test keys above (the test `ADMIN_PK`, the dev key of the `goosedev` secret and the three
  test `ORACLE_KEYS`) or their addresses appears in any role: `ADMIN_PK` or any of `ORACLE_KEYS` is one of
  the five keys, or `DEV_ADDR` is the address of one of them. There is no option to override.
- A private test of the XMRig header (01 §5) runs on its own network, `NET_ID =
  goosecoin-3-xmrig` (g, 2026-12-07): the goosecoin-3 values with the public test keys, like a
  rehearsal, and `HEADER_FORMAT` 2, `GENESIS_TIME` 1,796,601,600 (2026-12-07 00:00:00 UTC),
  `GENESIS_HEIGHT` 0 and the empty first state. Its time is built in, as a rehearsal's is. It
  takes no state file and no start option that changes a value. goosecoin-3 and its test chain
  are not affected by it.
- **goosecoin-main** (g, 2026-12-05 and 2026-12-07): `ADMIN_PK`, `DEV_ADDR` and the three
  `ORACLE_KEYS` are those of [launch-keys-mainnet.json](launch-keys-mainnet.json), made by g on his
  own devices; the admin key is kept offline. A node MUST refuse to run `goosecoin-main` if any of the
  five public test keys above or their addresses appears in any role, and likewise if any launch key
  of goosecoin-3 (its `ADMIN_PK` and three `ORACLE_KEYS`, their addresses, or its `DEV_ADDR`) does, so
  that no key of the test chain is used again on the main chain. There is no option to override.
  goosecoin-main starts from the empty first state at height 0 (05 §5, 09), takes no state file and no
  start option that changes a value, and its `DAY_BLOCKS`, `WINDOW_DAYS`, `MIN_ACCOUNTS` and `DEV_SHARE`
  are fixed at 2,880, 7, 3 and 0 (no dev fee on the main chain, g 2026-12-08; its `DEV_ADDR` is kept in
  the values and gets no share). Its `GENESIS_TIME` is set at launch; until it is built in, a program refuses to
  start goosecoin-main.
- Rehearsals of the main chain run on `NET_ID = goosecoin-main-rehearsal`: the goosecoin-main values
  with the public test keys, except a short payout day and vault so that one rehearsal sees a payout day
  and a vault hold and drip in about 3 hours (g, 2026-12-08): `DAY_BLOCKS` 240 (2 hours), `HOLD_BLOCKS` 120
  (1 hour) and `VAULT_DRIP_BLOCKS` 240 (2 hours), goosecoin-main's at 1/12 the length. goosecoin-main keeps
  2,880, 1,440 and 2,880. Then `GENESIS_HEIGHT` 0, the empty first state and a built-in `GENESIS_TIME`
  of 1,800,000,000. So that the exact build of a release can rehearse at any time, it may be started
  with its own `GENESIS_TIME` (goosenode `--genesis-time`), and with no other change: no test parameter
  and no state file.
- Wallets warn before sending to the address of the public test key (secret `00...01`), on
  every network.

## 2. The first block

The first block is not mined and has no body. It is a header in the network's format (01 §5),
194 bytes in format 1 and 190 in format 2:

| field | value |
|---|---|
| `version` | 1 |
| `height` | `GENESIS_HEIGHT` |
| `prev` | 32 zero bytes |
| `time` | `GENESIS_TIME` |
| `target` | `START_TARGET` |
| `miner` | `BURN` (32 zero bytes) |
| `body_root` | `PARAMS_HASH` (§3) |
| `state_root` | root of `GENESIS_STATE` (05 §5) |
| `extranonce` | 0 |
| `nonce` | 0 |

```
CHAIN_ID = block_id of the first block = H("block", those header bytes)
```

- It pays no reward. The first reward is in the block after it, at height
  `GENESIS_HEIGHT + 1`.
- `GENESIS_TIME` only has to be earlier than that block's time. It does not enter the
  difficulty (04 §2).
- `CHAIN_ID` is part of every signed message (01 §4). Two chains with different parameters,
  keys, start times, start heights or first states have different `CHAIN_ID`s even under the
  same `NET_ID`. Through `state_root` it commits to the first state and to the launch oracle
  keys (05 §5).
- goosecoin-3 has nothing to do with goosecoin-2's chain: it starts at height 0 with fresh
  balances and takes over no id, time, difficulty or balance of goosecoin-2.
- **Every program has the `CHAIN_ID` of each network it supports built in as a constant.** At
  start it rebuilds the first block from its own parameters and refuses to run if the id differs.
  A node with one wrong parameter, other than `VERSION_SCHEDULE` (which is in none of the three
  constants), therefore stops at once. The constants are published in this file: for
  goosecoin-3-test and goosecoin-3-rehearsal below, for goosecoin-3 when g sets the launch keys
  and time, and for goosecoin-main when g sets its first time. Until then a program refuses to start
  that network. Today goosenode runs this check
  and refuses; the wallet's own node ("Run my own node") does not run it yet, which is a planned
  follow-up.
- A value changed on purpose at start: goosecoin-3-test may be started with its own
  `GENESIS_TIME` and with test parameters (goosenode `--genesis-time`, `--test-param`);
  goosecoin-3-test and goosecoin-3-rehearsal may start from a first state in a file
  (`--first-state`); goosecoin-main-rehearsal may be started with its own `GENESIS_TIME` and
  nothing else; goosecoin-3 and goosecoin-main take none of them. The program then still rebuilds the first block from its built-in values and
  refuses to run if any of the three constants differs, and it compares the constants the change
  does not touch: a `GENESIS_TIME` touches only `CHAIN_ID` (which must then be the id of the
  built-in values with that time), a test parameter `PARAMS_HASH` and `CHAIN_ID`, a first state
  the root, `GENESIS_HEIGHT` and `CHAIN_ID`. `GENESIS_TIME` and `GENESIS_HEIGHT` must be the
  built-in ones unless the change sets them.
- Two nodes compare `CHAIN_ID` when they first connect and refuse each other if it differs.

The constants of goosecoin-3-test, for the values in the table of §1 as it stands. A change
to any of those values other than `VERSION_SCHEDULE` changes `CHAIN_ID`. A change to a
hashed value (§3) also changes `PARAMS_HASH`, and a change to `ORACLE_K` or `ORACLE_KEYS`
also changes the root. A test of the rules library compares all three with this file:

| constant | value |
|---|---|
| `PARAMS_HASH` | `8e637d1a305871ee886ec4ccc7e210d81e8b4ab9a31a318b8b126e1ea1006a4b` |
| root of the first state | `c19224b413fce6474237f0339733d4722361a4aa96bb5f204cbfeca2e8c5ea59` |
| `CHAIN_ID` | `7d272681a63705b1763e437010fb3d9c351d1689f5e3af48a7fca60927110bf6` |

The constants of goosecoin-3-rehearsal, for the values a program has built in for it: those of
§1 with the public test keys, `GENESIS_TIME` 1,800,000,000, `GENESIS_HEIGHT` 0 and the empty
first state. A rehearsal with another `GENESIS_TIME` has it built in (§1) and these constants
change with it; a rehearsal started from a state file keeps `PARAMS_HASH` and has its own root
and `CHAIN_ID`:

| constant | value |
|---|---|
| `PARAMS_HASH` | `9abd55d36edb06df137042201bb0d296243a307029abe33aed20e35b57e1c498` |
| root of the first state | `08502cd14bd95f6a7b1ccc76d7e18bc7a7a9f62f3e8b09d7eb86164141af402b` |
| `CHAIN_ID` | `ec6848b87248d236d1925837850fc9305dfcf9175134bfdf7544a01a86946370` |

The constants of goosecoin-3-xmrig, for the values a program has built in for it: those of §1
with the public test keys, `HEADER_FORMAT` 2, `GENESIS_TIME` 1,796,601,600 (2026-12-07 00:00:00 UTC),
`GENESIS_HEIGHT` 0 and the empty first state. The first block is the 190 header bytes of format 2
(01 §5). A program has them built in and refuses to start this network if it rebuilds others
(issue 159):

| constant | value |
|---|---|
| `PARAMS_HASH` | `d113c8b3d51c6999cf19579e3183908c6a374834809423161194ed45cf920a6a` |
| root of the first state | `5dd0dbe4bb484a24d4ff68918b20a96d95e0b291fb34c171125e06e88eaa44ee` |
| `CHAIN_ID` | `d4e6a5f27a4e5735488a4516ec998b0c8d1aae3eee75f3c08eea83a69bc59149` |

The constants of goosecoin-main-rehearsal, for the values a program has built in for it: those of the
goosecoin-main column of §1 with the public test keys, `DAY_BLOCKS` 240, `HOLD_BLOCKS` 120, `VAULT_DRIP_BLOCKS`
240, `GENESIS_TIME` 1,800,000,000, `GENESIS_HEIGHT` 0
and the empty first state. A rehearsal started with its own `GENESIS_TIME` keeps `PARAMS_HASH` and the
root and has its own `CHAIN_ID`, which must be the id of these values with that time:

| constant | value |
|---|---|
| `PARAMS_HASH` | `449587f277dde39a2b6fc38d20321c7e340eccc345cd6e0f00faf49bda5e9c33` |
| root of the first state | `2038cbdfacfa9f315b459ddac7e4f3a68e35018668bde344023f8458543f72fe` |
| `CHAIN_ID` | `ffa5e089fd9ed2f3818943fc48015f22c2d789f9b7c879b13584417104e3dc2e` |

<!-- main launch pin: node/tools/pin_launch.py --net goosecoin-main writes goosecoin-main's constants here -->
The constants of goosecoin-main, for its launch values: those of §1 with the launch keys of
[launch-keys-mainnet.json](launch-keys-mainnet.json), `GENESIS_TIME` 1,796,864,400 (2026-12-10 01:00:00 UTC), `LAUNCH_SEED` `0000000000000000000081ac7ea68ccb121deb5c39e1c4e0f96d815859205fa6` (the hash of Bitcoin block 979,472),
`GENESIS_HEIGHT` 0 and
the empty first state:

| constant | value |
|---|---|
| `PARAMS_HASH` | `7918881afc6d10e28c56131d7796f847eb2866f916744f780f36e8b49447d464` |
| root of the first state | `0a9cee557b125556a80f16bcc849a3454866e6068fe1006a7ed8c6736255d583` |
| `CHAIN_ID` | `d573647720d59a061d9f9df3838f85980bce5f563dc4509a3df0f4a0d9afe810` |
<!-- end main launch pin -->

<!-- launch pin: node/tools/pin_launch.py --net goosecoin-3 writes goosecoin-3's constants here -->
The constants of goosecoin-3, for its launch values: those of §1 with the launch keys of
[launch-keys.json](launch-keys.json), `GENESIS_TIME` 1,796,376,600 (2026-12-04 09:30:00 UTC), `GENESIS_HEIGHT` 0 and
the empty first state:

| constant | value |
|---|---|
| `PARAMS_HASH` | `013123dd9af7bc87f4012b9d28745cbda43df72f88e385284374911a5add082e` |
| root of the first state | `2f5007113f92d627d47dca9c6d8384ee164b4977d3982b708cde80849088c4fa` |
| `CHAIN_ID` | `39f574a79020d4b7f4c5fab7db63bd7a1bf82143bdbf12b771383b631d1c4482` |
<!-- end launch pin -->

## 3. Parameter hash

```
PARAMS_HASH = H("params",
       u64 of each of, in this order:
           COIN, MAX_SUPPLY, EMISSION_K, BLOCK_TIME, RETARGET_WINDOW, DAY_BLOCKS, WINDOW_DAYS,
           MIN_ACCOUNTS, CAP_MILLI_PER_SEC, FLOOR_MILLI, HOLD_BLOCKS, VAULT_DRIP_BLOCKS,
           MIN_FEE, MAX_TXS, MAX_SPLIT, MAX_NEW_MEMBERS, MAX_BODY_BYTES,
           MAX_WEIGHT, EPOCH_BLOCKS, SCI_TEAM, MAX_SNAP_ENTRIES, MAX_SNAP_CONFIRMS,
           MAX_ORACLES, ORACLE_DELAY_BLOCKS, REBIND_BLOCKS, SNAP_AGE_BLOCKS, SPREAD_DAYS
    || u8(POW_ALGO)
    || START_TARGET  (32 bytes, big-endian)
    || POW_LIMIT     (32 bytes, big-endian)
    || H("admin-key", ADMIN_PK)
    || DEV_ADDR      (32 bytes)
    || u8(HEADER_FORMAT), only when HEADER_FORMAT is not 1
    || u8(DEV_SHARE), only when DEV_SHARE is not 1
    || LAUNCH_SEED   (32 bytes), only when it is not all zero
    || "asert" || u64(ASERT_HALF_LIFE), only when ASERT_HALF_LIFE is not 0 )
```

`HEADER_FORMAT` is appended only when it is 2, so the hash of every format-1 network is the one it
had before the parameter existed (g, 2026-12-07). In a hash that also carries the `SCI_PROJECTS` rows (08a §2),
the `HEADER_FORMAT` byte comes before them, and the rows stay at the very end. `DEV_SHARE` is appended
the same way, only when it is 0 (g, 2026-12-08), after the `HEADER_FORMAT` byte and before any rows, so
no goosecoin-3 network's hash changes. `LAUNCH_SEED` is appended the same way, only when it is not all zero
(issue 28, g 2026-12-08), after the `DEV_SHARE` byte and before any rows, so no network without one changes.
Because `PARAMS_HASH` is a field of the first block, the seed is in `CHAIN_ID` and in every block after it:
on goosecoin-main, whose seed is the hash of a Bitcoin block named in advance, no block can be mined before
that Bitcoin block exists (anyone who has the hash and the program before the others has only that head start). Nodes do not ask Bitcoin: the value is built in with the launch pin, and anyone can
check it against the public Bitcoin chain and rebuild `CHAIN_ID` with `node/tools/pin_launch.py`.
`ASERT_HALF_LIFE` is appended the same way, only when it is not 0 (issue 29, g 2026-12-08), after `LAUNCH_SEED`
and before any rows, with the 5 bytes `asert` in front so that it cannot be read as part of a seed.

These are the launch values, 27 numbers and five further items (`MAX_BLACKLIST` and `MAX_NOTE` went with the blacklist, and `DEV_ADDR` came, on 2026-12-02), the two optional bytes `HEADER_FORMAT` and `DEV_SHARE`, the optional 32 bytes of `LAUNCH_SEED` and the optional 13 bytes of `ASERT_HALF_LIFE` above. `GENESIS_HEIGHT` and
`GENESIS_TIME` are not in this hash because the first block carries them in its own fields, and
the launch oracle set is not in it because the first block's `state_root` commits to it (05 §5).
`VERSION_SCHEDULE` is deliberately not part of the hash: later
versions are added to it without changing the first block, `CHAIN_ID`, or any signature (01 §9).
A rule change after launch carries its own parameters in the release that schedules it.
