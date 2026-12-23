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
| 3 | Activity (history) | later |

```
web/
  build.py                 builds the page into web/dist (Python 3, no npm, no network)
  src/goose-web.js         the browser window.goose: the wallet commands of UI-CONTRACT.md
  src/kdf-worker.js        Argon2id for the key file, off the page's thread
  src/web.css              hides what only the desktop does (mining, science, its own node, updates, reports, quit)
  src/wallet-core.js       the key code; the same bytes as node/crates/goose-wallet and goose-rules; signed messages
  src/reads.js             the Explorer's blocks (checked) and the goose pool's numbers (cleaned), as the desktop reads them
  vendor/                  the outside JavaScript it uses, unchanged, with VENDOR.json (versions, SHA-256 of every file)
  tools/vendor.mjs         copies those files from an npm install, or checks them (--check)
  tests/test_core.mjs      the key code against spec/vectors/prim and against the Rust wallet's own output
  tests/vectors/wallet.jsonl   that output: cargo run -q -p goose-wallet --example web_vectors (in node/)
  tests/vectors/web-keyfiles.json   key files this code wrote, opened by node/crates/goose-wallet/tests/web_keyfile.rs
  tests/test_reads.mjs     blocks against spec/vectors/cases, signed messages, the pool's numbers (backend.rs's own cases)
  tests/vectors/web-messages.json   messages this code signed and its text rules, checked by goose-wallet/tests/web_message.rs
  tests/test_sends.mjs     the page's sends against a made-up node: one line per send, and the next number behind a node that fell back
  tests/test_rtl.mjs       amounts and addresses in Arabic and Urdu read left to right (the UI both wallets share)
  tests/run.sh             runs the checks with Node 20 or newer
  tests/browser.mjs        the page in Chromium against a local rehearsal node (make, mine, send, lock, unlock)
```

## The page

```
python3 web/build.py            goosecoin-main through the goose pool's node: web/dist, ready for a static host
```

`web/dist` is the desktop's `ui/` (without `dev/`) plus `goose-web.js`, the vendored files, `net.js` (the network,
its CHAIN_ID and the node, written by the build) and an `index.html` with a Content-Security-Policy: scripts and
workers only from the page's own site (and the hash of its import map), connections only to the one node, no
frames, forms or base changes. `HEADERS.txt` has the same policy for the host to send as a header, with
`frame-ancestors 'none'`, which a page cannot set for itself.

What the page keeps, in this browser's localStorage only: the sealed key file (the same file as the desktop's), the
address book, and the wallet's own sends (signed bytes and status). The key is opened into memory on unlock and
dropped on lock, after 15 minutes without use (always on), and when the tab closes. A password of at least 10
characters is required: there is no wallet without one on the web.

It talks to one node (the goose pool's, as the desktop's light mode does) and checks its CHAIN_ID before trusting
an answer: `/api/status`, `/api/account`, `/api/quote`, `/api/tx`, `/api/block`, and the goose pool's own read-only pages
`/pool/stats`, `/pool/team` and `/pool/science`. The fee is the rules' MIN_FEE, pinned by the build,
never a node's word. A send is written down before it goes out and is offered again every minute until the node
shows it. The node gives no CORS answer to `POST /api/tx`, so the page cannot read the node's yes or no to a send. It
asks `GET /api/tx` where the send is instead, and so:

- a new send goes out only behind sends the node has already shown (never behind one it may have refused);
- a send the node has not shown after ten minutes of offers is marked refused (`not_taken`) and its bytes dropped;
- "You can spend" and the quote take off this wallet's own sends that the balance has not paid for yet: the node's quote
  looks at the balance alone, so with such a send the page reads the account in place of that quote;
- a send whose number the account has passed is refused (`nonce_used_elsewhere`) only after a second look.

Sends and their list are changed under one Web Lock shared by every tab of the wallet, so two tabs never sign the same
number. Adding CORS to `POST /api/tx` on the node would let the page show the node's refusal at once (a node change,
for the maintainer).

Hosting (for the maintainer to decide):

- Give the page an origin of its own (its own host name). localStorage, and so the sealed key file, is shared by
  every page of an origin: other pages on the same site could read the sealed file and try passwords offline.
- The host must send `HEADERS.txt`: a page cannot forbid framing itself (the page also refuses to run in a frame).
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

The node sends CORS headers only on a page's own answers. When it refuses before the page (too busy, or a node with no
pool pages), the browser hides the answer, so the web wallet says "did not answer" where the desktop names the refusal.
CORS on those refusals, and on `POST /api/tx`, would be a node change for the maintainer.

Signed messages (Settings) are made and checked in the page, in the desktop's format (`node/docs/SIGNED-MESSAGES.md`):
the same proof, byte for byte, from the same key and random bytes. Nothing is sent anywhere.

Not on the web yet: Activity shows this browser's own sends only (receipts and payouts come with step 3). Mining,
science, updates and bug reports stay in the desktop wallet; the Pool tab shows the pool, not this computer.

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
again byte for byte, and the pool cases of `backend.rs`'s own tests. Last (`test_sends.mjs`): the page's own sends against
a made-up node: a refused send made again keeps one line, and a new send behind a node
that fell back takes the next number (after sends this version wrote, less than 2,880 blocks down).
It also checks that the quote and "You can spend" count the sends on their way.

The other way round, `cargo test -p goose-wallet --test web_keyfile --test web_message` (in `node/`, so CI runs it)
opens key files the web wallet wrote (`tests/vectors/web-keyfiles.json`) and checks messages it signed
(`tests/vectors/web-messages.json`, with the web's verdict on 34 tricky texts, which the desktop must share) in the
desktop wallet's code. `GOOSE_WRITE_VECTORS=1 node web/tests/test_reads.mjs` writes that file again.

No CI job runs `web/tests/run.sh` yet: adding one is a CI change, which waits for the maintainer.

A key file may ask for up to 256 MiB and 8 Argon2 passes (the desktop's bounds); in a browser that can take
minutes, so the page opens key files off its main thread.
