# GOOSECOIN rulebook: goosecoin-3

**Status: mainnet goosecoin-main is live** (its values are in file 06; goosecoin-3 was the test
network, and its coins have no value). This folder is the rulebook of both. Nothing in this folder
changes the running goosecoin-2 chain. A change to these rules needs g's approval and a block height.

Revision 3 writes in what g decided on 2026-11-30: quantum-safe signatures alone, verified science
credit from launch day (file 08), and goosecoin-2 balances carried over with no deadline to claim
them. **The carry-over is withdrawn: g decided on 2026-12-02 that goosecoin-3 starts with fresh
balances (file 09).** **Review 3 of revision 3 is done: three advisors, 47 findings, every one in
REVIEW-LOG. g then decided five points the review had raised (ISSUES O2, O3, O5, O6, O8). Review
3b, two advisors, read the text changed by those decisions, most of file 08: 20 findings, all in
REVIEW-LOG and all worked in. The fixes changed three rules and most of what the fetchers do. The
same two advisors then checked the fixes: the three rules hold and the old attacks fail, and they
found 12 new points in what the fetchers do, three of them serious. Those are worked in as well.
A second check of that round found one more serious point and twelve smaller ones, all worked
in; the fix for the serious one worked in the advisor's model. A third round on the wording of
that fix found one serious gap in it, closed, and smaller points. The Python rules library in
`chain3/` implements revision 3 and two advisors have reviewed that code (REVIEW-LOG, last
section); it is a library, not a node. Payouts have been measured only in an advisor's model,
not with a real node, and what the fetchers do has not run as a program. One point waits for g
(ISSUES O6). On 2026-12-01 g removed the dev fund and the maturity tax; the text and the library
follow that, and the library also spreads the first payout as g decided (ISSUES O7).**
Revision 2, which the library implemented before, is commit 2a42f18.

This folder is the single written source of the chain rules for goosecoin-3. The Python node and the
Rust node are both built from it and tested against each other. If the code and this text disagree,
that is a bug to resolve here first, in writing, and then in the code.

## In plain words

goosecoin-3 keeps the economics g chose and makes the rules exact enough for two independent
programs to agree on every block.

What stays the same:

- RandomX mining on ordinary CPUs.
- The reward curve: each block pays a fixed slice of the coins not yet mined (the slice is
  1 / 4,549,684 as on goosecoin-2).
- The science payouts: daily, by science credit, with the goose pool share dripping out faster for
  steady miners. The way credit gains are turned into payouts is unchanged; where the credit
  numbers come from is new (below).
- The length of a payout "day": one hour on the test chain, as today (120 blocks of 30 seconds).
  On mainnet it is planned as a real day. The vault hold and the vault drip are real time on both.

What g changed on 2026-12-02 (below) replaces the block time, the cap, the split, the vault hold,
the fee and the blacklist of goosecoin-2.

What changes, approved in principle on 2026-11-30 and listed one by one in
[CHANGES-from-goosecoin-2.md](CHANGES-from-goosecoin-2.md):

- Whole numbers only. No fractions anywhere in the rules, so two programs cannot round differently.
- One exact byte layout for blocks and payments. Hashes and signatures are made over those bytes.
- Every block carries a fingerprint of all balances, so a node that disagrees finds out at once.
- Block times must strictly increase. This closes a way to cheat the difficulty.
- The first block and the starting difficulty are fixed in advance.
- A block is checked completely before any of it is applied.
- Written limits for everything a block can contain.
- Quantum-safe signatures (ML-DSA-44), from the first block.

Decided by g on 2026-11-30 and new in revision 3:

- **Verified science credit.** Block finders no longer write down anyone's science credit. The
  numbers come from Kessler@Home's public statistics, signed by two of three fetchers that g
  runs. A wallet asks the fetchers to link its address to a Kessler account, credit counts
  only while the account is on the GOOSECOIN team, and as today it is turned into pay only
  through blocks the address helps to mine (file 08).
- **A 48-hour credit window** on goosecoin-3 and its test chain, in place of 7 hours, so
  that one window always holds two of Kessler's daily files (g, 2026-12-02; it was 12 hours
  from 2026-11-30). The mainnet plan keeps 7 days.
- ~~Old GOOSE carries over.~~ Withdrawn on 2026-12-02, see below.
- **Quantum-safe signatures alone**, with no second signature beside them.
- **The first payout is spread** over 24 payout days, so that the coins piled up before it do
  not all go to the first account with a gain (ISSUES O7).

Decided by g on 2026-12-01:

- **No dev fund** on pool payouts and vault releases: they are paid whole. There is no treasury address. (On 2026-12-02 g added a dev share of the block reward and of the fee, below.)
- **No maturity tax.** A coin can be sent as soon as it arrives, at no cost but the fee.

