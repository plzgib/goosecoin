# 03. What a block does to the state

This file defines the state after a valid block at height `h`, given the state `S` after its
parent. The state itself is described in 05 §1. All amounts are in base units
(`COIN` base units make one GOOSE).

## 1. Order

The steps run in exactly this order.

| step | section | what happens |
|---|---|---|
| A | §2 | the reward, the day's pool payout and the day's vault set-aside are worked out from `S` |
| B | §3 | transactions: sends move coins; admin entries are noted |
| C1 | §4.1 | reward: 1% to the dev wallet (none with `DEV_SHARE` 0); of the rest 20% to the miners, 30% to the goose pool and what is left to the science vault |
| C2 | §4.2 | the goose pool pays out (payout days only) |
| C3 | §4.3 | science drip: locked pool payouts unlock a little |
| C4 | §4.4 | today's pool payout becomes new locked tranches (payout days only) |
| C5 | §4.5 | presence: who mined this block |
| C6 | §4.6 | a waiting oracle set falls due |
| C7 | §4.7 | science records: the snapshot, then the bookings |
| C8 | §4.8 | vault drip: held vault coins whose 12-hour hold is over unlock a little |
| C9 | §4.9 | today's vault set-aside becomes new held tranches (payout days only) |
| D | §4.10 | admin entries take effect: the oracle set |
| E | §4.11 | daily tidy-up of lists (payout days only) |

Two consequences worth stating, because they are easy to get wrong:

- **Step A reads only `S`.** The amounts paid on a payout day do not include this block's own
  reward or fees, and the people paid are the ones whose booked credit
  qualified before this block. What this block books counts from the next payout day.
- **Step B runs before any coin of this block is created.** A send can only use coins the sender
  had before the block (or received from an earlier send in the same block).

## 2. Step A: amounts fixed from S

### 2.1 Reward

```
r = (MAX_SUPPLY - S.mined) // EMISSION_K
```

The reward is 0 once fewer than `EMISSION_K` base units are left to mine. `mined` then stays
where it is, just below `MAX_SUPPLY`.

### 2.2 Payout day

`h` is a payout day when `h % DAY_BLOCKS == 0`. On other blocks the pool list and the vault list
are empty.

### 2.3 Gains

The gains of a payout day are worked out from the booked credit of the science users in `S`, as
written in 08 §6.
The result is a `gain[a]` for some addresses `a`, each at least `FLOOR_MILLI` and at most
`CAP_MILLI`, and their sum `total` (128 bits). If fewer than `MIN_ACCOUNTS` addresses have a
gain, there are no gains today.

No address has two gains: a science user pays one address, and an address is paid by at most
one user (08 §2).

### 2.4 Pool list

On a payout day with gains, `pile` is updated first, from `S` (08 §6.1).

```
if there are no gains: no pool payout
budget   = S.balance[POOL] - locked_pool         (08 §6.1; locked_pool is 0 once the pile is paid)
share[a] = budget * gain[a] // total           (128-bit product); dropped if 0
if no share is left: no pool payout
```

The budget is shared out; what the rounding leaves stays in the goose pool.

### 2.5 Vault list

```
if there are no gains: no set-aside
budget       = S.balance[VAULT] - locked_vault  (08 §6.1)
set_aside[a] = budget * gain[a] // total       (128-bit product); dropped if 0
```

## 3. Step B: transactions

Transactions are applied in body order to the running view (02 §6), which starts as `S`.

### 3.1 Send

```
balance[from] -= amount + fee
balance[to]   += amount
dev_fee   = fee * 3 // 10 if DEV_SHARE is 1, else 0   (30% to the dev wallet)
burn_fee  = fee * 3 // 10                          (30% burned)
balance[DEV_ADDR] += dev_fee
balance[BURN]     += burn_fee
balance[POOL]     += fee - dev_fee - burn_fee      (40%, or 70% with DEV_SHARE 0, and what the rounding leaves)
nonce[from]   += 1
if nonce was 0: key[from] = pk
```

Every coin of the balance can be sent, however recently it arrived. The fee split is the maintainer's
(2026-12-02); with the least fee of 0.01 GOOSE it is 0.004 to the goose pool, 0.003 to the dev wallet
and 0.003 burned. A part of 0 changes nothing (no account is made for it). `DEV_ADDR` is an ordinary
address (06 §1): its coins are the maintainer's and move by its key like any others. On a network with `DEV_SHARE` 0
(goosecoin-main, the maintainer 2026-12-08) there is no dev part: 70% of a fee goes to the goose pool and 30% is
burned.

### 3.2 Not used

It held the maturity tax of earlier drafts. The maintainer removed the tax on 2026-12-01.

### 3.3 Not used

It applied the admin blacklist of earlier drafts, removed on 2026-12-02 (01 §7.2).

### 3.4 Not used

