# 01. Types and encoding

Everything that is hashed, signed, stored as part of a block, or sent between nodes uses the byte
layouts in this file. There is exactly one valid encoding of every object.

## 1. Notation

- `u8`, `u16`, `u32`, `u64`: unsigned integers of 1, 2, 4 and 8 bytes, **little-endian**.
- `bytes[n]`: exactly `n` raw bytes, no length prefix.
- `a || b`: concatenation.
- `//`: division rounding down. All arithmetic is on non-negative whole numbers. There are no
  signed numbers and no fractions in any rule.
- **Widths.** Every quantity, including sums, counts and products, is computed in at least 64
  bits; `u8`, `u16` and `u32` fields are widened before any arithmetic. Rules that need more than
  64 bits say so (128 bits unless a rule says otherwise). A subtraction is only written where the
  result cannot be negative, or the text says what to do when it would be. These widths hold for
  every set of parameters that passes the constraints of 06 §1; the upper bounds listed there
  exist for that reason, and a test network's parameters must pass them too.
- `be(x)`: the 32 bytes `x` read as one big-endian number. Only targets and proof-of-work hashes
  are read this way.
- `ASCII("...")`: the bytes of the text, one byte per character, no terminator.

## 2. Hashing

The only hash function in the rules is **SHA3-256** (FIPS 202), with one exception: RandomX
inside the proof of work (04 §1).

Every hash is domain separated:

```
tag(kind)     = ASCII(NET_ID) || ASCII("/") || ASCII(kind)
H(kind, data) = SHA3-256( u8(len(tag(kind))) || tag(kind) || data )
```

`NET_ID` is a parameter (06 §1), for example `goosecoin-3`. The kinds in use:

| kind | data | used for |
|---|---|---|
| `block` | header bytes (§5) | block id |
| `body` | three section hashes (§6.4) | `body_root` in the header |
| `split` | split section bytes | part of `body_root` |
| `science` | science section bytes | part of `body_root` |
| `txs` | count and transaction hashes | part of `body_root` |
| `tx` | full transaction bytes | transaction hash (commits to the signature) |
| `txid` | transaction core bytes | transaction id (stable if re-signed) |
| `leaf` | state leaf bytes (05 §3) | state root |
| `held` | held vault tranches of one address (05 §3) | state leaf |
| `state` | globals and leaf hashes (05 §4) | `state_root` in the header |
| `oracles` | the oracle set and the waiting one (08 §7) | `ext_root` |
| `sci-user` | one science user and its bookings (08 §7) | `ext_root` |
| `sci-users` | the user hashes (08 §7) | `ext_root` |
| `ext` | the oracle hash, the last export time, the pile of the first payout and the users hash (08 §7) | `ext_root` in the state root (05 §4) |
| `params` | parameter bytes (06 §3) | first block |
| `admin-key` | admin public key | parameter bytes |
| `randomx-key` | epoch number (04 §1) | proof-of-work key |
| `pow-test` | header bytes | proof of work on the test-vector network only (06 §1) |

No other use of SHA3-256 on rule data is allowed, with one exception: address derivation (§3)
uses a fixed prefix that does not depend on the network, so that a wallet keeps one address on
every GOOSECOIN network. (The wallet key derivation of §4 and the oracles' link code and file hash
of 08 §9 also use plain SHA3-256. No node checks them, so they are not rule data.)

## 3. Addresses

An address is `bytes[32]`.

**Key address.** For an ML-DSA-44 public key `pk` (`bytes[1312]`):

```
A(pk) = SHA3-256( ASCII("goosecoin|addr|") || pk )
```

**Reserved addresses.** Every address whose first 31 bytes are zero is reserved. Three are in use:

| name | bytes | role |
|---|---|---|
| `BURN` | 32 zero bytes | coins sent here can never move |
| `POOL` | 31 zero bytes, then `0x01` | the goose pool |
| `VAULT` | 31 zero bytes, then `0x02` | the science vault |

