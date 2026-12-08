# 07. Node policy that both nodes share

Nothing in this file decides whether a block is valid. It is still written down, because the
Python node and the Rust node run side by side for months, and a difference here would make them
follow different chains for reasons that are not bugs in either.

Items marked **shared** MUST be the same in both nodes and are tested as a pair. The rest is
guidance, to be completed when the Rust node is designed in detail (Phase 3).

## 1. Blocks from the future (shared)

- A node does not connect a block whose `time` is more than `FUTURE_LIMIT = 120` seconds ahead of
  its own clock. It keeps the block aside and tries again when its clock has caught up.
- A block is held only after its header has passed 02 §2 and §3, proof of work included.
  Otherwise cheap fakes could push honest blocks out of the hold list.
- A held block is **never** marked invalid for its time, and its sender is not penalised for it.
- A block more than 2 hours ahead is not kept at all. The node can fetch it again later.
- The hold list is bounded: at most 64 blocks, one entry per block id. When it is full, the block
  whose `time` is furthest ahead is dropped first.
- **Clock check.** For each peer that it chose itself (outgoing connections) a node keeps how
  far that peer's clock was ahead of its own at the moment the peer last stated it, a negative
  number when it was behind. Once it has that number for at least 8 such peers, it sorts them
  and takes the middle one (with an even count, the lower of the two in the middle). If that
  is more than 60 seconds away from zero, it warns its operator. It does not adjust its clock
  from peers, and it does **not** stop building blocks on that evidence: peers can lie, and a
  pool that stopped on their word could be halted by anyone.
- A builder with a fast clock makes blocks that other nodes hold back until their own clocks
  catch up, at most `FUTURE_LIMIT`. Operators of block builders keep their clocks synchronised.

## 2. Best chain and reorg limit (shared)

- A node builds on, and reports as its tip, only a **fully valid** chain: every block on it has
  passed all of 02. It follows the fully valid chain with the most chain work (04 §4). On equal
  work it keeps the chain it has, which is the one whose blocks it fully checked first. When
  headers came does not count.
- **The reorg limit.** `REORG_LIMIT = 2,880` (1,440 until the 30-second blocks of 2026-12-02). Let `fork` be the last block the node's chain and
  another chain have in common, and `own` the chain work of the node's blocks above `fork`
  (04 §4). The node refuses the other chain if `own > REORG_LIMIT * work(fork)`, whatever the
  other chain's work. It raises an alarm for the operator and keeps its chain. `work(fork)` is
  `2^256 // (be(fork.target) + 1)`, also when `fork` is the first block. With steady difficulty
  that is a depth of `REORG_LIMIT` blocks, about one day.
- **When the limit is judged.** Twice, each time with the node's own chain as it is at that
  moment: when headers of the other chain are offered, before any proof of work (§5), and
  again when the other chain's blocks have been fully checked and the node would switch. A
  chain that was within the limit when its headers came and is beyond it when its blocks have
  been checked is refused then. Catching up (below) is judged the same way: what counts is
  whether the node is catching up at the moment of each judgement.
- The limit counts work, not blocks, for this reason. Anyone can build on an old block with
  times far apart, so that the difficulty falls to the easiest allowed after a few dozen blocks'
  worth of work, and then add blocks at almost no cost (REVIEW-LOG, N-Q1). A node that was
  switched off for a day and a half, or a new one, connects such a branch if it hears it
  before the real chain. Under a limit that counted blocks it would then refuse the real chain
  for good. Such a branch has little work above the fork however many blocks it has, so under
  this limit the node can always leave it for the real chain.
- A node keeps what it needs to leave its chain at every block where the limit still lets it.
  After a branch of the kind above that can be more than `REORG_LIMIT` blocks down.
- This limit can split the network after a very deep reorg: nodes that were online refuse it, and
  a node that starts later sees only the longer chain. Releases therefore carry checkpoints
  `(height, block id)` and a minimum chain work. A checkpoint is applied to **headers**: a
  header at a checkpoint height whose id differs from the checkpoint is refused, with
  everything built on it, before any proof of work. A node that is started with a checkpoint
  which its own stored chain contradicts gives up its blocks from that height on and raises
  an alarm for the operator. It does not store that verdict: started again with other
  checkpoints, it judges those blocks afresh. A node is **catching up** until the chain work of its tip has
  reached the minimum and its chain holds the highest checkpoint: it builds no blocks (§3),
  it tells wallets and peers that it is not in step, and the reorg limit does not apply to
  it, so that it leaves its chain for any valid chain with more work. Without the second
  condition a node that had followed a chain which a later release refuses could be held on
  the rest of that chain by the limit. The minimum is reached by checked blocks
  only. Work that headers merely claim does not count: headers one second apart claim any
  amount of it without a single hash (REVIEW-LOG, N-Q1).
