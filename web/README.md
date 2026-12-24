# The web wallet (issue #116)

The goosecoin wallet as a web page: the desktop wallet's own screens (`node/crates/goose-wallet-app/ui`) with a
browser `window.goose` (see `UI-CONTRACT.md`) in place of the app's backend. Keys are made, kept and used only in
the browser; only the sealed key file is stored, and nothing secret is ever sent anywhere.

It is being built in small steps:

| Step | What | State |
|---|---|---|
| 1 | Key code: keys, 24 words (and the optional passphrase), addresses, the key file, signed sends | here |
| 2 | The page: the screens, a browser `window.goose`, the build, the Content-Security-Policy | here |
| 2b | Pool, Leaderboard and Explorer tabs, signed messages | here |
| 3 | Activity: what reached or left the wallet's address, on any device | here |

```
web/
  build.py                 builds the page into web/dist (Python 3, no npm, no network)
  vercel.json              the headers the host sends with every file, and how it builds the page
  check_live.py            checks what a page's host sends this computer against a build: each listed file and header
  src/goose-web.js         the browser window.goose: the wallet commands of UI-CONTRACT.md
  src/kdf-worker.js        Argon2id for the key file, off the page's thread
  src/web.css              hides what only the desktop does (mining, science, its own node, updates, reports, quit)
  src/site.js              the website's explorer page: the Explorer's screens with no wallet around them (below)
  src/node.js              the one node a page reads, asked and checked (the wallet and the explorer page)
  src/core.js              bytes, hashes, addresses and amounts: all that reading the chain needs
  src/message.js           signed messages, read and checked
  src/wallet-core.js       the key code; the same bytes as node/crates/goose-wallet and goose-rules (exports the two above too)
  src/reads.js             the Explorer's blocks (checked) and the goose pool's numbers (cleaned), as the desktop reads them
  vendor/                  the outside JavaScript it uses, unchanged, with VENDOR.json (versions, SHA-256 of every file)
  tools/vendor.mjs         copies those files from an npm install, or checks them (--check)
  tests/test_core.mjs      the key code against spec/vectors/prim and against the Rust wallet's own output
  tests/vectors/wallet.jsonl   that output: cargo run -q -p goose-wallet --example web_vectors (in node/)
  tests/vectors/web-keyfiles.json   key files this code wrote, opened by node/crates/goose-wallet/tests/web_keyfile.rs
  tests/vectors/explorer.json   an explorer server's own answers, cut short; goose-wallet-app's explorer.rs checks them too
  tests/test_reads.mjs     blocks against spec/vectors/cases, signed messages, the pool's numbers (backend.rs's own cases)
  tests/vectors/web-messages.json   messages this code signed and its text rules, checked by goose-wallet/tests/web_message.rs
  tests/test_sends.mjs     the page's sends against a made-up node: one line per send, and the next number behind a node that fell back
  tests/fake-node.mjs      a node in memory for the tests: accounts, a waiting list, blocks, and ways to be wrong
  tests/test_safer_sends.mjs   sends, locks, tabs and Activity against that node, with a clock the test moves (plain Node)
  tests/test_rtl.mjs       amounts and addresses in Arabic and Urdu read left to right (the UI both wallets share)
  tests/test_words.mjs     the screens' joined messages (sent, landed, refused, a wrong password) in every language pack
  tests/test_explorer.mjs  the Explorer's screens drawn in a tiny page (dom.mjs): every state, and hostile text
  tests/test_proof.mjs     "Ask for proof" (ui/proof.js), with real signatures
  tests/test_chart.mjs     the chart of daily numbers (ui/chart.js)
  tests/test_site.mjs      the website's explorer page: built twice, then run over a made-up node
  tests/run.sh             runs the checks with Node 20 or newer
  tests/test_check_live.py that check against a page on this computer: right, and a changed, missing, moved, cut or wrongly typed file,
                           a missing or doubled header; and build.py --node
  tests/browser.mjs        the page in Chromium against a local rehearsal node (make, mine, send, lock, unlock)
```

## The page

```
python3 web/build.py            goosecoin-main through the goose pool's node: web/dist, ready for a static host
```

