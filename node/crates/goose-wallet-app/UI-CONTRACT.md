# The wallet app's UI contract

The line between the screens and the wallet. Everything the screens can do is in this file, and the
screens can do nothing else: they have no network, no files and no keys. A new set of screens (a
fork's own look) replaces the `ui/` folder and keeps this contract.

## The page

- The screens are plain files in `ui/` (`index.html` first), built into the binary and served to the
  system webview as `goose://app/<path>`. No framework, no build step, no fonts or scripts from the
  internet: the content security policy allows only `goose://app` (`default-src goose:; img-src goose:
  data:; style-src goose: 'unsafe-inline'`). Fonts ship in `ui/` or the page uses system fonts.
- One global, `window.goose`, set up before the page's scripts run:
  - `goose.call(name, args = {}) -> Promise<answer>`: one command (below). The promise resolves to
    the answer object when `ok` is true and rejects with an `Error` whose `message` is the answer's
    `error` text (plain words, fit to show a person) and whose `code` is a short word when there is one.
  - `goose.on(event, fn)`: the events below. The app also works if a screen never listens; polling
    the commands is enough.
- The page is one window, about 1100 x 720 at first, at least 380 wide (phone width must still work).
- For work without the app: `ui/dev/mock.js` gives `window.goose` with made-up answers in the same
  shapes, so the screens open in any browser (`ui/dev/index.html`). The app never loads `ui/dev/`.

## Numbers

Amounts are strings. `*_base` is in base units (1 GOOSE = 100,000,000), decimal digits only;
`*_goose` is the same amount as text in GOOSE ("12.5", no grouping, no trailing zeros). When a command
takes an amount, it takes GOOSE text ("1.5"). Times are whole seconds since 1970. Heights are numbers.

## Commands

Every answer has `ok`. Errors: `{ok: false, error: "words", code}`. `code` is "locked" (the wallet must
be unlocked first), "no_wallet" (there is none yet), or null.

### The app

| name | args | answer |
|---|---|---|
| `app.info` | | `edition` ("mini": light mode, no node; "full": the wallet's own node. One app: it changes when `own_node` is switched, so read it again after a switch), `version`, `net` ("goosecoin-3" by default; "goosecoin-3-test" in a build without the launch pin), `wallet` ("none", "locked" or "open"), `protected` (bool, the key file has a password), `passphrase` (bool), `address` (or null when there is no wallet), `science_move` (while the wallet is locked: the Kessler user whose science pay someone asked to move to another wallet, as a string, or null; the unlock screen then says that a locked wallet cannot cancel it), `key_file_gone` (bool: the key file of the wallet opened in this run is not on this PC any more; see "When the key file is gone". The web wallet leaves it out), `key_file_wrong` (bool: a file is there, but not as this run opened or wrote it: damaged, or another one; as with `key_file_gone`), `settings_unread` (bool: settings.json could not be read at this start; see "When the settings cannot be read"), `faucet` (`{configured, dev, payments}`: the Faucet tab shows only when `configured` is true, that is when this network has a faucet pinned or one was given at the start. The web wallet leaves it out and has no such tab), `links` (`{kessler_team, source, explorer, kessler_signup}`: the only links `app.open_link` opens), `kessler_invite` (the invite code Kessler@Home shows to everyone on its front page: the form for a new account starts with it) |
| `app.open_link` | `url` | opens one of `app.info`'s `links` in the person's own browser |
| `app.touch` | | the person is using the wallet now (the screens send it on their clicks and keys, at most twice a minute, while `idle_lock` is on). Nothing else |

On macOS, `app.info` also gives `science_disabled_reason` (a sentence). The screens keep the Science tab
visible and disabled and fall back to Wallet for Science routes. Settings shows the link status and Allow a move
for an existing Kessler link in the `linked` or `move waiting` state. An absent field means science is available.

### The wallet

| name | args | answer |
|---|---|---|
| `wallet.create` | `password` (string or null; a password is at least 10 characters), `passphrase` (string or null; a new passphrase is at least 10 characters — Unicode scalar values — and at most 256 UTF-8 bytes) | `address`, `words` (one string: 24 words with spaces between, shown once; the screen must make the person write them down), `warnings` (list of plain sentences to show) |
| `wallet.restore` | `words` (one string, case-insensitive, split on whitespace or U+FEFF), `password` (or null; at least 10 characters), `passphrase` (or null; any non-empty passphrase up to 256 UTF-8 bytes, including older shorter ones) | `address`, `warnings` |
| `wallet.unlock` | `password` (null for a file without one) | `address`. Desktop unlock, including automatic startup unlock, removes a legacy `wallet.new` (through 1.0.4), as `wallet.recover` and `wallet.password` do, only if its header matches the address and network, it has a key field, and `wallet.key` still matches the file just opened or written. Otherwise `wallet.new` stays. |
| `wallet.lock` | | |
| `wallet.words` | `password` (needed when the file has one) | `words`, `passphrase` (bool), `warnings` |
| `wallet.backup` | | `path` (where the copy went; it was read back and is the same), `can_show` (`wallet.show_copy` can open its folder; the web wallet leaves it out). Needs an open wallet with a password, and the key file must be the open wallet's. A copy of the sealed key file, byte for byte, in the person's Documents folder, the one Windows itself names (it can be in OneDrive or on another drive), or in their home folder when Documents is missing or cannot be written, named `goose3-key-copy-<8 letters of the address>.key` (then `-2`, `-3`, ...): never over another file. A wallet without a password is refused (the copy would hold the key in plain sight) |
| `wallet.show_copy` | | opens the folder of the last copy `wallet.backup` made since the start, with the file selected where the system can. Takes no path. An error when the file is not there any more (moved or deleted). Desktop only |
| `wallet.import` | `text` (the copy's text, at most 64 KiB), `password` (the copy's password) | `address`, `warnings`. Only when this PC has no wallet. The copy must have a password, open with it and be for this wallet's network (a copy without a password is refused: the 24 words bring that wallet back). The key is then sealed afresh with the same password as this PC's key file (nothing else of the copy is kept) and the wallet opens |
| `wallet.recover` | `words` (one string, read as in `wallet.restore`), `password` (the new one: at least 10 characters, or null), `passphrase` (needed exactly when the wallet has one; any non-empty passphrase up to 256 UTF-8 bytes, including older shorter ones) | `address`, `warnings`. For a forgotten password: the words must give the address of this PC's key file, which is then sealed again with the new password, and the wallet opens. Words (or a passphrase) for any other wallet change nothing and say so |
| `wallet.put_back` | | writes the key file again, byte for byte as it was, when it is gone from this PC. Works while the wallet is open and after it was locked. Never over another file or a damaged one: an error then that names the folder to move it out of, and nothing is written. Desktop only |
| `wallet.password` | `password` (the current one; needed when the file has one), `new_password` (string, at least 10 characters) | `protected` (true). Needs an open wallet. The key file is sealed again with the new password; a wallet made without one gets one here. The key file is only ever written over by these two commands, and only with the same key. When it is gone, both write it again |
| `wallet.balance` | | `balance_base`, `balance_goose`, `spendable_goose` (the balance less the amounts and fees of this wallet's sends that it has not paid for yet, on their way or in a block the node has not reached: the Send screen's "You can spend"; without this field the screen shows `balance_goose`), `held_goose` (what the science vault still holds: each tranche less what its drip has paid by this height), `dripping_goose` (vesting), `nonce`, `height`, `source` ("your node" or "reported by the pool": light mode says so next to every balance) |
| `wallet.check_address` | `to` | `ok` true with `address`, or an error saying what is wrong (a typo is caught). Only goose1 addresses: the hex form has no checksum, so it is refused. `own` is true for the open wallet's own address (the chain refuses a send to yourself: the screen says so and goes no further). `reserved` is "burn" or "pool" for those two addresses (the chain takes sends to them) with `reserved_warning` in words; the screen shows the words and asks the person to confirm |
| `contacts.list` | | `contacts`: the address book, a list of `{name, address}` (address in the goose1 form), in the order saved. Kept in `contacts.json` in the wallet's data folder, beside `settings.json`; nothing secret is in it. Needs no unlocked wallet. The names and addresses are plain text: the file shows who the person pays and the wallet password does not cover it. A file that holds the same address twice keeps the first. The file is read again at every call, so a file that could not be read for a moment shows up at the next one, with no restart; while it cannot be read the list shows the last good read. |
| `contacts.save` | `name`, `address`, `was` (optional: the address of the entry to change; without it a new entry is added) | `contacts` (the whole list). The name is trimmed, runs of spaces become one, 1 to 40 characters, no control characters. The address is checked as `wallet.check_address` checks it (goose1 spelling and typo check) and written in its goose1 form. Two entries never share an address; up to 500 entries. The burn address and the goose pool's account may be saved (the book never blocks an address). An error says what is wrong and changes nothing. A file that cannot be read gives an error and is left as it is. A file that is damaged or has lines that cannot be read is first copied to `contacts.json.damaged-<seconds>` beside it (no copy, no save), then the readable entries are saved. |
| `contacts.delete` | `address` | `contacts`. A file that cannot be read or is damaged is treated as in `contacts.save`. Only the saved name goes. |
| `wallet.quote` | `to`, `amount`, `fee` (optional, GOOSE), `review_id` (optional: one-use draft id from `faucet.prepare`) | `amount_goose`, `fee_goose`, `total_goose`, `enough` (bool; the desktop wallet counts its own sends that the balance has not paid for yet), `why` (words when not enough; never a bare E_ code the wallet knows), `fee_high` (bool: the fee is over 100 times the smallest; the screen asks the person to confirm it), `reserved`, `reserved_warning` (as in `wallet.check_address`), `maybe_paid` (words when an earlier send to the same address was refused but may have landed or may still land beside this one; else null: the screen asks the person to confirm the new send). A quote (and so a send) to the wallet's own address is an error in words. When `review_id` is present, the backend also verifies that `to`, `amount` and expiry still match that faucet draft; ordinary sends omit `review_id` and are never restricted |
| `wallet.send` | `to`, `amount`, `fee` (optional), `fee_high_ok` (true once the person confirmed a high fee), `reserved_ok` (true once the person confirmed a send to the burn or pool address), `again_ok` (true once the person confirmed `maybe_paid`), `review_id` (optional: one-use draft id from `faucet.prepare`) | `id`, `status` ("on its way"), `warnings` (a list of sentences the done screen shows as they are, such as "The node did not answer. The send is saved and offered again every minute; do not send it again."; empty when all went well), plus what `wallet.quote` gives. At most 16 sends are on their way at once (a node keeps no more per sender); the 17th is refused with words to wait. While the node has not come as far as the wallet's last look (its own node while it syncs, a pool that lags) and shows a number that a send of this wallet has used, the send is refused with words to wait: nothing is signed. When `review_id` is present and the send is saved, the draft is consumed and its transaction id is recorded against the rocket invoice to prevent repeat payments |
| `wallet.activity` | | `items`: list of `{kind ("sent", "received", "mined", "payout", "pool", "vault"), amount_goose, other (address or null), id (or null), height (or null), time, status ("on its way", "in block N", "refused (CODE)")}`, newest first. A line may also carry `old: true` (the web wallet: it was in the chain before the wallet first read its list): the screens show it like any other and never announce it as new. A send on its way is offered to the node again every minute (a node that restarted, or a reorganisation, takes it back). "in block N" is the block the node says holds the send's own id (it is asked by id, `GET /api/tx`, or in the wallet's own node directly, so how long the wallet was away does not matter; a pool that has no such call is looked through for the last blocks only). A send is `refused (CODE)` only when the node says so: it refuses the send itself, or, for a number the account has used, says the number is used while it finds the send in no block and not waiting. A node that has not come as far as the wallet's last look (its own node while it syncs, a pool that lags; the last look is kept over a restart) refuses nothing: the send stays "on its way" until the node is there (a last look higher than the chain can have come holds nothing back). Not finding a send never marks it refused: it stays "on its way" (except an expired faucet rocket payment whose nonce is unused, which is softly marked `refused (invoice_expired)` so later sends do not stall, while still checked for 120 blocks). A send in a block that leaves the best chain is "on its way" again. Its signed bytes are kept until its block is 2,880 blocks down (the most a node reorganises); a node that has not reached the block never moves it back. If the wallet was closed that long, the send is "on its way" again only when the node does not have it, the account has not used its number and its signed bytes are still kept. A send refused over its number (nonce_used_elsewhere, E_TX_NONCE, or invoice_expired) or for lack of funds (E_TX_FUNDS) is looked for again at each block for 120 blocks, counted from when the node has come as far as the last look, and corrected if it is in a block. The app keeps the sends it made; the rest comes from the node. "pool" and "vault" are what the goose pool payouts and the science vault dripped into the balance since the last look (worked out from the account's tranches). After those drips and named sends, the blocks can account for a "payout" from a mining split and "mined" from mining alone, up to what came in. The blocks must link the last look's tip to this one. Any money left is "received"; when linked blocks have drips that exceed what came in after named sends, that whole amount is "received". When a block that paid mining is replaced, its old line stays and later mining works off that amount before another mining line is written. A send to this wallet is its own "received" line with `other` (the sender), `id` and its block, read from the blocks since the last look (at most 40 from a pool, 2,880 from the own node; after a longer gap, or for what came in while the wallet was closed, there is no such line). The newest 200 sends and receipts with an id are kept, and 200 other lines. `notice`: a sentence when the settings could not be saved as the wallet opened (a full disk, say: they count for this run) or when something was wrong with the activity file, else null: a damaged file is copied aside (`activity.json.damaged-<time>`, the newest 5 kept) and a new list started, or its readable lines kept; a file another program holds is never written over while it cannot be read (the list goes to `activity.json.held` beside it, and each save tries the file again, then joins the two). A damaged or unreadable `activity.json.held` is never deleted or written over: its readable lines are used and it is copied aside, and the notice says so. One that cannot be read or copied is read again at the next save; if it still cannot be used whole, it is renamed to `activity.json.damaged-<time>` (before a new held file is written, or after activity.json is saved; it goes back when the new held file cannot be written). A damaged or held file never stops a send; only a folder where nothing at all can be written does (a send is written down before it goes out). The Wallet tab shows it as one line above the feed, and the "See all" sheet at its top. The file stays under about 900 KB (older wallets read back 1 MiB): the signed bytes of the deepest sends in a block go first. `totals`: null before the first look at this address, else `{since, today, week, all}`, each `{mining, pool, vault}` in GOOSE: what mined blocks and RandomX pool payouts (`mining`), the goose pool and the science vault have paid since `since` (unix seconds; up to a day before it when the node was still catching up), saved past the 200 lines; `week` is today and the 6 days before, by the PC's own date. Where the wallet cannot be sure, a total is too low rather than too high: money a replaced block took back is left out until later mining has made it up (for good where its line was never counted), a line written after a gap counts for the day the gap began or the day before, and lines written while the node's newest block is over a day old, and in the look after that, are not counted. |