Decided by g on 2026-12-02:

- **Fresh balances.** goosecoin-3 starts empty at height 0. Nothing carries over from goosecoin-2:
  no old addresses, no claim, no Ed25519 check (file 09).
- **No blacklist.** The admin key can no longer bar an address from science rewards or take back
  its unpaid vault coins: no rule lets anyone censor an address. The admin key's one power left is
  choosing the fetcher (oracle) keys, with 7 days' notice; g kept that over locking them at launch. It is a
  temporary stopgap: g wants no admin powers on the chain, and keeps this one only until a better
  way to replace a fetcher key is found (08 §3.3). The admin key cannot replace itself.
- **Science vault: 1-day hold, then a 3-day drip**, the same for everyone (was 7 + 7 days; changed on
  2026-12-04 to a 12-hour hold and 24-hour drip).
- **10,000,000 GOOSE** cap (was 1,000,000) and **30-second blocks** (was 60). The reward divisor
  stays 4,549,684, so a block pays 2.1980 GOOSE at the start and the half-life is about 3 years
  (g's pick). Every other rule counted in blocks is doubled so that it keeps its real time.
- **The split:** 1% of every reward to a dev wallet of g's first, then 20% to the miners, 30% to
  the goose pool and 50% to the science vault (was 10 / 20 / 70 with no dev share). This takes
  back the "no dev fund" of 2026-12-01 for the block reward only. **The main chain has no dev share**
  (g, 2026-12-08, `DEV_SHARE` 0 in 06 §1): there every reward is split 20% / 30% / 50% and every fee
  70% to the goose pool and 30% burned.
- **Fee 0.01 GOOSE** at least (was 0.0001), split 40% to the goose pool, 30% to the dev wallet and
  30% burned.

One limit came out of the security review of the first draft: at most 16 brand-new addresses
join the split per block. g said yes to it in principle on 2026-11-30. A limit on credit entries
per block went away with self-reported credit, and an expiry of science credit records was taken
out again after the second review showed that it would cost some people real pay and protect
little; g confirmed that on 2026-11-30. Revision 3 brings a few new bounds of its own that g has
not seen yet. All of this is explained in [ISSUES.md](ISSUES.md).

## Files

Read them in this order.

| File | What it fixes |
|---|---|
| [01-types-and-encoding.md](01-types-and-encoding.md) | Numbers, hashes, addresses, keys, and the exact bytes of a header, a block body and each transaction |
| [02-validity.md](02-validity.md) | Every check a block must pass, in order, with the reason code for each failure |
| [03-state-transition.md](03-state-transition.md) | What a valid block does to balances and the rest of the state, step by step |
| [04-difficulty-and-time.md](04-difficulty-and-time.md) | Proof of work, the difficulty rule, block times, chain work |
| [05-state-root.md](05-state-root.md) | What the state is, how it is tidied, and how its fingerprint is computed |
| [06-parameters.md](06-parameters.md) | Every number, per network, and the first block |
| [07-node-policy.md](07-node-policy.md) | Behaviour that is not a chain rule but that both nodes must share |
| [08-science-credit.md](08-science-credit.md) | Verified science credit: links between an address and a science account, signed credit snapshots, the keys that sign them, and how a payout day reads them |
| [09-fresh-balances.md](09-fresh-balances.md) | goosecoin-3 starts with fresh balances: what the withdrawn carry-over was and what was taken out |
| [ISSUES.md](ISSUES.md) | Open questions to settle at or before gate G0 |
| [CHANGES-from-goosecoin-2.md](CHANGES-from-goosecoin-2.md) | Every difference from the chain that is running today, in plain words |
| [REVIEW-LOG.md](REVIEW-LOG.md) | Every review finding and what was done about it |

Test vectors (work package 1.3) are in `spec/vectors/`; the README there says how they are laid
out and what a runner does with each. They are written by the generator of the Python rules
library (`chain3/vecgen/`) from this text as it stands, and are made again whenever the text or
the library changes. Like the text, they are a draft until gate G0. They are the only tests that
count for a gate.

## How this text is written

- "MUST" marks a chain rule: a block that breaks it is invalid for every node, forever.
- "Policy" marks node behaviour that can differ without splitting the chain. Policy that both
  nodes must still share is in file 07.
- Every rule that needs more than 64 bits says so.
- Section numbers are stable. Tests and review findings refer to them, for example `03 §4.3`.

## Who may change this folder

Only the lead, and only through a pull request that g merges. Builders cannot edit `spec/`.
The one exception is `spec/vectors/`: its files are written by the generator and by nothing
else, and a check on every change makes them again and compares. Its README is the lead's.
A change after gate G0 is a rule change and needs g's approval, a new header version and an
activation height (01 §9).
