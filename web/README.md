# The web wallet (issue #116)

The goosecoin wallet as a web page: the desktop wallet's own screens (`node/crates/goose-wallet-app/ui`) with a
browser `window.goose` (see `UI-CONTRACT.md`) in place of the app's backend. Keys are made, kept and used only in
the browser; only the sealed key file is stored, and nothing secret is ever sent anywhere.

It is being built in small steps. This folder has the first one so far:

| Step | What | State |
|---|---|---|
| 1 | Key code: keys, 24 words (and the optional passphrase), addresses, the key file, signed sends | here |
| 2 | The page: screens, `window.goose`, talking to the seeds and the goose pool, Content-Security-Policy | next |
| 3 | Activity (history) | later |

```
web/
  src/wallet-core.js       the key code; the same bytes as node/crates/goose-wallet and goose-rules
  vendor/                  the outside JavaScript it uses, unchanged, with VENDOR.json (versions, SHA-256 of every file)
  tools/vendor.mjs         copies those files from an npm install, or checks them (--check)
  tests/test_core.mjs      the key code against spec/vectors/prim and against the Rust wallet's own output
  tests/vectors/wallet.jsonl   that output: cargo run -q -p goose-wallet --example web_vectors (in node/)
  tests/vectors/web-keyfiles.json   key files this code wrote, opened by node/crates/goose-wallet/tests/web_keyfile.rs
  tests/run.sh             runs the checks with Node 20 or newer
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

It checks the vendored files against `VENDOR.json` (and that nothing else is in `vendor/`), then: every key,
ML-DSA, address and hash vector in `spec/vectors/prim`; and against the Rust wallet's output: the words, passphrase
secrets, addresses, send bytes and ids on goosecoin-main and its rehearsal network (each side's signature must
verify, since signatures are hedged), and desktop key files opening (wrong passwords and changed files refused).
Amounts, fees and nonces outside 0 to 2^64-1 are refused, never wrapped.

The other way round, `cargo test -p goose-wallet --test web_keyfile` (in `node/`, so CI runs it) opens key files the
web wallet wrote (`tests/vectors/web-keyfiles.json`) in the desktop wallet's code.

No CI job runs `web/tests/run.sh` yet: adding one is a CI change, which waits for the maintainer.

A key file may ask for up to 256 MiB and 8 Argon2 passes (the desktop's bounds); in a browser that can take
minutes, so the page opens key files off its main thread.
