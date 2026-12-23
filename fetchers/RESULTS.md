# Three test fetchers: results of 2026-11-30

Three fetcher programs (A, B, C) were written apart, each by its own builder from
`spec/08-science-credit.md` §9 and §10 and `PROTOCOL.md` alone, without seeing the other two. They
ran against each other on a private test network: the goose3 test chain (cheap proof of work),
a stand-in for Kessler's statistics files (an anonymised copy of the real file of 2026-11-30, 548
users, plus test accounts), and a relay between the fetchers that adds delay, cuts links and lets
the harness play a dishonest fetcher. The clock runs 60 times fast (10 times in the P3b-1 runs).
Nothing touched the live chain, the goose pool, the bridge or Kessler.

## Summary

| what | result |
|---|---|
| A, B and C sign the same bytes | **yes**: 3 runs with every fetcher in turn as proposer, 3 exports each, every snapshot signed at the first check except where a record really differed; 40 sign-ups, 9 more, rises, team changes, a name with two codes, `goose:fan`, a 4th decimal |
| Reading Kessler's file, the three side by side | 59 hand-made files and 25,000 changed ones: **2 gaps in the rulebook** (F1, F2 below) and B too lenient on broken XML declarations |
| Attack Q3b-1 (a proposer holds a turn open to get a thief's move signed over the owner's cancel) | **holds** with each of A, B and C as the honest signer: it answers and does not sign; the account stays with the owner. Control with an endless copy: the thief gets the account each time, so the test can see the attack |
| Q3b-2 (a cancel that reached the signer under 5 minutes before) | **closed**. First measured: such a cancel was missed and the thief's move was signed. g then chose the stronger rule (2026-11-30): a signer adds a cancel it holds for a move the proposal completes to the records of the turn. Rerun with each of A, B and C as signer: each answers with the cancel, never signs the move, and the account stays with the owner |
| Attack P3b-1 (a stream of newly signed requests for 300 linked accounts, 0.2 to 1 s between fetchers) | **holds**: every export signed in turn 0, 0.3 to 3 minutes after the fetchers were ready, 2 proposals and 1 answer per export. Control without the fixed set: the exports still got in, but took 7 to 8 minutes, two turns and about 165 proposals and 165 answers each. So the fixed set does what it is for; at 300 accounts the old rule was slow, not stuck (the advisor estimated 480 to 2,400 accounts for no snapshot at all) |
| One implementation bug found by the attacks | B did not keep the proposer's signature when it signed, so a proposer that kept the snapshot to itself held it back (N3b-2). Fixed (one line), the Q3b-1 control then worked with B too |

## Decided by g on 2026-11-30, written into the draft rulebook

- Abuse checks stay report only, with no minimum Kessler credit (ISSUES O6).
- The theft rule above (08 §9 Check and sign; ISSUES O8; REVIEW-LOG Q3b-2).
- The first science payout is spread over 24 payout days with gains, a 24th of the pile each
  day on top of the usual pay (new 08 §6.1, 03 §2.4 and §2.5, 05, 06 `SPREAD_DAYS`; ISSUES O7).
  The library and the Rust node do not have it yet; that is owed when the node work resumes.

## Findings for the rulebook (08 §9)

- **F1. "has ID N".** "exactly one `id` child whose text is ASCII digits only ..." reads two ways.
  A took "exactly one of the `id` children has such a text", so `<id>7</id><id>abc</id>` has ID 7. B
  and C took "exactly one `id` child, and its text is ...", so that element has no ID. Two fetchers
  then build different snapshots for one file. Proposed wording: "has exactly one `id` child, and
  the text of that child is ...". A is to follow it.
- **F2. Encodings and character references.** The text says "well-formed XML" and nothing about the
  encoding. B refuses a file declared ISO-8859-1 or UTF-16 and refuses `&#13;`; A and C take all
  three. B also takes some broken XML declarations the others refuse. Kessler serves UTF-8.
  Proposed: "The file is used only if it is UTF-8 and well-formed XML 1.0 (a declared encoding
  other than UTF-8 is not used)". B is to take `&#13;` and refuse broken declarations.
- **F3. Which signatures a finished snapshot carries.** B puts in the `k` lowest positions it
  holds, A and C every signature they hold. Both pass on the chain and `core` is the same, so this
  is harmless, but two oracles can hand in different bytes for one snapshot. Proposed: "exactly
  `k` signatures, the lowest positions".
- **F4. A record that loses to the held one.** A answers "taken" and passes it on, B refuses it
  and does not pass it on, C answers "known" and passes it on. No build changes. Wording only.
- **F5. `base_height` at the first block.** All three read "not below `GENESIS_HEIGHT`" as
  allowing height 0, so the first snapshot comes about 6 blocks after launch, not "about the first
  hour after launch" as the text says. Wording only.

## Load

A first P3b-1 run sent requests as fast as the harness could sign them (about 240 a second, 130,000
during one export) with all three fetchers and the harness on one 4-core machine. The export still
got in, but after 92 minutes and 19 turns. The harness's relay was itself overloaded in that run (it
passed 194,000 records between fetchers), so the number says more about one small machine than
about the rules. With one request per account per minute (about 5,700 per export) every export got
in in turn 0. The cost of a real flood on separate machines is still not measured (as ISSUES O6
and N3b-4 already say).

## Not tried yet

Reorganisations and admin bars during a turn, more than 2,048 sign-ups at
once against the real limit, a fetcher restart in the middle of a turn, clock skew between
fetchers, and fetchers on separate machines. An oracle list change was added later: scenario `keychange`.

## How to run

```
chain3/native/build.sh                                   # once
python3 -m pytest fetchers/a/tests fetchers/b/tests fetchers/c/tests -q
python3 fetchers/testnet/xmldiff.py 5000                 # the three file readers side by side
cd fetchers/testnet
python3 scenarios.py basic --impls=a,b,c                 # about 4 minutes
python3 scenarios.py q3b1  --impls=a,b,c                 # the signer is the third; about 10 minutes
python3 scenarios.py q3b2  --impls=b,c,a
python3 scenarios.py p3b1  --impls=a,b,c                 # about an hour (fixed set, then the control)
python3 scenarios.py keychange --impls=a,b,c             # the first one's key is replaced; about 4 minutes
```

Results land in `/tmp/claude-0/fetch-runs/<name>.result.json`. `FETCH_BASE_PORT` moves the ports
(each run uses base to base + 300).
