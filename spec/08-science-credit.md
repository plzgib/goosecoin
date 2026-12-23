# 08. Verified science credit

**Status: revision 3 of the draft. Written after g approved the science credit plan on
2026-11-30, and changed on g's further decisions of that day: sign-ups go to the oracles and
not on the chain, a credit total may go down, and moving an account takes 7 days unless the
current wallet agrees (06:56 UTC, ISSUES O6, O3, O8); a 12-hour window on the test chain
(07:07 UTC, ISSUES O2), made 48 hours on 2026-12-02 (ISSUES O2). Review 3 read the text before those changes. Review 3b read the
changed parts (sections 2 to 5, 7, 9 and 10) at f063291: two advisors, 20 findings, all
worked in (REVIEW-LOG). The fixes changed three rules of this file (one wait per user in
`REBIND_BLOCKS` blocks, no link to a barred address (the bar went with the blacklist on 2026-12-02), one rise counts for at most one window's
cap) and most of §9 and §10. The same two advisors then checked the fixes at 17d2490: 17 of
the 20 findings are closed and 3 partly, the three chain rules hold, and they found 12 new
points, all in §9 and §10 (REVIEW-LOG, "Review 3b, check of the fixes"). Those are worked in
here. Both advisors then checked those last fixes at d49376e. They hold. That second check
brought one more serious point, a stream of requests that could keep the oracles from ever
agreeing (P3b-1), and twelve smaller ones; all are worked in, and the fix for P3b-1 worked
in the advisor's model. One advisor then read the wording of that fix at ac54815: nothing
serious, five points of wording (F3b-1 to 5), worked in. While doing so the lead found that
a signer's fixed set could be kept alive and gave it a life of 5 minutes (L3d-1). The attack
advisor then attacked that at 08e9ae6: the limit was needed and is enough, and its three
smaller points (Q3b-2 to 4) are worked in.**

This file holds everything about science credit: what is stored, the bytes of the records, the
checks, what the records do to the state, and how a payout day reads it. Files 01, 02, 03, 05 and
06 point here and keep the order of checks and steps.

## 1. In plain words

On goosecoin-2 the finder of a block writes down each member's science credit. Nobody can check
those numbers, and they decide where 90% of every block goes. On goosecoin-3 the numbers come
from the science project's own public statistics file instead.

- **Link.** A wallet asks to have its address linked to one Kessler@Home user ID. The owner
  proves the account is theirs by putting a short code, made from the address, into the Kessler
  user name. The signed request goes to the fetchers, not on the chain (§10).
- **Snapshot.** A small set of fetchers ("oracles", three at launch, all run by g) download
  Kessler's public statistics file. When at least two of them agree, they sign a compact copy:
  for each linked user ID its total credit and its team. The snapshot also names the links
  whose code the oracles have seen. Snapshots are the only science record in a block.
- **Nodes check signatures, never the web.** A node checks that enough oracle keys signed and
  that time moves forward. It then stores the totals. A total may go down, because Kessler
  takes credit back when a result turns out to be invalid. A lower total is a new starting
  point. It never takes away credit that has already counted.
- **Moving an account.** A user ID that is already linked moves to another address at once if
  the wallet it pays now signs the request as well. Without that signature the move waits
  7 days, and in that time the wallet it pays now can cancel it. Such a wait can start once
  in 7 days for one account.
- **Booking.** As on goosecoin-2, credit turns into pay only through blocks the owner helps to
  mine. Each time a user's address is a member of a block, the chain books the credit that
  user has earned so far while on the GOOSECOIN team. Someone whose miner is off for a while
  loses nothing up to the cap of one window: the credit is booked when they next help mine a
  block, and what one window holds above the cap is cut (§6). (g decided on 2026-11-30 that
  science pay keeps needing mining, with no minimum amount and no scaling, and that credit is
  booked in every block the address helps to mine, ISSUES O5.)
- **Payouts** use the rise of each user ID's booked credit over the window, exactly as before:
  capped, with a floor, split by whole numbers. The coins go to the address the user ID is
  linked to on the payout day.

What this does not do: Kessler does not sign its file, so "verified" means "two of g's three
fetchers agree on what Kessler published". Two oracle keys together can write any total and
link any account to any address. The fetchers can be caught, because every file and every
request they signed for is published, but the rules cannot stop them (ISSUES O1).

## 2. What is stored

This state is not per address. It is fingerprinted through `ext_root` (§7, 05 §4).

| name | content | at the start |
|---|---|---|
| `oracles` | `k`, which is 2, and a list of 3 public keys, in ascending byte order (01 §7.4) | set at launch (06 §1) |
| `next_oracles` | nothing, or a waiting set that is also 2 of 3 (`k`, which is 2, and 3 keys in ascending byte order, 03 §5 item 14) and a height `start` | nothing |
| `last_export` | u64, the export time of the last snapshot accepted | 0 |
| `pile` | `days` u8, `pool` u64, `vault` u64: what the goose pool and the science vault held on the first payout day with gains, paid out over `SPREAD_DAYS` payout days (§6.1) | `days` 255, `pool` 0, `vault` 0 |
| `users` | for each user ID whose link has ever been confirmed: `addr`, `since`, `move_to`, `move_at`, `milli`, `team`, `at`, `elig` and `booked` | empty |

For a user:

- `addr` is the address it pays, and `since` is the height at which that link became active.
- `move_to` is the address of a **waiting move**: where the user is to be moved to. With no
  waiting move it is 32 zero bytes. (32 zero bytes are `BURN`, which can never be a link.)
- `move_at` is 0 until a wait has been started for the user. From then on it is the height at
  which the last wait started plus `REBIND_BLOCKS`, and nothing sets it back, not even a move
  that is completed or dropped. It is the first height at which a waiting move can be
  completed, and for every user the first height at which another wait can start.
- `milli` (u64) and `team` (u32) are its total credit in thousandths and its team as of the
  last snapshot that listed it, and `at` (u64) is the height of that snapshot. All three are 0
  until a snapshot has listed the user.
- `elig` (u64) is the credit that counts: the sum of every rise of `milli` between two snapshots
  in a row that both showed the user on team `SCI_TEAM`, each rise counted for at most `CAP_MILLI`
  (§5, §6). A fall of `milli` adds nothing and takes nothing away, so `elig` never goes down and
  can be larger than `milli`. Credit earned before the link, or between two snapshots of which
  either shows the user off the team, is never in it. The chain sees a user's team only at each
  export: someone who leaves the team and comes back between two exports counts as having stayed.
- `booked` is a list of `(height u64, elig u64)` in ascending height: the value of `elig` written
  down in blocks that the user's address helped to mine. Payouts read only this list.

- A user ID pays **one** address, and an address is paid by **at most one** user ID.
- `oracles(h)`, the set that signs snapshots in a block of height `h`: `next_oracles` if there
  is one and its `start <= h`, otherwise `oracles`.

## 3. Bytes

The science section of the body (01 §6.2):

```
sci_version u8        MUST be 1 in header version 1 (01 §9)
snapshots:  count u32   MUST be <= 1
            count x snapshot (§3.2)
```

### 3.1 Not used

Earlier drafts had a second record here, the bind: a sign-up signed by the wallet and put in a
block. Sign-ups are no longer block records (ISSUES O6). The wallet's request and what the
oracles do with it are in §10.

### 3.2 Snapshot