It applied the claim of earlier drafts. goosecoin-3 starts with fresh balances and has no claim.

### 3.5 Oracle set entry

```
admin_nonce += 1
```

Its effect is applied in step D (§4.10).

## 4. Steps C to E

Where a step visits several addresses, the order of the visits does not change the result.

### 4.1 Reward

```
members      = the split entries, or [(header.miner, 1)] if the split is empty
W            = sum of the weights                    (up to about 10^12: more than 32 bits)
dev_part     = r // 100 if DEV_SHARE is 1, else 0   (1% to the dev wallet, taken first)
rest         = r - dev_part
miners_total = rest // 5                             (20% of the rest)
for each (a, weight) in members:
    amt = miners_total * weight // W                 (128-bit product)
    if amt > 0: balance[a] += amt
pool_part          = rest * 3 // 10                  (30% of the rest)
if dev_part > 0: balance[DEV_ADDR] += dev_part
balance[POOL]     += pool_part
balance[VAULT]    += rest - pool_part - (sum of amt paid to members)
mined             += r
```

Rounding dust from the members' division goes to the vault. The split is the maintainer's (2026-12-02): 1% of
every reward to the dev wallet, then 20% / 30% / 50% to the miners, the goose pool and the science
vault (was 10% / 20% / 70% with no dev share). In block 1 that is 2,197,954 base units to the dev
wallet, 43,519,506 to the miners, 65,279,259 to the goose pool and 108,798,765 to the vault. On a
network with `DEV_SHARE` 0 (goosecoin-main, the maintainer 2026-12-08) there is no dev part: the whole reward is
split 20% / 30% / 50%.

### 4.2 Goose pool pays out

If the pool list (§2.4) is not empty:

```
balance[POOL] -= sum of all share[a]
```

### 4.3 Science drip

Each address `a` with locked pool payouts ("vesting tranches", `(orig, left)`, 05 §1):

```
D = DAY_BLOCKS
n = number of heights p in presence[a] with p < h and p + D >= h      (0 <= n <= D)
got = 0
for each tranche of a, in stored order:
    take  = min(left, max(1, orig * (D + 4 * n) // (5 * D * D)))      (128-bit product)
    left -= take
    got  += take
remove the tranches with left == 0
balance[a] += got
```

In words: per day a tranche unlocks 20% of its original size, plus up to 80% more in proportion
to how many of the last `DAY_BLOCKS` blocks the address helped mine, spread evenly over the day's
blocks, and never less than 1 base unit per block.

Worked example at `D = 120`: `orig = 1,500`, `n = 72` gives
`1,500 * 408 // 72,000 = 8` per block (`D + 4 * n = 120 + 288 = 408`, `5 * D * D = 72,000`;
`612,000 / 72,000` is 8.5, rounded down).

Presence for this block is added in §4.5, after the drip, so `n` never counts block `h` itself.
Tranches created by this block (§4.4) start dripping in the next block.

### 4.4 New pool tranches

If the pool list is not empty:

```
for each (a, amount) in the pool list:
    append (orig = amount, left = amount) to vesting[a]
```

### 4.5 Presence

```
for each address a in members (§4.1):  append h to presence[a]
```

### 4.6 A waiting oracle set falls due

Step C6 of 08 §5: if a new oracle set was announced and its start height has come, it replaces
the set in force.

### 4.7 Science records

Step C7 of 08 §5, in two parts. The block's snapshot, if it has one, is applied first: its
confirms link science users to addresses and start, complete or drop moves, and its credit totals
are taken over, each rise counted for at most `CAP_MILLI`. Then the credit that counts is booked
for every science user whose address, as the snapshot left it, is a member of this block.

Nothing in this step moves a coin. The bookings are read on the next payout day (§2.3).

### 4.8 Vault drip

Each address `a` with held vault coins ("held tranches", `(gross, release)`, 05 §1). For a
tranche `t` and a height `x`:

```
due(t, x) = 0                                                                if x < release
            gross * min(VAULT_DRIP_BLOCKS, x - release + 1) // VAULT_DRIP_BLOCKS   otherwise
```

The product in `due` is a 128-bit product. `unpaid(t, x)` is what is left of a held tranche `t`
after block `x` (§5 item 1 uses it):

```
unpaid(t, x) = gross                      if release > x
               gross - due(t, x)          otherwise
```

```
for each tranche t of a, in stored order:
    if release > h: skip it
    balance[a] += due(t, h) - due(t, h - 1)
remove the tranches with release <= h and due(t, h) == gross
```

The tranches of one address are stored in ascending order of `release`. Set-asides are added
in that order (§4.9), at most one per payout day, so no two tranches of one address share a
`release`. An implementation may stop at the first tranche with
`release > h`.

In words: when the hold ends, the whole tranche unlocks evenly over `VAULT_DRIP_BLOCKS` blocks,
starting with the block in which the hold ends.

