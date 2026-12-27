# Changelog

## 1.0.8 (2026-12-27)

A plain update: no chain rule changes. Wallets install it by themselves about a day after they first see it in the release log, or right
away with "Update now".

Faucet
- The game moved to a new nest: it runs on a new server, faucet.plzgib.info. If you pressed Play in 1.0.7, you won't be asked again:
  opening the tab sends your wallet address and network address there.
- Rockets you bought at the old faucet and didn't fire stay there. They don't show in 1.0.8, so fire them before you update.
- Fairer on slow lines, and leaving the tab in the middle of a round no longer hides how it ended.
- The goose stays up until the rocket's satellite hits him. Click a payout to see its payment.

Mining
- Pool payouts now count as mining. The mining total starts at 0 with this update, with a "GOOSE since" date. Your coins are all still there.
- A bar on every tab says when the goose pool your wallet needs isn't answering.
- `--pool` on a wallet with its own node counts for that run only.
- Bad connections can't hold up mining for long.

Explorer
- The full Explorer is in: all sends, waiting sends, top holders, charts and the full history of an address.
- Opening the Explorer tab contacts the Explorer server. It sees your network address and every address you look up, also when you run
  your own node.

Wallet
- New wallets need a passphrase of at least 10 characters, if you use one. Old wallets open as before.
- Narrow windows cut far less off, and the Pool tab lists only science workers seen in the last 3 days.

Thanks to SidGrip, who made the game and much of this: #247, #282, #283, #286 and #305, and the finds behind #302.

## 1.0.7 (2026-12-24)

A plain update: no chain rule changes. Wallets install it by themselves about a day after they first see it in the release log, or right
away with "Update now".

