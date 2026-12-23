# What changes from goosecoin-2 to goosecoin-3

Written for g, in plain words. Each row says what happens today, what the rulebook says, and what
anyone would notice. "Approved rule" refers to the 13 rules in the build plan that g approved in
principle on 2026-11-30. The exact text is what gate G0 approves.

An independent review ran today's node and a model of this rulebook side by side for 253,000
blocks and 327,000 payments. Every difference it found is in this file.

**Revision 3** adds what you decided on 2026-11-30: quantum-safe signatures alone, verified
science credit from launch day, goosecoin-2 balances carried over with no deadline to claim
them (withdrawn on 2026-12-02: goosecoin-3 starts with fresh balances, row 15), and a credit window of 12 hours on the test chain, 48 hours since 2026-12-02 (rows 14 to 17 below). The third review
measured what those rows do to pay in a model of its own, not with the real node; its numbers
are in the rows and in ISSUES. What you decided last (sign-ups through the fetchers, totals
that can be corrected, the 7-day move) has been written in and read by two advisors (review
3b). Their 20 findings are worked in. The same two advisors then checked the fixes in three
rounds. The block rules held each time. Each round found further points in what the fetchers
and wallets do: 12, then 13, then 7 small ones, all worked in (REVIEW-LOG). None of it has
run on real fetcher programs yet.

**On 2026-12-01** you removed the dev fund and the maturity tax (rows 18 and 19), and the rules
library now spreads the first payout as you decided on 2026-11-30 (row 20, ISSUES O7).

**On 2026-12-02** you changed six more things (rows 21 to 26): no blacklist, a 1-day vault hold
with a 3-day drip, 30-second blocks, a 10,000,000 GOOSE cap with a 3-year half-life, a 1% dev
share of every block reward with a 20 / 30 / 50 split of the rest, and a 0.01 GOOSE fee split
40 / 30 / 30 between the goose pool, the dev wallet and the burn address. Every pay figure in
this file that was measured in a model (rows 16 and 17, N1, section 4) was measured with the old
values: 60-second blocks, 10 / 20 / 70 and a 7-day vault hold. With the new values they have not
been measured yet.

## 1. Not changed