- **Side branches.** Headers that fork off the node's own chain are taken only as one sequence
  that starts at the fork point. One header, or one whole block offered with its body, is a
  sequence of one. Before any proof of work is computed, the node runs checks
  02 §2 on the whole sequence. If one header fails them, the whole sequence is dropped, the
  headers before it too, and the peer may be penalised (§5). If one is more than 2 hours
  ahead (§1), the sequence is dropped and nobody is penalised. The checks cost almost nothing
  and fix every target, so the node can add up the chain work the sequence would have. If
  that total is not more than the chain work of the node's own tip, the sequence is dropped:
  nothing is stored, no proof of work is computed, nobody is penalised. Otherwise the node
  checks the proofs of work in order. At the
  first failure it drops the whole sequence, stores nothing of it, and may penalise the peer:
  the headers before the failure can be cheap ones, and what they claim rests on the ones
  after it. Only when every proof of work has passed does the node store the headers, ask for
  the bodies and check the branch fully.

  Headers that build on a stored block which is not the node's tip are judged in the same way,
  with the chain work of that block added to what the sequence would have. So while a branch
  that was accepted is ahead of the tip and its bodies are still being fetched, headers that
  extend it are taken one at a time. A branch that is not ahead grows only by a sequence that
  puts it ahead: one more cheap block on a branch that lost is dropped like any other sequence
  that is behind, and nothing of it is stored. The reorg limit is judged for these headers
  too, before any proof of work, with `fork` the last block that the stored branch has in
  common with the node's chain.
- **What is kept of side branches.** Headers and blocks that are not on the node's chain are
  kept within a bound of the node's own, a number of blocks and a size. When it is passed,
  the leaf with the least chain work goes first; a leaf is a block that no kept block builds
  on. So a weak branch is taken off from its end, and the branch that is ahead goes last.
  Nothing is lost for good by that: a branch that comes to be ahead is offered again as a
  sequence from the fork point. The bound never removes a block of the node's own chain.
  Two more things it never does. It does not count, in its number of blocks, the kept chain
  with the most work when that is ahead of the node's tip: that is the chain whose bodies the
  node is fetching, the way it catches up, and it is bounded by the proof of work of its
  headers and by the number of headers without a body that a node keeps (its bytes still
  count). And it never removes a header that the same offer has just taken: the bound is met
  again by the next offer.

  The reason: with only "time greater than the parent's" as a rule, someone can choose the times
  on a side branch so that its difficulty falls to the easiest allowed after a few dozen blocks'
  worth of work, and then produce headers at a tiny fraction of the normal cost. Such a branch
  never has more work than the real chain, so this rule never stores or checks it.

**The bridge guardian** is part of this policy (ISSUES B1):

- it runs its own full node and trusts no other;
- "20 confirmations" means about 20 minutes of the whole network's hash power, which on a small
  chain is cheap to out-mine. The value the guardian mints within any window MUST stay below what
  it would cost to reorg that window;
- any reorg deeper than its confirmation depth is an alarm and pauses minting until a person
  looks.

## 3. Building a block (shared)

A block producer (a solo node or the pool) MUST build blocks that every node accepts:

- A node that is catching up (§2) or whose version alarm blocks (§5) builds no block. It gives
  no block template to anyone, its own miner and a pool's members included.
- `time = max(own clock, parent.time + 1)`. A parent with time `2^64 - 1` cannot be built on;
  a node never follows such a block (04 §3).