Faucet
- A new tab with a game, Grab a Goose Egg, by SidGrip (#223): sneak past the goose and win a little GOOSE. Rockets can be bought, and the faucet
  can be fed.
- The game runs on SidGrip's own server. Nothing is sent there before you press Play; after that it gets your wallet address and network
  address. Every payment still goes through the wallet's own Send form.

Mining and science
- Without a password on the wallet, mining goes on by itself after an update.
- New switch: open and mine by itself each time the wallet starts, also after a power cut if it had run for 10 minutes. It is off at
  first, and never works with a password. The wallet does not add itself to your start-up apps.
- Blocks you find alone say "mined" in Activity.
- Mining comes back sooner after a silent backup pool or a clock that was set back.
- Slowing science down can no longer leave it stopped after a crash.

Wallet
- The Explorer has a page for every address. Its list of sends needs a node of version 1.0.6 or later; the balance always shows.
- The words in the pictures are in all ten languages.
- A new key file survives a power cut on Linux and Mac.
- The Linux wallet closes cleanly when it is stopped with a signal, and draws round shapes on Arch and openSUSE.
- A payment in a block that was replaced shows once.

Node and tools
- `goosewallet send --nonce N` sends only as the account's next payment, so a payout can be tried again without paying twice.
- Windows builds of RandomX always have its speed settings on.
- Pool statistics and waiting sends cost a node less work.
- An explorer server with the history of every address.
- More test vectors for the mainnet rules, and mainnet refuses a clock offset.
- The three fetchers take a user list of at most 8 MB.
- The web wallet has its own repository now, plzgib/goosecoin-web-wallet.

## 1.0.6 (2026-12-24)

A plain update: no chain rule changes. Wallets install it by themselves about a day after they first see it in the release log, or right
away with "Update now". A wallet that restarts itself into an update mines again once it is opened.

Sending
- Both wallets ask before a payment to somebody whose earlier payment was refused but may still arrive, whatever else was sent
  in between.
- A send that cannot be saved takes back only itself: the rest of the activity list stays as it was.

Wallet
- Every message has words in all ten languages, the warnings that came with 1.0.5 included.
- GPU science stays off after a quit, also when BOINC did not answer.
- A key file that is damaged or cannot be read at the start says so, instead of looking like no wallet.
- On the backup pool, the pool pages show the backup pool's numbers.
- Quit and open again at once works, and a start that fails says why.
- Recovery words leave no copy in the computer's memory once they are shown or typed.

Web wallet
- Activity shows the coins that arrived, also after a reload and those from other devices.
- Sends and locking are stricter, and a phone that has only a comma can type an amount.
- Every build lists its files, and `web/check_live.py` compares a page on the internet with that list.

Node and pool
- Pools and payments are steadier, and a winning block is kept when new work arrives.
- "Paid today" counts the whole day, and a bug report counts as sent only when it arrived.
- A web page can read a public node's answers and the blocks of an address.

Fetchers and releases
- The fetchers use a limited amount of memory, and one slow neighbour no longer holds up the others.
- Uninstalling takes everything the installer made, and says so when the wallet is still open.

Thanks to SidGrip, whose pull requests #205, #207, #210, #212 and #247 are in here in part.

## 1.0.5 (2026-12-23)

A plain update: no chain rule changes. Wallets install it by themselves about a day after they first see it in the release log, or right
away with "Update now".

Sending
- When a node refused a send and that send may have landed all the same, the wallet says so and asks before it makes the
  next one. The web wallet does the same.
- The amount you can send counts the sends that are still on their way.
- A node that lags behind can no longer make the wallet refuse a send, send with a used number or list income twice.
- A send is followed again when its block was replaced while the wallet was closed, and a waiting payment is tried again
  when handing it on failed.

Wallet
- If the key file goes missing or is damaged while the wallet is open, the wallet says so and offers to write it again.
- Settings that cannot be read are no longer taken for empty ones: the wallet waits for you before it goes online.
- The wallet opens also when its own node cannot start, and starts that node again after a disk error.
- Locking the wallet always drops the keys, also when stopping mining fails.
- Pool mining stays signed in after a bug report, and in light mode Stop holds whatever the pool does.
- A locked wallet says when someone asks to move its science account. The science client uses the proxy you set.
- If an update goes wrong twice in a row, the wallet still has the old program to go back to.
- Arabic and Urdu: amounts read left to right and the sliders point the right way. A browser never translates the 24
  recovery words or a signed message.

Node and pool
- Sync looks at every peer's chain and tries the next address when one does not answer.
- The goose pool gives no new work while its own node is behind, and a crash in its first set-up no longer blocks it.
- Waiting sends keep their 24-hour limit after a reorganisation.

Fetchers and releases
- The three fetchers share out their places fairly, stay up when a neighbour sends bad data, and follow a change of the
  signing keys by themselves. Whoever runs one updates it together with the others.
- Before a release is signed, the signing tool checks that its files belong together and shows every one of them.

Thanks to SidGrip for the community fixes that make up a large part of this release.

## 1.0.4 (2026-12-23)

A plain update: no chain rule changes. Wallets install it by themselves about a day after they first see it in the release log, or right
away with "Update now".

Wallet
- New to GPU science? You can now make a Kessler@Home account inside the wallet: on the sign-in sheet, press "New here?
  Create an account". The wallet signs you in, joins the team and adds its code to your user name, so that the account
  pays this wallet. Science stays off until you turn it on, and your password is never saved. If Kessler@Home says no,
  the form links to its own sign-up page and shows the invite code. (#104, #238)
- Signing in to or out of Kessler@Home no longer freezes the science screens, or quitting, while the science client
  starts. (#238)
- After a crash or a power cut, mining and science that were on stay off until you turn them on again. A pause you set
  still runs out by itself. (#158, #230)
- "Save a key file copy" says "Saved" only after the file read back the same, and a new "Show in folder" button opens
  it. On Windows it now saves to the Documents folder Windows really uses, also when that is in OneDrive or on another
  drive. (#224, #226)
- Saved contacts are no longer wiped when their file could not be read for a moment. A damaged file is copied aside
  before anything is written. (#228, #234)
- An open wallet with a password now says to quit and open it again to finish an update. Before, it promised a restart
  that never came. (#220, #229)
- Linux: the Mine tab shows its picture and links with mining off too. (#160, #231)
- The window's title bar shows the version: "GOOSE 1.0.4". (#235, #236)

Is your wallet open with a password? Your current version may say that it restarts by itself. It does not while the wallet is
unlocked: once 1.0.4 is installed, quit the wallet and open it again.

Saved a key file copy with 1.0.0 to 1.0.3 and can't find it? Search This PC for "goose3-key-copy".

## 1.0.3 (2026-12-20)

A plain update: no chain rule changes. Wallets install it by themselves about a day after they first see it in the release log, or right
away with "Update now".

Wallet
- Windows: a wallet that already downloaded one update but has not restarted yet can now install the next one, instead
  of stopping with "cannot move the running program aside (os error 5)". (#215, #216)
- When the built-in goose pool stops answering while you mine, mining moves to the backup goose pool
  (pool2.plzgib.info) after about a minute, and moves back by itself once the main pool answers again. Only the
  built-in pool, only while mining is already on; your setting stays the same. (#217, #218)
- With science off or paused, the wallet starts no science helpers in the background, and it leaves a BOINC you
  installed yourself alone once that BOINC has taken the wallet's stop. (#187, #219)

Stuck on an older version with "os error 5"? That wallet runs the old update code, so it needs a hand once: quit the
wallet fully (tray icon > Quit), open it again, then press "Update now". If that still fails, download the 1.0.3
Windows zip from this release, quit the wallet, and copy the zip's goosecoin-wallet.exe over the old one in your
install folder.

## 1.0.2 (2026-12-18)

A plain update: no chain rule changes. Wallets install it by themselves about a day after they first see it in the release log, or right
away with "Update now".

Wallet
- Mining is faster: the miner starts the next hash while it finishes the last one (about 20% more hashes on a Windows
  test PC). (#121, #127)
- A new switch, Settings > Advanced > "Classic mining, as in 1.0.0", for a computer where mining got slower after an
  update. (#121, #127)
- The mining presets follow the thread dial; Balanced uses half the threads, rounded up. (#163, #164)
- After mining stops for a moment (a preset, the schedule) the wallet keeps its mining data for 3 minutes, so starting
  again is quick. (#121, #127)
- A Leaderboard tab: team 79's climb up the Kessler@Home team list, drawn as a skein of geese. Display only; projections
  say "at today's pace". (#123, #124, #126, #129)
- The wallet in ten more languages: Chinese, Hindi, Spanish, French, Arabic, Bengali, Portuguese (Brazil), Russian,
  Urdu and Indonesian, picked with the globe button in Settings. Arabic and Urdu read right to left. English stays the
  default. (#115, #122, #148, #169, #170, #171, #172, #173, #176)
- If a new version will not start after an update, the wallet puts the old one back and says so once. (#128, #132,
  #140, #142, #155, #156)
- A damaged activity list is set aside safely and never stops you from sending. (#131, #133)
- The wallet is named GOOSECOIN WALLET everywhere: window, tray, installers and file properties. (#161, #162)

Node and pool
- A solo miner hands in a found block and takes new work at once. (#134, #135)
- Sync gets past a deep fork and fetches the heaviest branch first. (#125, #130)
- The goose pool checks its file's chain before it changes it, and the wallet runs the node's start check on its
  pinned values. (#136, #137)
- The goose pool lists the top Kessler teams for the Leaderboard (already live on the pool). (#123, #126)

Install and fetchers
- A page that says how to check a wallet download (docs/VERIFY.md), and a one-command build for Linux and Windows
  (docs/BUILDING.md) that marks its result as unsigned. (#141, #143, #146, #150, #152, #153)
- Fetcher A keeps its progress when a sync stops midway. (#117, #120)

Thanks to SidGrip for the community review behind the updater and start-check fixes.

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