`create` and `restore` need `wallet` "none"; the other wallet commands need "open" (`unlock` needs
"locked"). A password or passphrase that is empty is refused with a plain error: the screen sends null
for "none".

A node that has not reached the block of the last look (the wallet's own node that starts empty, a pool that
lags) writes no "received", "mined", "payout", "pool" or "vault" line in `wallet.activity`: that income was listed already.
When it gets there, linked blocks can account for mining within the same block limits, with the rest on one "received" line ("closed" after a start), and no line when the account's
number moved. A last look the chain cannot have reached holds nothing back; one up to 2,880 blocks above the node is
waited for, also on a test network that started again.

### When the settings cannot be read

settings.json may be there and still not be usable: cut short, filled with zeros, too big, not a list of settings, with a
setting of the wrong kind (a number where a text belongs), or held by another program for longer than a second. The
wallet does not know then whether the person uses a proxy, or turned start-up mining off. So for as long as `unread` is set:

- Nothing is written over the file. Settings the person changes work and stay in memory.
- No request leaves this PC: not to the goose pool, other nodes, the fetchers, Kessler@Home or the release log, with or
  without a proxy. Commands that need the network answer with an error.
- Mining does not start by itself: not by start-up mining, not by the schedule, not after a restart into an update.
  `mining.set` with `on` true, `science.set` with `gpu` "on" and the Kessler@Home account commands answer with an error that says to look at Settings first.
- The screens show a bar above every tab and above the unlock screen. The first card in Settings asks for the proxy,
  shows the goose pool and has one button, "Use these settings": `settings.set` with `proxy` and `checked`.

`checked` first keeps the old file as `settings.json.damaged-<seconds>` beside it (a copy, or the file itself under that
name when it cannot be read), then writes the new one. When that does not work the call gives an error and the wallet goes
on waiting. When the file reads well by then, the call gives an error that says to quit and open the wallet again: the
person's own settings are in it, and it is not replaced. A file that reads well at the next start is used as if nothing
had happened.

### When the key file is gone

A clean-up program, a sync folder, an antivirus or the person can take `wallet.key` away while the wallet runs. From the
moment a wallet opens until the wallet quits, it keeps the key file's text in memory, also while it is locked. So with
the file gone:

- `app.info` says "open" or "locked" as before, never "none", with `key_file_gone` true, and `key_file` is sent. The
  screens show a bar above every tab and above the unlock screen, with "Put the key file back" (`wallet.put_back`) and,
  while the wallet is open, "See my 24 words".
- `wallet.words`, `wallet.backup`, `wallet.password`, `wallet.unlock` and `wallet.recover` work as ever, with the same
  password. The password is always checked against the wallet's own key file text, never against a file that was put in
  its place.
- `wallet.create`, `wallet.restore` and `wallet.import` make or take in no other wallet: an error, and nothing changes.
  Only this same wallet's own words or key file copy are taken; they write the file again.
- The wallet does not restart into an update. Quitting drops the last copy of the key, so the screens ask first.

A `wallet.key` that is there but is not as this run opened or wrote it (emptied, damaged, another wallet's, an older
copy; other line ends do not count) is the same case with `key_file_wrong` true: the same bar in other words, the same
question before a quit, no restart. The words, copy and unlock use the wallet's own text. `wallet.put_back` works once the
person has moved that file away; `wallet.password` and `wallet.recover` write over it only when it names the same wallet.
A file that another program holds for a moment is neither gone nor wrong: only the restart waits for it.

To remove the wallet from this PC on purpose, quit it first: while it runs it still has the key, and "Put the key file
back" writes the file again.

The screens offer setup (a new wallet, words, a copy) only when `app.info` says "none", also after the code "no_wallet".
A `wallet.key` that was already damaged, or was another file, when the wallet started is no wallet to open and not
"none" either: `app.info` fails with a sentence that says so and names the folder, and the start screen shows it.

### A wallet that opens by itself

The wallet program, not the screens, opens a wallet without a password as it starts, before the window is there, in these
two cases and no other. `app.info` then says "open" from the first call.

- The start is a restart into an update and the wallet was open and mining as it began (or mining rested by the schedule):
  always, whatever the settings say. It opens and mines on. If mining was off, `open_alone` below opens the wallet and
  mining stays off until the person starts it, a new schedule level does, or the next start.
- `open_alone` is on: at every start, after a crash or a power cut too. It opens and mines. But when the run that crashed had
  opened by itself too and had not lasted 10 minutes (`on_trial` in `settings.json`), mining may be what crashes the wallet:
  `mining_waits` is set, and the wallet stays locked until the person opens it. When that mark cannot be saved (a full
  disk), it opens and does not mine. While the schedule's Rest holds mining there is no mark: nothing mines.