`web/dist` is the desktop's `ui/` (without `dev/`) plus `goose-web.js`, the vendored files, `net.js` (the network,
its CHAIN_ID and the node, written by the build) and an `index.html` with a Content-Security-Policy: scripts and
workers only from the page's own site (and the hash of its import map), connections only to the one node, no
frames, forms or base changes. The policy is written once, in `web/vercel.json`, for the host to send as a header;
the build puts the same policy in the page (for `--node`, with that node), without `frame-ancestors 'none'`, which
a page cannot set for itself, and stops if the policy lacks the import map's hash or the node. `SHA256SUMS` lists
every file of the page.

Two builds of one commit are file for file the same, so anyone can compare a page on the internet with this code.
Check out the version the page shows (Settings; a release's tag is `goosecoin-wallet-` and that version), then:

```
python3 web/build.py && python3 web/check_live.py https://the.page.example/
```

It fetches every file in `web/dist/SHA256SUMS` and fails if one is not the built file, is sent on from another
address, has the wrong content type, or does not come with each header of `web/vercel.json`, once. That shows what
the host sent to this computer just now. It does not show what the host sends to other people or at another time,
and it does not look for files or headers beyond those two lists.

What the page keeps, in this browser's localStorage only: the sealed key file (the same file as the desktop's), the
address book, and the wallet's own sends (signed bytes and status). The key is opened into memory on unlock and dropped
on lock (in every tab of the wallet at once), after 15 minutes without use (always on; a device that slept through them
locks at the first touch, and setting the clock back does not hold the lock off), when the page is left or the tab
closes, and when another tab changes the key file. A password of at least 10 characters is required: there is no wallet
without one on the web.