A reserved address MUST NOT appear as a block's miner, a split member, the address in a confirm of
a snapshot (08 §3.2), or a transaction sender. Of the
reserved addresses only `POOL` and `BURN` may receive a send. (No key can produce a reserved
address in practice; the rule exists so that no implementation has to reason about it.)

goosecoin-3 starts with fresh balances (g, 2026-12-02): nothing is carried over from
goosecoin-2, so there are no carried addresses and no claims. An address that happens to begin
with `ASCII("goosecoin-2/")` is a plain address like any other.

**Text form (not a chain rule).** Wallets and APIs show an address as `goose1` followed by the
bech32m encoding (BIP-350, human-readable part `goose`) of the 32 bytes: 64 characters with a typo
check. Nodes convert at the API edge only. Sorting is always by the 32 raw bytes, never by the text.

## 4. Keys and signatures

Signatures are **ML-DSA-44** as in FIPS 204, the pure variant with a context string (not
HashML-DSA).

- Public key: `bytes[1312]`. Signature: `bytes[2420]`. Any other length cannot be encoded.
- `Verify(pk, M, ctx, sig)` is `ML-DSA.Verify` of FIPS 204 with message `M` and context `ctx`.
- Contexts: `CTX_TX = ASCII(NET_ID) || ASCII("/tx")` for sends,
  `CTX_ADMIN = ASCII(NET_ID) || ASCII("/admin")` for the admin entry (the oracle set)
  and `CTX_SNAP = ASCII(NET_ID) || ASCII("/snap")` for snapshots (08 §3). Three more belong to
  the records a wallet sends to the oracles (08 §10), which no node checks:
  `CTX_BIND = ASCII(NET_ID) || ASCII("/bind")`, `CTX_AGREE = ASCII(NET_ID) || ASCII("/agree")`
  and `CTX_KEEP = ASCII(NET_ID) || ASCII("/keep")`. Any other off-chain message (pool sign-in
  and the like) MUST use a context different from all six.
- The signed message of every transaction and snapshot, and of every record of 08 §10, starts
  with `CHAIN_ID` (06 §2), so a signature made for one chain is not valid on another chain that
  happens to share the network name.
- Every signature in the rules is ML-DSA-44. No Ed25519 key of goosecoin-2 is checked anywhere.

Both nodes MUST verify with the same pinned implementation: `mldsa-native` at commit
`c1c5e23180c04415ff285b7c3304159772dead04`, portable C backend on every platform. Signing may be
randomised ("hedged"); verification does not depend on how the signature was made. Test vectors
are signed with the 32 random bytes set to zero, so that they can be reproduced.

**Wallet key derivation** is not a chain rule, but all GOOSECOIN wallets and the fixed test keys
(06 §1) share it. For a 32-byte wallet secret:

```
xi       = SHA3-256( ASCII("goosecoin|mldsa44|") || secret )
(pk, sk) = ML-DSA.KeyGen_internal(xi)            (FIPS 204, Algorithm 6, parameter set ML-DSA-44)
address  = A(pk)
```

## 5. Header

A network's `HEADER_FORMAT` (06 §1) fixes the layout of every header on it, from the first block.
Format 1 is exactly 194 bytes:

| offset | size | field | type | meaning |
|---:|---:|---|---|---|
| 0 | 2 | `version` | u16 | rule version (§9) |
| 2 | 8 | `height` | u64 | `GENESIS_HEIGHT` for the first block (06 §1) |
| 10 | 32 | `prev` | bytes[32] | block id of the parent (32 zero bytes in the first block) |
| 42 | 8 | `time` | u64 | seconds since 1970-01-01 UTC |
| 50 | 32 | `target` | bytes[32] | proof-of-work target, **big-endian** |
| 82 | 32 | `miner` | bytes[32] | address of the block's miner |
| 114 | 32 | `body_root` | bytes[32] | §6.4 |
| 146 | 32 | `state_root` | bytes[32] | fingerprint of the state after this block (05 §4) |
| 178 | 8 | `extranonce` | u64 | free for the block producer (a pool gives each miner its own) |
| 186 | 8 | `nonce` | u64 | free for the miner |