How much of a tranche has been paid is not stored. After block `h` it is always `due(t, h)`,
because a tranche drips in every block from its release until it is removed and nothing pauses
it. A tranche is removed in the block where `h - release + 1 == VAULT_DRIP_BLOCKS`. A tranche
that has not reached its release is never removed here.

### 4.9 Vault set-aside

```
for each (a, amount) in the vault list (§2.5):
    balance[VAULT] -= amount
    append (gross = amount, release = h + HOLD_BLOCKS) to held[a]
```

### 4.10 Step D: admin entries take effect

```
for each oracle set entry of this block, in body order:  as written in 08 §5
```

An oracle set entry only writes down the set that will sign snapshots later. Nothing in this step
moves coins. The admin blacklist of earlier drafts, which barred addresses from science rewards and
took their unpaid held coins back to the vault, was removed on 2026-12-02 (01 §7.2): no rule lets
the admin key, or anyone, stop an address or take back its coins.

### 4.11 Step E: daily tidy-up

On a payout day the lists are trimmed as in 05 §2. Trimming never changes any amount that a later
rule computes; it only bounds the size of the state.

## 5. What must always hold

These follow from the rules. Both implementations test them after every block.

1. **Nothing is created or lost.** The sum of all balances, plus all `left` of vesting tranches,
   plus `unpaid(t, h)` of all held tranches (§4.8), equals `mined`.
2. `mined <= MAX_SUPPLY`.
3. Not used (it was about the lots of the maturity tax, removed on 2026-12-01).
4. Every vesting tranche has `0 < left <= orig`. Every held tranche that has started has
   `due(t, h) < gross`. No `orig` and no `gross` is above `mined`.
5. Not used (it bounded the maturity tax).
6. On a payout day, `sum(share) <= budget <= S.balance[POOL]` for the pool list and
   `sum(set_aside) <= budget <= S.balance[VAULT]` for the vault list (§2.4, §2.5).
7. Not used (it was about the order of the lots).
8. Not used (it was about the blacklist, removed on 2026-12-02).
9. Held tranches of one address have `release` heights that do not decrease, and `gross` above
   0.
10. The bookings of one science user (08 §2) have strictly increasing heights and strictly
    increasing `elig`, and there is at least one. The `elig` of the latest booking is at most
    the user's `elig`. No user's `milli` is above `2^63 - 1`: it is 0 at the link and
    otherwise comes from an entry of a snapshot, which has that bound (08 §3.2).
11. Presence heights of one address strictly increase.
12. After block `h`, no presence height, booking height, or `since` or `at` of a user is
    above `h`, no `move_at` is above `h + REBIND_BLOCKS`, and no held tranche has a
    `release` above `h + HOLD_BLOCKS`. The set-aside of §4.9 appends at the end of the list
    and relies on the last of these: a tranche with a later release in front of it would
    break the order of item 9, and the vault drip, which may stop at the first tranche that
    is not yet released (§4.8), would then pass over coins for good.
13. No science user has ID 0. No two science users pay the same address. No user's address
    is reserved. A `move_to` that is not 32 zero bytes (a waiting move) is not
    reserved and not the user's own address, and that user's `move_at` is at
    least its `since` plus `REBIND_BLOCKS`. A user without a waiting move can have any
    `move_at` that item 12 allows.
14. The oracle set in force has exactly 3 keys in strictly ascending order, and `k` is 2
    (01 §7.4). The same holds for a waiting set, and after block `h` its `start` is above `h`
    and at most `h + ORACLE_DELAY_BLOCKS`.
15. Not used (it was about the carried addresses of goosecoin-2; goosecoin-3 starts with fresh
    balances).
16. Of the reserved addresses only `BURN`, `POOL` and `VAULT` are in the state, and they
    hold nothing but a balance.
17. `pile` (08 §6.1) is `(255, 0, 0)` until the first payout day with gains. After that day
    `pile.days` is below `SPREAD_DAYS`, and `pile.pool` and `pile.vault` are at most `mined`.
    The goose pool holds at least `pile.pool * pile.days // SPREAD_DAYS` and the science vault
    at least `pile.vault * pile.days // SPREAD_DAYS` (128-bit products): what the last payout
    day with gains locked, which is at least what the next one locks. So `budget` (§2.4, §2.5)
    is never negative.

Items 9 to 14 and 16 are orders and shapes that the rules produce and then rely on: a rule
that says "the latest booking" or "oldest first" may read the stored order instead of
searching. The last sentence of item 4 and item 17 are relied on in the same way: they keep
every `orig`, `gross` and pile amount at or below what has been mined, so at most `MAX_SUPPLY`,
at most 2^56 (06 §1). A state that
did not come from applying blocks, such as one loaded from a file (05 §6), is checked against
them first (05 §1).

Coins in circulation are `mined - balance[BURN]`.
