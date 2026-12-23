# Open issues for gate G0

Each item says what is open, what the draft assumes, what I recommend, and who decides.
"g" means the decision is g's. "Measure" means work package 1.2 or 1.3 must produce a number
first. Nothing here blocks reading the rest of the rulebook.

## Decided by g on 2026-12-02

g changed six rules for goosecoin-3 on 2026-12-02. They are in the draft and in the test cases.
None of the pay or timing measurements below was made with them; where a section quotes a
number from before, it says so.

- **No blacklist and no clawback.** The admin entry that barred an address (type 0x02) is gone.
  The admin key's only power is naming the oracle set, with the 7-day notice (g kept the swap,
  decision card 08:16 UTC). g then asked for no admin powers at all (09:49 UTC) and keeps this one
  only as a temporary stopgap "until we figure out a better solution" (09:51 UTC, 08 §3.3); the
  admin key swap drafted that morning (type 0x05) was removed. Open: a better way to replace a
  stolen or lost oracle key with no admin. g: "i just dont want to have control over other peoples money".
  The sections below that were about bars (S3-8, C6, A1) are kept for the record and say so.
- **30-second blocks, 10,000,000 GOOSE.** `BLOCK_TIME` 30, `MAX_SUPPLY` 10,000,000 GOOSE.
  `EMISSION_K` stays 4,549,684, so the reward halves about every 3 years (decision card) and the
  first block pays 2.1980 GOOSE, about 6,330 GOOSE a day.
- **Block counts doubled** so that they keep their time: a payout day of 120 blocks on the test
  chain, `RETARGET_WINDOW` 60, `REORG_LIMIT` 2,880, `ORACLE_DELAY_BLOCKS` and `REBIND_BLOCKS`
  20,160, `SNAP_AGE_BLOCKS` 240, a sign-up request's life 40,320 blocks. `EPOCH_BLOCKS` 4,096.
- **Vault: 1-day hold, then a 3-day drip** (`HOLD_BLOCKS` 2,880, `VAULT_DRIP_BLOCKS` 8,640), the
  same for everyone. **Changed 2026-12-04 (g, before launch, from block 0): a 12-hour hold, then a
  24-hour drip** (`HOLD_BLOCKS` 1,440, `VAULT_DRIP_BLOCKS` 2,880).
- **1% of every block reward to a dev wallet**, off the top; the rest splits 20/30/50 to the
  miners, the goose pool and the science vault (g 08:11 UTC). This partly reverses F1.
- **Minimum fee 0.01 GOOSE**, split 40% goose pool, 30% burned, 30% dev wallet (g 08:14 UTC).

g also chose "Decide later" for the end of goosecoin-2 (08:17 UTC): no date is set; g picks it
once goosecoin-3 is stable.

## New since the plan was approved

The security review of the first draft found that a block finder could fill the state with junk
for free. The draft closed that with N1 and N2. A third rule, S3, was added at the same time.

g said yes to all three in principle on 2026-11-30, on the descriptions given then. Review 2
afterwards measured their effect on payouts by running code. The descriptions below are the
corrected ones. N1 stays in the draft. **S3 is taken out again; g confirmed that on
2026-11-30.** N2 is gone in revision 3, because the thing it limited is gone.

**S3. Expiry of science credit records. Taken out. Decided by g on 2026-11-30.**
What it was: an address whose recorded credit had not risen for about 8 days lost its credit
records, and its next report started a fresh baseline.

What review 2 found:

- **It costs real pay.** Anyone whose credit is not recorded in a block for more than 8 days,
  while their science account keeps earning, loses the science pay for that credit. Three
  ordinary cases: the CPU miner is off while the GPU keeps earning; the PC is switched off for a
  holiday while earlier tasks are still being validated; a small solo miner finds a block less
  often than every 8 days. In the tests the first two lost between 3% and 43% of their pay over
  40 to 45 days, and small solo miners up to 89%. The money goes to everyone else. With breaks of
  up to 7.9 days nobody lost anything.
- **It protects little.** N1 already limits how fast addresses can be added, and a block finder
  can make its junk permanent anyway by paying each address a single base unit. A victim of a
  wrong credit value was freed only if the attacker had stopped.
- g was told that S3 "touches payouts a little" and that the three rules together "close a free
  way to bloat every node". For S3 both statements were wrong.

Options:

- (a) No expiry, exactly as on goosecoin-2 today. **This is what the draft now says.**
- (b) A narrow form: old credit records are removed only from addresses that hold nothing else on
  the chain (no coins, never sent, nothing locked or held). In the tests nobody's pay changed,
  and it tidies away empty leftovers.
- (c) The rule as first described.

Decision: g chose (a) on 2026-11-30. It changes nothing for anybody, and it is one rule fewer for
two programs to agree on.