| size | field | type | rule |
|---:|---|---|---|
| 1 | `ver` | u8 | 1 |
| 1 | `kind` | u8 | 1 (signed by oracles). 0 (self-reported) and 2 (proof of the web session) are reserved |
| 1 | `project` | u8 | 1 (Kessler@Home); other values are reserved |
| 8 | `export_time` | u64 | the time Kessler made the file, from Kessler's own `tables.xml` |
| 8 | `base_height` | u64 | the height of the block whose state the oracles built this snapshot on (§9) |
| 32 | `file_hash` | bytes[32] | plain SHA3-256 of the statistics file after decompression (§9); for auditors, not checked by nodes |
| 4 | `confirm_count` | u32 | at most `MAX_SNAP_CONFIRMS` |
| 37 x count | `confirms` | `{ user_id u32, addr bytes[32], how u8 }` | strictly ascending by `user_id`; `user_id` at least 1; `how` is 0, 1 or 2 |
| 4 | `entry_count` | u32 | at most `MAX_SNAP_ENTRIES` |
| 16 x count | `entries` | `{ user_id u32, milli u64, team u32 }` | strictly ascending by `user_id`; `milli` at most `2^63 - 1` |
| 1 | `signers` | u8 | bit `i` set means the key at position `i` of the oracle list signed |
| 2420 each | `sigs` | bytes[2420] | one per set bit of `signers`, lowest bit first |

```
core = every byte before signers
each signature MUST satisfy Verify(oracle key at that position, CHAIN_ID || core, CTX_SNAP, sig)
```

A confirm says what the oracles have seen for one user ID. Its `how` byte:

| `how` | name | meaning |
|---:|---|---|
| 0 | asked | the Kessler name holds the code of `addr`, and the key of `addr` signed a request |
| 1 | agreed | as 0, and the address the user pays now signed the request too |
| 2 | keep | the address the user pays now, which is `addr`, signed that a waiting move is to be dropped |

With no confirms, no entries and no signer a snapshot is 60 bytes; with 2,048 confirms, 2,048
entries and the 3 signatures of a full oracle set it is 115,864 bytes, the largest snapshot that can
be valid. One with `signers` = 0xFF still frames, at 127,964 bytes, and is then refused with
`E_SNAP_SIGNERS` (§4.2 d).

### 3.3 Oracle set (admin entry, transaction type 0x04)