Format 2 is exactly 190 bytes. It is the layout that stock XMRig mines: XMRig writes a 4-byte nonce
at byte 39 of the work it is given and changes nothing else (g, 2026-12-07). The fields and their
meanings are those of format 1, except that `nonce` is a u32 and `prev` is written in two parts
around it:

| offset | size | field | type | meaning |
|---:|---:|---|---|---|
| 0 | 2 | `version` | u16 | as in format 1 |
| 2 | 8 | `height` | u64 | as in format 1 |
| 10 | 29 | `prev` bytes 0 to 28 | bytes[29] | the first 29 bytes of the parent's block id |
| 39 | 4 | `nonce` | u32 | free for the miner; little-endian like every integer (§1), as XMRig writes it |
| 43 | 3 | `prev` bytes 29 to 31 | bytes[3] | the last 3 bytes of the parent's block id |
| 46 | 8 | `time` | u64 | as in format 1 |
| 54 | 32 | `target` | bytes[32] | as in format 1, **big-endian** |
| 86 | 32 | `miner` | bytes[32] | as in format 1 |
| 118 | 32 | `body_root` | bytes[32] | as in format 1 |
| 150 | 32 | `state_root` | bytes[32] | as in format 1 |
| 182 | 8 | `extranonce` | u64 | as in format 1 (a pool gives each miner its own) |

Wherever these rules say `header.prev` they mean the 32 bytes put back together, in order. A
rule that names "the header bytes" means the 194 or 190 bytes of the network's format.

```
block_id = H("block", header bytes)
```

The proof-of-work hash (04 §1) is a different value and is used only for the work check.

## 6. Body

A block is `header || body`. The body has three sections, in this order.

### 6.1 Split section

```
count   u32          MUST be <= MAX_SPLIT
count x { addr bytes[32], weight u32 }
```

Entries MUST be strictly ascending by `addr` (so no address appears twice). `weight` MUST be
between 1 and `MAX_WEIGHT`. `count = 0` means a solo block: the header's miner is the only member,
with weight 1.

### 6.2 Science section

```
sci_version u8        MUST be 1 in header version 1 (later versions: §9)
snapshots:  count u32   MUST be <= 1
            count x snapshot                    (08 §3.2)
```

- The fields of a snapshot, and their own rules, are in 08 §3.2.

A snapshot is the science project's credit totals, signed by the oracle keys, together with
the links between science accounts and addresses that the oracles have confirmed. It is
defined in 08, with its checks and with what it does to the state. A sign-up is not a block
record: the wallet sends its signed request to the oracles (08 §10).

The section is versioned so that another way of proving science credit can replace this layout
later without moving anything else.

### 6.3 Transaction section

```
count   u32          MUST be <= MAX_TXS
count x transaction (§7)
```

Order is the block producer's choice, within the nonce rules of 02 §6.

### 6.4 Body root

```
split_hash   = H("split",   split section bytes)
science_hash = H("science", science section bytes)
tx_hash(t)   = H("tx", full bytes of transaction t)
txs_hash     = H("txs", u32(count) || tx_hash(t_1) || ... || tx_hash(t_count))
body_root    = H("body", split_hash || science_hash || txs_hash)
```

Showing that one transaction is in a block needs the header, the two other section hashes and the
other transaction hashes of that block, about 2.8 KB at most. It shows the transaction is in that
block; it does not show the block is valid or on the best chain (ISSUES R1).

## 7. Transactions

The first byte is the type. Header version 1 knows types `0x01` and `0x04` and no others (`0x02` and `0x03` are not used, §7.2, §7.3). Types
`0x10` to `0x1F` are reserved for science records of later versions. Any other type, and a
reserved type before a version activates it (§9), has no known layout, so the body cannot be
framed (§8).

### 7.1 Send (type 0x01)