- A block producer hands out no work (its own miner, the pool's `/pool/work`) at height 0 while its
  clock is earlier than the genesis time. The answer is a plain "not yet" (`not_ready`) and the
  caller tries again. Above height 0 work goes on even when the tip is a little ahead of the clock
  (`FUTURE_LIMIT`), so that no one can make honest miners wait by stamping a block ahead. This is
  policy, not a chain rule: the template itself is still built as above, and `FUTURE_LIMIT` does not change.
- `target = next_target(parent)`.
- It runs every check of 02 on its own block template before handing out work.
- At most `MAX_NEW_MEMBERS` of the block's members may be addresses that are not yet in the
  state (02 §6.1). A pool with more newcomers than that brings them in over the following
  blocks.
- A block producer does not write anyone's science credit. It includes what others signed:
  - **The snapshot.** If a snapshot is waiting or kept aside (§4) that passes 08 §4 against
    the parent's state, with the block's own `time` in the place of `header.time`, it goes
    into the block. Of two that pass, the one that §4 ranks first. A producer does not hold
    a valid snapshot back.
  - **Admin entries** are taken before sends, in the order of their nonce.
- Sends are taken from the waiting list in fee order, keeping each sender's nonces in order.
  On equal fee the one that has waited longest goes first.
  Every transaction is re-checked against the running view exactly as in 02 §6. One that
  fails is left out of the block, and it leaves the waiting list together with the same
  sender's later nonces.
- A producer cannot change a snapshot; it can only leave it out. What a
  producer with most of the hash power gains by that is in 04 §5.

## 4. Waiting transactions (mempool, shared in outline)

- A transaction is accepted only if it passes 02 §9 against the node's state **plus the
  transactions of the same sender already waiting**: the nonce continues the sequence and the
  balance covers all of them, each its amount and fee.
- Bounds for sends: at most 5,000 and 16 MiB in total, at most 16 per sender, each dropped 24
  hours after the node took it. When a send is dropped, for its age or to make room, the
  same sender's later nonces go with it, because they no longer continue the sequence.
- A second send with the same sender and nonce replaces the first only if its fee is
  higher. The replacement starts its own 24 hours.
- **A full list.** A new send gets in only if its fee is higher than the lowest fee waiting.
  The send with that fee leaves, of equal fees the one taken last, and this repeats until
  the new one fits. If, before it fits, the lowest fee left is not below its own, nothing
  leaves and the new send is refused.
- **After a switch** to another chain, the transactions of the blocks given up are judged
  again on the new state, without a second signature check. Those that pass wait again and
  count as taken at the moment of the switch. The bounds hold then as well: where they would
  be passed, the lowest fee leaves first, as in a full list.
- **Admin entries** wait apart from these bounds: at most 8, and a ninth is refused. They
  do not expire (§7).
- A wallet's quote of a send is its amount plus its fee. There is no maturity tax (g,
  2026-12-01), so the quote does not change with the block in which the send lands.
- **Snapshots.** A node keeps one waiting snapshot: of those that pass 08 §4 against its state,
  the one with the latest `export_time`, among those the one with the highest `base_height`,
  and among those the one it saw first. (Two different snapshots of one export can both be
  validly signed, 08 §9.) A snapshot that stops passing (08 §4.2 lists what can cause that)
  is dropped.

  A snapshot that fails only because its `export_time` is later than the tip's time, and is
  not later than the node's own clock, is **kept aside**: one such snapshot, chosen by the
  same order. It is not waiting, and the node does not pass it on. After every new tip it is
  judged again, and then it waits or is dropped. A producer looks at it when it builds a
  block (§3). Without this a snapshot offered once, while the last block is older than the
  export, would be refused by every node and lost.

## 5. Talking to peers (shared in outline)

- Blocks, headers, transactions and snapshots travel as lowercase hex of their bytes
  (01 §10).
- On first contact two nodes exchange `CHAIN_ID` and refuse each other if it differs (06 §2).
- **Cheap checks first.** On a header the node checks 02 §2 before any proof of work, checks the
  proof of work before asking for or reading the body, and never spends RandomX work on a header
  whose parent it does not have.
- **Verdicts are remembered.** The outcome of 02 §2 and §3 for a header is stored by block id.
  A body offered for a header that is already known costs only its size check, framing and
  hashing (02 §4), never a second proof-of-work check, also not when the block is then
  checked fully: a node computes the proof of work of a block once for as long as it keeps
  the header. A header that failed its proof of work is remembered by id in a bounded list
  of the node's own. A header that failed 02 §2 costs almost nothing to judge again and
  need not be remembered.
- **Nothing unbounded before proof of work.** Headers with an unknown parent are kept in a
  bounded list (at most 8 per peer and 64 in total) after checks 02 §2.1 to §2.3. When the list
  is full, the entry that has been in it longest is dropped first. Side branches are bounded by
  the rule in §2. A header that forks off at a block where the reorg limit refuses the other
  chain (§2) is refused before its proof of work is computed, and so is a header that builds
  on a stored branch which forks off at such a block.
- **Missing bodies.** A header without its body is not part of the node's chain (§2). The node
  asks at most 3 peers at a time for a missing body, and never asks a peer for a body while its
  ask for it is open. An ask that ends without the body (an error, no answer in time, an answer
  without it) frees its place at once: a peer not yet asked for that body comes first, and the
  same peer is asked for it again only after a wait that doubles with each such failure, up to a
  bound of the node's own. So one failed answer does not stop a node that has a single peer,
  and no peer is asked for the same body over and over. The node forgets the header after 24
  hours without a body. It can learn the header again later. A body that fails 02 §4 says nothing about the block (02 §1): the node drops the
  body, may penalise the peer, and still accepts the header with its real body.