Its bytes are in 01 §7.4. It is signed with the admin key and counts the admin nonce (02 §6.7).
It is the admin key's only entry: the blacklist of earlier drafts was removed on 2026-12-02, and the
admin key keeps one power, choosing the oracle keys with `ORACLE_DELAY_BLOCKS` blocks of notice
(g's pick on 2026-12-02, over locking the set at launch).

The admin key chooses the three keys, not how many there are or how many must sign. Every oracle
set is 2 of 3, from the first block (g, 2026-12-03): an entry with a `k` other than 2 or a
`count` other than 3 breaks a content rule (01 §7.4, §8 rule 7) and its block is invalid
(`E_CANON`), so the admin key cannot install a set that one key alone can sign for, nor one that
needs all three.

This power is a temporary stopgap. g, 2026-12-02: "i do not want admin privs on a block chain ...
i do not want to interfere with the decentralized no control aspect of the chain aside from making
wallet updates", then "ok i will do the admin for the fetcher keys until we figure out a better
solution". So the admin key has no other entry and no other power: it cannot move, hold, bar or
take back coins, and it cannot replace itself (the admin key swap drafted on 2026-12-02, type 0x05,
was removed the same day). A stolen or lost admin key is replaced only by a rule change at a block
height (01 §9). When a better way to replace oracle keys is agreed, this entry is removed the same
way.

## 4. Checks

### 4.1 Without the state (02 §5.7)

For the snapshot, if there is one:

| # | check | code |
|---|---|---|
| a | the `addr` of every confirm is not reserved (01 §3) | `E_SNAP_ADDR` |
| b | not used (it checked the key of a bind) | |

`ver`, `kind`, `project`, the counts, the orders, a confirm's `user_id >= 1` and `how <= 2`, and
an entry's largest `milli` are content rules of 01 §8 (`E_CANON`). Under `sci_version` 1 a
snapshot has the layout of §3.2 whatever its `ver` byte says, so a wrong `ver` is a content
failure too, not a framing failure. An entry's `user_id` has no content rule: an entry for
user 0 fails check f of §4.2 (`E_SNAP_USER`), because no user has ID 0.

### 4.2 Against the state (02 §6.8)

All of these read `S`, the state after the parent. The confirms and entries of one snapshot do
not see each other.

| # | check | code |
|---|---|---|
| a, b | not used (they checked binds) | |
| c | `export_time > S.last_export`; `export_time <= header.time`; `base_height < h` and `h - base_height <= SNAP_AGE_BLOCKS` | `E_SNAP_TIME` |
| d | no bit of `signers` is set at or above the number of keys in `oracles(h)`, and the number of bits set is at least the `k` of `oracles(h)` | `E_SNAP_SIGNERS` |
| e | every confirm passes the rules below, and no two confirms name the same `addr` | `E_SNAP_CONFIRM` |
| f | every entry's `user_id` is a user in `S` or is confirmed by this snapshot | `E_SNAP_USER` |
| g | not used (it refused a total that went down, ISSUES O3) | |
| h | every signature verifies with the key at its position in `oracles(h)` (§3.2) | `E_SNAP_SIG` |

Check e, for a confirm `(u, a, how)`:

```
if how is 0 or 1:
    a MUST NOT be the address of any user in S              (so not the user's own either)
if u is not a user in S:
    how MUST be 0
else, with U = S.users[u]:
    if how is 0 or 1:
        if how is 1:  h - U.since >= REBIND_BLOCKS MUST hold
        if how is 0:  h >= U.move_at MUST hold
    if how is 2:
        a MUST equal U.addr
        U MUST have a waiting move                          (U.move_to is not 32 zero bytes)
```

The one test `h >= U.move_at` does two jobs. For the address that the waiting move names it
is the end of the wait. For any other address it says that a new wait cannot start, and a
waiting move cannot be replaced, until `REBIND_BLOCKS` blocks after the last wait started,
whether that wait was completed, dropped by a keep, or is still there. In any
`REBIND_BLOCKS` blocks in a row one user ID can therefore start at most one wait and make at
most one agreed move, and it causes at most four confirms: a keep for a wait that started
earlier, an agreed move, a new wait, and a keep for that one. Over a long time that is three
for every `REBIND_BLOCKS` blocks. Without this, a linked account could ask for a new
address at every export, and about 2,048 of them filled every snapshot (review 3b, A3b-1).

A snapshot is all or nothing: one bad confirm or entry makes the block invalid. The oracles sign
against the state after block `base_height`, and a snapshot can be included for
`SNAP_AGE_BLOCKS` blocks after that. In that time two things can change what checks e and f
read: another snapshot, and a reorganisation that replaces the block at
`base_height` or one before it. A third changes what checks d and h read: a new oracle set
that comes into force (§5, C6), because the bits of `signers` are positions in the set of
the block that includes the snapshot. A snapshot that has stopped passing is not repaired.
The oracles build a new one as soon as there is a `base_height` for it (§9).
Nodes do not check that `base_height` is the height the oracles really used; the field bounds
how long a signed snapshot can be held back, and it tells auditors which state to compare with.

No node sees the request behind a confirm. That the key of `addr` signed, that the code is in
the Kessler name, and for `how` 1 and 2 that the current address signed, is the oracles' word,
like the totals (§9 says what they publish so that anyone can check it afterwards).

## 5. What the records do (03 steps C6, C7 and D)

**C6. A waiting oracle set falls due.** If `next_oracles` exists and its `start <= h`:
`oracles = next_oracles` without its `start`, and `next_oracles` becomes nothing.

**C7. Science records.** First the snapshot, then the bookings:

```
if the block has a snapshot:
    for each confirm (u, a, how):
        if u is not a user yet:
            users[u] = { addr = a, since = h, move_to = 32 zero bytes, move_at = 0,
                         milli = 0, team = 0, at = 0, elig = 0, booked = [ (h, 0) ] }
        else if how is 1, or how is 0 and users[u].move_to == a:          (the move happens)
            users[u].addr = a;  users[u].since = h
            users[u].move_to = 32 zero bytes                              (move_at stays)
        else if how is 0:                                                 (a wait starts)
            users[u].move_to = a;  users[u].move_at = h + REBIND_BLOCKS
        else:                                                             (how is 2: keep)
            users[u].move_to = 32 zero bytes                              (move_at stays)
    for each entry (u, milli, team):
        if users[u].team == SCI_TEAM and team == SCI_TEAM and milli > users[u].milli:
            rise = min(milli - users[u].milli, CAP_MILLI)                 (CAP_MILLI: §6)
            users[u].elig = min(users[u].elig + rise, 2^64 - 1)
                                                  (the sum is worked out in at least 65 bits)
        users[u].milli = milli;  users[u].team = team;  users[u].at = h
    last_export = export_time

for each member a of this block (03 §4.1) that is the address of a user u
        after the confirms above have been applied (not as it was in S):
    if users[u].elig > the elig of the latest entry of users[u].booked:
        append (h, users[u].elig) to users[u].booked
```

- A snapshot only updates what the chain knows about an account. Nothing is paid for credit
  until it is booked.
- A rise counts only if the snapshot before it and this one both show the user on the team.
  The first snapshot that shows a user on the team is therefore a starting point, as a first
  credit report was on goosecoin-2.
- **A total may go down.** The lower total is stored and is the starting point for the next
  rise. Nothing is taken from `elig`. Credit that Kessler takes away and later gives back
  therefore counts twice; that is the price of being able to correct a wrong total
  (ISSUES O3).
- **One rise counts for at most `CAP_MILLI`,** the most that one window can pay. This changes
  no payout. A gain is the difference of two bookings, cut at `CAP_MILLI` (§6). If no rise
  between the two bookings is above `CAP_MILLI`, the difference is the same with and without
  this rule; if one is, the difference is at least `CAP_MILLI` either way. What the rule
  changes is how far a wrong total can push `elig`. Without the cut, three wrong totals near
  the top of the range brought `elig` to `2^64 - 1`, and that account could never be booked
  again (review 3b, A3b-7). With it, that would take more than 10 billion snapshots on the
  test chain, and about 760 million with the cap planned for mainnet.
- The sum still cannot pass `2^64 - 1`; it stops there. Like the `total` of §6, which is 128
  bits wide, this sum needs more than 64 bits: it is formed first and cut afterwards. A
  program that adds in 64 bits and lets the sum wrap around gets a different `elig`.
- **Moving.** A first link is made at once. A move of a user that already has a link happens
  at once with `how` 1, and that is allowed once in `REBIND_BLOCKS` blocks. With `how` 0 it
  takes two confirms: the first writes the waiting move, the second, `REBIND_BLOCKS` blocks
  later or more, completes it. A `how` 2 confirm drops a waiting move. A `how` 0 confirm for
  another address starts a new wait, and replaces a waiting move that was not completed, but
  only once `REBIND_BLOCKS` blocks have passed since the last wait started (§4.2). A user's
  totals, `elig` and bookings stay with the user ID through a move; coins already paid stay
  where they went.
- The members of a block are its split entries, or its miner if the split is empty, the same
  addresses that are paid by the block and get presence (03 §4.1, §4.5). A miner that is not in
  its own split is not booked. (On goosecoin-2 it is; ISSUES O5.)
- The bookings read the science state as this block's snapshot left it: the address each user
  pays after the confirms, and its `elig` after the entries. A user that this snapshot moved
  from one address to another is booked only if the new address is a member of the block.
- A user's first booking is made at 0 when its link is first confirmed. Everything that counts
  after that is paid once it is booked, however long that takes, up to the cap per window (§6).
  What one window holds above the cap is cut and is not paid later.

**D. Oracle set entries** (03 §4.10; the admin nonce was already counted in step B, 03 §3.5):

```
for each oracle set entry (k, keys) of this block, in body order:
    next_oracles = { k, keys, start = h + ORACLE_DELAY_BLOCKS }
```

A later entry replaces an earlier one that has not fallen due, and the wait starts again. The
set in force never changes in less than `ORACLE_DELAY_BLOCKS` blocks, so everyone sees a change
coming.

## 6. Gains on a payout day (03 §2.3)

```
WINDOW_BLOCKS = DAY_BLOCKS * WINDOW_DAYS
CAP_MILLI     = CAP_MILLI_PER_SEC * BLOCK_TIME * WINDOW_BLOCKS
tip           = h - 1
boundary      = tip - WINDOW_BLOCKS            (0 if tip < WINDOW_BLOCKS)

for each user u in S:
    a = users[u].addr
    now  = elig of its latest booking
    then = elig of its latest booking with height <= boundary, if it has one;
           otherwise elig of the earliest booking it still holds
    g = min(now - then, CAP_MILLI)
    if g >= FLOOR_MILLI:  gain[a] = g

if the number of gains < MIN_ACCOUNTS:  there are no gains today
total = sum of all gain[a]                     (128 bits)
```

- This is the rule of goosecoin-2 with bookings in the place of credit reports. The cap is
  applied first, then the floor, as before.
- On goosecoin-3 and its test chain the window is 48 payout days, which is 48 hours (5,760
  blocks), so that one window always holds two of Kessler's daily files and a second science
  project fits (08a); goosecoin-2 has 7. The mainnet plan keeps 7 days (06 §1, ISSUES O2).
- The gain belongs to the address the user ID pays **in `S`**, on the payout day. A waiting
  move changes nothing until it is completed.
- Every user has at least one booking, the one made when its link was confirmed.
- A user who does not mine has no new booking and so no gain. Its `elig` keeps counting, and
  the whole of it is booked in the next block its address is a member of. The cap then limits
  what one window pays, as it does today for someone who returns after a break. The part above
  the cap is gone for good: once that booking is older than the window it is the starting
  point, and no longer a gain.
- If no snapshot arrives, `elig` stops rising, gains shrink to zero as the window moves on, and
  the pool and the vault keep their coins until snapshots resume.

### 6.1 The first payout, spread (decided by g on 2026-11-30, ISSUES O7)

Until the first payout day with gains, the goose pool and the science vault keep their coins
(about 9 hours at Kessler's pace; goosecoin-3 starts with fresh balances, so nothing else). That pile is not paid
on one day. It is paid out over `SPREAD_DAYS` payout days with gains, an equal part each day,
on top of what the pool and the vault take in as usual:

```
at the start of a payout day with gains (there are gains after MIN_ACCOUNTS), in S:
    if pile.days == 255:                       (the first payout day with gains)
        pile.pool  = S.balance[POOL]
        pile.vault = S.balance[VAULT]
        pile.days  = SPREAD_DAYS
    if 1 <= pile.days <= SPREAD_DAYS:
        locked_pool  = pile.pool  * (pile.days - 1) // SPREAD_DAYS      (128-bit product)
        locked_vault = pile.vault * (pile.days - 1) // SPREAD_DAYS
        pile.days   -= 1
    otherwise:
        locked_pool = locked_vault = 0
```

- The pool list uses `S.balance[POOL] - locked_pool` as `budget`, and the vault list uses
  `S.balance[VAULT] - locked_vault` as `budget` (03 §2.4, §2.5). Neither is ever negative: the
  pool and the vault lose coins only through these two lists, so their balances never fall
  below what is locked, and what is locked only shrinks (03 §5 item 17).
- A payout day without gains changes nothing in `pile`: the pile waits, as the rest does.
- The first payout day pays the first part of the pile. Everything that came in before that
  day counts as pile, including that day's own takings, so nothing is paid twice and nothing
  is lost. After `SPREAD_DAYS` payout days with gains `pile.days` is 0 and nothing is locked
  again. The last part also pays what the rounding left.
- On the test chain that is 24 hourly payouts; on the mainnet plan 24 daily payouts.
- Why: on the test chain `MIN_ACCOUNTS` is 1, so without the spread a single first account
  took the whole pile, about 95 GOOSE against 11.87 for a normal hour (S3-13). Spread out,
  everyone who is linked in the first day or so shares it.

The pool list and the vault list (03 §2.4, §2.5) are worked out from `gain` and `total` as
before. Presence and the steadiness drip (03 §4.3, §4.5) stay per address.

## 7. Fingerprint

```
set_bytes(k, keys) = u8(k) || u8(number of keys) || each key (1312 bytes), in list order

oracle_hash  = H("oracles", set_bytes(oracles)
                            || u8(0)                                     if next_oracles is nothing
                            || u8(1) || set_bytes(next) || u64(start)    otherwise )

user_hash(u) = H("sci-user", u32(user_id) || addr || u64(since) || move_to || u64(move_at)
                             || u64(milli) || u32(team) || u64(at) || u64(elig)
                             || u32(count) || count x { height u64, elig u64 })      (the bookings)
users_hash   = H("sci-users", u32(number of users) || user_hash(u) for each user, ascending by id)

pile_bytes   = u8(pile.days) || u64(pile.pool) || u64(pile.vault)
ext_root     = H("ext", oracle_hash || u64(last_export) || pile_bytes || users_hash)
```

An implementation may keep `user_hash` values between blocks. Outside a payout day a block
changes at most `MAX_SNAP_ENTRIES + MAX_SNAP_CONFIRMS + MAX_SPLIT` of them. On a payout day
the tidy-up (05 §2) can shorten the bookings of any user, and so change any of them.

## 8. Limits and what they bound

| limit | value | what it bounds |
|---|---|---|
| `MAX_SNAP_ENTRIES` | 2,048 | users in one snapshot, about 33 KB |
| `MAX_SNAP_CONFIRMS` | 2,048 | links, moves and keeps in one snapshot, about 76 KB |
| one snapshot per block | | a snapshot is checked in one piece |
| `MAX_ORACLES` | 8 | the most keys an oracle set could have; every set has 3 (01 §7.4); `signers` is one byte |
| `REBIND_BLOCKS` | 20,160 | how long a move waits when the current address has not agreed, the least time between two such waits of one user, and the least time between two moves the current address did agree to |
| `ORACLE_DELAY_BLOCKS` | 20,160 | notice before a new oracle set signs |
| `SNAP_AGE_BLOCKS` | 240 | how long after its `base_height` a snapshot can be included, about 2 hours |

The two waits of 20,160 blocks are counted in blocks of real time, about 7 days with 30-second
blocks. They are not payout days (a payout day on the test chain is 120 blocks, one hour).

Users are created only by a confirm, and a confirm needs the oracles. A block finder can
therefore no longer make science accounts. What a stranger can put on the chain costs one
Kessler account that shows in Kessler's file, and an account shows there only once it has
credit: each one can become a user, and a user stays for good. The science state grows by
at most `MAX_SNAP_CONFIRMS` users per snapshot, which is 12,288 a day at six files a day.
These rules do not bound how many Kessler accounts
someone can make (ISSUES O6). They do bound what such accounts can do: when more ask than
fit, Kessler credit decides who goes first (§9), and one user ID causes at most four
confirms in any `REBIND_BLOCKS` blocks in a row (§4.2).

More than `MAX_SNAP_ENTRIES` linked users do not break anything: a snapshot lists only users
whose total or team changed, and if those are too many they are listed in turn, the one that
has waited longest first (§9). A user that has to wait a turn loses nothing below the cap,
because the next snapshot that lists it brings the whole rise (ISSUES O4). A new account
starts at the end of that line.

## 9. The oracles (shared behaviour, not chain rules)

Every oracle MUST behave the same way, or two of them will not sign the same bytes.

- **The code.** `code(addr)` is the text `goose:` followed by the first 16 characters of the
  lowercase base32 form (RFC 4648 alphabet `a-z2-7`, no padding) of
  `SHA3-256( ASCII("goosecoin|sci-code|") || addr )`. A user proves a link by having
  `[goose:xxxxxxxxxxxxxxxx]` anywhere in the Kessler user name. Once the chain shows the user
  ID paying that address, the code may be removed. Sixteen characters are 80 bits: with 8,
  someone could search for an address whose code equals a code that a user left in their name,
  and take over that account's pay.

  Exactly: the name is the content of the user's `name` element after the file has been
  parsed as XML, so that `&amp;` and the like are already decoded. A **code in a name** is a
  match of the pattern `\[goose:[a-z2-7]{16}\]`, compared byte by byte with no change of
  case. A name **shows `code(addr)`** when it holds exactly one match and that match is `[`,
  then `code(addr)`, then `]`. A name with two matches shows nothing, also when both are the
  same code. Other text with `goose:` in it, such as `goose:fan`, is not a code and changes
  nothing.
- **Fetch.** An oracle reads `stats/tables.xml` from Kessler over HTTPS, at least every 2 minutes.
  When its `update_time` is new, the oracle downloads `stats/user.gz` and uses it only if the
  `Last-Modified` time of `user.gz` is at or after that of `tables.xml`; otherwise the files are
  still being written and it tries again later. `export_time` is that `update_time`. The `update_time` is the whole text of the one `update_time`
  child of the top element, read as the text of a `user` child is read below (character data, CDATA
  included, comments left out). It counts only if that text is ASCII digits and nothing else (no sign,
  space or decimal point) and the element has no child element and no processing instruction inside
  it; with no such child, two of them, or anything else, the file is not used and the oracle tries
  again later. An oracle
  does not use an `update_time` that is more than 600 seconds ahead of its own clock: one wrong
  time from Kessler, once in the chain, would keep every later snapshot out until real time caught
  up with it. `file_hash` is the SHA3-256 of the content of `user.gz` after decompression, because
  two downloads of the same file can differ in their compressed bytes.
- **Who is in the file.** The file is read as XML. A file that is not well-formed XML, or
  that has a document type declaration (`<!DOCTYPE`), is not used: the oracle tries again
  later, as for a file that is still being written. There is one exception: the three characters
  `]]>` in character data, which XML does not allow there but an export can hold, are text like any
  other characters, and the file is used. The same holds for `tables.xml`. A `]]>` that closes a
  CDATA section still closes it, and one outside character data is judged as XML judges it.
  `file_hash` is the hash of the file as it came. The `user` elements that are looked at
  are the children of the top element. The **text** of a child such as `id` is its
  character data, with CDATA included and comments left out. Only the five entities that
  XML itself defines (`&amp;`, `&lt;`, `&gt;`, `&quot;`, `&apos;`) and numbered character
  references are decoded; there can be no others without a document type declaration. A
  child that has an element or a processing instruction inside it has no text and fails
  every test below. A `user` element **has ID `N`** if it has exactly one `id` child whose
  text is ASCII
  digits only, at least one, with nothing before or after them, and the number they write
  is `N`, at least 1 and at most `2^32 - 1`. IDs are compared as numbers: `007` and `7` are
  the same ID. A `user` element without such an `id` is ignored. User `N` **is in the file**
  if exactly one `user` element has ID `N`, and in that element all of this holds:
  - there is exactly one `name` child; its text is the name (above);
  - there is at most one `teamid` child, and its text is ASCII digits only, at least one,
    with nothing before or after them, and writes a number of at most `2^32 - 1`; with no
    `teamid` child the team is 0;
  - there is exactly one `total_credit` child, and its text is one or more ASCII digits,
    then at most one point followed by any number of digits, also none, with no sign, no
    exponent and nothing before or after, and is at most `2^63 - 1` in thousandths as an
    entry reads it (below).

  A user ID that fails any of this, and every user ID that two or more elements have, is
  treated as if it were not in the file: it gets no confirm and no entry.
- **Wait for requests.** An oracle is **ready** for an export 20 minutes after the
  `Last-Modified` time of the `user.gz` it accepted, by its own clock. Counting from that time,
  and not from the moment of the download, makes all oracles ready together, as long as
  their clocks agree: an oracle's clock is kept right with NTP (operators' notes). A request can
  only be taken once a file shows its code (§10), so the wait gives the wallets of new users
  time to hand theirs in for the same export. For an account that is already in Kessler's
  file, a new link shows on the chain up to about four and a half hours after the code went
  into the name: up to 4 hours until Kessler's next file, then the wait and the next blocks.
  A new Kessler account is not in the file until its first task has been validated (the
  file lists only accounts with credit), so its link waits for that as well.
- **State used.** `base_height` is the newest multiple of 120 that is at least 12 blocks below the
  oracle's tip at the moment it builds, not below `GENESIS_HEIGHT`, and not below the newest
  block of its best chain that holds a snapshot. If there
  is no such height yet, no snapshot is built yet. That can be the case in about the first
  hour after launch, and for about an hour after a block with a snapshot. The
  snapshot is built on the state after the block at `base_height` on the oracle's best chain,
  called `B` below. The 120 (one hour of 30-second blocks; it was 60 with 60-second blocks) is an
  oracle constant that makes oracles with slightly different tips
  choose the same block. It is not `DAY_BLOCKS`, and it must stay well below `SNAP_AGE_BLOCKS`.
  The 12 blocks (6 minutes) keep a snapshot clear of short reorganisations. A snapshot is the
  only record that can make check e fail where it passed before (§4.2). A snapshot built on a
  state older than another one can fail in the block that takes it, and a new one built on the
  same `base_height` would fail in the same way. (Until 2026-12-02 an admin bar could do the same;
  the blacklist is gone, P3b-2.)
- **Confirms.** For each user ID there is at most one candidate, worked out from the state
  after `B`, the file, and the records of this build (below), which are at most one request
  and one keep record for a user ID:
  1. **Keep.** The user has a waiting move, and the build has a keep record for that user
     ID with `made >= move_at - REBIND_BLOCKS`, which is the height at which that move was
     written. The candidate is `(user_id, the address the user pays, 2)`.
  2. Otherwise the oracle looks at the request the build has for that user ID,
     `(user_id, addr)`. It is used only if all of this holds:
     `made + REQUEST_LIFE_BLOCKS >= base_height`; and `addr` is not the address of any user. Then:
     - the user ID is not a user yet: `(user_id, addr, 0)`, a **first link**;
     - the request carries a valid signature of the address the user pays: `(user_id, addr,
       1)` if `base_height + 1 - since >= REBIND_BLOCKS`, and nothing before that;
     - in every other case: `(user_id, addr, 0)` if `move_at <= base_height + 1`, and
       nothing before that. This completes the waiting move if it names `addr`, and starts
       a wait otherwise.

  A keep record does one thing: it turns a waiting move into candidate 1. It does not hold a
  request back once that move is gone. The chain does that: after a keep, no new wait can
  start before `move_at` (§4.2). From `move_at` on, a request that is still good starts a
  new wait, and the wallet has 7 days again to answer it. (Until the check of review 3b's
  fixes, a keep record also held back every request that was not newer than itself. That
  went on deciding builds for a week after the move was gone. An oracle that had been down
  could then no longer take the keep record, and two honest oracles built different
  snapshots: C3b-1. A fresh request got past such a keep record in any case.)

  Then, in this order: for each address, only the candidate with the lowest user ID stays.
  And if more than `MAX_SNAP_CONFIRMS` are left, the places go

  1. to keeps, the lowest `move_at` first;
  2. then to first links;
  3. then to moves that happen: `how` 1, and `how` 0 for the address the waiting move names;
  4. then to waits that start.

  Within groups 2, 3 and 4 the user with the highest total in the file goes first. Totals
  are compared in thousandths, as an entry reads them (below), so `100.0004` and `100.0009`
  are equal. Among equals, in every group, the lowest user ID goes first.

  A request's `made` plays no part in this order, because the signer chooses it, and a user ID
  alone does not decide it, because old accounts can be kept in store. Review 3b showed what
  an order by `made` and user ID allowed (A3b-1): about 2,048 Kessler accounts that asked
  for a new address at every export took every place, and no honest sign-up was confirmed. A
  total cannot be chosen. It is Kessler credit, earned by computing.

  A name that holds two codes confirms nothing. A user who moves replaces the old code by the
  new one, so an old request that someone hands in again cannot pull the user back.

  **The records of a build.** For the length of one turn an oracle builds from one fixed set
  of records: a copy of the records it holds (§10.3), taken at one moment. A record that is
  handed in after that moment is held as usual and is used from the next turn on. A record
  that §10.3 replaces or deletes after that moment stays in the copy.

  - A proposer takes the copy when its turn begins, or when it has accepted the files of
    the export if that is later, and uses it until the turn ends.
  - A signer keeps at most one copy for each proposer. The proposer is the oracle whose key
    signed the proposal, and a proposal that fails item 1 of "Check and sign" is dropped
    and starts nothing. A copy belongs to one export and one turn number `t` (Propose).
    The signer takes it when a proposal of that proposer has passed item 1 and it has no
    copy for that proposer with this `export_time` and this `t`; a copy it had for that
    proposer is dropped at that moment. It also drops a copy 5 minutes after it took it,
    the length of a turn. For a signer, "this turn" means the life of that copy.
  - An oracle that has been restarted takes its copies anew from the records it holds then.
    A record that was sent to it earlier in the turn and that it does not hold is missing
    until the next turn.

  To its fixed set a signer adds every record that this proposer has sent it in this turn,
  with this proposal or with an earlier one, and a proposer adds every record that came with
  an answer in this turn (below). The fixed set and these are the **records of the turn**.
  Of them, a record **counts** only if its `made` is not above the oracle's tip and

  - for a request: it has the layout and the valid signatures of §10.1, and in the file of
    this export its `user_id` is in the file and the name shows `code(addr)`;
  - for a keep record: it has the layout and the valid signature of §10.2, and in the state
    after `B` its `user_id` is a user that pays `addr`.

  For each user ID the build has one request: of those that count, the one that §10.3 would
  hold (the highest `made`, and so on). The same goes for the keep record. A record that is
  set aside (§10.3) is not held and takes no part. The tests an oracle makes when a record
  is handed in look at its tip and at its newest file at that moment. A build asks again,
  against `B` and the file of this export, so that two oracles that took a record at
  different moments, or got it from each other, build the same.

  The set is fixed for a turn because a build has to stand still while two oracles compare
  it. Without that, wallets that keep sending newly signed requests for a few hundred
  accounts they really hold change some oracle's build between every proposal and its
  check, every round ends in an answer, and no snapshot is ever signed (P3b-1). A signer's
  copy lasts no longer than a turn because an old copy leaves out what came after it. A
  proposer that could keep a signer's copy alive for days, by naming the same `t` again,
  could get a move signed although the signer had held the owner's keep record all week
  (L3d-1, Q3b-1). So a record that an honest oracle holds can miss a snapshot which that
  oracle signs only if the oracle began to hold it after it took its copy: less than 5
  minutes before, plus the time the check takes. A keep record against a move that the
  snapshot completes never misses (Check and sign, Q3b-2).
  **Known limit.** A signature that an oracle has already given stays valid on that core until
  the export is done. A keep record that reaches the oracle after its first signature cannot
  withdraw that signature. This is a known limit of the test network. A rule to close it is to
  be decided before launch.
- **Entries.** One entry for each user in that state, and for each user ID that a confirm of
  this snapshot makes a user, that is in the file (above) with a total or a team different from
  the `milli` and `team` the state holds for it (0 and 0 for a user that is new): its
  `total_credit` in thousandths and its team ID (0 for no team). A total that is lower than
  the state's is listed like any other. `total_credit` is read as decimal text: the digits
  before the point, then the first three digits after it, with missing digits counted as 0. It
  is never passed through a floating-point number, which could round differently on two
  machines.

  If more than `MAX_SNAP_ENTRIES` users qualify, they are listed in turn, the one that has
  waited longest first. A user that is in the state has waited since the height `at`, or
  since the height `since` if no snapshot has listed it yet (`at` is 0). The lowest of these
  heights goes first. Among equal heights a user that has been listed goes before one that
  has not, and then the lower user ID. The users that this snapshot creates come after all
  of those, the lower user ID first.

  So a new account starts at the end of the line, and every account's turn comes, because a
  listing puts a user behind all the others. The order before this one was "lowest `at`
  first", and a user that had never been listed had `at` 0. The check of review 3b's fixes
  showed what that allowed (N3b-1): 2,048 new accounts at every export took every place, no
  existing user's credit reached the chain, and after one window nobody had a gain.
- **Propose.** The oracles take turns to propose a snapshot. That way they sign the same bytes
  even when, for a moment, their tips differ or one holds a record that another does not.
  For one export, turn 0 starts when the oracle is ready, and each later turn 5 minutes after
  the one before. The turns of an export are counted on from there and never start again at
  0. They end when the chain's `last_export` has reached this export, or when the oracle has
  accepted the files of a newer one. Turn `t` belongs to the oracle at position
  `(export_time / 14400 + t) mod n` (whole-number division) of the oracle list that signs at
  the height after its tip, which has `n` keys. The 14400 is the 4 hours between Kessler's
  exports today. It only decides whose turn 0 is. If Kessler changes its pace the turns
  work as before, and only how evenly turn 0 goes round changes; it is not a number to
  correct.

  During its turn an oracle does the following, and nothing while it knows a finished
  snapshot of this export that would pass §4 in a block on its tip. It chooses `base_height`
  as above, builds the snapshot from the state after `B`, the file and the records of the
  build, signs `core`, and sends the other oracles a **proposal**: the number `t` of the
  turn, `core`, its signature and the hash of block `B`. It sends no records with it: an
  oracle that lacks some builds something else and says so (Check and sign), and gets them
  then, in parts. So the size of a message does not grow with the number of records behind
  a snapshot.
  A signer uses the number to tell which proposals belong to one turn, and takes no
  proposal whose number is not a turn of the oracle that signed it (Check and sign, item
  1). It does not compare the number with its own clock. The proposer builds again when an
  answer arrives (below) and when its tip moves. When its tip has moved it proposes again
  only if the bytes of `core` are not those of its last proposal. After an answer it always
  sends a proposal back (below). For the length of the turn it keeps its `base_height`, as
  long as block `B` is still on its best chain and no block above `B` holds a snapshot;
  otherwise it chooses a new one.
- **Check and sign.** An oracle works on a proposal once it is ready for that export itself.
  It signs `core`, and sends its signature to all the other oracles, only if all of this
  holds, checked in this order:
  1. the proposal's signature verifies with a key of the oracle list that signs at the height
     after its own tip, and `(export_time / 14400 + t) mod n` is the position of that key
     in that list, for the `t` the proposal names;
  2. it has itself accepted files with this `export_time` and this `file_hash`, and has
     accepted none of a newer export;
  3. `base_height` is a multiple of 120 and not below `GENESIS_HEIGHT`; the block at that
     height on its best chain has the hash the proposal names and is at least 12 and fewer
     than `SNAP_AGE_BLOCKS` blocks below its tip; and no block above it on its best chain
     holds a snapshot;
  4. every record sent with the proposal has the layout and the valid signatures of §10.1 or
     §10.2, and a `made` that is not above its tip;
  5. the snapshot it builds itself, from the state after that block, its own copy of the
     file, and the records of the turn (above: its fixed set and the ones this proposer
     has sent it in this turn), has exactly the bytes of `core`.

  Before item 5, for each confirm of `core` with `how` 0 that completes a waiting move (in
  the state after `B` the user's `move_to` is that confirm's address), the signer looks at
  the keep record it holds for that user ID at this moment. If that keep record counts
  (above) and has `made >= move_at - REBIND_BLOCKS`, it joins the records of the turn,
  also when it is not in the fixed set. The build then turns that move into a keep, so the
  signer does not sign the move: it answers, and the answer carries the keep record to the
  proposer, which builds it in. So no honest oracle signs a move while it holds the owner's
  cancel, however late in the turn the cancel reached it (decided by g on 2026-11-30, closes
  Q3b-2; measured on the test network, fetchers/RESULTS.md). A keep record that joins this
  way stays in the records of the turn, like one a proposer sent.

  When 3 or 4 fails, it checks again each time its tip has moved, until the turn ends.
  Its own chain may be a little behind, or have another block at that height for a while.
  When 3 fails because a snapshot lies above `base_height`, the proposer will
  choose a new `base_height` as soon as it has that block. When 5 fails, it sends the
  proposer an **answer**: the lowest 128 of the user IDs for which the two builds differ (all
  of them if they are fewer), and for each of those the request and the keep record that its
  own build has chosen (The records of a build), if it has one and the proposer did not send
  it. Records it holds that are not records of the turn do not go into an answer. The
  proposer adds the records of the answer to its build, builds again, and sends a proposal
  back in every case: the new `core` and signature if the bytes have changed, the same ones
  if they have not. That proposal names the user IDs of the answer, and carries for each of
  them the request and the keep record that the proposer's build has chosen, without those
  the answer brought. If an answer names more than 128 user IDs, the proposer takes the
  lowest 128.
  The signer checks that proposal like any other. For the user IDs that were named, both
  sides now build from the same records: a build depends on no other record of a user ID than
  the two it has chosen. (Such a record can decide a build without standing behind a confirm:
  a newer request that has to wait takes the place of an older one that could have been
  confirmed at once. That is why the chosen records travel in both directions, also when the
  proposer's own build has not changed: D3b-1.) If the builds still differ, for user IDs that
  had no place in the last answer, the next answer names the next ones, and so on.
  A full snapshot, 2,048 sign-ups of which a signer has none, takes 16 answers.

  A signer has one answer to a proposer open at a time: it sends the next one when the
  proposal that names the user IDs of the last one has come. A message can get lost. If the
  signer's tip moves before that proposal has come, it sends the answer for those user IDs
  again. The proposer keeps no list of what it has sent, so it can send it again.

  This ends. For one `core` a signer names a user ID once, unless the answer that named it
  is taken for lost or it has a record to send for it that none of its answers carried.
  A proposer that never sends anything back gets one answer for each block, until the
  signer's copy ends 5 minutes after it was taken; the parts do not make a copy live longer.
  Then the turn is another oracle's. Nothing is lost by that: a record that came with a part
  is also handed in in the ordinary way (below), so it is in the fixed set of the next turn,
  and an oracle that is restarted between two parts has it on its disk. An answer may name
  user IDs and carry no record. A record that was sent once stays in the other side's builds
  for the rest of the turn, whether or not that oracle took it in the ordinary way (D3b-6).
  If the two builds still differ after all parts, one side holds a record
  whose `made` is above the other's tip, where it does not count yet. The proposer builds
  again when its tip moves, and the signer checks again when its own does.

  A record that reaches an oracle with a proposal or with an answer is also handed in to
  that oracle in the ordinary way (§10.3), whatever the build made of it. Proposals and
  answers are taken only from the other oracles of the list. An answer carries no oracle
  signature, because an oracle key signs snapshots and nothing else (below); how the oracles
  know each other on the wire is the operators' matter and is not written here.
- **Finished.** A snapshot exists as soon as `k` oracles have signed the same bytes: the
  proposer and `k - 1` others. Nobody waits for the rest. Every oracle that holds `k`
  signatures over the same bytes assembles the snapshot and hands it to nodes and to the
  other oracles at once, whether it proposed it or not. A signer has the proposer's
  signature from the proposal, and it gets the other signers' because each of them sends its
  signature to all. Two different snapshots of one export can each collect `k` signatures,
  for example when a turn ends while answers are still on their way. Each of them is a
  correct build. The chain takes one, the other then fails `E_SNAP_TIME` and is dropped, and
  a record that was only behind the other one is used at the next export.

  Nothing a proposer sends is taken on trust: every signer downloads the file itself, checks
  every record itself and builds every byte itself. As long as `k` honest oracles are
  running, this is what one more oracle that is down, slow or dishonest can do:

  - It can let its own turns go by: one turn in every `n`, 5 minutes each. It cannot hold a
    finished snapshot back, because every oracle that signed it hands it in.
  - As proposer it cannot get a total, a link or a move signed that the signer does not
    build itself, and it cannot leave out a record of this signer's fixed set.
  - It can keep a record out of one snapshot if an honest oracle does not have it in its
    fixed set of that turn. As proposer it sends its proposal only to the signer that
    lacks the record. As signer it completes the snapshot of an honest proposer that lacks
    it. The record is used at the next export. A fixed set is never more than 5 minutes
    old, so this can only be a record that this honest oracle began to hold in the last 5
    minutes, or does not hold yet. A keep record against a move that the snapshot completes
    is the exception: an honest signer that holds it uses it whenever it began to hold it
    (Check and sign). Wallets send every record to every oracle, and again
    every 5 minutes, but a record can wait at one oracle behind a flood of junk (§10.3),
    and an oracle does not pass on what it holds outside a turn (N3b-3, P3b-5, Q3b-2,
    Q3b-4).
  - It can make the others compute. Every proposal that passes item 1 costs a signer one
    build, and nothing here bounds how many an oracle sends. A signer keeps one copy for
    each proposer, so its memory is bounded; how many proposals of one oracle it works on
    in a given time is the operators' matter (Q3b-3).

  Two oracle keys together can still sign anything (ISSUES O1). Before the check of review
  3b's fixes only the proposer handed a snapshot to nodes, and a rebuild started the turns
  again at 0. One dishonest oracle could then keep a signed snapshot to itself, propose
  again each time it had run out, and so lose every export in which turn 0 was its own, one
  in three (N3b-2).
- **Rebuild.** A signed snapshot can stop passing §4 before it is in the chain: the chain took an
  older snapshot first, a reorganisation replaced the state it was built on, a new oracle set came into force, or `SNAP_AGE_BLOCKS` blocks went by. The oracles
  watch for this. Nothing starts again. The turns of the export go on as they were, and once
  no finished snapshot of the export passes any more, the oracle whose turn it is builds a
  new one (Propose), on a `base_height` chosen as under "State used", which is never below a
  block whose snapshot broke the old one. An oracle that has accepted the
  files of a newer export stops proposing and signing for an older one; the newer file holds
  everything the older one did.
- **Publish.** Anyone who holds `k` signatures over the same bytes can assemble the snapshot
  and hand it to a node. Every oracle publishes, in a public archive, the files it signed for
  under their `file_hash`, and with each snapshot the request or keep record behind every one
  of its confirms. Anyone can then recompute each entry and check each confirm. The archive
  is kept as release files or on a branch of its own in the goosecoin repository, not on the
  main branch: the science work estimates about half a gigabyte a year. Because the requests
  are published, anyone can see which GOOSE address is paid for which Kessler account. The
  chain shows the same thing in every confirm.
- **Keys.** An oracle key signs snapshots and nothing else. It is never an address key.

A block producer includes a waiting snapshot in its next block (07 §3). It cannot change it.

## 10. Requests from wallets (shared behaviour, not chain rules)

Sign-ups, moves and keeps reach the chain only as confirms. What stands behind a confirm is a
record that a wallet signs and sends to the oracles. No node ever sees these records, so
nothing here can make a block invalid; it is written down because the oracles must agree on
it, and because wallets and auditors must produce and check the same bytes. In the two
tables below the last column is part of the layout: bytes that break one of its rules are
not a request or a keep record, whatever they are signed with.

### 10.1 Request

A wallet asks for `user_id` to pay `addr`. 3,779 bytes, or 7,511 with the agreement.

| size | field | type | rule |
|---:|---|---|---|
| 1 | `ver` | u8 | 1 |
| 1 | `project` | u8 | 1 (Kessler@Home) |
| 4 | `user_id` | u32 | at least 1 |
| 32 | `addr` | bytes[32] | the address to be paid; not reserved |
| 8 | `made` | u64 | the height of the wallet's tip when it signed |
| 1312 | `pk` | bytes[1312] | the public key of `addr` |
| 2420 | `sig` | bytes[2420] | |
| 1 | `agreed` | u8 | 0 or 1 |
| 1312 | `old_pk` | bytes[1312] | only if `agreed` is 1: the public key of the address the user pays now |
| 2420 | `old_sig` | bytes[2420] | only if `agreed` is 1 |

```
core = ver || project || user_id || addr || made                    (46 bytes)
A(pk) MUST equal addr                                               (01 §3)
sig     MUST satisfy Verify(pk,     CHAIN_ID || core, CTX_BIND,  sig)        (01 §4)
old_sig MUST satisfy Verify(old_pk, CHAIN_ID || core, CTX_AGREE, old_sig)
```

The agreement counts only if `A(old_pk)` is the address the user pays in the state a snapshot
is built on. Otherwise the request is treated as one without it.

### 10.2 Keep record

The wallet a user pays now says that a waiting move is to be dropped. 3,778 bytes.

| size | field | type | rule |
|---:|---|---|---|
| 1 | `ver` | u8 | 1 |
| 1 | `project` | u8 | 1 |
| 4 | `user_id` | u32 | at least 1 |
| 32 | `addr` | bytes[32] | the address the user pays now |
| 8 | `made` | u64 | the height of the wallet's tip when it signed |
| 1312 | `pk` | bytes[1312] | the public key of `addr` |
| 2420 | `sig` | bytes[2420] | |

```
core = ver || project || user_id || addr || made                    (46 bytes)
A(pk) MUST equal addr
sig MUST satisfy Verify(pk, CHAIN_ID || core, CTX_KEEP, sig)
```

### 10.3 What an oracle does with them

- Each oracle takes records at a public web address, with no login. A wallet sends every
  record to every oracle. An oracle passes each record it takes or sets aside (below) on to
  the other oracles, once: it remembers the hash of what it has passed on. It limits how
  many records one sender may hand in.
- An oracle takes a **request** only if all of this holds, checked in this order, so that junk
  is turned away after one hash, before any signature check: the layout is right and `made`
  is at most 12 blocks above the oracle's tip; in the newest file it has accepted, `user_id`
  is in the file and its name shows `code(addr)` (§9); `A(pk) == addr` and `sig` verifies;
  and, if `agreed` is 1, `old_sig` verifies. Anything else is refused with its reason and not
  stored. "Code not seen yet" is the usual reason for a new user: the wallet sends the same
  bytes again until a file shows the code.
- It takes a **keep record** only if all of this holds, checked in this order: the layout is
  right and `made` is at most 12 blocks above its tip; in the state at its tip `user_id` is a
  user that pays `addr` and has a waiting move; `A(pk) == addr` and `sig` verifies. Without
  the test for a waiting move, anyone could make an oracle check a signature for every
  linked account. A keep record is of no use without a waiting move (§9, Confirms).
- **Limits.** A junk record reaches a signature check only if it names a real account with
  the address its name shows, or a user that has a waiting move with the address it pays. All
  of these are public, so anyone can send such junk. An oracle limits it per sender. A
  **sender** is one IPv4 address or one IPv6 `/48`. One IPv6 address would not do: a single
  connection has more of them than anyone could count. An oracle does
  not limit per user ID, which would let anyone shut a chosen account out. And it does not
  give all senders together one small budget, because junk would
  use the budget up: junk requests can arrive at about 3,300 a second for every 100 Mbit/s
  (review 3b, A3b-4). Keep records are checked before requests, in a queue of their own, so
  that a flood of requests cannot hold a keep record up. Each queue is served in turns over
  the senders that have a record waiting in it: one record per sender per turn, and of one
  sender the newest first. An oracle keeps only a few waiting records per sender. Junk keep
  records for one victim then put at most one check per sender in front of the owner's
  record, where one line for all would put all of them there (N3b-4). What a signature check
  costs with the real library has not been measured, and nothing here bounds how many
  senders someone can rent.
- **A record from a wallet that is a block ahead.** A record that passes all of this but whose
  `made` is still above the oracle's tip is not used yet. The oracle sets it aside, for each
  user ID at most one request and one keep record (the highest `made`), and checks it again
  as above when its tip reaches `made`. Only then is it taken. Until then it is not held: it
  takes no part in a build and is not sent with a proposal or an answer. Without the setting
  aside, a wallet that is one block ahead of two oracles would have its record refused by
  both, and a keep record sent once could be lost. A request stays set aside while the
  oracle has accepted no file yet, and a keep record that does not pass stays set aside until
  the oracle's copy of the chain has caught up (below).
- For each user ID it holds one request, the one with the highest `made` (among equal `made`,
  one whose `agreed` is 1 before one whose `agreed` is 0, then the lower bytes), and one keep
  record, the one with the highest `made` (among equals, the lower bytes). A request is
  deleted when the newest file no longer shows its code, or when
  `made + REQUEST_LIFE_BLOCKS + SNAP_AGE_BLOCKS` is below the oracle's tip. A build stops
  using it earlier, once `made + REQUEST_LIFE_BLOCKS` is below that build's `base_height`
  (§9); it is held a little longer so that two oracles with different tips still build the
  same snapshot. A keep record is deleted when, in the state at the oracle's tip, its user
  no longer pays its `addr`; it could otherwise stand in the way of a keep record of the
  address the user pays now. No keep record is deleted before the oracle's copy of the chain
  has caught up (after a restart, for example) and has reached its `made`: a copy that is
  short does not show the link yet. So an oracle never stores more than four records for a real
  Kessler account (the two it holds and two set aside), and none for anyone else.
- An oracle writes the records it holds and the ones it has set aside to disk, and has them
  again after a restart. An oracle that has lost them, or that is new in the oracle set,
  starts with none. It gets them from the wallets, which send again every 5 minutes
  (§10.4), and from the other oracles: their proposals and answers bring every record a
  build needs (§9).
- `REQUEST_LIFE_BLOCKS` is 40,320, about 14 days: long enough for one request to carry a move
  through its 7-day wait, and short enough that an old request is worthless soon after.

### 10.4 What a wallet does

- It shows the code, and sends its request to every oracle, again every 5 minutes, until the
  chain shows its user ID paying its address. While a move waits it keeps sending. A request
  whose `made` is more than 20,160 blocks below the wallet's tip is replaced by a newly signed
  one, so that it cannot run out before the move is completed. It tells a new user that a
  link can take up to about four and a half hours to show, and that a new Kessler account
  has to finish its first task before that time starts.
- When it links an account that already pays another address whose key it holds, it adds the
  agreement by itself. The move then happens at the next export if the link it replaces is at
  least `REBIND_BLOCKS` blocks old, and otherwise at the first export after it has reached
  that age.
- It watches the user ID that pays its address. If the chain shows a waiting move that it did
  not ask for, it signs a keep record at its tip and sends it to every oracle at once, and it
  signs and sends a new one every 5 minutes for as long as the chain shows that waiting move.
  A new one each time, and not the same bytes: a keep counts only if it was signed at or
  after the height at which the move was written, and a reorganisation can move that height
  up by a block. It tells the owner that someone who knows the Kessler password tried to move
  the science pay, and that the owner should change that password. The next attempt can
  start 7 days after this one started, not before. It starts by itself if the other
  request is still good then and its code is still in the Kessler name, so the wallet goes
  on watching. Signing needs the keys: a wallet that runs but is locked, or has not been opened
  since its start, sends no keep record. It still reads its account by its address, and tells the
  owner that a move is waiting and that the wallet has to be opened to cancel it.
- The wallet cannot tell a thief from its own owner who is moving the account with another
  wallet and without the agreement. It cancels both, and a keep record that has been sent
  cannot be taken back. An owner who means to do this gives the old wallet the new address
  first; the old wallet then sends no keep records for a move to that address. A wallet that
  makes a request for an account that pays another wallet says, before it sends: if the
  other wallet is open (running and unlocked) in the next 7 days it will cancel this move unless
  it has been told this address, and after a cancel the next try has to wait 7 days.
- An owner who has lost the old wallet keeps the new code in the Kessler name for the 7 days
  of the wait. The oracles complete a move only while the name still shows the code.

What follows from this, said plainly (ISSUES O8):

- Someone who has only the Kessler password cannot move an account while its wallet is open
  (unlocked) and online at least once in any 7 days, long enough for an oracle to take its keep
  record, and can try once in 7 days. A wallet that only runs, locked, does not stop the move.
- An owner who starts a move from a second wallet, without the agreement, while the first
  wallet is open, has that move cancelled by the first wallet, and waits 7 days before the
  next try and 7 more for it to complete.
- Someone who has the key of the wallet an account pays can keep the account there for good,
  whatever the Kessler name says. That person already receives the pay. The owner's way out is
  a new Kessler account.
- If the oracles' web addresses cannot be reached, sign-ups and moves wait, and a keep record
  cannot be handed in. Credit totals do not depend on requests and keep flowing.
- Which GOOSE address is paid for which Kessler account is public: the oracles publish every
  request they used, and every confirm is in a block.