| size | field | type | rule |
|---:|---|---|---|
| 1 | `type` | u8 | `0x01` |
| 32 | `from` | bytes[32] | sender |
| 32 | `to` | bytes[32] | recipient |
| 8 | `amount` | u64 | base units |
| 8 | `fee` | u64 | base units: 40% to the goose pool, 30% to the dev wallet, 30% burned; with `DEV_SHARE` 0 (goosecoin-main) 70% to the goose pool, 30% burned (03 §3.1) |
| 8 | `nonce` | u64 | 0 for the sender's first send, then 1, 2, ... |
| 1312 | `pk` | bytes[1312] | present **if and only if** `nonce == 0` |
| 2420 | `sig` | bytes[2420] | |

```
core = type || from || to || amount || fee || nonce          (89 bytes)
txid = H("txid", core)
sig MUST satisfy Verify(pk_of(from), CHAIN_ID || core, CTX_TX, sig)
```

`pk_of(from)` is the `pk` in this transaction when `nonce == 0`, and otherwise the key the chain
learned from that address's first send. A send is 2,509 bytes, or 3,821 bytes with the key.

### 7.2 Type 0x02 is not used

Type `0x02` was the admin blacklist in earlier drafts: an entry that barred addresses from science
rewards and took back their unpaid science payouts. g removed it on 2026-12-02 ("i just dont want to
have control over other peoples money"; no wallet or rule may censor an address). `0x02` is now an
unknown type like any other value header version 1 does not know (§8, rule 2). The admin key's only
entry is the oracle set (§7.4).

### 7.3 Type 0x03 is not used

Type `0x03` was the claim of goosecoin-2 coins in earlier drafts. goosecoin-3 starts with fresh
balances, so it has no claim, and `0x03` is an unknown type like any other value header version 1
does not know (§8, rule 2).

### 7.4 Oracle set (type 0x04, admin)

| size | field | type | rule |
|---:|---|---|---|
| 1 | `type` | u8 | `0x04` |
| 8 | `n` | u64 | admin nonce: 0, 1, 2, ... |
| 1 | `k` | u8 | how many oracle signatures a snapshot needs; MUST be 2 |
| 1 | `count` | u8 | MUST be 3 |
| 1312 x count | `keys` | bytes[1312] each | ML-DSA-44 public keys, strictly ascending as byte strings |
| 2420 | `sig` | bytes[2420] | |

```
core = every byte before sig
txid = H("txid", core)
sig MUST satisfy Verify(ADMIN_PK, CHAIN_ID || core, CTX_ADMIN, sig)
```

It names the keys that sign snapshots from `ORACLE_DELAY_BLOCKS` blocks after it is included
(08 §5). It is 6,367 bytes.

Every oracle set is 2 of 3 keys, from the first block: the launch set (06 §1) and every set an
entry names. The admin key chooses the three keys; it cannot choose `k` or `count` (08 §3.3). The
two fields stay in the layout, and a `k` other than 2 or a `count` other than 3 is a content
failure (§8, rule 7), whatever the admin key signed. A `count` other than 3 still frames: the
key list is read with the `count` the entry gives (§8, rules 1 and 3).

## 8. Canonical decoding

A body is read in two stages, and 02 treats a failure in each differently.

**Framing** (02 §4.2, `E_BODY`): finding where every section and every entry starts and ends.
A decoder MUST reject a body in which

1. a count's entries cannot fit in the bytes that remain: with `n` the count and `r` the number
   of body bytes after it, `n * m > r`, where `m` is the smallest size an entry of that list can
   have (table below). This is checked **before** any memory is reserved for the list, so the
   memory a body can claim is bounded by its size;
2. `sci_version` or a transaction type is not a value the block's header version knows (§9; an
   unknown one has no known layout);