RandomX mining, the reward divisor (4,549,684),
daily payouts by science credit with the 40 credit per second cap and the 1
credit floor (how far they look back is row 17), the steadiness drip (20% a day plus up to 80% for
steady miners), address format (`goose1...`, 64 characters) and the way a wallet makes its key
from its secret (both from PR #18). The way gains are turned into payouts is also unchanged; where
the credit numbers come from is row 14.

A payout "day" on the test chain stays one hour, as today: 120 blocks of 30 seconds (mainnet plan:
2,880 blocks, a real day). Where this file says "daily" or "a day" about payouts it means that
payout day. The vault hold (12 hours) and drip (24 hours) are real time.

## 2. Changed on purpose

| # | Today (goosecoin-2) | goosecoin-3 | What you would notice | Approved rule |
|---|---|---|---|---|
| 1 | Some amounts use decimal fractions inside the program | Whole numbers only; science credit counted in thousandths | Some amounts differ by 1 base unit (0.00000001 GOOSE). See section 3 | 1 |
| 2 | Blocks and payments are text (JSON); hashes are made over that text | One exact byte layout; hashes and signatures are made over the bytes | Nothing in the wallet. Old blocks and old signed payments are not valid on the new chain | 2 |
| 3 | A block does not say what the balances should be afterwards | Every block carries a fingerprint of the full state | A node with a wrong balance stops at once instead of drifting | 3 |
| 4 | A block's time must be later than the middle one of the last 11 | A block's time must be later than its parent's | Nothing. Closes a difficulty cheat (from more than eleven times the blocks down to at most 1.2 times, and only for a miner who has most of the hash power and shuts everyone else out) | 4 |
| 5 | The first block is mined like any other; the first two difficulties are picked by whoever starts the chain | The first block and the starting difficulty are fixed in every program. The first block pays no reward | The first reward is in the block after the first one | 5 |
| 6 | A block is checked, then applied in a second pass that recomputes some amounts | A block is checked fully, then applied in one go, or not at all. Each rejection has a named reason | Nothing | 6 |
| 7 | Several limits are unwritten or loose: label text, credit size, and a block's miner or a split member can be almost any text, even `science-vault` | Every limit is written (06 §1). Miners and split members must be real addresses. Blocks no longer carry labels (row 14) | The explorer shows the Kessler account number an address is linked to, from the chain | 7 |
| 8 | Each block repeats the reward split, the day's payout list and the vault list | Blocks no longer carry these; every node computes them | Smaller blocks. The explorer shows the same numbers, computed | 8 |
| 9 | Ed25519 signatures (goosecoin-2) | ML-DSA-44 quantum-safe signatures alone (your decision of 2026-11-30), one pinned library, key sent only with an address's first payment. No old Ed25519 key is checked anywhere | Payments are about 2.5 KB instead of about 0.3 KB | 9 |
| 10 | No rule for how rules change later; the science section has one fixed form | Rule changes ship as a numbered version that starts at a fixed block; the science section is versioned | Lets later rule changes arrive without another restart | 10 |
| 11 | The maturity tax is checked on the balance before the block and then worked out again after the block's payouts. When a vault drip arrives in the same block, that second pass counts the drip as spent first: this payment is taxed less than quoted, but more of what is left counts as fresh, so the next payment within 48 hours is taxed more | There is no maturity tax any more (row 19), so there is nothing to work out twice | Nothing is burned on a send, and the wallet's quote is the amount plus the fee. Example in section 5 | 11, replaced by your decision of 2026-12-01 |
| 12 | At most 100 pool members can be paid in one block | 1,024, if the speed test passes (ISSUES L1) | Large pools pay every member in every block | 12 |
| 13 | Up to 200 payments per block | 80 payments per block, 512 KiB | About 160 payments a minute with 30-second blocks (row 23), sized for the larger signatures | 13 |
| 14 | Whoever finds a block writes down the science credit of the people in it. Nobody can check those numbers, and they decide where 90% of every block goes | The numbers come from Kessler's own public statistics file. Three fetchers run by you download it, and two must sign the same totals. A wallet asks the fetchers to link its address to one Kessler account, and the owner proves the account by putting a short code into the Kessler user name. Credit counts only while the account is on the GOOSECOIN team, and it is booked for pay in the blocks the address helps mine (row 16). A total that Kessler lowers is taken over as a new starting point | One sign-up step in the wallet, and a code to paste into the Kessler name once. The link shows on the chain after Kessler's next file; Kessler makes one every 4 hours. A block finder can no longer invent credit. Pay amounts: rows 16 and 17 | your decisions of 2026-11-30 (ISSUES S1, O3, O6) |
| 15 | goosecoin-2 balances, locked pool payouts and held vault coins | goosecoin-3 starts with fresh balances: an empty chain at block 0. Nothing carries over and there is nothing to claim. The carry-over of revision 3 is withdrawn | Everyone starts at zero on goosecoin-3. Block numbers start again at 0, and `mined` counts only goosecoin-3 coins | your decision of 2026-12-02 (replaces your decision of 2026-11-30) |
| 16 | An address gets science pay only if it also mines. Today's pool writes credit down only in every 10th block, for the members of that block, and for its own address also when that address is not among them | Each time your address helps mine a block, in any block, the chain books the credit your Kessler account has earned on the team so far. No minimum amount of mining and no scaling. The pool's own address is booked only when it is in the split | Measured in a model. Pool members who are in most blocks: within about 5% of today. Small solo miners are paid where today they mostly are not, and that comes out of everyone else's share: in a test with as many solo miners as pool members, the pool members got 8.5% to 35% less than today. The pool's own address gets nothing unless it mines into its own split. Someone whose miner was off is caught up, within the cap, when they next help mine a block; an address that is in a block less than about once per window loses to the cap | your decisions of 2026-11-30 (ISSUES O5) |
| 17 | Payouts look back over 7 payout days, which on the test chain is 7 hours | 48 payout days on goosecoin-3 and its test chain, which is 48 hours, so that one window always holds two of Kessler's daily files (your decision of 2026-12-02; it was 12 hours from 2026-11-30). The mainnet plan keeps 7 real days | Measured in a model with 4-hour files: steady earners up to 40 credit per second get 1.9% less than today and nobody loses to the cap. With 7 hours, earners at 38 to 40 credit per second would have lost 3.6% to 7.1%. Those numbers are for the 12-hour window; 48 hours was not measured. A new account's pay builds up over 48 hours | your decisions of 2026-11-30 and 2026-12-02 (ISSUES O2) |
| 18 | 1% of every goose pool payout and of every vault release goes to the dev fund, an address of yours | No dev fund and no treasury address. Pool payouts and vault releases are paid whole | Science pay is about 1% higher | your decision of 2026-12-01 |
| 19 | Coins earned in the last 48 hours pay up to 2.5% when sent, falling to zero, and that tax is burned | No maturity tax. A coin can be sent as soon as it arrives, for the fee alone | Nothing is burned on a send | your decision of 2026-12-01 |
| 20 | The first science payout pays everything the pool and the vault have piled up, all to whoever has a gain that day | That pile is paid over 24 payout days with gains, an equal part each day on top of the usual pay (08 §6.1) | Everyone linked in the first day or so shares the pile; on the test chain one first account no longer takes it all | your decision of 2026-11-30 (ISSUES O7) |
| 21 | The admin key can bar an address from science rewards and take back its unpaid vault coins (the blacklist) | No blacklist. Nobody, the admin included, can bar an address or take back its coins. The admin key's one power left is choosing the fetcher keys, with 7 days' notice | Nothing for anyone who is not barred. Fake accounts cannot be stopped by the admin; your agents watch the chain instead | your decisions of 2026-12-02 (07:46, and the card at 08:16 that kept the fetcher swap) |
| 22 | Science vault coins are held 7 days, then drip out over 7 more | Held 1 day, then drip out over 3 more, the same for everyone. No trust score and no faster unlock for mining | Vault pay starts 6 days sooner and is all paid 10 days sooner | your decision of 2026-12-02 (card at 07:53) |
| 23 | A block every 60 seconds | A block every 30 seconds. Every rule counted in blocks is doubled so that it keeps its real time (payout day 120 blocks, difficulty window 60 blocks, RandomX key every 4,096 blocks, deepest reorganisation 2,880 blocks) | Payments confirm about twice as fast. How often two miners find a block at once has not been measured yet | your decision of 2026-12-02 |
| 24 | Cap 1,000,000 GOOSE; 0.2198 GOOSE in the first block; half-life about 6 years | Cap 10,000,000 GOOSE; 2.1980 GOOSE in block 1, about 6,330 a day; half-life about 3 years | Ten times the coins, mined twice as fast: about 2,062,995 GOOSE after 1 year, 6,850,197 after 5 and 9,007,874 after 10 | your decisions of 2026-12-02 (card at 08:05 for 3 years) |
| 25 | 10% to the miners, 20% to the goose pool, 70% to the science vault | 1% of every reward to your dev wallet first; then 20% to the miners, 30% to the goose pool and 50% to the science vault | Block 1: 0.0220 GOOSE to the dev wallet, 0.4352 to the miners, 0.6528 to the goose pool and 1.0880 to the vault. This takes back row 18 for the block reward only | your decisions of 2026-12-02 |
| 26 | Fee at least 0.0001 GOOSE, all to the goose pool | Fee at least 0.01 GOOSE: 40% to the goose pool, 30% to the dev wallet, 30% burned | A send costs 0.01 GOOSE: 0.004 to the pool, 0.003 to the dev wallet and 0.003 burned | your decision of 2026-12-02 (08:14) |

## 3. New since your approval of the plan

These came out of the security review of this draft. You said yes to them in principle on
2026-11-30. The second review then measured what they do to payouts, and the table below has the
corrected answers. Details and reasons are in ISSUES.md under the same names.

| name | What it is | What you would notice | Touches payouts? |
|---|---|---|---|
| N1 | At most 16 brand-new addresses can join the split per block | A pool with more than 16 newcomers in the same minute brings the rest in over the next blocks, about 30 seconds per 16 | Very slightly. A newcomer who waits misses its share of the blocks it waits for: at most about 0.0013 GOOSE for an hour's wait, under about 1% of its first week. The rest of the pool gets it. Matters mainly on launch day |

N2, a limit of 128 credit entries and 128 links per block, was in this table. It is gone in
revision 3, because block finders no longer write credit or links. What takes its place:

| name | What it is | What you would notice |
|---|---|---|
| Sign-ups go to the fetchers | Your decision of 06:56 UTC, in place of "20 sign-ups per block". A sign-up is not written into a block. The wallet sends it to the three fetchers, and the link reaches the chain inside their next signed snapshot | Nothing different in the wallet. A sign-up needs a real Kessler account. When more ask than one snapshot can take, the accounts with the most Kessler credit go first, so a made-up account has to have more Kessler credit than a real one to go ahead of it. What that still allows is in ISSUES O6 |
| One snapshot per block, up to 2,048 accounts | From the approved plan | Nothing while fewer than about 5,000 accounts are linked (ISSUES O4) |
| Accounts are listed in turn | **New, not seen by you yet.** When more than 2,048 accounts have new credit at once, the ones that have waited longest are listed first, and a new account starts at the end of the line | Nothing while fewer than 2,048 accounts have new credit at once. Many made-up accounts make everyone's turn come later; how much is measured in ISSUES O4 |
| 2,048 links per snapshot | **New, not seen by you yet.** How many sign-ups and moves one snapshot can confirm. It was 256 in the last draft | A launch-day crowd is linked together and not in groups 4 hours apart (ISSUES O7) |
| A sign-up request lasts 14 days | **New, not seen by you yet.** A signed request is good for about 14 days from the moment the wallet signed it. The wallet signs a new one by itself after 7 | Nothing |
| The fetchers wait 20 minutes before they sign | **New, not seen by you yet.** After each new Kessler file, so that the sign-ups it shows for the first time make the same file | Credit reaches the chain 20 minutes later. A sign-up does not slip by 4 hours. A new link shows up to about four and a half hours after the code went into the Kessler name |
| The fetchers take turns | **New, not seen by you yet.** One fetcher proposes each snapshot and the others rebuild every byte before they sign. If it is down, the next one takes over after 5 minutes. Every fetcher that signed a snapshot hands it to the network itself, and for each turn a fetcher works from the requests it had when the turn began | Nothing. One broken fetcher costs 5 minutes when it is its turn; checked in two models, not yet with the real programs |
| Sign-ups are public | **New, not seen by you yet.** The fetchers publish every request they used, so anyone can check them. That also shows which GOOSE address is paid for which Kessler account. The chain shows the same in every link | Your Kessler name and your GOOSE address can be matched by anyone |
| Moving an account takes 7 days unless the old wallet agrees | Your decision of 06:56 UTC. With the old wallet's signature the move happens with Kessler's next file. Without it the move waits 7 days, and the old wallet can cancel it | Moving between two wallets you hold: no wait. Lost the old wallet: 7 days. Someone with only your Kessler password cannot move your pay while your wallet is open (unlocked) and online at least once in any 7 days (ISSUES O8). A locked wallet warns you but cannot cancel |
| One try in 7 days | **New, not seen by you yet.** A move without the old wallet's signature can be started once in 7 days for one account. It stops made-up accounts from asking again every 4 hours, and a thief from trying again right after a cancel | If your old wallet cancels a move you started yourself from another wallet, the next try waits 7 days. The wallets warn you first |
| One rise counts for at most one window's cap | **New, not seen by you yet.** A single jump of a Kessler total counts for no more than the most one window can pay | Nothing. No payout changes. A wrong total can no longer fill an account's counter for good |
| A credit total can be corrected downward | Your decision of 06:56 UTC | Nothing in normal use. A wrong total no longer freezes an account (ISSUES O3) |

**S3, taken out again.** The draft also had an expiry of science credit records after about 8
days without a rise. You were told it "touches payouts a little". That was wrong. In the second
review's tests, people whose credit went unrecorded for more than 8 days (the CPU miner off while
the GPU keeps earning, a PC switched off for a holiday, a small solo miner who rarely finds a
block) lost between 3% and 43% of their pay over 40 to 45 days, and the rule protected little.
The draft is back to today's behaviour: credit records do not expire. You confirmed that on
2026-11-30 (ISSUES S3).