It talks to one node (the goose pool's, as the desktop's light mode does) and checks its CHAIN_ID before trusting an
answer: `/api/status`, `/api/account`, `/api/tx`, `/api/block`, `/api/history`, `/api/stats`, and the goose pool's own read-only
pages `/pool/stats`, `/pool/team` and `/pool/science`. The fee is the rules' MIN_FEE, pinned by the build, never a
node's word, and whether the balance the node reports is enough for a send is worked out in the page. A send is
written down before it goes out and is offered again every minute until the node shows it. The page does not read the
node's yes or no to a send (a node from before 1.0.6 gives no CORS on its answer to `POST /api/tx`). It asks `GET
/api/tx` where the send is instead, and so:

- a new send goes out only behind sends the node shows at that moment (never behind one it may have refused or lost);
- a send that a node which is up to date has not shown for ten minutes (since it was made, or since it was last shown)
  is marked refused (`not_taken`) and its bytes dropped, also when the account has passed its number. It is always
  offered in the minute before: after a closed page the first look offers it, and only a later one can refuse it. It is
  still looked for in a block, at every look for 120 blocks and then every half hour for as long as the list holds it;
- "You can spend" and the quote take off this wallet's own sends that the balance has not paid for yet;
- a send whose number the account has passed is not called refused at once for that: it may be the send that used the
  number. It is (`nonce_used_elsewhere`) when another send of this wallet with that number is in a block;
- the next send takes the lowest number that no open send of this wallet holds (open: on its way, or in a block less
  than 2,880 blocks down), so the number of a refused send is the first to be used again, and of two sends with one
  number only one can land. A new send to the same address with another number than a refused one could land beside
  it, so the person is asked first, until a send to that address past that number was made;
- a node that has not reached a send's block does not take the send out of it, and a block above the node's own tip is
  not believed;
- a send in a block is looked at until it is seen 2,880 blocks down, also when the wallet was away longer than that.

A send whose number was used by a send made elsewhere with the same key (another browser, the desktop wallet) is refused
like any other the node does not show; the send that used the number has a line of its own (Activity, below).

Sends and their list are changed under one Web Lock shared by every tab of the wallet, so two tabs never sign the same
number and never write over each other's list. A browser without Web Locks sends nothing and leaves the list as it is;
everything else works there. A public node from 1.0.6 on lets a page read its answer to `POST /api/tx`: reading it would
show a refusal at once.

Hosting (for the maintainer to decide):

- Publish the page only from the tagged commit of a release (`goosecoin-wallet-` and its version). The check above
  goes by the version the page shows, so anyone who compares a page built from another commit is told it differs.
- Give the page an origin of its own (its own host name). localStorage, and so the sealed key file, is shared by
  every page of an origin: other pages on the same site could read the sealed file and try passwords offline.
- The host must send the headers of `web/vercel.json`: a page cannot forbid framing itself (the page also refuses to
  run in a frame). A host that does not read that file needs the same headers set its own way.
- Browsers may clear a site's storage (Safari after some weeks without a visit). The page asks to keep it, but the
  24 words and a key file copy are the way back: the screens already ask for both.

The Explorer shows a block only when its id is the hash of its own header, its body is the one the header's body
root names (a check the desktop's light mode does not make), its content is in range (as the desktop's `decode_block`)
and it is the block asked for. That ties what it shows to the block id the node gives; it does not prove the block is
on the real chain (no proof of work, parent or signature is checked, as in the desktop's light mode), so the Explorer,
like the balance, is what the goose pool's node says. From the pool's pages only numbers, addresses that read and
short cleaned team and worker names reach the screens, cut down as the desktop wallet does (`reads.js`, ported from
`backend.rs`). Two small differences come from the browser's JSON reader: a whole number written as `5.0` reads 5
(the desktop reads 0), and a number too big for a double reads as missing (the desktop refuses the whole page).

A public node from 1.0.6 on sends CORS headers on all its answers under `/api/` and `/pool/`, its refusals too. With an
older node the browser hides a refusal (too busy, or a node with no pool pages), and the web wallet says "did not
answer" where the desktop names it. One is told apart: a node that answers for its status, but twice hides its answer for an
address's `/api/history` in the Explorer, is one from before 1.0.6, and the page says so.

Signed messages (Settings) are made and checked in the page, in the desktop's format (`node/docs/SIGNED-MESSAGES.md`):
the same proof, byte for byte, from the same key and random bytes. Nothing is sent anywhere.

Activity joins the newest 30 blocks that hold a send from or to the wallet's address with this wallet's own sends as
this browser keeps them. A send in one of those blocks has the block's line and time, whatever this browser's list says
of it, so every device shows it the same. The node names those blocks (`GET /api/history`, nodes from 1.0.6; with an
older node Activity is the browser's own sends) and the page reads and checks each as the Explorer does. A node can
leave one out, and a node that lies can make up a whole block with sends in it: Activity trusts the node as the balance
does. What was in the chain already when the wallet first read that list is marked `old`: the screens show it, and never
announce it as new, however late it is read. Sends of another wallet that used this browser before are not shown.
Payouts of the goose pool and the science vault are part of a block, not sends: the balance counts them, and Activity
has no line for them.

Not on the web yet: mining, science, updates and bug reports stay in the desktop wallet; the Pool tab shows the pool,
not this computer.

To test a build in a browser (never against goosecoin-main):

```
T=$(( $(date +%s) - 3600 ))
CID=$(goosenode --net goosecoin-main-rehearsal --genesis-time $T --data /tmp/n --chain-id)
python3 web/build.py --net rehearsal --chain-id $CID --genesis-time $T --node http://127.0.0.1:18475 --out /tmp/w
python3 -m http.server 18081 --bind 127.0.0.1 -d /tmp/w &
node web/tests/browser.mjs http://127.0.0.1:18081/ http://127.0.0.1:18475 goosenode --net goosecoin-main-rehearsal \
  --genesis-time $T --data /tmp/n --listen 127.0.0.1:18475 --public --alone --mine {MINE} --threads 3 \
  --pool-name 127.0.0.1 --pool-operator {MINE}
```

## The website's explorer page

```
python3 web/build.py --explorer --out FOLDER [--node URL] [--explorer-server URL]
```

writes the Explorer's screens (`ui/explorer.js` and what it uses, unchanged) into a folder of static files for a page of
another site, with no wallet: no "you", no address book, nothing kept, no key code. It reads one node, the website's seed
unless `--node` names another, and an explorer server only when `--explorer-server` names one. The page itself is the
site's own and holds four lines, in this order:

```
<link rel="stylesheet" href="FOLDER/screens.css">      after the site's own style sheets; every rule stays inside .goose-ex
<main class="goose-ex" id="goose-ex"></main>           the screens are drawn here
<script defer src="FOLDER/screens.js"></script>
<script type="module" src="FOLDER/site.js"></script>   no inline script and no import map: a strict policy fits
```

The two servers are the only ones it asks: a Content-Security-Policy of the page names the same ones in `connect-src`.
`BUILT.txt` in the folder says which commit and command made it, and `SHA256SUMS` lists its files, as the wallet's does.
`--out` must be named: `web/dist` is the wallet's. Never edit the folder: build it again. The scripts come
from `ui/index.html`'s list (base, art, chart, proof and every `explorer*.js`), the modules from what `site.js` imports, and
the style rules are those of `ui/app.css` whose class and id names those scripts use. The first view loads about 75 KB
(gzip); the QR code comes with the first address page and the signature code when a proof is checked. The page's old links
(`#/block/`, `#/send/`, `#/address/`, with a hex address too) lead to the new ones.