3. any field, of fixed or of variable length (a public key, an
   oracle key list, a snapshot's lists or its signatures, one for each set bit of `signers`),
   runs past the end of the body;
4. any byte is left over after the last transaction.

| list | smallest entry `m` in header version 1 | why |
|---|---:|---|
| split | 36 | `addr` and `weight` |
| snapshots | 60 | no confirms, no entries, no signature |
| confirms, inside a snapshot | 37 | `user_id`, `addr` and `how` |
| entries, inside a snapshot | 16 | `user_id`, `milli` and `team` |
| transactions | 2,431 | an oracle set with `count` 0: `type`, `n`, `k`, `count` and `sig` |

`m` is the smallest size that can be **framed**, not the smallest that is allowed. An
oracle set `count` of 0, and a snapshot whose `ver` is not 1, break content rule 7,
not a framing rule: a body that holds one is framed, gets its body root, and is then refused
with `E_CANON`. (Under `sci_version` 1 a snapshot has the layout of 08 §3.2 whatever
its `ver` byte says.) Rule 1 is only an early
exit. It MUST NOT reject a body that can be read entry by entry to its last byte, and a body
that passes rule 1 and then runs out of bytes fails by rule 3. All four rules give the same
code, so it does not matter which of them an implementation reports.

A body that cannot be framed has no body root (§6.4) and so cannot be the body a header commits
to.

**Content** (02 §5.0, `E_CANON`), checked after the body root has matched. A decoder MUST reject
a body in which

5. a count is larger than its stated maximum (the counts inside a snapshot included);
6. a list is not strictly ascending where this file or 08 §3 requires it;
7. a `weight`, an oracle set's `k` (2) or `count` (3),
   a snapshot's `ver`, `kind` or `project`, a confirm's `user_id` or `how`, or an entry's
   `milli` is outside its listed values.

The split matters for 02 §1. A framing failure says only that these bytes are not the committed
body. A content failure is found in the committed body itself, and is final for the block.

There are no optional fields, no variable-length integers, and no padding. Decoding an accepted
body and encoding the result MUST give back the same bytes, in every implementation.

## 9. Versions

`VERSION_SCHEDULE` (06 §1) is a list of `(height, version)` pairs, strictly ascending in both, the
first at height `GENESIS_HEIGHT`. `version_at(h)` is the version of the last pair whose height is
`<= h`. `header.version` MUST equal `version_at(header.height)`. goosecoin-3 starts with the
single pair `(GENESIS_HEIGHT, 1)`.

A later rule change, whether it loosens or tightens the rules, ships as the next version number
with an activation height fixed in a release:

- From that height, blocks MUST carry the new version and follow the new rules.
- A version states which `sci_version` values and which transaction types it knows, with their
  layouts and smallest sizes (§8). Where a version says nothing about these, the lists of the
  version before it stand. Version 1 knows `sci_version` 1 and types `0x01` and `0x04`.
- A version may define a one-time change to the state (for example to move the science records
  to a new form). Let `S` be the state after the parent of the version's
  first block, and `S'` the state after the change. **In that block, every check of 02 §6 and
  every step of 03 uses `S'` wherever the text says `S`.**
- A node that has not been upgraded sees those blocks as invalid (`E_VERSION`) and does not
  follow them; it never follows blocks it cannot fully check. There is no miner signalling.
- If some miners keep producing blocks of the old version, a node that has not been upgraded
  follows those. Old and new rules then run as two chains with the same `CHAIN_ID`, and a payment
  or admin entry signed for one can be replayed on the other. A rule change therefore needs every
  miner and every node to upgrade before the activation height. 07 §5 says what a node does when
  it sees that it has been left behind.
- A block refused with `E_VERSION` is remembered as bad only as long as the node's software and
  `VERSION_SCHEDULE` stay the same. After an upgrade those marks are cleared.
- Adding a version never changes the first block or `CHAIN_ID` (06 §3). No restart of the chain
  is needed, and existing signatures stay valid.

## 10. On the wire and in files

Between nodes, and between a node and its helpers, a header, a block, a transaction or
a snapshot travels as the **lowercase hex** of its bytes: characters `0-9a-f` only, even length, nothing else (no
prefix, no blanks, no uppercase). Decoders MUST reject anything else rather than repair it.

JSON views of a block or transaction are for people and for the explorer. They are produced from
the bytes and are never turned back into bytes for hashing or signing.