One smaller addition to the admin tools, with no effect on anyone else: launch rehearsals run on
their own network name so that the public rehearsal key can never be used on the real test chain.
(An admin entry naming up to 256 addresses went with the blacklist, row 21.)

## 4. Tiny number differences from "whole numbers only"

Each computed amount differs by at most 1 base unit (0.00000001 GOOSE). Balances can drift by a
few base units over time, because one amount feeds the next (7 units at most after 6,000 blocks in
a stress test). Nothing ever pays out more than the pool or the vault holds.

- Reward split (10% and 20% then; 1% and then 20% and 30% of the rest now): cannot differ. Checked for every reward size that can occur.
- Daily science split: no difference in about 47,000 payouts on simulated chains; 128 of 325,000
  in a random test, each by 1 base unit.
- Science drip per block: no difference in about 2.3 million drips on simulated chains; 23 of
  1,000,000 in a random test, each by 1 base unit.

Work package 1.6 repeats this with the real Python goosecoin-3 node before G0.

These comparisons were made before revision 3. The arithmetic that turns gains into payouts has
not changed since. Where the gains come from is new (rows 14, 16 and 17). The third review
compared that with today in a model of its own; the comparison with the real nodes is work
package 1.6.

## 5. A send in the same block as a vault drip

A miner holds 10,000,000 base units and sends 9,000,000 with the fee of 1,000,000 (0.01 GOOSE) in a
block in which a vault drip of 50,000 also arrives for them.

