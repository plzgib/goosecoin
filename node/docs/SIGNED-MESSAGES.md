# Signed messages

A wallet proves it holds an address by signing one line of text. Anyone can check the proof with
the text alone: no node, no network, no key file. A Discord bot uses this to tie a Discord account to
a GOOSE address, then reads that address's balance from the chain.

**Not a chain rule.** No node checks signed messages, and a signed message can never move GOOSE
(see "Why it can never be a send" below).

## What is signed

- **Text:** one line of UTF-8, 1 to 1024 bytes. No control characters (no line breaks or tabs), no
  line or paragraph separators (U+2028, U+2029), no byte-order mark (U+FEFF), no direction marks or
  overrides (U+200E, U+200F, U+061C, U+202A to U+202E, U+2066 to U+2069), no blank at either end, and
  it does not start with `-----`. The text is signed exactly as it is (no Unicode normalisation).
- **Signed bytes:** `ASCII("goosecoin|signed-message|") || u16(len(text)) || text`, the length in
  bytes, little-endian.
- **Signature:** ML-DSA-44 (FIPS 204, pure, with a context string), context `ASCII("goosecoin|msg")`,
  with the wallet's key (01 §4). The wallet signs hedged (random); checking does not depend on that.

## The proof

```
-----BEGIN GOOSECOIN SIGNED MESSAGE-----
<the text>
-----BEGIN SIGNATURE-----
address: goose1...
key: <base64 of the 1312-byte public key>
sig: <base64 of the 2420-byte signature>
-----END GOOSECOIN SIGNED MESSAGE-----
```

About 5.3 KB. Base64 is standard (RFC 4648 §4) with `=` padding, on one line each. Pasted into
Discord, a text this long turns into a `message.txt` file, which a bot reads as an attachment.

## Checking a proof

1. Find the `-----BEGIN GOOSECOIN SIGNED MESSAGE-----` line; ignore anything before it. Trim `\r`
   and blanks from the ends of every line.
2. The next line is the text; the line after it must be `-----BEGIN SIGNATURE-----`. The text must
   follow the rules above.
3. Then `name: value` lines until `-----END GOOSECOIN SIGNED MESSAGE-----` (blank lines skipped):
   exactly `address`, `key` and `sig`, once each. Any other line is an error.
4. `key` is 1312 bytes and `sig` 2420 bytes after strict base64 decoding.
5. The address must start with `goose1` and equal the `goose1` text of
   `SHA3-256("goosecoin|addr|" || key)` (01 §3).
6. `ML-DSA-44.Verify(key, signed bytes, "goosecoin|msg", sig)` must be true.

The proof then shows that whoever holds that address's key signed that text. It says nothing about
when, or for whom: the checker puts its own one-time code, its name and an expiry time in the text
and checks them (see the Discord flow below).

The proof names no network. An address is the same on every GOOSECOIN network (01 §3), and so is the
proof that someone holds it.

## Why it can never be a send

- **Context.** Every context of the rules (`/tx`, `/admin`, `/snap`, `/bind`, `/agree`, `/keep`) and
  of the pool sign-in (`/pool`) is `NET_ID || "/" || kind` (01 §4): it holds a `/`.
  `goosecoin|msg` holds none, so it differs from all of them on every network. Pure ML-DSA signs the
  context together with the message, so a signature made under one context never checks under
  another. 01 §4 asks every off-chain message to use a context different from the rules' six; this
  one does.
- **Bytes.** Every signed record of the rules starts with the 32-byte `CHAIN_ID`; a signed message
  starts with `goosecoin|signed-message|`.

`node/crates/goose-wallet/tests/message.rs` (`never_a_send`) checks both ways for each context.

## Where it is

| what | where |
|---|---|
| Rust library | `goose_wallet::message` (`sign`, `verify`, `armor`, `signed_bytes`) |
| Command line | `goosewallet --file F sign-message "TEXT"`; `goosewallet verify-message [PROOF_FILE]` (no key file; stdin without a file) |
| Wallet app | `message.sign`, `message.verify` (UI-CONTRACT.md) |
| JavaScript (for a bot) | `node/tools/signed-message/verify.mjs`, on the audited `@noble/post-quantum` and `@noble/hashes`; `node verify.mjs --self-test` |
| Fixed proof | `node/crates/goose-wallet/tests/vectors/signed-message-1.txt` (secret 1, signed with zero randomness); Rust and JavaScript both check it |

## A Discord bot: the check, step by step

1. A member runs `/verify`. The bot makes a one-time text, for example
   `GOOSECOIN Discord check: server 1576794895727992945, user 42, code 7f3a9c, until 2026-12-02 15:00 UTC`,
   and keeps it for 15 minutes.
2. The member signs exactly that text in the wallet (Settings, "Sign a message") and copies the proof.
3. The member pastes it to the bot (`/verify-proof` with the file Discord makes from the paste).
4. The bot checks the proof, then that the text is the one it gave this Discord user, not used
   before and not expired. Then it stores `discord user -> address` and forgets the code.
5. The bot reads the address's balance from a Goosecoin node and gives roles by its own thresholds,
   re-reading balances on new blocks or on a timer. `/unlink` removes the address.