**N1. At most 16 brand-new addresses can join the split per block** (02 §6.1, `MAX_NEW_MEMBERS`).
Touches payouts very slightly.
Without it, a block finder can create about a thousand new addresses per block at no cost, and
every node has to carry them forever. With it, the free route is 16 per block, and the paid route
(a send, with a fee) is 80.
What a person would notice: a pool with more than 16 newcomers in one block brings the rest in
over the next blocks, about 30 seconds per 16 since 2026-12-02. A newcomer who waits misses its
share of the blocks it waits for, at most about 0.0013 GOOSE for an hour's wait and under about
1% of its first week's pay (measured with the old values, not with 30-second blocks), and the rest of the pool gets it. This matters mainly on launch day, when every
address is new: a pool of 50 needs 4 blocks to bring everyone in. (g was first told "does not
touch payouts"; measured in review 2.) Recommendation: yes.
Revision 3 changes one detail: the block's miner no longer counts unless it is also a member,
because nothing can bring a miner that is paid nothing into the state any more (02 §10).

**N2. At most 128 credit entries and 128 links per block. Gone in revision 3.**
Block finders no longer write credit or links (S1), so `MAX_CREDIT`, `MAX_LINKS` and `MAX_LABEL`
are removed. What bounds science records per block now is in 08 §8: one snapshot per block,
`MAX_SNAP_ENTRIES` and `MAX_SNAP_CONFIRMS`.

## Decided by g on 2026-11-30 (revision 3)

These three were open in the last draft. g decided them in the project chat, and revision 3
writes them into the rules. Review 3 has since read revision 3 and measured its payouts in a
model (REVIEW-LOG). g then decided five more points on the same day: O2, O3, O5, O6 and O8
under "Science credit" below. **The text changed by those five decisions has not been
reviewed yet.**

**K1. Quantum-safe signatures only. Decided: ML-DSA-44 alone.**
g approved the recommendation "ML-DSA-44 alone" (05:44 UTC). No hybrid: 01 §4 stands as it was.
With fresh balances (G1, reversed on 2026-12-02) there is no other signature in the rules.

**S1. Verified science credit from the launch day of goosecoin-3. Decided.**
g approved all eight recommendations of the science credit plan (05:44 UTC, "ok approve your
recommendations"). Self-reported credit is not in any version of goosecoin-3. The rules are in
file 08. Where each approved point lives:

| approved point | where |
|---|---|
| Snapshots signed by oracles, from launch day | 08 §3 to §6 |
| g runs 3 fetchers and any 2 must agree | `ORACLE_K` 2 and 3 `ORACLE_KEYS` (06 §1); every later set is 2 of 3 too (01 §7.4) |
| A change of fetcher keys is signed by g and takes effect 7 days later | 01 §7.4, 08 §5, `ORACLE_DELAY_BLOCKS` |
| A short code in the Kessler user name proves the account | 08 §9 |
| The total Kessler score counts, and only while on the GOOSECOIN team | 08 §2 and §5, `SCI_TEAM` |
| Payout days and the window stay as they are, if Kessler publishes often enough | 03 §2, 08 §6. Kessler publishes every 4 hours, so the test chain's window is 12 hours (O2) |
| The files the fetchers signed for are published in the GitHub repository | 08 §9 |
| 20 new sign-ups per block | Replaced by g's decision of 06:56 UTC: sign-ups go to the fetchers and not on the chain (O6) |
| One snapshot per block with up to 2,048 entries (from the approved plan) | 01 §6.2, `MAX_SNAP_ENTRIES` |

Where the draft departs from the plan's own field list, for the same result with fewer bytes
and fewer rules. Review 3 checks each of these:

- A sign-up request carries no CPID and no code. The code is worked out from the address
  (08 §9).
- The 40 credit per second cap is applied on the payout day, as today, and is not a rule about
  what a snapshot may contain.
- "Only while on the team" is counted exactly: a rise in the total counts when the snapshot
  before it and the snapshot that shows it both have the user on the team (08 §2, §5). Credit
  earned between two snapshots of which either shows another team is never paid. The chain
  sees the team only at each export, so someone who leaves the team and returns between two
  exports counts as having stayed (review 3, S3-10; accepted). An earlier form of this draft
  left a user out for a whole window instead.
- One science user pays one address, and one address is paid by at most one user.
- The snapshot itself names the links the oracles have confirmed.

New numbers in revision 3 that g has **not** seen yet. They are bounds on work and waiting
times, chosen by me, and are for g to confirm at G0:

| number | value | what it is |
|---|---|---|
| `MAX_SNAP_CONFIRMS` | 2,048 | sign-ups and moves one snapshot can confirm. It was 256; raised so that a launch-day crowd is linked together (O7) |
| `MAX_ORACLES` | 8 | largest set of fetcher keys (since 2026-12-03 every set is exactly 3 keys, 01 §7.4) |
| `REBIND_BLOCKS` | 20,160 (about 7 days; 10,080 before the 30-second blocks) | the wait of a move that the old wallet did not sign. g approved "7 days" (O8); the exact number of blocks is mine |
| `SNAP_AGE_BLOCKS` | 240 (about 2 hours) | how long a signed snapshot can wait to get into a block; from the fetcher design of the science work |
| life of a sign-up request | 40,320 blocks (about 14 days) | how long a signed request can be used by the fetchers (08 §10) |
| wait before signing | 20 minutes | how long the fetchers wait after a new Kessler file, so that new sign-ups make the same file (08 §9) |
| a fetcher's turn | 5 minutes | how long the others wait for the fetcher whose turn it is to propose a snapshot, before the next one takes over (08 §9) |
| code length | 16 characters | the code in the Kessler name; 8 could be forged by search (08 §9) |

**G1. goosecoin-2 balances carry over, and claiming has no deadline. REVERSED on 2026-12-02.**
g: "with goose3 we can just start new balances" (07:06 UTC 2026-12-02). goosecoin-3 starts with
fresh balances at height 0; file 09 now says what was taken out. C1 to C6 below are closed by
this; C3 comes back in another form (see there). The original decision, for the record:
g: "yeah sure lets carry them over" (05:45 UTC), and "No deadline" on the decision card
(05:57 UTC). My recommendation had been to start empty. The rules are in file 09: the first
block of goosecoin-3 takes the last block number of goosecoin-2, every old address that holds
something is in the first state, and a small record signed with the old key moves it to a new
address. What follows from that decision is in C1 to C4.

## Decided by g on 2026-12-01

**F1. No dev fund. Decided; partly reversed on 2026-12-02.**
g now wants 1% of every block reward and 30% of every fee paid to a dev wallet (`DEV_ADDR`,
06 §1; 03 §3.1, §4.1). There is still no `DEV_FUND_PCT` and no `TREASURY`. On 2026-12-08 g removed
the dev share on the main chain (`DEV_SHARE` 0 on goosecoin-main: the reward splits 20/30/50 and a fee
70% goose pool, 30% burned); goosecoin-3 keeps it. The text from
2026-12-01, for the record:
There is no `DEV_FUND_PCT` and no `TREASURY`. Pool payouts share out the whole budget and a
vault release pays its whole `gross` (03 §2.4, §4.8); no address is treated apart from the
reserved ones. The admin key and the oracle keys stay (06 §1). A vault tranche that is already
dripping at the cut-over gave its 1% on goosecoin-2, so it is carried at the size that drips
and pays out exactly as it would have (09 §6). (No longer applies: nothing is carried, G1.)

**F2. No maturity tax. Decided.**
There is no `MATURE_BLOCKS`, `TAX_MAX_PPM` or `LOT_BUCKET`, and an account keeps no lots. A send
needs `balance >= amount + fee` (02 §6.4b, 03 §3.1), and nothing is burned on a send. The fresh
coins of goosecoin-2 were to be carried as plain balance (no longer: nothing is carried, G1). The section and item numbers that
held the tax stay, marked "not used" (03 §3.2, 03 §5 items 3, 5 and 7), so that references to
the others keep their meaning.

The vote server's early-unlock burn (2.5% in goosecoin-3) and the bridge's 1% burn each way are
settings of those apps, not chain rules (CHANGES, section 8).

## Science credit

**O1. The fetchers ("oracles") are trusted, and g runs all three.**
Kessler does not sign its statistics file, so no rule can check a snapshot against it. Whoever
holds two of the three oracle keys can write any credit totals, and 90% of every reward follows
them. What limits the damage:

- every file an oracle signed for is published, so a false snapshot can be shown to be false by
  anyone afterwards, but not undone;
- the admin can replace the keys, which takes 7 days (g kept this on 2026-12-02; there is no
  bar any more);
- if the oracles stop, nothing is paid wrongly: gains shrink to zero and the pool and the vault
  keep their coins until snapshots resume.

For the test chain this is the approved design. For mainnet it is open: independent operators,
more keys, or a proof made from the web session itself (the snapshot has a `kind` byte reserved
for that). Decide before mainnet. On 2026-12-03 g fixed every oracle set of goosecoin-3 and its
test network at 2 of 3 keys in the rules, from the first block (01 §7.4, 06 §1): the admin key
chooses the keys only, so more keys or another threshold would need a rule change (01 §9).

**O2. The credit window on the test chain. Decided by g on 2026-11-30: 12 hours; changed by g on 2026-12-02: 48 hours.**
Credit reaches the chain only when Kessler publishes a new statistics file and the oracles sign
it, and it is booked in the next block the account's address helps to mine. The cap is counted
per window. If files come less often than the window is long, credit arrives in lumps, and a
lump above the cap is cut.

Kessler publishes every 4 hours (the science work, 2026-11-30, two samples only: update times
01:45 and 05:45 UTC, each file appearing about 38 minutes later). The approved plan said to
keep the window as it is "if Kessler updates its stats often enough" and "otherwise make it
longer". Review 3 measured both lengths in a model of 504 payout days (E3-1), against what
goosecoin-2 pays for the same credit and the same mining:

| science pay against today | 7-hour window | 12-hour window |
|---|---|---|
| steady earners up to 35 credit per second | 2.5% more | 1.9% less |
| 38 / 40 / 45 credit per second | 3.6% / 7.1% / 4.1% less | 1.9% / 1.9% / 1.8% less |
| credit that comes in 6-hour bursts close to the cap | 5.8% more | 24.7% more |
| if Kessler slowed to one file every 12 hours, at 40 credit per second | 27% less, and 210 of 504 payout days pay nothing | 3.0% less, and 2 of 504 |

g chose "12 hours, book in every block" on the decision card (07:07 UTC). `WINDOW_DAYS` is 12
on goosecoin-3 and stays 7 on the mainnet plan, where the model is within 0.04% of today with
4-hour files (06 §1). What the longer window costs: a new user's pay builds up over 12 hours
in place of 7, someone who stops is paid for 12 hours after stopping, and steady earners give
up about 2% to people whose credit comes in bursts.

**Changed on 2026-12-02 (g, decision card, 10:31 UTC): 48 hours.** `WINDOW_DAYS` is 48 on
goosecoin-3 and goosecoin-3-test (5,760 blocks, cap 6,912,000,000 thousandths). Why: Kessler's
statistics file was later seen to come once a day, not every 4 hours, and a 48-hour window
always holds two daily files; the second science project of 08a uses the same window. The
Rust rules and both vector folders already used 48. What it costs, on top of the 12-hour
trade-offs above: a new user's pay builds up over 48 hours, someone who stops is paid for 48
hours after stopping, and a fake account would be paid longer before the oracles notice. Not
measured in the 504-day model; the table above is for the 7- and 12-hour windows only.

Still open, not blocking: two samples are all we have of Kessler's timing, and the science
work keeps measuring. A block producer with most of the hash power can hold snapshots back;
04 §5 has what that costs.

**O3. A credit total that goes down. Decided by g on 2026-11-30: a snapshot may lower a total.**
Kessler can lower a total (a result is found invalid later). Until review 3 a snapshot could
not lower a record. Review 3 found what that meant (S3-4): if one snapshot ever carried a total
that was too high, no later snapshot could bring it down. That takes two stolen oracle keys, or
one mistake that both fetchers share, such as a misread decimal point. The user would then
earn nothing until the real total passed the wrong one, which may be never, and a few such
snapshots could freeze every account. Only a new version of the rules could have undone it.

g approved the fix with "Yes, all three" on the decision card "Apply my three recommended
security fixes to the goosecoin-3 rulebook draft?" (06:56 UTC). The rule now (08 §5): a lower
total is stored and becomes the new starting point. It adds nothing to the credit that counts
and takes nothing away.

What it costs, as g was told: credit that Kessler takes away and later gives back counts
twice. It gives two stolen oracle keys nothing they do not have already (O1). The approved
plan had said "no credit total goes down"; this decision replaces that point. What a lowered
total does to pay is not measured.

Review 3b found that an account could still be frozen for good (A3b-7): three wrong totals
near the top of the number range filled its count of credit, and it could never be booked
again. Fixed: one rise counts for at most `CAP_MILLI`, the most one window can pay (08 §5).
That changes no payout. Still true: a wrong total pays its account up to one full window's
cap, once for every time it happens.

**O4. More than 2,048 linked science users.**
A snapshot lists at most 2,048 users, and the chain takes one snapshot per export. A snapshot
lists only users whose total or team changed. If more than 2,048 changed, they are listed
in turn, the one that has waited longest first (08 §9), and a user's credit reaches the chain
later. No credit is
lost by waiting, but it arrives in larger lumps, and a lump above the cap is cut as in O2.
Review 3 measured it on the 7-hour window (E3-3): with 3,000 and with 5,000 users nobody
loses; with 10,000 users, earners at 30 to 40 credit per second get 79% to 92% of their pay,
and the longest wait for an entry is 16 hours. Not measured on the 12-hour window. Not a
question for the test chain's first months; decide before the count passes about 5,000
(several snapshots per export, or a larger limit).

The check of review 3b's fixes found a hole in "longest-waiting first" (N3b-1). An account
that had never been listed counted as waiting since block 0, so new accounts went first. The
advisor ran 2,048 new Kessler accounts at every export: they took every place, no existing
account's credit reached the chain, and after one window nobody had a science gain. Fixed in
the text: a new account starts at the end of the line. The advisor proposed a simpler order,
"accounts that have been listed always go before accounts that have not". The lead did not
take it: about 2,048 linked accounts that change their team at every export, which is free
at Kessler, would then fill every snapshot, and no new account would ever be listed.

The advisor then ran three orders against both attacks (test-chain numbers, 600 users at
launch, 20 newcomers per export). With 2,048 accounts that change team at every export, its
own order left 780 of 800 newcomers linked but never listed; the order in the text listed
every newcomer within 2 exports. A third order (accounts whose credit rose go first) starved
newcomers in the same way. Its words: "the new order is the best of the three".

What is left with the order in the text, measured: with enough made-up accounts in the line
everyone's turn comes later, and a late turn brings a lump that the cap can cut.

- Accounts that change team for free: with 4,096 of them an existing account is listed at
  least every 480 blocks (8 hours) and an earner at 40 credit per second keeps 92% of what
  it earned; with 8,192, every 960 blocks and 89%.
- 2,048 new accounts at every export, kept up for 120 exports (20 days, about 245,000
  accounts): the line grows to 32,308, the longest wait for an entry is 3,120 blocks (52
  hours), and of the credit they earned accounts keep 99.6% at 10 credit per second, 90% at
  15, 79% at 20, 62% at 30 and 51% at 40.
- The rule behind both: on the test chain an account that earns `r` credit per second
  loses once its wait is longer than 28,800 / `r` blocks. Not measured with the 7-day
  window of the mainnet plan.

That is the open point of O6: nothing bounds the number of made-up accounts.

**Decided by g on 2026-11-30 ("go"):** the oracles' abuse checks stay report only (they log and
publish what looks made up, and change no build), and there is no minimum Kessler credit for a
link. The point above stays open as a limit that is known and watched, not as a rule to add.

**O5. Does science pay still need mining? Decided by g on 2026-11-30: yes, booked in every block the address helps to mine.**
On goosecoin-2 an address has its credit written down only in a block it is part of, as miner or
as a pool member, so only people who also mine get science pay. The first draft of file 08 paid
every linked account on the team, mining or not. The science plan had not intended that, so it
was put to g with four options: no mining needed; as today; a fixed minimum of mining; science
pay scaled by how much one mines. g chose "Yes, as today" (06:32 UTC), with no minimum and no
scaling. The rule (08 §5, §6): a snapshot only updates what the chain knows about an account,
and the credit that counts is booked in each block the account's address is a member of.

What g was told before choosing, and what stays true:

- Almost any mining is enough. Today's pool pays whoever handed in one of its last 512 shares,
  about 8 blocks of the whole pool's work, and one share in that stretch puts a member in the
  block. A higher CPU rate buys a bigger slice of the miners' 10% and faster unlocking of goose
  pool payouts, and nothing else.
- Nobody can check hardware. The chain sees none, and the pool sees shares handed in, not what
  a PC could have done. A rule tied to "a fair level for this PC" cannot be enforced.
- The finder of a block writes its split, so this rule leans on the pool being honest about
  who mined, as it does today.
- Review 3 put a number on that (S3-9). Whoever finds a block can list up to 1,023 other
  addresses in its split at a weight so small that they are paid nothing. It costs the finder
  3 of 2,197,954 units of its own share, and every listed address is booked and gets presence.
  So "needs mining" means "is named in a block by whoever found it", today and on goosecoin-3.
  No rule can tell real mining from being listed. `MAX_NEW_MEMBERS` slows this only for
  addresses that are not in the state yet.

**A correction, and g's second decision.** g was told that this rule is "as today". Review 3
compared it with today's code (E3-4, E3-5) and found two differences, and the lead checked
both in `chain/goosechain.py`:

- Today the pool writes credit down only in blocks whose height is a multiple of 10. A small
  solo miner is therefore written down only when it finds such a block, and in the model many
  of them got no science pay at all in 60 days. The draft books in every block the address
  helps to mine.
- Today the pool's own address has its credit written down as the block's miner, also when it
  is not in the split. In the model that was worth about 174 GOOSE in 42 days in a pool of 50,
  with no mining. The draft books an address only when it is a member of the block.

g was told so and asked again, together with the window (O2). g chose "12 hours, book in
every block" (07:07 UTC), so the draft stands as written. What that changes against today,
measured in the model on the 7-hour window:

- Members of a pool who are in most blocks: within about 5% of today.
- Small solo miners: paid where today they mostly are not. In a test with 20 solo miners and
  20 pool members over 60 days, half of the solo miners got no science pay at all from today's
  code, and the other half got between an eighth and four fifths of what the draft pays them.
  That comes out of everyone else's share: the pool members got 8.5% less than today when the
  solo miners earned 0.5 credit per second, and 35% less when they earned 5.
- The pool's own address: nothing, unless the operator mines into its own split (07 §6).
- A new account starts counting when its link is confirmed, not at its first report. Someone
  who links and starts mining a day later loses 1.6% in the model; today 15.1%.

**How little mining is enough.** In the model, 1/10,000 of a pool's hash power put an address
in 4% to 5% of the blocks, and that gave full science pay at 10 credit per second. In a large
pool a weak CPU can fall out of most blocks: in the pool of 500, a weak CPU at 5% intensity was
in 0.45% of the blocks, and such members got 41.5% of what "no mining needed" would have paid
them.

**Saved-up credit is booked in one go, and that is intended.** What the chain knows about an
account keeps rising with every snapshot, whether the address mines or not, and it is booked
the next time the address is in a block. That booking counts as the gain of the windows it
falls in, and the cap of 08 §6 bounds it like any other gain. goosecoin-2 behaves the same
way. It follows from "no minimum and no scaling" and is not a fault (noted by the science
thread, 2026-11-30). Measured in review 3 (E3-6), at 0.5 credit per second: booking once per
window or once a week changes pay by a few percent either way; booking once a month loses
about 40% on the 7-hour window and 27% on the 12-hour one, because the lump is far above the
cap. At 30 to 38 credit per second, booking once a week keeps about 5% of full pay on the
7-hour window and 7% to 8% on the 12-hour one. So "almost any mining is enough" holds for
someone whose address is in a block about once per window or more often.

**Listing a friend, measured (E3-7).** A block writer who lists an address with no CPU at
weight 1 in every block gets it full science pay: 162.5 GOOSE in 42 days in the pool of 50,
for 2.57 GOOSE that come out of the honest members' share. Every rule that needs mining has
this, today's included.

**The other three options, for the record.** "No mining needed" would cost miners 8% to 11%
of their science pay in the mixed pools; it goes to accounts that only do science (about 154
GOOSE each in 42 days in the pool of 50) and to the operator. A minimum of mining and scaling
by mining both move pay to large CPUs: in the pool of 50, a 10% minimum gave CPU farms 123%
and weak CPUs at 5% intensity 30% of the draft's pay, and scaling by presence gave them about
180% and 7%. Tables and scripts: `rulebook-review-3/ec/` in the project files.

**O6. Sign-ups. Decided by g on 2026-11-30: they go to the fetchers, not on the chain.**
Until review 3 a sign-up (a "bind") was a free record in a block, at most 20 per block, free
because a newcomer has no coins. Review 3 measured what free costs (S3-1):

- All 20 places of every block: 13.8 thousandths of a second of signing per block on one
  processor core. One key was enough, because the same address could name any number of user
  IDs.
- The waiting list of a node (2,000 binds): full after 1.55 seconds of work.
- Block producers took the oldest binds first, and the oldest were the junk. Only members of
  a pool that finds blocks would still have got through.
- The chain would have carried about 203,000 waiting binds (9 MB) for as long as the attacker
  liked, and their fingerprint cost every node about 0.18 seconds per block in Python (S3-12).

A fee would not have fixed it: a newcomer has no coins, and a fixed number of places can
always be bought. A limit per address would not have either, because addresses are free.

g approved the fix with "Yes, all three" (06:56 UTC). Sign-ups do not go on the chain at all.
The wallet sends its signed request to the oracles (08 §10). They hold the Kessler file, so
they turn away at once every request whose code is not in a Kessler name, which the chain
could not do. The link reaches the chain as a confirm inside a signed snapshot. Gone from the
rules: the bind record, the waiting list and its fingerprint, the 7-day life of a waiting
bind, and the limit of 20 per block, which g had approved at 05:44 UTC and which this decision
replaces.

What it costs, as g was told: each oracle needs an address on the web that wallets can reach,
and the signed requests are published in the archive instead of in blocks. Trust does not
move: two oracle keys could already link any account to any address.

What is new in the text. Review 3b has read it (REVIEW-LOG), and its findings changed it:

- A request names the height it was signed at and is good for about 14 days. That is the end
  date review 3 asked for (S3-3): an old request that someone hands in again is worthless
  soon after, and the oracles still confirm nothing while a name holds two codes.
- The oracles wait 20 minutes after a new Kessler file before they sign, counted from the
  time Kessler's server gives for the file. A request can only be taken once a file shows
  its code, and without the wait every sign-up would slip to the next file, 4 hours later.
- If the oracles' web addresses are down or flooded, sign-ups and moves wait. Credit totals
  do not depend on requests and keep flowing.
- How the three stay in step (08 §9). The first form had each oracle build alone and try
  again after 10 minutes if the others had built something else. Review 3b showed that this
  does not always meet, and that a wallet's cancel of a move could be lost between two
  oracles (X3b-1). The science work, which builds the fetchers, proposed the form that is in
  the text now: the oracles take turns to propose a snapshot, and the others sign it only
  after they have downloaded the file themselves, checked every request themselves and built
  the same bytes themselves. An oracle whose own records say something else sends them back,
  and the proposer builds again. The check of the fixes found three gaps in this form, now
  closed in the text. A cancel that had done its work went on holding back the request it
  had answered, an oracle that had been down could no longer take that cancel, and two
  honest oracles then built different snapshots (C3b-1); a cancel now only cancels, and the
  7-day limit on the chain does the rest. Only the proposer handed a signed snapshot to the
  network, so a dishonest one could keep it and lose one export in three (N3b-2); now every
  oracle that signed hands it in, and in the advisor's run it then goes in at once. And the
  back and forth between proposer and signer had no end (C3b-2). Both advisors checked
  these fixes in their models: every case ends with a signed snapshot or a defined wait,
  and an oracle that keeps a snapshot to itself or stays silent costs its own turn.
- The second check found one more serious gap, which was there from the first form on
  (P3b-1). A signer signs only if its own build from all the records it holds is the same.
  Wallets that keep sending newly signed requests for accounts they really hold change that
  build all the time. With requests for about 500 to 2,500 real accounts, linked for at
  least 7 days, some oracle's build changed between every proposal and its check, and in
  the advisor's run one export never got in. No dishonest oracle is needed. Fixed in the
  text: an oracle uses one fixed set of records per turn, and later records wait for the
  next turn. In the advisor's run with that, every export went in at the first try. None of
  this has been tried with real programs on a real network, and the real delays between
  the oracles decide how many accounts the attack would have needed.
- The oracles publish every request they used, so that anyone can check each link. The
  requests are public for that reason: anyone can see which GOOSE address is paid for which
  Kessler account. The chain shows the same in every confirm. For g to know before launch.
- The archive of files and requests is not kept on the main branch of the repository: the
  science work estimates about half a gigabyte a year. It goes into release files or a
  branch of its own.

**Made-up accounts.** "Junk can no longer crowd out real sign-ups" was in this folder after
g's decision. Review 3b showed that it was wrong (A3b-1). A snapshot confirms at most 2,048
links and moves. Its advisor ran about 2,048 Kessler accounts that asked for a new address at
every export: they took every place, 0 of 600 honest launch-day sign-ups and 0 of 1,100
later ones were confirmed, and on the test chain, where one account is enough for a payout,
the attacker's was the only one paid. Two fixes are in the text:

- A chain rule (08 §4.2 e): for one account, a move without the old wallet's signature can
  start once in 7 days. One account can then cause at most four confirms in any 7 days,
  three on average, where it could cause one every 4 hours.
- What the oracles do when more ask than fit (08 §9): cancels go first, then first sign-ups,
  then moves, then new waits, and within each the account with the most Kessler credit. The
  time a request was signed and the account number alone no longer decide, because an
  attacker chooses the first and can stock up on the second. Kessler credit has to be earned
  by computing.

The advisor ran its attacks again on the new text (REVIEW-LOG, check of the fixes). With 600
users at launch and 100 newcomers at each of 8 exports, the old attacks fail: all 800
newcomers were linked against 2,048 attacker accounts that sign early or late, and against
4,096 accounts that start and cancel moves in turn. What an attacker needs now:

- To make newcomers miss one export, 4 hours: about 2,048 linked accounts that each started
  a move earlier and all cancel at the same export. One account can do that once in 7 days.
  In the run 0 of 100 newcomers were linked at that export and all 200 at the next.
- To keep newcomers out for as long as the attack lasts: 2,048 new Kessler accounts at
  every export, 12,288 a day, each with more Kessler credit than the newcomers it pushes
  out. In the run, of 800 newcomers only the 100 who came before the attack were linked.

Still open: a Kessler account is the whole cost of a sign-up, and nothing here bounds how many
someone makes. Each one that is linked stays in the state for good, up to 12,288 new ones a
day, and every node pays for it in every block (L1: a payout day takes 1.84 seconds in Python
with 300,000 users). The science work looked at Kessler's real files of 2026-11-30 for what
such an account costs. No account without credit is listed: all 544 users in the file have at
least 122.9 credit, so an account shows only after its first task has been validated. Making an
account needs no email check and no captcha, only an invite code that is public. So a made-up
account costs one validated task, and no more. The second attack above is what this allows. A
larger smallest amount of credit before an account can be linked would bound it further. **Not
decided. For g before launch.**

**Junk sent to the oracles.** Records that name a real account with its real address reach a
signature check, and both are public (A3b-4). The text now says how an oracle limits them:
per sender, never per account (that would let anyone shut one account out), keep records
first, and a keep record is looked at only for an account that has a move waiting. The
check of the fixes asked what "per sender" means on a web address with no login (N3b-4): one
IPv6 connection has an endless number of addresses, and a thief knows exactly which account
has a move waiting. The text now counts one IPv4 address or one IPv6 `/48` as one sender and
serves the senders in turn, so junk for one victim does not all stand in front of the
owner's cancel. What a signature check costs was measured by the signature work with the
real library (mldsa-native at the pinned commit, called from Python, one core of a cloud
machine): about 0.08 thousandths of a second for a check and 0.26 for a signature. It is
not measured on the machines the oracles will run on, and how many senders someone can
rent is not bounded.

What a sign-up costs a new user, measured in review 3 on the earlier text (E3-9): with the
code pasted at once, about 1 hour of pay (0.8%); each day the code is missing costs about a
day of pay. The wallet has to show the code and say so while it has not been seen.

**O7. The first science payout after launch pays out everything that has piled up. Decided by g on 2026-11-30: spread it over 24 payout days.**
The science state starts empty on every network (05 §5). Nobody has a gain until a link is
confirmed, two snapshots have shown the account (a starting point and a rise) and the rise is
booked: about 9 hours at Kessler's pace. Until then the pool and the vault keep their coins.
On the first payout day with gains, all of it goes to whoever has a gain that day. Review 3
(S3-13) worked out the size: after 480 blocks without gains the pool holds about 21.10 GOOSE
and the vault 73.85 (an upper bound, counted from an empty chain), plus whatever goosecoin-2
left in both, against 11.87 GOOSE for one hour of science pay later on. On the test chain
`MIN_ACCOUNTS` is 1, so a single first account takes all of it. goosecoin-main has 3 (g, 2026-12-07;
the plan had 25), and its 24 payout days of spread are 24 real days.

Review 3 also measured a launch with 600 sign-ups under the earlier limit of 256 confirms per
snapshot (E3-10): they were confirmed in three groups, with first pay at blocks 420, 660 and
900, and the first group got 1.72 GOOSE per user over 3 days against 1.22 and 1.13 for the
later groups. The limit is therefore 2,048 now, so that everyone whose code is in the first
file is linked together. If more than 2,048 ask at once, the accounts with the most Kessler
credit go first (O6). Neither changes that the first payout holds everything saved up.

Choices, none measured: leave it; a higher `MIN_ACCOUNTS` on the test chain; science payouts
that start at a height announced before launch; spread the pile.

**Decided by g on 2026-11-30 ("go"): spread it.** What the pool and the vault hold on the first
payout day with gains is paid out over `SPREAD_DAYS` = 24 payout days with gains (24 hourly
payouts on the test chain, 24 daily on the mainnet plan), an equal part each day on top of the
usual pay (08 §6.1, 03 §2.4, §2.5, 05, 06). This adds `pile` to the science state and its
fingerprint, and `SPREAD_DAYS` to the parameter hash.

**Implemented on 2026-12-01** in the library (`chain3/goose3`), without a dev fee (F1). The
offer vectors `spread-walk` cover the first payout day, a payout day without gains in the
middle, the last part, and a pool and a vault that goosecoin-2 left full; the economy vectors
run `SPREAD_DAYS` from 1 to 254. The first state of goosecoin-3 starts with `pile` (255, 0, 0).
Still owed: the Rust node.

**O8. Moving an account. Decided by g on 2026-11-30: 7 days, unless the current wallet agrees.**
The code in the Kessler name is the only proof of an account, so whoever can change the name
could move the pay. Review 3 (S3-7): a thief put its own code in the name and signed up; if
the account's link was at least 7 days old, the next export confirmed the move, about 4.6
hours later. The thief then received the account's gains, including everything earned but not
yet booked, and the 7-day wait between moves locked the real owner out.

g approved the fix with "Yes, all three" (06:56 UTC). The rule now (08 §4.2 e, §5): moving a
user ID that already has a link takes `REBIND_BLOCKS` blocks, about 7 days, unless the wallet
it pays now signed the request as well; then it happens with the next export. During the wait
the wallet it pays now can cancel the move, and wallets do that by themselves (08 §10.4).
Someone who has lost the old wallet waits 7 days.

How it is built (read by review 3b): the waiting move is written on the chain, in two new
fields per user, so every wallet and the explorer can see it. A confirm carries one more byte
that says whether it is a request, a request the current wallet agreed to, or a cancel. The
oracles complete a waiting move with a second confirm, and only while the Kessler name still
shows the code.

What follows from it, to tell g plainly:

- A thief who has only the Kessler password can try once in 7 days (since review 3b; before,
  after every cancel). Each try needs a cancel from the wallet, which it sends by itself, and
  the owner has to change the Kessler password to end it. A try that was cancelled starts
  again by itself 7 days after it started, for as long as the thief's code is in the Kessler
  name. If a move waits for 7 days in
  which the wallet is never online, the thief gets the account. A cancel is used from the
  oracles' next turn on (08 §9), so a first cancel that an oracle begins to hold in the
  last 5 minutes before it signs the move can come too late. Before the fixed set of
  records (P3b-1) that was a matter of seconds. It concerns only an owner whose wallet was
  offline for the whole 7 days. **Closed by g on 2026-11-30 ("go"):** a signer refuses a
  snapshot that completes a move while it holds a cancel that counts, also when the cancel
  is not in its fixed set (08 §9 Check and sign, Q3b-2). The three test fetchers do this, and
  the Q3b-2 run on the test network shows the thief losing (fetchers/RESULTS.md). What is
  left: a cancel that reaches no honest signer before the snapshot is signed.
- The same limit holds for the owner. An owner who starts a move from a second wallet
  without the old wallet's signature, while the old wallet is open (running and unlocked), has that move
  cancelled by the old wallet. The next try waits 7 days, and 7 more to complete. The new
  wallet warns before this happens, and the old wallet can be told the new address
  beforehand, so that it lets that move through (08 §10.4).
- Whoever holds the key of the wallet an account pays can keep the account there for good,
  whatever the Kessler name says. That person already receives the pay. An owner whose wallet
  key was stolen makes a new Kessler account. (Before 2026-12-02 a bar by the admin could stop
  the pay; there are no bars now, S3-8 is moot.)
- A cancel has to reach the oracles. If their web addresses are down for the whole 7 days, it
  cannot. Review 3b found two ways for a cancel to be lost although it had been sent, with
  the wallet online the whole time (X3b-1, A3b-2). A wallet one block ahead of two oracles
  sent it once, both refused it as "from the future", and nothing sent it again. And when a
  reorganisation moved the thief's request one block up, the cancel counted as signed too
  early. Fixed in the text: the wallet signs and sends a new cancel every 5 minutes while
  the move waits, an oracle sets a record that is a block ahead aside and does not refuse
  it, and the oracles hand each other their records before they sign.
- Before 2026-12-02 the admin could stop a waiting move by barring the address it names
  (A3b-6). There are no bars now; only the cancel stops a move.
- Another way to carry a cancel, not drafted: as a transaction on the chain, signed by the
  wallet. It would not need the fetchers to be reachable. It needs a new kind of transaction
  that pays no fee. For g at G0 if the fetchers' reachability is a worry.

## Carried balances (closed on 2026-12-02)

g decided on 2026-12-02 that goosecoin-3 starts with fresh balances (G1). Nothing is carried, so
C1, C2, C4, C5 and C6 no longer apply; they stay below for the record. C3 comes back in another
form: what the bridge's wrapped coins and the coins the pool holds on goosecoin-2 mean once
goosecoin-3 starts fresh, and what happens to goosecoin-2 itself, are for g before launch. Both
are outside this rulebook.

**C1. One old signature check stays in the rules for good.**
A claim is checked with Ed25519, SHA-512 and SHA-256 (09 §4), pinned bit for bit, in both nodes.
With no deadline this check can never be removed. It is also the one part of goosecoin-3 that is
not quantum-safe: an old address that has not been claimed is protected only by its old key.
Coins that have been claimed are safe. If that ever matters, a deadline can still be set later
by a rule change with long notice (01 §9); that would be g's decision.

**C2. Old addresses with no key on record.**
Most goosecoin-2 addresses are the hash of their key, and those can always be claimed. The
oldest kind was made from a seed and only later linked to a key on the chain. One of those that
was never linked cannot be claimed, because no key hashes to it. The tool that builds the first
state lists every such address and its balance for g before launch (09 §6). Their owners must
finish the link on goosecoin-2 before its last block.

What the signatures work found on a test copy of the live chain: the chain data cannot tell a
never-linked seed address from an ordinary address that has never sent, because both are 36 hex
characters with no key on record. Of 9 addresses that hold something, 2 have a key on record
(one is the bridge's) and 7 do not; those 7 hold about 20.8 GOOSE and some locked and held
coins. Wallets installed since the goosecoin-1 relaunch make ordinary addresses, which can
always be claimed, and the goosecoin-2 node links an old seed address by itself once it runs and
is in step. So the plan, with no rule change: the first-state tool prints the addresses without
a key; the wallet tells the owner of an old seed wallet to run the goosecoin-2 wallet once
before the last block; and g checks the key backups against that list before choosing the last
block. A claim for seed addresses after the cut would need a two-step record of its own; that is
not in the draft.

**C5. Locked payouts on an old address unlock at the slow rate until they are claimed.**
Presence is not carried over, and an old address cannot mine. So a locked pool payout under an
old address unlocks at 20% of its original size per payout day. An owner who was mining all the
time had up to 100% per payout day on goosecoin-2. After the claim the payouts follow the new
address. The wallet claims on first start, so this touches only owners who wait; they receive
the same coins, later. The amounts per day are also worked out with whole numbers, where
goosecoin-2 rounds a decimal number, so single units can fall on another day (review 3, X3-8).
Not measured on the real chain.

**C6. A bar on an old address does not follow its claim. Moot: no claims (G1) and no bars
(2026-12-02).** Kept for the record:
An earlier form of the draft moved the blacklist flag with the coins. Review 3 (S3-2) showed
what that allows: the holder of any barred old address claims into somebody else's address,
that address becomes barred, and its held vault coins go back to the vault, with no signature
from its owner. So the flag stays behind. An old address that was barred holds no vault coins
any more and cannot earn science pay. If g wants a bar to carry over to goosecoin-3, the admin
bars the new address after the claim; the first-state tool lists the barred old addresses.
PR #18 moves the flag and has to follow this (X1).

Two things follow, both written down and neither changed:

- A bar and a claim of the same old address in one block: the claim runs first, and the bar
  then finds no such address and does nothing. Review 3 (E3-11) moved 253.1 GOOSE of held
  coins out from under a bar that way. The advisor proposed to let such a bar reach the
  claim's target. Not taken, for the reason above: nothing that happens to an old address
  should be able to bar another address. The admin bars the target, which the claim names in
  public (09 §4.3).
- A bar is on an address, not on a Kessler account (E3-17, not measured). A barred person who
  links the Kessler account to a new address is paid again until the admin bars that address
  too. On goosecoin-3 itself an account whose address is barred cannot be moved (08 §4.2 e),
  so this is about bars that were set on goosecoin-2.

**C3. Coins held by the bridge and the pool.**
Any address that the bridge or the pool holds coins at is carried like every other, and whoever
holds its old key claims it. The launch plan must list those addresses, and the wrapped coins
outside the chain must match what the bridge claims. Outside this rulebook; it blocks launch,
not G0.

**C4. The cut-over.**
g chooses the last goosecoin-2 block at launch. Blocks after it are not carried, so goosecoin-2
must be stopped at that block. Anyone can build the first state with the published tool and must
get the same file (09 §6). A rehearsal on its own network comes first (06 §1).

## Other decisions for g

**A1. The admin key on the test chain, and on mainnet.**
On goosecoin-3 the admin is one fixed key (06 §1). Since 2026-12-02 its only power is naming the
oracle keys, with 7 days' notice; it can no longer bar addresses or send their held vault coins
back to the vault. There is no rule to
replace the admin key itself. What it is worth: after the 7-day delay, whoever holds it decides
who signs the credit totals (O1). It must be kept as carefully as the oracle keys. A miner with most of
the hash power can keep admin entries out of blocks.

Review 3 put numbers on a stolen admin key (S3-11):

- (Moot since 2026-12-02: there are no bars.) Until review 3, barring an address nobody used
  created it. 49 entries of 256 addresses fit in
  one block: 12,544 new addresses per block and 18 million a day, enough to stop every node
  within a day. That is closed: barring an address that is not in the state now does nothing,
  unless a science user pays it or is waiting to be moved to it (03 §4.10).
- Still true: the holder of the key can name a new oracle set again and again, so that the 7-day wait never ends for the real admin's set.
- Still true: with most of the hash power as well, it can keep the real admin's entries out of
  blocks, and its own oracle set then falls due after 20,160 blocks, about 6 days at the
  fastest pace the difficulty rule allows (worked out, not measured, for 30-second blocks).

Choices for mainnet: a second key that must also sign an oracle set entry, or a way to replace
the admin key after a long wait. Recommendation: keep one key for the test chain; decide for
mainnet together with O1.

**P1. A minimum payout, or a cap on the number of people paid per day?**
The security review proposed one of these as a further brake on fake accounts. Both change who
gets paid (small earners would be skipped), so neither is in the draft. With verified credit a
fake account needs a real Kessler account on the team with real credit, so the case for it is
weaker than before. Recommendation: not now.

## Limits

**L1. 1,024 pool members per block. Measure.**
Approved on condition that the Python node checks a worst-case block well inside the block time.
The block time is 30 seconds since 2026-12-02; the measurements below were made against 60
seconds and are not repeated yet. The slowest one (7.8 s) is inside 30 seconds by a factor of
about 3.9, but the new values (twice the blocks per payout day) change the state, so it must be
measured again. The
worst case to measure is not 1,000 honest miners but a hostile state: 1,024 members, 80 sends,
and as many fake science accounts as the rules allow, each
with a full set of locked and held tranches. If Python cannot keep up, `MAX_SPLIT` falls back to 100.
Work package 1.2 measures this.

Review 2 worked out the size of that state. A block finder with every block can keep
`MAX_CREDIT x WINDOW_BLOCKS` = 53,760 fake accounts earning. Because a payout day on the test
chain is one hour, each of them holds up to 336 vault tranches, 18 million in all, and about 9
million of them drip in every block. In Python the drip step alone was measured at about 12
seconds per block for that state. This is the number to beat or to cap, and it comes from the
fake accounts, not from the 1,024 members. On mainnet's real day the same count is 14 tranches
per account.

**First measurement, 2026-11-30** (work package 1.2a, the Python rules library at the text of
commit 70b94a8, on a 4-core cloud machine): a worst-case block on exactly that state is checked
and applied in 7 to 8 seconds, with about 2 GB of memory. About 5 seconds are the vault drip,
about 2 seconds the state fingerprint, and the 80 signature checks take 8 milliseconds. That is
inside the 60 seconds by a factor of about 7, so `MAX_SPLIT` stays at 1,024. The measurement is
repeated on the final text, after the code has been reviewed, and on the machine that runs the
pool.

**Second measurement, 2026-11-30** (the same library brought up to the text of commit 40f1ada,
same machine): 5.9 seconds for a worst-case block on a payout day and 4.7 seconds for the block
after it, with about 2.2 to 2.6 GB of memory. The vault drip is still the largest part, 4.1 to
4.5 seconds for about 9 million tranche visits. It can be made faster without changing any
amount (keep a running sum per account, or do the same arithmetic in compiled code); that is an
implementation choice and needs no rule.

**Revision 3 changes this worst case and it must be measured again.** The numbers above are for
self-reported credit. Under file 08 a paid science account needs a link that the oracles
confirmed, so a block finder alone can no longer make 53,760 of them. The new worst block has
1,024 members, 80 sends, one full snapshot (2,048 entries, 2,048 confirms, 8 oracle
signatures; 3 since every oracle set became 2 of 3 on 2026-12-03, 01 §7.4) and as many paid users as the oracles have confirmed. Work package 1.2 measures it
when the library has revision 3.

**First numbers for revision 3, 2026-11-30** (the library at builder commit 488cb10, measured
by the code review's second advisor on a cloud machine; not yet the full worst-case block).
The cost of a block now grows with the number of science users in the state, not only with
what the block holds: a block with one credit entry takes 8 thousandths of a second with
30,000 users, 34 with 100,000 and 76 with 300,000; a payout day, which tidies every user,
takes 0.13 seconds with 30,000 users and 1.84 seconds with 300,000. The largest snapshot
the rules allow (2,048 confirms, 2,048 entries, signed) is 116 KB and takes 0.07 seconds. A
block of 80 claims took 0.45 seconds, because the old signature scheme was checked in plain
Python (5.6 thousandths of a second each); there are no claims any more (G1). Nothing bounds the number of users (O6: up to
12,288 new ones a day), so these times have no upper end until O6 is decided. They can be
made smaller without changing a rule (the library copies and re-hashes all users where it
could touch only the changed ones).

**Third measurement, 2026-11-30** (the reviewed revision 3 library, commit a30f845, on a
4-core cloud machine; output kept with the
review notes). The same hostile state as
before, now with 53,760 linked science users, each with a full set of locked and held
tranches, and one full snapshot in each measured block (2,048 entries, 2,048 confirms), 1,024
members and 80 sends. A block on a payout day: "best 7.775 s of 3 runs (8.370, 8.678,
7.775)". The block after it: "best 6.932 s of 3 runs (6.932, 9.062, 7.259)". Peak memory 2.6
GB. The slowest run is inside the 60 seconds by a factor of 6.6, so `MAX_SPLIT` stays at
1,024. The drips are still the largest part (5.2 seconds); the state fingerprint takes 1.0 to
2.3 seconds, more than in revision 2 because of the users. Two things are still owed: the
same run on the machine that runs the pool, and an answer to O6, because 53,760 is no longer
the most users an attacker can have.

**Fourth measurement, 2026-12-03: the Rust rules, against 30-second blocks** (`node/`, the
state speed-up change that shares the account and user maps between states and lets the drips
visit only accounts with tranches; from `node/`, `cargo run --release -p goose-vectors --bin
worst-case -- --repeat 5` for the main state and the plain addresses, and `-- --science 161280
--plain "" --repeat 3` for three times the users; a 4-core Intel Xeon 2.30 GHz cloud machine
that other builds were using at the same time, load average 8 to 44, so these are upper
bounds). The hostile state of goosecoin-3-test with its real values: 53,760 linked science
users, each with 5 pool tranches and 95 held tranches (the most a paid account can hold under
the 1-day hold and 3-day drip), 1,024 members, 80 signed sends and one full signed snapshot
(2,048 entries, 2,048 confirms) in each block. Everything but the header and its one RandomX
hash is timed. A block on a payout day: best 0.56 s of 5; the block after it: best 0.50 s of
5; peak memory 538 MB. That is inside the 30 seconds by a factor of about 50. The same state
with three times the users (161,280): 1.7 s for the payout-day block and 2.0 s for the block
after it (best of 3), 1.6 GB. These are the same as before the change within the noise of the
machine, because every account of this state has tranches and is touched in every block. The
largest parts are the state root (0.3 to 0.5 s: every touched leaf is hashed again, with the
hash of its 95 held tranches) and steps C to E (0.15 to 0.33 s, mostly the drips). What the
change does show is on a large ordinary state: a block of 1,024 members on 1,000,000 plain
addresses took 0.16 s before and 0.09 s after, because the next state no longer copies every
account and the drips no longer visit every account; what is left is mostly the state root,
which reads every leaf.

**L2. 80 payments per block, flat minimum fee.**
`MAX_TXS = 80` and `MAX_BODY_BYTES = 512 KiB` followed the approved "about 80 payments a minute";
with 30-second blocks that is about 160 a minute (not measured). The minimum fee stays flat
(0.01 GOOSE since 2026-12-02, was 0.0001) whatever the size; a first send is 3.8 KB and later
sends 2.5 KB. Revisit before mainnet if blocks fill.

## State fingerprint

**R1. Flat list now, tree later? Measure.**
The root is a flat hash over one 32-byte hash per address (05 §4). It is the simplest form to get
identical in two programs. Its costs:

- Every block hashes 32 bytes per address in the state. Measured in the Python rules library:
  about 0.5 seconds per block per million addresses when leaf hashes are kept between blocks,
  about 4.6 seconds from nothing, and about 0.8 GB of memory per million addresses.
- Addresses can be added at up to 16 per block for free (N1) and 80 per block by paying fees.
  A hostile miner with all the blocks could add about 23,000 a day for free. That is slow enough
  for the test chain; it is not an answer for mainnet. One more way in exists since revision 3
  and does not grow without bound: an address that is paid for science for the first time
  (bounded by the science users the oracles confirmed). (The target of a claim was another,
  gone with fresh balances, G1.)
- The science state is hashed beside the addresses (08 §7): one hash per science user. Not
  measured yet.
- It gives no short proof of one balance. A Mini wallet has to trust the server it asks
  (07 §9), and a server can lie about any balance. The proof in 01 §6.4 only shows that a payment
  is in a block, not that the block is valid or on the best chain.

A tree can replace the flat list later by a header version change that touches only hashing, not
economics. Work package 1.2 measures both nodes on the hostile state of L1 before G0. Decide
before mainnet.

**R2. About 2,880 lots per active miner. Gone with the maturity tax (F2, g, 2026-12-01).**
A miner who was paid in every block held one lot per block for 48 hours, about 46 KB of state,
hashed in buckets. With no tax there are no lots and no buckets. Held vault tranches are still
hashed on their own (05 §3).

## Time and difficulty

**T1. No rule limits how far a block's time may run ahead of its parent. Closed by simulation.**
An earlier draft had "at most parent + 7,200 seconds". It was dropped: it does not protect the
difficulty, and after any stall longer than two hours it would force every block builder to write
a false time or halt the chain. The security review simulated the remaining rule (strictly
increasing times, plus the 120-second future limit as node policy): a miner with all the hash
power gains about 20% more blocks per day. Review 2 added forks to the simulation: a miner with
more than about half the hash power that also refuses to build on anyone else's blocks gains
about 12% (at 60%) to 19% (at 75% or more), and the dropped rule would not have stopped that
either. A minority miner gains nothing. Under today's goosecoin-2 rule a majority miner gets more
than eleven times the blocks.

**T2. The difficulty rule can leave the chain stalled for hours after a burst of hash power.**
Numbers in 04 §5: about 2 to 20 hours after an ordinary burst, and up to 33 hours if the burst
miner also stamps its blocks one second apart. The 30-block average is on g's list of fixed
economics, and it is what goosecoin-2 does today. A tighter limit in the "harder" direction or a different rule (ASERT)
would fix it. Both are economic decisions. Recommendation: keep for the test chain, decide before
mainnet. **Decided (g, 2026-12-08, issue 29): goosecoin-main uses ASERT with a one-hour half-life after
an anchor at block 242 (04 §2); the goosecoin-3 networks keep the average rule.** Simulated at 30-second
blocks, a hundredfold one-hour burst now costs about 6 hours instead of 18 to 27. Still to measure on the
rehearsal chain.

**T3. A node that is behind can be handed a cheap branch. Narrowed by the reorg limit of
07 §2, not closed.**
Found while the Python node was outlined, and measured by the attack advisor (REVIEW-LOG,
N-Q1). Times far apart let the difficulty of a branch fall to the easiest allowed after about
24 blocks' worth of work; every block after that costs 256 hashes. Such a branch never beats
the real chain, but a node that was switched off for 26 to 35 hours or longer, or a new
node, takes it if it hears it first. With the reorg limit counted in blocks, 1,441 of these
blocks locked the node out of the real chain for good.

What the draft does now: the limit counts the work of the node's own blocks above the fork
against the work of the block at the fork, so a cheap branch can always be left; the
minimum chain work counts checked blocks only; and a node below the minimum is not bound by
the limit.

What is left, reasoned and not run:

- To lock a node anyway, someone must put about a day of the whole network's work, at the
  difficulty of the fork, on a branch before the node hears the real chain. Against a node
  that was off for `D` days that needs about `1/D` of the hash power: half at 2 days, about
  a seventh at 7. One such branch works against every node that stopped within the day
  after its fork and hears the attacker first.
- A release that is old protects less: its newest checkpoint and its minimum chain work are
  old, and a day of work at an old difficulty can be cheap today. Releases should carry a
  fresh checkpoint, and a node that was off for many days should start from a current one.
- When the hash power of the real chain collapses, a day's blocks hold less work than
  `REORG_LIMIT` blocks at the old difficulty, and a miner with most of the hash power can
  rewrite more than 2,880 blocks until the work has added up.
- Not taken: letting a block count as final only after some hours on the node's own clock.
  It would need the lock to last for those hours, but two nodes with the same blocks would
  then decide differently, and the two programs could not be tested as a pair.

Recommendation: keep for the test chain. Who decides: the lead writes node policy; g hears
this at G0 with the rest of 07.

## Kept quirks (faithful to today)

**E1. Gone with the dev fund (F1, g, 2026-12-01).** A goose pool share that fell to the treasury
address was paid at once instead of being locked. There is no treasury address any more, and
every share is locked the same way (03 §4.4).

## Dependencies on other work

**X1. PR #18 (quantum-safe signatures) must adopt this byte layout.**
It currently signs and hashes JSON and uses the context `goosecoin tx`. Work package 1.2 builds
the Python goosecoin-3 node on top of PR #18 and changes it to 01 §4 and §7. The address format
and the key derivation of PR #18 are kept unchanged. Its rehearsal switch becomes the separate
rehearsal network of 06 §1. Its claim of old balances goes: goosecoin-3 starts with fresh
balances (G1, file 09). Its hybrid switch goes (K1).

**B1. The bridge trusts 20 confirmations and one node.**
Outside this rulebook, but 07 §2 states what the guardian must do. Blocks mainnet.

**M1. The mainnet column in 06 §1 is a plan, not an approval.**
Closed: the column is now goosecoin-main, with the values g approved (2026-12-05: fresh chain, start
difficulty as goosecoin-3, payout day 2,880 blocks, 7-day window, one offline admin key; 2026-12-07:
header format 1, own port, 3 science accounts; 2026-12-08: no dev share, `DEV_SHARE` 0). Its `GENESIS_TIME` is set at launch. Still open for mainnet
and not closed by this: O1 (the oracle design), A1 (the admin key), T2 (the difficulty rule) and B1 (the bridge).

**V1. Speed of 80 signature checks in the Python node.**
Measured in work package 1.2a: 80 checks take about 8 milliseconds. Closed.