It never does: with a password; while the settings cannot be read; while `mining_waits` is set; for `--check`. A pool that
does not answer yet, as on a PC whose network comes up later, does not hold up the window: mining is on and tried again
until it does. The schedule's Rest holds this mining as any other. The wallet adds itself to no start-up list of the
system: that is for the person to do.

### Bug reports (issue #107)

| name | args | answer |
|---|---|---|
| `report.send` | `text` (5 to 1,000 characters, counted as characters and after trimming; a tab becomes a space and a soft hyphen is dropped; no other control or invisible characters, which the desk refuses), `doing` (optional: what the person was doing, up to 500 characters, the same rules), `contact` (optional: a Discord name for a reply, up to 40 of letters, digits, space and `. _ + -`), `tab` (optional: the tab the report names: the tab whose bug button opened it, or the tab the person was on before Settings when it opens from the Settings card), `log` (optional bool, default true: add the tail of the wallet's log), `preview` (optional bool: send nothing) | `id` (four capital hex digits the done screen shows, so the person can name the report on Discord; null when an older pool took the plain report); with `preview` true, `preview` (the report as plain text, exactly the parts the pool would get, without the id) and `warn` (true when the typed text looks like a key, a password or secret words: the screen warns, it never blocks or changes the text). Sends one report to this wallet's own goose pool (`POST /pool/report`, no `Origin`). The pool gets `text`, `app` (the wallet's version), `os` ("Windows", "Linux" or "macOS") and `more` (issue #198): `doing` and `contact` when given, `edition`, `tab`, `uptime` (seconds since the wallet started), `mining` (e.g. "mining pool 3 threads" or "off"), `science` (e.g. "on task running bundled" or "paused installed"), `chain` (the network, the last height the wallet saw, and with its own node whether it is synced and its peers; no call to the node), `cpu` (the PC's thread count), `id` and `log` (the newest lines of the wallet's in-memory log, each time as a UTC clock, up to 2,000 characters, scrubbed on this PC of goose addresses, long hex, key-like blobs, e-mails, IPs, links, paths and `password=`-like pairs; the pool scrubs it again). The pool also gets `session`: the wallet signs in to its pool (as for mining) and the desk takes a report only from a live session, so the limits count the signed-in address and not the IP. Never the address, keys, balance or other settings reach the report or the team channel; the sign-in itself shows the pool the wallet's address and public key, as when mining. A pool from before `more` and the sign-in rule refuses those keys (400): the wallet then sends the plain report. Needs an unlocked wallet (to sign in); a locked one says so ("Unlock your wallet to send a report"); `preview` needs no unlock. Errors in words: no goose pool ("Reports go through your goose pool."), desk closed (503), busy (any 429: "The report desk is busy. Try again later."), a pool without a desk (404), a refused text (400 `bad_request`: "The text has characters the desk does not take."), a bad Discord name or a long `doing`, no answer. The screens say: do not paste keys, passwords or secret words; they never cut a long text, Send waits |

### Signed messages (proof that this wallet holds its address; node/docs/SIGNED-MESSAGES.md)

| name | args | answer |
|---|---|---|
| `message.sign` | `text` (one line of plain text, 1 to 1024 bytes: no line breaks, tabs or blanks at the ends) | `address`, `message`, `proof` (the signed message as text, about 5 KB, to copy: pasted into Discord it becomes a file, which is fine). Needs an open wallet. Nothing is sent anywhere and nothing costs GOOSE. A signed message can never move GOOSE |
| `message.verify` | `proof` (the text someone pasted) | `address` (who signed), `message` (exactly what they signed), `mine` (bool: this wallet signed it). Needs no wallet and no network; a bad proof is an error with words |

### Mining

| name | args | answer |
|---|---|---|
| `mining.status` | | `on` (bool), `threads`, `max_threads` (the PC's threads minus one), `hashrate` (hashes a second, number), `mode` ("pool" or "alone"; light mode is always "pool"), `pool` (name or null), `shares` (accepted this session), `blocks` (blocks this PC found since the count last began: mining alone, those its node took; mining for a pool, those the pool answered `block: true` for, which the screens tell in words of their own. A replaced block is not taken off, and the count starts at 0 again with the wallet, and may when mining or the node is changed or the pool sign-in is renewed), `state` ("mining", "stopped", "waiting for the chain", "pool not answering"), `huge_pages` ("on", "off", "unavailable" or "unknown": what the last RandomX dataset got; unknown until mining has built one), `huge_pages_advice` (plain words; the wallet never turns huge pages on or changes system policy) |
| `mining.set` | `on` (bool), `threads` (optional) | what `mining.status` gives. `mode` is not a setting: with its own node the wallet mines for the goose pool when it has a pool address, alone otherwise. In light mode a stop (also by a lock) ends the hashing at once, and a new thread count or pool counts at once, also while the pool does not answer |

### The chain

| name | args | answer |
|---|---|---|
| `chain.status` | | `height`, `synced` (bool), `peers` (own node: count; light mode: null), `source` ("your node" or the pool's address), `block_seconds` (30), `tip_time` (the tip block's time, or null), `trouble` (null; an own node that is not running, or that stopped and was started again: `{text (why, in words), renew (bool: a new folder would help, `node.renew`), running (bool), retry (seconds until the wallet starts it again by itself, or null)}`. While it is not running `height` is null or the last one known, `synced` false and `peers` 0) |
| `node.renew` | | only on the person's click: the folder of an own node that cannot start, or keeps stopping over what is in it, is put aside whole under a new name in the data folder (`node-old`, `node-old-2`, ...; nothing in it is changed or deleted), and the node starts in a new one and downloads the chain again. `kept`: where the old folder is. Refused in words while the node runs well, and when `renew` is false (the folder is in use by another program, the disk is full, a file may not be read or written) |
| `chain.blocks` | `count` (1 to 20, default 10), `before` (a height: list the blocks under it; default the tip) | `blocks`: newest first, each `{id, height, time, miner (address; null for the first block, which the rules make), tx_count}`; `next_before` (the height to pass as `before` for the next page, or null at the start of the chain). Reads the node (its own, or the pool's in light mode); needs no wallet |
| `chain.block` | `height` or `id` (64 hex digits) | the block `{id, height, time, miner, tx_count, prev, confirmations, size_bytes, split, txs}`; `split`: who shares the miners' part of the reward, `[{address, weight}]` (each has its weight's part; empty when all of it is the miner's); each of `txs` is `{id, kind ("send" or "admin"), from, to, amount_goose, fee_goose, height, block}` (`from` and `to` are null for "admin"). Error "No such block on the chain." |
| `chain.tx` | `id` (64 hex digits) | `{id, status}` with `status` "mined" (then also the send's fields as in `chain.block`, `time`, `confirmations`, `place` (its place in the block, from 1) and `tx_count` (of how many)), "waiting" (the node has it, no block yet) or "unknown" |
| `chain.address` | `addr` (a `goose1...` address, no other form), `before` (a height: the sends in blocks under it; default the tip) | what anyone can read of an address: `address`, `name` (the chain's own addresses: "burn", "pool", "vault", and "dev" where the network pays a dev share; else null), `balance_goose`, `locked_goose` (goose pool and science vault payouts not paid out yet), `sends_made`, `height` (of the balance), `history` (false: the node is older than 1.0.6 and cannot list an address's sends), `sends` (from or to the address, newest first, each as in `chain.block` with `time` and `confirmations`), `next_before` (the `before` of the next page, or null at the end). A page ends with the block that brings it to 25 sends or more, or after 25 blocks. Every block is checked as for `chain.block`. `before` 1 lists nothing and reads no block: the balance alone. Rewards and payouts are not sends and are not listed |
| `chain.stats` | | the chain's totals as the node itself counts them (`/api/status`, `/api/stats` and its newest block): `height`; `hashrate` (H/s, a whole number: what finds a block as hard as the newest one every 30 s, from that block's own header; null when there is no such block); `mined_goose`, `max_goose` (all that can ever be), `next_reward_goose`; `burned_goose` and `today` (`{complete, sends, sent_goose, fees_goose, burned_goose}`: the UTC day so far; `complete` false: the node could not read every block of it), both null when the node gives no such totals now or they do not add up. Totals of the chain that do not add up are an error in words. The overview shows it where there is no explorer server |
| `explorer.read` | `what` with `overview`; `address` {`addr`}; `history` {`addr`, optional `kind` ("all", "in", "out", "mined", "science") and `before`}; `days` {optional `addr`}; `blocks` {optional `before`}; `block` {`height`}; `sends` {optional `before`}; `top`; `waiting` {optional `addr`} | This call asks only the explorer server built in for `goosecoin-main` (the web wallet uses `explorer` in `net.js`), even when the wallet uses its own node or pool for chain reads. On any other network there is none, and this call returns `{off: true}` without asking anyone. A reply to `/api/explorer/<what>` needs `ok: true` and the fields in chain3/goosenode/INTERFACE.md §3. `address`, `history` and address `days` must name the requested address, and `block` must name the requested height. One wrong field in the expected shape rejects the whole reply. The call returns the fields without `ok`, with numbers in decimal text and amounts in base units. A 404 returns `{off: true}` except for a missing block. Errors say when the server cannot answer, is still reading the chain, has stopped, or the page is too old. |

An own node that cannot start never keeps the wallet from opening: it opens with `edition` "full" and no node, says why
in `trouble`, and offers what there is: `settings.set {own_node: true}` tries again, `settings.set {own_node: false}`
is light mode, and `node.renew`. It never picks one itself: light mode would show the pool the wallet's address, and a
new folder means a new download. Until the node runs, commands that read the chain answer an error in words (the pool is
not asked instead), and mining that is on reads "waiting for the chain". The Wallet tab shows the reason in a box, and
Settings under "Run my own node"; "What you can do" there opens a sheet with the ways out. (`--check` still fails with the reason.)

An own node whose store fails while it runs (a full disk, a file another program holds for a moment) cannot go on: the
wallet stops it, says why in `trouble`, and starts it again by itself in the same folder, after 10 seconds, then 30, 60, 120
and 300 (every 300 from then on), also while the wallet is locked. The same for a node that could not start. Mining that
was on goes on with it. The reason stays in `trouble` (`running` true) until the node has run for 10 minutes; `renew` is
offered for a node that stopped only when it failed more than once in that time, and never for one that could not start
and now runs: its folder has opened. "Try again" by hand does not move the wallet's own next try. The `node` event comes at each change.

### The goose pool (its own numbers, read only)

`pool.health` takes no arguments and returns `{ok: true, warning: null | "light" | "node"}` without waiting for its
one background `GET /pool/info`: one every 14 seconds at most, or at once after a source change or recovery.
It uses the miner's time limits and counts a valid reply or named refusal as an answer. To show the warning, repeated
misses must span a minute of wall-clock time, with no gap over a minute or last miss older than a minute. While the miner reports silence from the built-in main pool, a backup move must
also fail in that silence. Before a warning or failed move, the end of miner silence clears earlier misses.
If mining is on but the miner is making no pool calls because its own node is down or still syncing, there is no
backup move and a minute of probe misses decides when to warn.
A successful move starts a fresh check of the backup. In light mode the warning stays on after mining stops if the
source is the same. An answer or a source change clears the warning. A locked wallet, a wallet without a pool, or one
with its own node and mining off gives `null` and asks nothing.
The screen supplies the words for `"light"` and `"node"`.

Each of the commands below calls its own page of the goose pool (`pool_url`: `/pool/stats`, `/pool/team`, `/pool/science`), in light
mode and with the wallet's own node; a wallet without a pool answers an error in words. Only numbers reach the screens,
and from `pool.science` also a bounded GPU model text. Days are UTC days; "week" is the last 7 with today.
While mining is on the built-in pool's backup, these pages and a bug report (`report.send`) go to the backup.

| name | args | answer |
|---|---|---|
| `pool.stats` | | the pool's `GET /pool/stats`: `time`, `hashrate` (hashes a second), `miners` (addresses with shares in the pay window), `sessions`, `miners_all_time`, `window_shares`, `blocks_found`, `shares` and `blocks` as `{day, week, all}`, and `list`: up to 200 miners (this wallet's own line is always among them when the pool lists it), each `{address (goose1...), you (bool: this wallet), shares, blocks (both {day, week, all}), uptime ({day, week}, each 0 to 1), last_share (time, 0 for none), hashrate (hashes a second, the pool's estimate over the last 10 minutes; null when an older pool does not send it), cut (the part of `miners_part`, 0 to 1, this miner would get if a block were found now, an estimate; null when not sent)}`. Numbers only, each null (or an empty list) when an older pool does not send it: `reward` and `miners_part` (base units of the next block, and of it what all miners together get), `hours` (up to 25 rows, newest last, each `{t (the hour's start, seconds), seconds (3600, less for the current hour), work (hashes), blocks, expected (blocks expected)}`), `luck_24h` (`{blocks, expected}`), `recent_blocks` (up to 10, newest first, each `{height, time, address (goose1...), you, effort (1 is the expected work, under 1 is lucky; null when not sent), reward}`), `paid_today` (`{blocks, miners}`: base units paid to miners from this UTC day's pool blocks) and `vault` (`{height, time, set_aside}`: what the pool's last payout day set aside for the science vault, in base units, 0 for nothing; null for an older pool or before a payout day was seen) |
| `pool.team` | | the pool's `GET /pool/team`, where Kessler@Home team 79 stands: `ready` (false while the pool has not read the numbers, or has no such call; then nothing else), `team` (79), `rank` (by total credit, 1 is the most), `rank_recent` (by recent average credit), `teams` (how many there are), `credit`, `recent_credit`, `gap_ahead` (credit the team one place up has more, or null), `created` (when the team was made, or null), `updated` (when the pool read them), `first` (the pool's first daily sample, or null) and `history` (its newest daily samples, 60 at most, oldest first), each `{day (UTC day number), rank, teams, credit}`, and `ladder` (the leaderboard around the team, 30 at most, best first, empty for an older pool: the top 10, the 2 teams on either side of team 79, and every team above it while it is in the top 28; the tab shows the top 10 and the neighbours and uses the rest for the projections, each `{rank, name (the team's public name, cleaned as worker names are, or null; text to show, never an identity), credit, recent_credit (credit a day, the recent average), us (bool: team 79)}`). The pool reads the project's public statistics itself, about once an hour: the wallet never asks the statistics site for this |
| `pool.science` | | the pool's `GET /pool/science`, the GPUs on team 79 and how fast each works: `ready` (false while the pool has not read the numbers, or has no such call (404, which also adds `missing`: true); then nothing else), `team` (79), `time`, `updated` (when the pool read them), `count` (how many GPUs the pool counts: it can be more than `workers` holds) and `workers` (100 at most, fastest first, no ids), each `{name (the worker's public Kessler@Home name as the pool read it, its `[goose:...]` link code already taken out by the pool: control, format and invisible characters such as bidi overrides and zero-width spaces dropped, spacing made one space, 40 characters at most, or null; text to show, never an identity: two people can have the same name), gpu (model text of 64 characters at most, only letters, digits and space . _ ( ) + - /; a name with any other character reads null, whole), credit (all-time credit), credit_hour (credit an hour, the recent average, one decimal), last_seen (UNIX time of the day's start, or null; the pool's 0, "no time", reads null), first_seen (the UTC day start of the first day the pool saw it on the team, or null)}`. Both lists of workers (the Science tab's and the Pool tab's) show only the active ones: seen today or in the 3 UTC days before, by the pool's own `time` (`last_seen` is a day, so this is as near to 72 hours as it tells; a worker without one is not shown). It is one rule, `gpuTeam` in base.js, made in the page: the pool still sends everyone. The heading counts the active workers, never `count` (the Science tab shows the first 8 of them until "See all"); when `count` is more than `workers` holds it says so ("62 of the fastest 100", "0 of the fastest 100"), as an active worker slower than those is not in the list. The Science tab's list shows each worker's name (its GPU under it; a worker without a name shows its GPU), credit an hour, total credit, how long it has been on the team ("new", "1 day", "12 days"; a worker first seen on the pool's earliest day in `workers`, the hidden ones too, was there before it, so "12+ days"; a dash when it was last seen before the pool first saw it) and when it was last seen; the Pool tab's science workers list shows the name with its GPU and days on the team under it. Every word from the pool is escaped. Numbers, the bounded model text and the bounded name only. This PC's own GPU is not marked: the pool sends no ids. The Pool tab's This PC card says when a worker with this wallet's Kessler name (`account_name` of `science.status`, its link code taken out) was last seen, however long ago; without a name, when no listed worker has it, or when an active worker has it, it says nothing. The wallet never asks the statistics site |

### The faucet (desktop wallet, Grab a Goose Egg)

Every faucet request runs in Rust (`src/faucet.rs`) against the network's compiled HTTPS origin and
pinned public `goose1...` receiving address (`docs/FAUCET.md`) — or, on `goosecoin-3-test` with
`--dev-test-net`, an explicit
`--faucet-url` + `--faucet-address` development override (public HTTPS with payments enabled, or
numeric loopback `http://` with payment handoffs disabled) — routed through the wallet's proxy
setting with redirects refused and responses bounded and sanitized. The screens never talk to the
faucet directly, never see the faucet session cookie (`gf_id`), and never hold faucet signing keys.
On the first visit the tab shows whose server the game runs on and what playing sends there, with a Play button; the
screens call no `faucet.*` command before it is pressed (`faucet_seen` in the settings).
Every command below needs an open wallet (`locked` / `no_wallet` error codes otherwise) and supplies
the open wallet's own `goose1...` address automatically.