## The key code

- Keys: ML-DSA-44 from `xi = SHA3-256("goosecoin|mldsa44|" || secret)` (01 §4), addresses `goose1...` (bech32m of
  `SHA3-256("goosecoin|addr|" || pk)`), signatures hedged as the desktop's.
- Words: BIP-39 English, 24 words for the 32 bytes. With a passphrase the secret is
  `SHA3-256("goosecoin|bip39-seed|" || BIP-39 seed)`, as on the desktop.
- Key file: the desktop's format (`goosecoin-3 key`, Argon2id 64 MiB / 3 passes, XChaCha20-Poly1305, the network and
  address bound to the seal). A file moves both ways: the web opens desktop files and the desktop opens web files.
  The web always uses a password.
- Sends: the bytes of 01 §7.1, signed over chain id || core with context `NET_ID/tx`; the id is `H(txid, core)`.

## Outside code

Only these, copied unchanged into `vendor/` by `tools/vendor.mjs` (only the files really imported):

| Package | Version | For |
|---|---|---|
| @noble/post-quantum | 0.8.0 | ML-DSA-44 |
| @noble/hashes | 2.5.0 | SHA3-256, Argon2id, PBKDF2 and SHA-512 for BIP-39 |
| @noble/ciphers | 2.5.0 | XChaCha20-Poly1305 |
| @scure/bip39 | 2.5.0 | the 24 words |

All are MIT, plain JavaScript with no dependencies outside this list, and work in a browser and in Node. The page
loads them from its own site (an import map), never from anywhere else. To update them:

```
mkdir /tmp/v && cd /tmp/v && npm i @noble/post-quantum@X @noble/hashes@X @noble/ciphers@X @scure/bip39@X
node web/tools/vendor.mjs /tmp/v/node_modules && sh web/tests/run.sh
```

## Checks

```
sh web/tests/run.sh
```

It checks the vendored files against `VENDOR.json` (and that nothing else is in `vendor/`), then (`test_core.mjs`): every key,
ML-DSA, address and hash vector in `spec/vectors/prim`; and against the Rust wallet's output: the words, passphrase
secrets, addresses, send bytes and ids on goosecoin-main and its rehearsal network (each side's signature must
verify, since signatures are hedged), and desktop key files opening (wrong passwords and changed files refused).
Amounts, fees and nonces outside 0 to 2^64-1 are refused, never wrapped. Then (`test_reads.mjs`): every block vector of
`spec/vectors/cases` (the ids; the blocks the rules accept read whole and match their body root; changed or cut
blocks are refused), the desktop's fixed signed message (`goose-wallet/tests/vectors/signed-message-1.txt`) made
again byte for byte, and the pool cases of `backend.rs`'s own tests. Then (`test_sends.mjs`): the page's own sends against
a made-up node: a refused send made again keeps one line, and a new send behind a node
that fell back takes the next number (after sends this version wrote, less than 2,880 blocks down).
It also checks that the quote and "You can spend" count the sends on their way. Last (`test_safer_sends.mjs`): the rules
above against a node that is wrong, behind or silent, two tabs, the locks, the key file's memory, Activity (what
arrived, a list that comes late, a block that does not check, a node without the list), and the screens' own part (an
amount typed with a comma, the 24 words at the idle lock, no toast for an old payment).

The other way round, `cargo test -p goose-wallet --test web_keyfile --test web_message` (in `node/`, so CI runs it)
opens key files the web wallet wrote (`tests/vectors/web-keyfiles.json`) and checks messages it signed
(`tests/vectors/web-messages.json`, with the web's verdict on 34 tricky texts, which the desktop must share) in the
desktop wallet's code. `GOOSE_WRITE_VECTORS=1 node web/tests/test_reads.mjs` writes that file again.

CI runs all of it in its "Web wallet" job, which also builds the page twice and compares, and runs
`python3 web/tests/test_check_live.py`.

The page opens key files off its main thread, and only those that ask for 64 MiB at most, which is what both wallets
write (the desktop also opens files of up to 256 MiB). Making a wallet runs Argon2 once.
