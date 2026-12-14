# Changelog

## 1.0.1 (2026-12-14)

A plain update: no chain rule changes. Wallets install it by themselves about a day after they first see it in the release log, or right
away with "Update now".

**Please note:** after this update installs, mining starts again only once you open your wallet ("Open my wallet",
or "Unlock" if it has a password). GPU science carries on by itself only if it was on and not paused.

Noted: a request to take over the Goosecoin Kessler team was declined; the team is secure. Hardening of how science
payouts depend on the team is planned for a later update.

Wallet
- Mining is faster when the computer allows huge pages (about +40% on one thread on a Windows test PC); it falls back
  to normal memory by itself and never asks for admin rights. See docs/HUGE-PAGES.md. (#111, #112)
- A weekly schedule that switches mining presets at set times. (#81, #82)
- The Science and Pool lists show each science worker by their Kessler name, total credit and days on the team. (#95, #101)
- Home shows "1.0.x is ready · Update now" when an update is waiting; no LIGHT tag, and NODE when you run your own
  node. (#94, #100)
- A science client that is slow to start gets up to 5 minutes to answer, and mainnet science uses its own port, 31429
  (the test network keeps 31428). (#85, #98)
- The Science sign tells the truth when science is on with no task; the sign-in sheet says the wallet's code goes in
  your Kessler name; signing out stops a waiting link; a wallet in WSL uses its own science ports. (#103, #105, #106,
  #107, #109)
- Typing your Kessler user ID puts this wallet's code in place of an old one in your Kessler name. (#65, #66)
- Mining stays on while GPU science is on. (#69, #70)
- Activity shows one summary line for a stretch of payouts. (#78, #79)
- The Mine tab's Start/Stop button comes back after switching the bar. (#71, #89)

Node and pool
- A public node can ask to be listed; the seeds check it before handing it out, and tell it whether it is listed.
  See docs/PUBLIC-NODE.md. (#96, #102, #108, #110)
- A fair peer list: one spelling per node, grouped by provider, answers shuffled. (#80, #93)
- Mining start-up waits for every thread, and the pool never drops a winning block. (#97, #99)
- The pool shows each science worker's Kessler name and first day on the team. (#88, #92)
- The pool's report desk can post through a relay and logs why a post failed. (#72, #77)
- How to run a private RandomX pool, tested end to end. (#83, #84)

Install and fetchers
- The download names the mainnet wallet and its release key. (#90, #91)
- The fetcher image carries the mainnet launch keys. (#63, #64)

Thanks to SidGrip for the community reviews and ideas behind the public-node and safety work.

## 1.0.0 (2026-12-09)

First version of the Goosecoin repo, seeded from Goose3 at wallet 1.8.0 (commit e7425c3). Nothing here is a mainnet
yet: the chain rules, launch values, update and release addresses still say Goose3 and change only in the rules PR,
with the maintainer's approval. The Goose3 changelog stays in that repo.