Outgoing payments (buying rockets or voluntary donations) never happen automatically: `faucet.prepare`
builds a local one-use `review_id` draft verified against the network's pinned faucet address,
persisted session cookie (for rockets), storage health, and exact tagged atomic invoice amount, then
hands it to the wallet's existing Send review sheet (`wallet.quote` -> user confirmation -> Hold to
send -> `wallet.send`). `wallet.send` revalidates and reserves the draft right before signing, refuses rocket payments that
would queue behind an earlier pending send, rechecks the deadline before first broadcast, durably
binds the rocket `invoice_id` and its payment deadline onto the saved Activity entry before
broadcast, blocks concurrent cancellation, stops rebroadcasting expired rocket orders while
continuing to track any transaction already submitted, and releases an expired rocket send's unused
nonce via soft refusal (`invoice_expired`) when the node reports it unknown so ordinary sends never
stall. Ordinary sends without `review_id` remain completely unrestricted.

| name | args | answer |
|---|---|---|
| `faucet.status` | `{}` | `mode` ("live" or "demo"), `dev`, `payments_ready`, `rocket_payments_ready`, `storage_warning`, `address_mismatch`, `server_now`, `cooldown`, `pending_verification`, `pending_confirm_round` (first unresolved confirmation-watch round handle, or null), `pending_confirm_rounds` (all restored unresolved confirmation-watch round handles), `stats`, `recent_claims`, `odds`, `daily_pool`, `donation`, `rocket`, `config`. If `donation.address` or a restored `rocket.pending_invoice.pay_to` does not match the network's pinned address, `address_mismatch` is true, the untrusted address is omitted and payments are disabled |
| `faucet.attempt.start` | `{}` | `started` (bool), opaque local `round` handle, `ko_lucky`, `paid_ko_active`, `ko_expires_at`, `ko_remaining_secs`, `cooldown`, `pending_verification`, `daily_pool`, `odds` |
| `faucet.attempt.pickup` | `round`, `trajectory` (list of `{x, y, t}` with elapsed `t` in ms, non-decreasing), `goose_ko` | `bitten` (bool), `egg_type`, `escape_mult`, `cooldown` |
| `faucet.attempt.bite` | `round`, `peak_speed` (optional) | `bitten` (true), `cooldown`, `stats`, `daily_pool`, `odds` |
| `faucet.attempt.claim` | `round`, `trajectory`, `goose_ko` | `outcome` ("claim", "bite", "pending" or "rejected"), `mode`, `egg_type`, `amount_goose` (> 0), `txid` (required 64 lowercase hex in live mode, with echoed address matching open wallet), `confirmed` (bool, as the faucet reports it; omitted live values default false. The screens call a payout confirmed only once `chain.tx` shows its `txid` in a block, to the open wallet's address and with `amount_goose`; until then they say that the faucet sent it and the wallet waits to see it), `confirmation_status` ("confirmed" or "pending"), `storage_warning` (bool), `pending_verification`, `cooldown`, `stats`, `recent_claims`, `daily_pool`, `odds`. Persists a per-watch file before submission (aborting before the network call if disk persistence fails), updates persisted `txid` on provisional/pending replies, and keeps the watch until a definitive terminal server outcome |
| `faucet.attempt.check` | `round` | `outcome` ("claim", "bite", "claiming", "active", "payout_failed", "payout_dropped", "expired" or "unknown"), `confirmed` (bool on claim; omitted live values default false), `confirmation_status` ("confirmed" or "pending" on claim), `storage_warning` (bool on claim), `claim` (decoded from the server's nested `claim` object, or null), `pending_verification`, `reason` (on terminal failure), `cooldown`. Drops the watch only on definitive terminal server outcomes (including 400/404/410 replies whose JSON body explicitly confirms an unknown or expired attempt) |
| `faucet.rocket.invoice` | `quantity` (1 or 2) | opaque local `invoice` handle, `quantity`, `amount_base`, `amount_goose`, `expires_in_secs`, `in_grace`, `min_confs`, `paid_txid`. Refused unless `quantity` is 1 or 2, a persisted `gf_id` session cookie is established, `mode` is "live", `pay_to` matches the network pin, and `amount_atomic` matches the configured base unit price plus valid micro-tag |
| `faucet.rocket.check` | `invoice` | `paid`, `expired`, `in_grace`, `node_busy`, `txid`, `credits_granted`, `credits_ready`, `credits_next_round`, `launches_used`, `launches_remaining`, `expires_in_secs`, `min_confs`. A sent order that the wallet cannot confirm reports `confirmation_unavailable: true` here or in the pending invoice from `faucet.status` |
| `faucet.rocket.cancel` | `invoice` | `cancelled: true` for server cancellations. An uncertain cancellation response purges local drafts and blocks payment until fresh server status or check confirms the invoice state. Refused once signing begins. A sent order with `confirmation_unavailable` can be dismissed locally, returning `dismissed: true` and keeping the payment associated with its invoice |
| `faucet.rocket.fire` | `{}` | `fired`, `reorg_pending` (when payment block is reconfirming), `ko_hit`, `ko_still_active`, `ko_expires_at`, `ko_remaining_secs`, `target_kind` ("goose", "building", "scientist", "sun", "meadow", "launchpad" or null), `target_building` ("dish", "obs", "lab", "mast" or null), `target_sci_idx`, `pad_broken` (bool), `credits_ready`, `credits_usable`, `credits_banked`, `launches_used`, `launches_remaining`, `buyable_remaining`. Persists a Rust-generated idempotent `fire_key` before sending (failing closed if the save fails) and retains it across 429, 5xx, transport errors, and `reorg_pending` |
| `faucet.prepare` | `kind` ("rocket" or "donation"), `invoice` (for "rocket") | local one-use draft `{kind, to, amount_goose, review_id, expires_at}` verified against the network's pinned faucet address |

### Settings (mining intensity, the proxy, mining at start, the idle lock, and the wallet's own node)

| name | args | answer |
|---|---|---|
| `settings.get` | | `threads`, `max_threads`, `proxy` (string, "" for none), `pool_url` (the goose pool's address; "" means mining solo. The light mode's pool must be https, or this computer), `start_mining` (bool), `open_alone` (bool, default false: "Open and mine by itself each time the wallet starts"; false while the wallet has a password (`app.info`: `protected`), and the screens then show it greyed and say why), `mining_waits` (bool, read only: after a crash `start_mining` and the schedule start no mining until the person's next own turn-on, see Science below; the Mine tab then says that mining waits), `mining_toasts` (bool, default false: a toast for each mining, goose pool or science vault payout), `idle_lock` (bool, default false), `idle_lock_minutes` (read only, 15), `keep_in_tray` (bool, default true: closing the window leaves the wallet running in the system tray; false: closing quits), `faucet_seen` (bool, default false: the person pressed Play on the Faucet tab's first screen), `own_node` (bool, default false), `node_trouble` (`trouble` of `chain.status`, also in light mode after a switch to the own node that failed; null once the node runs or light mode is chosen), `classic_mining` (bool, default false: mine as wallet 1.0.0 did, with no huge pages and no pipelined hashing), `schedule_on` (bool, default false), `schedule` (the weekly schedule: a list of `{days, at, level}`, see `settings.set`), `schedule_now` (the level of the change in force now, or null when the schedule is off, empty, or the PC's clock cannot be read), `schedule_next` (`{level, at}` with `at` a minute of the week from Monday 00:00, or null), `language` (the screens' language: "en", the default, or a language pack's code such as "zh-CN"), `unread` (null, or why settings.json could not be read at this start; the other values are then a new wallet's, not the person's) |
| `settings.set` | any of `checked` (true: the person has looked at the settings that stand in for a file that could not be read; they are written and the wallet goes online with them, after everything else in the same call; without `unread` it does nothing), `threads`, `proxy`, `start_mining` (off for a new wallet, until the person turns it on; false turns `open_alone` off too), `open_alone` (bool: with it on, a wallet without a password opens at every start of the program and mines, with nobody there; see "A wallet that opens by itself". True turns `start_mining` on as well, and is refused in words while the wallet has a password or there is none yet. A password set on the wallet turns it off, and it stays off when the password goes), `mining_toasts` (bool), `idle_lock` (bool: with it on, 15 minutes without use lock the wallet as `wallet.lock` does, so mining stops, and send the `locked` event; the time counts from the switch and from `app.touch`; a send never asks for the password again while the wallet is open. A wallet with no password has nothing to lock: it is never locked this way, and the screens show the switch there only while it is on, so it can be turned off. Science is never touched), `keep_in_tray` (bool: with it on, closing the window (X, Alt+F4) hides it and leaves the wallet's icon in the tray, mining, science and the node carrying on as they were; the icon's menu has Open and Quit, and a left or double click on it shows the window. With it off, or where no tray can be shown (no tray host on the desktop, the appindicator library missing), closing quits as before: the wallet never hides itself with no way back. Closing never changes the science switch), `faucet_seen` (bool), `classic_mining` (bool: the mining threads switch over at once and build the dataset again), `schedule_on` (bool), `schedule` (at most 8 changes `{days, at, level}`: `days` 1 to 127, bit 0 Monday to bit 6 Sunday; `at` the minute of the day in the PC's own time, 0 to 1439; `level` "quiet", "balanced", "flat" or "rest". A change acts once when its time comes, and when the schedule is switched on or edited: quiet, balanced and flat set `threads` and the GPU work dial as the Settings presets do and start mining (an open wallet only: a locked one acts once it is opened; while `mining_waits` is set after a crash they set the dials and start no mining); rest stops mining and holds GPU science, as the battery hold does, for as long as it is the change in force (`science.status` says so in `note`). It never turns science on and never ends the person's pause. What the person changes by hand lasts until the next change. The `schedule` event comes when a change acts), `language` (a code: 2 or 3 small letters, optionally a dash and 2 to 4 letters, e.g. "zh-CN"; anything else is refused in words. The screens show their words in it through `ui/lang/` (issue #115): English is written in the screens, a pack `ui/lang/<code>.js` gives each piece its words, and recovery words, addresses, amounts, names and typed text are never changed. The tray menu's Open and Quit follow it from the next time the icon is made), `own_node`, `pool_url` (own node only; light mode is refused in words. Https, or this computer, as `https://host[:port]` only: a path or user name is refused; "" mines solo; running mining moves over at once. A refused or failed change leaves the address as it was. Turning `own_node` off while solo is refused in words) | what `settings.get` gives. A proxy is `socks5://host:port` or `http://host:port`. `own_node` switches the running wallet between light mode and its own node (a few seconds; the wallet stays open; mining moves over); it can fail with words, and then nothing changed. The own node's first peer is the goose pool's node unless the app was given peers. |

### Science (Kessler@Home, team 79)

GPU science must always be easy to stop: an obvious on/off and a pause, which the wallet's own
self-check always respects (it never starts science again behind the person's back), and quitting
the wallet stops the science client it started. On a laptop the default is careful: science pauses
on battery and above a GPU temperature. **Science starts off**: a new wallet reads `gpu` "off" until
the person turns it on.

The wallet never reads a BOINC password file. It talks to its own bundled client directly on that
client's control port (127.0.0.1:31428, mainnet 31429; a Linux wallet inside WSL adds 10, #107), with a password it makes fresh for every start of the client and
writes into the client's own folder before starting it; it drives a BOINC already on the PC only through
BOINC's own command-line tool (`boinccmd`, which finds that BOINC's password itself). Which BOINC (`client`):

- **"bundled"**: the BOINC client the wallet runs as its own. Windows: it comes with the wallet (`boinc.exe`
  and `boinccmd.exe` sit in the `boinc` folder beside the wallet, and the wallet checks them against their
  known hashes before it runs them). Linux: the distribution's own client (`/usr/bin/boinc`, else
  `/usr/bin/boinc_client`), run only if it is a regular file owned by root that
  nobody else can write, started through `setpriv --pdeathsig KILL` so that it ends when the wallet does,
  even if the wallet is killed (without a `setpriv` that has `--pdeathsig`, util-linux 2.33 or newer, there is no
  own client: "installed" below; a client or `setpriv` that is there but not trusted stays "bundled" and is refused
  with words, never replaced by the installed BOINC). Its science apps end with it when the wallet closes or science is switched off;
  after a `kill -9` of the wallet itself they stop when BOINC's heartbeat finds the client gone (about 30 seconds). It has its own
  data folder (Linux: `$XDG_DATA_HOME/GOOSECOIN-3/science`, else `~/.local/share/GOOSECOIN-3/science`) and
  its own port, and never touches a BOINC the person installed (nor the BOINC service, nor `/var/lib/boinc`). The wallet starts it only while science is on (or paused) or while the person signs
  in or out, with its GPU following the rule below, and stops it when
  science is turned off and when the wallet quits. A client that does not answer the wallet is ended
  (at once when science is off or the wallet quits, after a minute otherwise), `boinc` then says why in
  words, and the wallet does not start it again by itself for five minutes (turning science on tries
  again at once). Another BOINC on the PC, or one left over with its own password, cannot get in the way.
  It uses the wallet's proxy setting, names looked up by the proxy too; when the setting changes the wallet starts it
  again (node/docs/BOINC.md, "Traffic and the proxy setting").
  Science runs on the GPU only: BOINC may use one CPU core (to feed the GPU), and any task that would compute
  on the CPU is ended. At each start of the client the wallet first sets the CPU mode, and the GPU mode unless
  science may run, to "never" (a crash may have left "auto" saved), ends the CPU tasks, and only then sets the
  CPU mode to "auto"; a CPU task that arrives later is ended at the next look. The CPU mode is not "never"
  while science runs, because in BOINC that holds the GPU's tasks too. Each task ended counts at Kessler as a
  failed one: when Kessler keeps sending them (3 or more), or one cannot be ended, `note` says so.
- **"installed"**: a BOINC already on this PC (Linux where the distribution's BOINC client or `setpriv` is
  missing, or a build of the wallet without the bundle). The wallet drives it as above and never installs, starts, signs in or stops it.
  It does not use the wallet's proxy: `note` says so while science is on and a proxy is set, and so does Settings.
- **"none"**: no BOINC was found. `boinc` says so in plain words.

A stop is "never" in BOINC and stays until the person turns science on or resumes it in the wallet: off,
a pause (when its time runs out the switch reads "off"; it does not start again by itself), and quitting
the wallet (the next start reads "off"). Quitting stops BOINC's GPU work whatever the switch said,
also for a person who never used science in the wallet: BOINC's GPU mode is one for every project. A start
after a crash, a kill or a power cut (the last run ended without a quit, `running` in `settings.json`) turns
nothing on by itself either (#158): science that was on reads "off" and a BOINC that ran on is stopped (a pause
in force reads "paused" and is left to run out), and mining waits for the person (`mining_waits`, saved, so it
lasts over a quit and a restart): the `start_mining` setting starts none, and the schedule's changes move the
dials and start none. The wait ends with the person's next own turn-on: they start mining, turn science on or
resume it, switch `start_mining` on, or switch the schedule on (`schedule_on` true; an edit of its rows ends
nothing). With `open_alone` on, mining waits only after a crash in the first 10 minutes of a run that opened by itself (see "A
wallet that opens by itself"); science stays off all the same. Only that turn-on or resume of science sends "auto". The holds for battery
and heat last 90 seconds in BOINC and are renewed while they apply, so BOINC lets go of them by itself
and the wallet never sends "auto" for them; a stop made in BOINC Manager is therefore left alone. BOINC
keeps a lasting GPU mode and a temporary one: a stop (off, pause, quit) is sent whenever the lasting mode
is not "never", even while a hold is in force, and a hold is not sent over a stop of the person's own
that lasts longer (a lasting one, or BOINC Manager's "Snooze GPU"). The wallet looks at BOINC every
10 seconds on a thread of its own, so a slow network never lets a hold run out.

**The Kessler@Home account (bundled client only).** The person signs in to their own Kessler@Home account
with its email and password, typed in the wallet. The wallet works out the login hash itself (what BOINC
sends), asks kesslerathome.org for the account key (through the proxy setting), hands the key to its own
BOINC client, and joins team 79. The password is used once and dropped: it is never saved, never logged,
never put in a command line and never sent anywhere but, as BOINC's own hash, to kesslerathome.org. The
account key lives only in the bundled client's own data folder, as in any BOINC. Signing in does not
turn science on. A person with no account can make one in the wallet (`science.create_account`, issue #104): only when they fill in the
form and press the button, with BOINC's own call for programs (`create_account.php`) and the project's public invite code, the password
handled as in a sign-in. When Kessler@Home says no, the wallet tries nothing else: the sheet has a button for the project's own sign-up
page in the person's browser, and the invite code to copy. A sign-in of a wallet that is not linked yet (and asks for no user, or asks
for the user signed in) puts its code in the account's Kessler name (linking by itself, below), and the sign-in sheet says so
before the person signs in (#105). A person who has the account key (from their
Kessler@Home account page, like `570_` and 32 hex digits) can paste it instead (`science.sign_in_key`, in the same sign-in
sheet, so on the Science tab's setup and in Settings alike); it is checked by format, used once and kept nowhere, as with the
key read from a BOINC account file.

| name | args | answer |
|---|---|---|
| `science.status` | | `gpu` ("on", "off" or "paused"), `paused_until` (time or null), `pause_on_battery` (bool), `temp_limit_c` (number), `gpu_pct` (number, 30 to 100: how much of the time the GPU task runs; 100 is all of it), `gpu_pct_live` (bool: the dial changes something now; false on macOS, with the person's own installed BOINC, or when a freeze below 100 did not work or could not be written down first), `on_battery` (bool or null when unknown), `temp_c` (the GPU's temperature, or null when it cannot be read or is not read: off or paused by the person, the wallet reads none and starts no temperature helper; when it cannot be read while science is on, the temperature limit cannot hold science back, and a heat pause already under way lasts until a reading shows the card cooled), `boinc` ("connected", or plain words on why BOINC cannot be reached, e.g. "BOINC is not running"; with science off, a BOINC installed on this PC that took the lasting stop is not looked at again until the settings change or science is turned on, so this keeps the words of that last look), `stop_unsure` (bool: science is off, paused or held but the BOINC installed on this PC runs and has not taken the wallet's stop, so its GPU may still be working; an off or a pause whose lasting stop BOINC already took does not count, a battery or heat hold does; `note` then says so and points to BOINC Manager, and the screens show it instead of "it stays off"; a battery or heat hold, `gpu` "paused" with no `paused_until`, shows its `note` too, as it goes on by itself), `running` (bool: a science task runs on the GPU now), `progress` (a number from 0 to 1: how far that task is, or null when none runs or BOINC does not say), `link` ("none", "waiting for the code", "linked" or "move waiting"), `linked` (bool: the chain shows a Kessler user paying this wallet), `user` (the Kessler user ID as a string: the one the chain shows, or the one being linked; null for none), `code` (the text to put into the Kessler user name, brackets included, e.g. "[goose:tqcqociekjbhlbvd]"; null while the wallet is locked or missing), `link_note` (words for the link card: what to do next, or what happened), `allow_move_to` (the other wallet a move is allowed to, goose1..., or null), `team` (79), `note` (words for the screen: why GPU science is paused or cannot run, or, while it is on, what the CPU guard has to say (a CPU task that cannot be ended; Kessler keeps sending CPU tasks: turn off "Use CPU" in the Kessler preferences), or, when no task runs, how many Kessler tasks are here and why BOINC holds them, e.g. "26 Kessler tasks are here, but BOINC holds them: the PC is in use."; else the same as `link_note`), `client` ("bundled", "installed" or "none"), `account` ("none", "working", "signed in" or "failed": the Kessler@Home account on the bundled client; always "none" for the other clients), `account_name` (the Kessler user name, or null), `team_state` ("joined" for team 79, "not joined", or "unknown" while it cannot be read), `setup_note` (words: what sign-in or sign-out is doing now, or why it failed; "" when there is nothing to say) |
| `science.allow_move` | `to` (the person's other wallet, goose1...; null clears it) | what `science.status` gives. When the person moves their Kessler account to their other wallet on purpose, this wallet then does not cancel that move. Needs an open wallet. The note under "waiting for the code" names it as "Science, Allow a move" |
| `science.sign_in` | `email`, `password` (the Kessler@Home account's, typed by the person; both non-empty) | what `science.status` gives, with `account` "working": the sign-in runs in the background (a few seconds to a minute: it starts the bundled client, asks Kessler, hands over the key, joins team 79). Read `science.status` every couple of seconds until `account` is "signed in" or "failed" (`setup_note` says why). Errors at once (`ok` false): not the bundled client, an empty field, a sign-in already running. A wrong password or an unknown email ends as "failed" with words. Linking by itself: when this wallet is not linked and asks for no Kessler user, the sign-in also reads the account's user ID and name, puts `code` in the name (through the Kessler site's own edit form) and starts the link, as `science.link` would; a wallet already signed in does the same once a run (again every 30 minutes while it does not work). The code stays in the name: it tells the person's other wallets that the account is taken. `link_note` says what it did, or why it could not (then typing the user ID in the link card still works); one older wallet code in the name (such as a Goose3 test wallet's) is replaced by this wallet's code only when the person typed that account's user ID in the link card (with no ID typed it may be the code of their linked wallet on another PC, so it is left alone with words), a name with two codes is never changed, and a linked wallet is never switched |
| `science.create_account` | `name` (the public Kessler user name), `email`, `password`, `invite` (all typed by the person; `invite` starts as `app.info`'s `kessler_invite`) | what `science.status` gives, with `account` "working": Kessler@Home makes the account, then the job goes on as `science.sign_in` does after the key is known (hands over the key, joins team 79, links the wallet). Errors at once (`ok` false, nothing sent): an empty field, a name the site does not take or too long to hold the wallet's code, an email with no `@`, a password under 6 characters or with other than ASCII characters (the site's own rules, which it cannot check on a hash), not the bundled client, signed in already, a wallet that a Kessler user pays or that waits for one (a second account could not pay it), a sign-in already running. The science client is started first: when it cannot start, no account is made. Ends as `account` "failed" with fixed words in `setup_note`: the email has an account, the name, the email or the invite code is not taken, or Kessler@Home did not make the account (switched off for programs, or an answer the wallet does not know: sign up on the web site). An account that was made while the wallet could not finish signing in says so. The same email and password asked again give the same account, never a second one |
| `science.join_team` | | what `science.status` gives. Tries team 79 again for a signed-in account that is not on it (`team_state` "not joined"). The wallet also tries by itself right after sign-in |
| `science.sign_in_key` | `key` (the Kessler@Home account key the person pasted, e.g. `570_` and 32 hex digits, or 32 hex digits; whitespace around it is dropped) | what `science.status` gives, with `account` "working": the same job as `science.sign_in` after the key is known (starts the bundled client, hands over the key, joins team 79, links the wallet as `science.sign_in` does). Errors at once (`ok` false): not the bundled client, an empty key, a key in the wrong format, a sign-in already running. The key is checked by format only, goes straight into the job and is kept nowhere: not in a file, an answer, an error, a log or a command line. A key Kessler does not accept ends as `account` "failed" with words. |
| `science.use_installed_account` | | what `science.status` gives, with the account job running (`account` "working"), like `science.sign_in` but with no typing: the person has said yes to "use the Kessler account from your BOINC?" (offered once, only while `science.status` says `installed_account` true: the wallet has its own client, is not signed in, and a BOINC installed on this PC has a Kessler@Home account file this wallet may open; that file is not read until the yes). The wallet reads the account key from the account file of the BOINC installed on this PC for this one job and keeps no copy; it hands the key to the wallet's own client, joins team 79 and links the wallet to the account as a sign-in does. A missing or unreadable file, or one the wallet does not understand, ends as `account` "failed" with words in `setup_note`, and the person signs in as before. Their BOINC's file is only read, never changed. Refused at once when the wallet has no client of its own or a sign-in or sign-out is running. |
| `science.sign_out` | | what `science.status` gives. Detaches this PC from Kessler@Home and removes the account key from the bundled client's folder; science is turned off, also when the sign-out cannot start (refused in words: one is running). Once a sign-out has worked, a link still "waiting for the code" stops (`user` null, `link` "none": the wallet no longer asks for an account it is not signed in to; signing in again or typing the user ID asks again), and a user ID that linking by itself found during or after the sign-out is dropped. A sign-out that failed leaves the link as it was, and a link the chain shows is never touched (#106). It answers at once with `account` "working": how it ended is `account` and `setup_note` of `science.status` once that is no longer "working". The Kessler account itself is untouched |
| `science.set` | any of `gpu` ("on" or "off"), `pause_hours` (1 to 24; 0 ends a pause), `pause_on_battery` (bool), `temp_limit_c` (60 to 95), `gpu_pct` (30 to 100; never turns science on or ends a pause) | what `science.status` gives |

On macOS, `science.status` reports `gpu: "off"`, `client: "none"`, and the disabled reason in `note`.
`science.set` accepts `gpu: "off"` without a resume request. The account commands that can start a
science client answer with the disabled reason before doing any work.

### Updates (the public release log, node/docs/RELEASES.md)

The wallet installs only releases that are in the public release log, and by itself only 20 minutes after it
first saw one there (it looks every 10 minutes, so a new release is installed within the hour). On mainnet
the wait is a day and it looks every hour (issue 193); the `note` names the wait. The person
can install sooner with "Update now"; every check still applies. Once a new version is installed (`state`
"installed"), the wallet restarts into it by itself when it is idle: no send on its way or being made, and
not a password wallet that is open (the restart would lock it; that one restarts when it is locked or
closed). Mining and science carry on as they were: a wallet that was mining has no password then, so it opens by itself
and mines on (see "A wallet that opens by itself"), and science resumes only if the person's switch was on
and not paused, never science that was off (`restart.json` in the data folder, read once by the next
start). The screens promise that restart only to a wallet that makes it (issue 220): a wallet that is open
with a password (`app.info`: `wallet` "open" and `protected` true) reads "Quit the wallet and open it again
to finish the update", on the Updates card and in Settings' checks, and why it does not restart by itself.
The `note` of "installed" and the refusal of a second "Update now" promise no restart. A version put in
place is still "installed" after a later look of that run that finds it the newest, also when "Update now"
put it in place before its wait was over (it is never shown as waiting again). Where it is shown as
"installed", a look that cannot reach the release log leaves it so (`checked_at` then stays at the last look
that did reach it). A newer version, or a look that is refused or fails, shows as it does for any wallet,
until a look reaches the log again.
A build from source does not update itself (`state` "off") and makes no update request.

| name | args | answer |
|---|---|---|
| `update.check` | | `version` (running), `state` ("off", "not checked yet", "checking", "up to date", "waiting", "installing", "installed", "offline", "failed", "refused"), `latest` (the newer version, or null), `ready_at` (time it installs by itself, while "waiting"; or null), `note` (plain words to show), `checked_at` (time or null), `withdrawn` (bool: the running version was withdrawn in the log; the screen asks the person to update), `update_now` (bool: show the "Update now" button; false while the release key moved less than a week ago). Starts a look at the log (at most once a minute) and answers with what is known now; the `update` event brings the result |
| `update.now` | | what `update.check` gives, with `state` "installing". Only while a newer version is known (`latest`); an error in words otherwise |

"refused" means a check failed (the log was rewritten, a signature or a download did not match): the
screen shows `note` plainly and offers nothing to click.

### Quitting

| name | args | answer |
|---|---|---|
| `app.quit` | | stops mining, the science client the wallet started (and every program it started), and the wallet's node, saves the settings, removes the tray icon if there is one, then closes the window and ends the program. The tray icon's Quit does the same, but while the key file is gone or wrong it shows the window and sends `key_file` with `quit`, so that the screens ask first (closing the window where that quits, too) |

Closing the window is not quitting: with `keep_in_tray` on (the default) and a tray to show, the X or Alt+F4 hides the
window and the wallet runs on. The tray icon (the wallet's goose) is there while the window is hidden: a left or double
click shows the window, a right click gives a small menu, Open and Quit. Starting the wallet again on the same data
folder shows the running wallet's window instead of starting a second wallet: the running one holds `wallet.lock` in the
data folder, and the second start leaves a note, `show.request`, which the running wallet sees within half a second. The
wallet has no network listener for any of this.

## Events (`goose.on`)

| event | data |
|---|---|
| `balance` | what `wallet.balance` gives, when it changes |
| `block` | `{height, time}` for every new tip (`time` is the block's) |
| `mining` | what `mining.status` gives, every few seconds while mining |
| `schedule` | `{level}`: a change of the weekly schedule acted (read `settings.get`, `mining.status` and `science.status` again) |
| `landed` | `{id, height}` when a send of this wallet is in a block (the screen pings) |
| `science_move` | `{user}` once when the chain shows someone asking to move this wallet's Kessler account to another wallet: an open wallet cancels it by itself every 5 minutes; the screen tells the person to change their Kessler password. A locked wallet asks its node or goose pool for its account every 5 minutes and sends `{user, locked: true}` once instead: it has no keys, so it cannot cancel the move. The app then shows its window, and the unlock screen says so for as long as the move waits (`app.info` `science_move`) |
| `refused` | `{id, code}` when a send on its way is now refused by the chain (its GOOSE stays in the wallet, but unless the code is `nonce_used_elsewhere` or a check that never changes (`E_TX_AMOUNT`, `E_TX_FEE`, `E_TX_ADDR`, `E_TX_KEY`, `E_TX_SIG`) the signed send could still land until the wallet's next send uses its number: the screens say so) |
| `update` | what `update.check` gives, when it changes |
| `node` | `trouble` as in `chain.status`, or null: the wallet's own node stopped, was started again, did not start, or has run well since (read `chain.status` and `mining.status` again) |
| `locked` | `{why: "idle"}` when the idle lock locked the wallet: the screens go back to the unlock screen and show a toast, "Locked after 15 minutes without use." (the time is `idle_lock_minutes`). A new wallet's 24 words on the setup screens are taken off too. The web wallet also locks by itself with `why` "left" (the page was left) and "elsewhere" (another tab locked the wallet or changed its key file): the same, and the toast says only that the wallet is locked |
| `key_file` | `{gone: bool, wrong: bool}` when the key file went or changed, or is back; also while the wallet is locked. With `quit: true` the person asked to quit from the tray, or by closing the window, while the file is gone or wrong: the screens ask before they call `app.quit` |
| `tray` | `{first: true}` once, the first time the window is closed to the tray (never again, also after a restart: `tray_hint_seen` in settings.json): the screens show a toast saying the wallet is still running and how to quit it. The window stays on screen for 5 seconds so that it can be read, then goes to the tray |

## Rules for the screens

- Every tab has the goose on it. Words: "mining" (never "pecking"), "science vault", "goose pool" (the GPU science side; CPU mining is "RandomX").
- Every tab has the same bar at the bottom: a Mining switch and a Science switch (`mining.set`, `science.set`), each
  showing its slider while it is on (CPU threads; GPU work, `gpu_pct`). Nothing is sent before the first status answer.
  Science turns on only from the person's click on its switch; a paused switch stays on and only "Resume" ends the pause.
- The Wallet tab fits its first window (1100 x 720) with no scrolling: the balance with Send, Receive and Copy address,
  a status card that only shows (it has no mining button: the bar has the switch), four tiles (unlocking, science vault,
  earned today, miner) and activity, one line a row, which scrolls inside its card. "Earned today" is today's mining,
  pool and vault from `wallet.activity`'s `totals`; without totals it is summed in the page from the lines (mined, payout,
  pool and vault since local midnight). A phone scrolls the page as one.
- The address book is a sheet. Settings, Advanced, "Your address" has an "Address book" button: the list (name and short
  address, Edit and Delete with a one-line "Delete NAME?" check), "Add an address" and a form with Name and Address
  (`contacts.save`; the wallet's words show under the form). The Send sheet has "Pick from the address book" under the
  To field: there a click on a row fills To and goes back to Send (the typed amount stays). When To holds a saved
  address, the hint says "That is NAME." and the review step shows the name beside "To". Sending never needs the book.
- Receive (a sheet) shows a QR code of the plain address above the address text. `ui/qr.js` draws it from the vendored
  `ui/vendor/qrcode.js` (qrcode-generator, MIT; its version, checksum and license are in `ui/vendor/`): byte mode, error
  correction M, no network. It holds only the address, no amount and no link format.
- "See all" on the Wallet tab opens a sheet with every activity line and a filter row: All, Received (a line that came in
  while the wallet was closed counts as received), Sent, Mined (mined and payout lines), Pool, Vault. The sheet opens
  on All and allows one pick at a time. Payouts of one block (mined, payout, pool and vault) show as one "Block payouts"
  line with the total and open to their parts. A receipt with no sender or send link joins that line only when the block
  also has a pool or vault line. Other receipts and sends have their own lines and open the Explorer when they have a
  send link. The filter chooses which `wallet.activity` lines show. The "Not spendable yet" lines under it stay.
- Science and Mine share one layout of three top panels: the scene card (the picture, Full view, "What am I looking
  at?", and a "Right now on this PC's ..." caption under it), the numbers card (one big number, four tiles, and the
  effort slider as its last row: CPU threads on Mine, GPU effort on Science), and a controls band of four cells whose
  first cell is the big on / off button (52 px, the whole cell wide, the same spot on both tabs).
- The Mine tab is mining only: the raid scene and its caption (what the CPU does now), the mining tiles (speed, shares
  and blocks this session, earned this session, mined today) with the CPU threads, the controls band (Start mining /
  Stop mining, which sends `mining.set` as the bar's switch does, so the two always agree; "Start with the wallet", the
  `start_mining` setting; where it mines, goose pool with its address or solo), the chain strip with the newest blocks,
  and a goose pool card from `pool.stats` (what mining brought this wallet today, this week and all time, and "Mined
  today", are `mining` + `pool` of `wallet.activity`'s `totals`; without totals the page sums the mined, payout and pool
  lines. "GOOSE since" and the date of `totals.since` stands under a total when counting began after its period did,
  and always under All time). It has no science card.
- The Science tab is Kessler@Home only: while a setup step is left, one strip of four dots (client, account, team,
  linked) with "Finish setup", which opens the steps in Settings; the GPU now (the scene, the task's progress, the GPU's
  temperature, tasks an hour), the science vault for this wallet, the GPU effort slider (`gpu_pct`, 30 to 100, with
  − and +; it moves with the bar's slider, never turns science on or ends a pause, and says in one line when the
  wallet only keeps it: `gpu_pct_live` false, or no BOINC), one controls band (Turn science on / off in the big
  button, which reads "Resume now" while paused; pause, with "Turn science off" while paused; on battery; heat limit),
  then a team 79 row from `pool.team` (place, place by recent credit, team credit a day, credit to the next place).
  While the account is not linked, one line says this work may not be paid. Numbers the wallet does not have yet are
  marked COMING. The link card stays under Science projects.
- Tab order in the side rail: Wallet, Mine, Science, Pool, Leaderboard, Explorer, Settings — with Faucet inserted between Pool and Leaderboard whenever `app.info.faucet` is present (all desktop builds; on a phone narrower than 400 px the Leaderboard tab reads "Board"). Science's icon is a graphics card (the GPU), Pool's a CPU chip. The CPU mining side is labeled "RandomX" (the Pool tab's "MINING · RANDOMX", the Mine tab's "RandomX pool" card), never "goose pool", which on screen means the GPU science side. Only display words changed: the pool address, `pool_url` and the commands are the same. If the work algorithm changes, change these labels with it.
- The Explorer tab (explorer.js) only reads. It knows only what app.js hands it about the wallet, so the same file can run on a page without a wallet. It reads blocks, sends and address balances from the wallet’s node or pool. Anyone can look up any address and see what can be spent and what is locked. With an explorer server, it adds totals, balance over time and full history. The server sees the address being looked up, even if it is the wallet’s own address or the wallet runs its own node. Labels and contacts stay on the page.
  The node or pool is always used for the balance. It also lists an address’s sends for older pages opened by block height, or when the server’s history is unavailable or fails its checks. If a list is needed and the server read is still pending after 150 ms, the node starts listing sends. Retries of a failing server keep the node’s list on screen, and server history can take over once it passes the checks. The node’s list covers sends and leaves out mining and science payouts.
  The node’s pages stay available when the server is off, down, more than 10 blocks behind or ahead, on another chain or gives totals that fail the checks. Two newest blocks at one height are no other chain when the block 10 below is the same. The overview, block pages and server history views give a reason when server data fails to load or pass a check. If the server is off, only the pages that need it say so. After a failed read, the next block or page change checks the server again. An expired cursor or a missing block leaves the server links in place. A successful retry or refresh brings the data back.
  The overview adds eight numbers, sends over 14 days and the newest sends. The block list adds rewards, fees and how many miners were paid. A block page shows how much each miner got when the parts add up. The server also provides `#explorer/sends`, `/waiting`, `/top` and `/charts`. Source notes say where the numbers come from and can show how far the server has read. The goose pool’s part of the fees pays for GPU science. Addresses that begin and end alike are marked “look-alike.” “Save as CSV” saves the history lines on show. Only the web wallet has the button because the desktop window has nothing that can save the file.
- The Leaderboard tab (board.js, issue #124) only shows: team 79's place on Kessler@Home from `pool.team`, as "the skein", a V of geese flying up a paper sky whose height is the place (log scale; the sun at the top is number 1, the teams above fly as kites). Beside it the ladder (the top 10, a gap row, the team and its neighbours; team names escaped and cut short), the climb (the place each day, stepped, with a dashed line "at today's pace" from 7 days of samples on) and four numbers. A projection is always "at today's pace", never a date, and shown only when the team's pace beats the other team's; past a year it reads "over a year". The flock flies in once per visit; under reduced motion it is one still picture. A missing number is a dash.
- The Pool tab itself only shows: it never switches science or mining (the bar under it does). What the pool does not serve (an older pool, or a number it has not read yet) shows as a dash with a plain line under it, never as COMING: a dash means "not known".
- The Pool tab's science side has three cards: This PC (the task, the GPU effort (a dash while `gpu_pct_live` is false), the tasks BOINC still lists and, once the list no longer shows a worker with this wallet's Kessler name, the day one was last seen: the pool sends no ids, so a name is all there is to match), Team 79 (its place from `pool.team`, then its pace, the credit an hour of the active workers together and what the last payout day set aside for the science vault) and the active workers. The credit an hour adds up the workers shown and says so.
  Its goose has no teeth (his mouth opens to 0.28 at most).
- Copying (an address) uses `navigator.clipboard`, falling back to `document.execCommand("copy")`.
- Never show a full secret anywhere but the words screen; never put a password or the words in a URL,
  `localStorage` or a log.
- Every tab has a small bug button (issue #200), a bug icon with the word "Report" and the tooltip "Report a bug". It sits at the foot of the rail on a wide window. On a phone, it sits beside the tab name and scrolls with the page. It opens the same report sheet as Settings, which names the tab it came from. It never covers a control, is a real button (keyboard, focus ring) and has a border in Windows contrast themes.
- The foot of the side rail has no edition tag in light mode; a wallet that runs its own node shows "NODE" there (it changes when "Run my own node" is switched).
- While a newer version waits out its day before it installs by itself and "Update now" may install it (`update.check` `state` "waiting" with `update_now` true; not while it installs, not when this version was withdrawn), the Wallet tab shows one small line among its pills: "1.0.x is ready · Update now". Its button sends `update.now`, as the Settings card does; the line then reads "Installing 1.0.x…" until the wallet answers, and a calm toast says so if the install did not go through. The screens ask `update.check` once when the wallet opens, so a waiting version shows without opening Settings.
- In light mode ("mini") every balance is labeled "reported by the pool"; before the pool has told one, a "–" stands there. Settings has a plain "Run my own node" switch (`own_node`) that says what each side means: light and quick but trusting the goose pool, or checking everything itself with more disk and memory. The window title is "GOOSE" and the running version, for example "GOOSE 1.0.4".
- Settings order, top to bottom: Your wallet (Backup, Sign a message, Check a proof, three tiles), the Kessler@Home setup steps
  (on macOS, the existing link status and Allow a move if linked or a move is waiting),
  Mining intensity, "Everything else looks after itself", Security with Updates, then Advanced. Only the order moved: each button keeps its command.
- A passphrase is an advanced choice at setup, off by default and typed twice. The screen shows the warning from
  `wallet.create`. A new passphrase needs at least 10 Unicode scalar values. Restore and recovery also accept shorter
  non-empty passphrases. All three have a 256 UTF-8 byte limit. Create shows the same short-passphrase message as the
  wallet ("A passphrase needs at least 10 characters: a short one can be guessed quickly if the 24 words are found.").
  The screen passes the passphrase through exactly as typed, including leading and trailing spaces.
- The screens and `wallet.restore` split recovery words at Rust whitespace and invisible U+FEFF. A U+FEFF inside a
  word splits it in two. The screen requires exactly 24 words.