- **Penalties.** Where this file says that a node may penalise a peer, the node does so only
  for what the peer's bytes show whatever the node's own tip, state or clock is:
  - bytes that are not what they were offered as (02 §9, last paragraph);
  - a header that fails a check of 02 §2 other than 2.5 against its own parent, or its proof
    of work;
  - a body that fails 02 §4 for its header, and a block that fails any later check of 02;
  - a transaction that fails with `E_TX_AMOUNT`, `E_TX_FEE`, `E_TX_ADDR`, `E_TX_KEY`,
    `E_TX_SIG` or `E_ADMIN_SIG`, and a snapshot that fails with `E_SNAP_ADDR`.

  Nothing else costs a peer anything: not `E_VERSION` (the node's own software may be the old
  one), not a parent that is unknown or invalid, not a nonce, a balance or a time that
  depends on the last block the peer has seen, and not a snapshot's signers or signatures,
  which depend on the oracle set in the node's state. How many points a fault costs, and
  what a count of points leads to, is each node's own. The two nodes agree on which faults
  cost points at all.
- **RandomX keys.** Let `e` be the epoch of the node's tip, `tip height // EPOCH_BLOCKS`. A node
  keeps or builds RandomX data for the epochs `e - 1`, `e` and `e + 1` only. It does not build
  data for any other epoch because a peer sent a header from it; such a header waits until the
  tip has moved. While a node catches up, its tip moves forward and the epochs follow it in
  order. There is one exception. For a side branch that has passed the tests of §2 that come
  before the proof of work, the node builds the data for the epochs of that branch's headers,
  in order from the fork's, and still holds data for at most three epochs at a time. With
  steady difficulty that is never an epoch older than `e - 1`, because `REORG_LIMIT` is smaller
  than `EPOCH_BLOCKS` (06 §1). It is an older one only when the node leaves a branch whose
  difficulty was walked down (§2).
- **Versions.** On first contact two nodes also exchange a hash of their `VERSION_SCHEDULE` and
  warn their operators if it differs. A node that sees headers which fail only check 02 §2.5
  (`E_VERSION`) and would otherwise, proofs of work included, have more work than its own chain
  raises an alarm and logs it, because its software is probably out of date (01 §9). The alarm
  stops the node building blocks only while those headers form a chain with more work than its
  tip by more than a margin of the node's own, a few blocks' worth (the Python node: 6 blocks of
  the tip's work): then the network has really moved on. Within the margin the node goes on
  building, so one cheap header of a newer version stops nobody. The alarm is judged again when
  the tip moves and when more such headers come, and it goes away by itself once no such chain
  has more work than the tip. The operator sees it, and whether it stops building, in the
  node's local status.
- Request sizes, rate limits, timeouts and the largest header sequence are fixed in the Phase 3
  design. They must exist on every endpoint.

## 6. Pool mode

- A pool gives each miner its own `extranonce`, so that one miner's work cannot be handed in by
  another. Miners change only `nonce` (8 bytes at byte 186 in header format 1, 4 bytes at byte 39 in
  format 2, 01 §5).
- The pool's choice of split members and weights is pool policy. The chain only limits their
  number and form (01 §6.1).
- A pool no longer reports credit or labels for its members; the chain takes both from
  snapshots (08). A pool that signs in its members uses a signature from the member's
  address over a message that names the `CHAIN_ID`, the pool and an expiry time, with its own
  context (01 §4).
- Sign-ups do not pass through a pool or a node: the wallet sends its request to the oracles (08 §10).
- The pool's own address is booked for science credit only in blocks it is a member of: its
  split names it, or the split is empty (08 §5). On goosecoin-2 its credit is also written
  down when it is only the block's miner. An operator who wants science pay for the pool's
  address mines into its own split.

## 7. Admin tooling

- The tool that signs admin entries never signs two different entries with the same nonce `n`.
- An admin entry has no expiry: once signed it can be included at any later time while its nonce
  is the next one. The admin signs the next entry only after the previous one is in the chain.
- The admin key names the oracle keys and does nothing else (a temporary stopgap, 08 §3.3). A
  new oracle set starts to sign only `ORACLE_DELAY_BLOCKS` blocks after its entry is in the
  chain (about 7 days), so a stolen admin key cannot take over the science payouts unseen, but
  it can after that delay if nobody reacts (ISSUES A1, O1). It is kept on g's own machines,
  as the oracle keys are (06 §1).
- Before signing an oracle set entry the tool shows every key of the new set and the height at
  which it would start.

## 8. Local interfaces

Not chain rules, but required for a node that holds keys or can send coins:

- every local endpoint that can spend, reveal a key or change settings needs a per-install secret
  token and checks the `Host` and `Origin` of the request;
- key files are readable by their owner only;
- no interface returns a private key to a web page.

## 9. Mini wallets

A Mini wallet runs no node and asks a server for balances. With the state fingerprint as it is
(05 §4) the server cannot prove a balance, so the wallet shows server values as reported, not
verified, and never treats a payment as final on a server's word alone for large amounts
(ISSUES R1).

## 10. The oracles

What the oracles fetch, how they build and sign a snapshot, and what they publish is shared
behaviour between them, not node policy. It is written in 08 §9, and what wallets send them
in 08 §10. A node never contacts the science project or an oracle; it only takes finished
snapshots.
