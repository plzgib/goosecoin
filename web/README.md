# The shared browser code

What the web wallet and the website's explorer page share: the wallet's key code, reading and checking blocks, and the outside
JavaScript. It lives here because it must agree byte for byte with the desktop wallet and the chain's rules beside it.

| Product | Where |
|---|---|
| The web wallet (the page, its sends, its checks, publishing) | [goosecoin-web-wallet](https://github.com/plzgib/goosecoin-web-wallet), which uses this repository at one fixed commit |
| The website's explorer page | here (below) |
| The screens of all three | `node/crates/goose-wallet-app/ui`, for the desktop wallet, the web wallet and the explorer page |

A change here or in `ui/` reaches the web wallet only when its repository moves to a newer commit of this one. The page as it
was up to 1.0.6 is still built and checked from the tag `goosecoin-wallet-1.0.6` of this repository (`web/README.md` there).

```
web/
  build.py                 builds the website's explorer page (Python 3, no npm, no network)
  src/site.js              the website's explorer page: the Explorer's screens with no wallet around them (below)
  src/node.js              the one node a page reads, asked and checked (the web wallet and the explorer page)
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
  tests/test_screens.mjs   the wallet's own screens over a made-up window.goose: amounts with a comma, the 24 words, toasts
  tests/test_rtl.mjs       amounts and addresses in Arabic and Urdu read left to right (the UI both wallets share)
  tests/test_words.mjs     the screens' joined messages (sent, landed, refused, a wrong password) in every language pack
  tests/test_explorer.mjs  the Explorer's screens drawn in a tiny page (dom.mjs): every state, and hostile text
  tests/test_proof.mjs     "Ask for proof" (ui/proof.js), with real signatures
  tests/test_chart.mjs     the chart of daily numbers (ui/chart.js)
  tests/test_round.mjs     the canvas clipping probe, offscreen path bounds (ui/round.js) and script order on both wallet pages
  tests/test_faucet.mjs    the Faucet tab (ui/faucet.js): its first visit, claims and payouts
  tests/test_site.mjs      the website's explorer page: built twice, then run over a made-up node
  tests/run.sh             runs the checks with Node 20 or newer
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
`BUILT.txt` in the folder says which commit and command made it, and `SHA256SUMS` lists its files. Never edit the folder: build it
again. The scripts come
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

All are MIT, plain JavaScript with no dependencies outside this list, and work in a browser and in Node. Both pages load
them from their own site, never from anywhere else (the web wallet through `vendor/importmap.json`, the explorer page by path).
To update them:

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
again byte for byte, and the pool cases of `backend.rs`'s own tests. Then (`test_screens.mjs`): the wallet's screens (an amount
typed with a comma, the 24 words at the idle lock, no toast for an old payment); and the Explorer's.

The other way round, `cargo test -p goose-wallet --test web_keyfile --test web_message` (in `node/`, so CI runs it)
opens key files the web wallet wrote (`tests/vectors/web-keyfiles.json`) and checks messages it signed
(`tests/vectors/web-messages.json`, with the web's verdict on 34 tricky texts, which the desktop must share) in the
desktop wallet's code. `GOOSE_WRITE_VECTORS=1 node web/tests/test_reads.mjs` writes that file again.

CI runs all of it in its "Shared web code" job, which also builds the explorer page twice and compares.