| | tax quoted by the wallet | tax burned | balance after |
|---|---|---|---|
| today (goosecoin-2, with its own numbers) | 21,176 on a smaller example | 19,930 | all of it "fresh" |
| goosecoin-3 | none | 300,000 of the fee, nothing else | 50,000 |

Today the quote and the burn differ, and what is left over counts as fresh, so the next payment
within 48 hours is taxed on more. goosecoin-3 has no maturity tax (row 19): the quote is the
amount plus the fee wherever the payment lands, and of the fee 30% is burned (row 26). A test of
the rules library runs the goosecoin-3 row.

## 6. Mechanical changes with no economic effect

| # | Today | goosecoin-3 |
|---|---|---|
| a | The goose pool and the science vault are the names `goose-pool` and `science-vault` | They are two reserved addresses (01 §3). Wallets and the explorer still show the names |
| b | A block's id is its RandomX hash | A block's id is a cheap hash of the header; RandomX is used only to prove the work (04 §1) |
| c | The RandomX key is made with SHA-256 from a text | Made with the same hash as everything else (04 §1) |
| d | Split members can come in any order | Sorted by address, which also rules out duplicates. The lists inside a snapshot are sorted too |
| e | Every credit report is stored | Credit is booked only when the counted amount went up |
| f | Old lists are trimmed at different moments, or never | One daily tidy-up (05 §2). Payouts are identical |
| g | To be paid for science an address needs a link and a credit record, both written by the block finder | It needs a link confirmed by the fetchers and credit totals signed by them. This is not mechanical any more: see rows 14 and 16 in section 2 |
| h | Rules from early test phases (V1 to V5: roster, grace period, failsafe, key linking) are still in the code, switched off | Removed |
| i | "Time not more than 2 minutes ahead" is mixed in with the chain rules | Kept, as node behaviour (07 §1) |
| j | A payment signed for one test chain could in theory be replayed on another with the same name | Every signature includes the chain's own id (06 §2) |
| k | The difficulty of blocks 2 to 31 depends on the first block's time | It does not; the chain can be launched any time after the first block's fixed time (04 §2) |
| l | Each held vault payout stores how much of it has been paid out | Not stored; it follows from the block height (03 §4.8). Payouts are identical |
| m | The state fingerprint covers balances and locks | It also covers the science records, account moves that are waiting, and the fetcher keys (08 §7) |

## 7. What this means for the apps

- Wallets, the pool, the explorer and the bridge guardian must be moved to the new byte layout
  and block ids (work package 1.5). The plan already counts this work.
- goosecoin-3 is a new chain that starts with fresh balances (file 09). New work for
  the apps that the plan did not count: the sign-up
  screen with the code for the Kessler name; the wallet's watch on its own science account,
  which cancels a move it did not ask for (08 §10.4); the three fetchers, each with a web
  address that wallets send sign-ups to, and their public archive.

## 8. App settings, not chain rules

- The vote server's early-unlock burn is 2.5% in goosecoin-3 (your decision of 2026-12-01); it is a setting of the vote server.
- The bridge keeps its 1% burn on each way across; it is a setting of the bridge.
