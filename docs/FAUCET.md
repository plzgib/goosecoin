# Faucet setup and verification

The desktop wallet includes a native **Faucet** tab (Grab a Goose Egg) backed by a Rust IPC bridge
(`node/crates/goose-wallet-app/src/faucet.rs`). All network calls run inside Rust through the wallet's
configured proxy with strict response bounds and zero direct webview network access.

## Security model

- **Faucet wallet secrets never touch the desktop wallet.** The faucet's dispensing wallet file, password,
  and signing secret stay exclusively on the remote faucet server. The desktop wallet holds only the
  faucet's **public** HTTPS origin and **public** `goose1...` receiving address. Payout eligibility,
  cooldowns, egg selection, trajectory validation, and daily caps are enforced server-side.
- **Pinned receiving address protects wallet users from server or redirect tampering.** Each
  supported network (`goosecoin-main` and `goosecoin-3-test`) pins its official faucet `goose1...`
  address in `src/faucet.rs`. Before the wallet pre-fills a rocket invoice
  or a voluntary donation, Rust verifies that `pay_to` / `donation.address` matches the compiled pin
  exactly (and for rocket invoices also verifies the exact tagged atomic amount and a persisted session
  cookie), and revalidates and reserves the draft right before signing. If a server returns any other
  address, Faucet payments are disabled and the untrusted address is never shown.
- **No automatic sends.** Buying rockets or donating creates a local one-use `review_id` draft and opens
  the wallet's standard Send confirmation sheet (`wallet.quote` -> user review -> Hold to send ->
  `wallet.send`). Transaction confirmation runs inside the wallet's existing WebView UI boundary, the
  same trust boundary as ordinary sends.
- **The first visit asks.** The game runs on the faucet operator's server. The tab says so, and that playing sends the
  wallet address and network address there, before its first request; Play is kept in the settings (`faucet_seen`).
- **The wallet confirms payouts itself.** A payout is called confirmed once the wallet's own node or pool shows its
  transaction in a block, to this wallet's address and with the amount named (`chain.tx`).
- **No censorship.** Faucet address pinning only validates tagged drafts initiated from the Faucet tab.
  Ordinary sends without `review_id` remain completely unrestricted.

### Recompiled clients and anti-abuse boundaries

- **Altering compiled wallet metrics yields no advantage.** If someone recompiles the wallet with relaxed
  sensitivity thresholds (`bite_speed_px`, `max_step_px`, `min_roundtrip_ms`, `escape_mult`), zeroed
  cooldowns, forced `goose_ko: true`, injected `force_egg` / payout amounts, or a lower `rocket_unit_base`,
  the faucet server ignores client-side settings and enforces its own thresholds, cooldowns, egg rolls,
  KO eligibility, and exact on-chain invoice amounts before dispensing coins or crediting rockets.
- **Open-source client limitation (programmatic slow trajectories).** Because the wallet is open source
  and talks to the faucet over standard HTTPS JSON, the server cannot cryptographically attest that an
  unmodified binary or a human mouse/touch pointer produced a request. A recompiled wallet or standalone
  HTTP script that programmatically generates slow trajectories obeying all official server speed and
  timing rules can still claim once per cooldown window, the same as an honest player.
- **Defense against automated farming.** Mass extraction is bounded server-side rather than by client
  obscurity: 20-minute cooldowns keyed by IP, signed device cookie, and wallet address; hourly `/24`
  (IPv4) and `/48` (IPv6) subnet caps; a hard daily GOOSE pool cap plus real on-chain hot-wallet
  balance limits with automatic odds throttling; and optional reverse-proxy / Cloudflare edge rate
  limiting and bot challenges when deployed in front of the faucet service.

## Assigning the official faucet address and URL

By default, both network constants (`MAIN_FAUCET` and `TEST_FAUCET`) in
`node/crates/goose-wallet-app/src/faucet.rs` ship as `None`,
so the wallet shows no Faucet tab until the maintainer assigns a verified public faucet.

1. On the authorized faucet server, read the faucet wallet's public `goose1...` receiving address:

   ```bash
   goosewallet --file "$FAUCET_WALLET_FILE" address
   ```

2. Independently confirm that same wallet against the intended network's node (if the wallet file is
   password-protected, pass `GOOSE_WALLET_PASSWORD` or provide the password on stdin):

   ```bash
   goosewallet --file "$FAUCET_WALLET_FILE" --node "$GOOSE_NODE_URL" balance
   ```

3. Configure and verify the standalone faucet deployment (see the standalone faucet repository's live
   cutover checklist in `SETUP.md`): `GOOSE_WALLET_FILE`, wallet password/password file,
   `GOOSE_NODE_URL` (mainnet node port `8475`), `FAUCET_DONATION_ADDRESS`, live mode, HTTPS TLS
   termination on port 443 in front of `127.0.0.1:8787`, rocket base cost (`0.01` GOOSE = `1_000_000`
   base units), and confirmation depth.

4. Confirm `GET /api/health` returns HTTP 200 with `"mode": "live"` and `"live_ready": true`, and
   `GET /api/status` reports `"mode": "live"`, the exact same canonical lowercase 64-character
   `goose1...` address in `donation.address`, and `"is_demo_placeholder": false`.

5. Assign the verified HTTPS origin and public address in `node/crates/goose-wallet-app/src/faucet.rs`:

   ```rust
   pub const MAIN_FAUCET: Option<FaucetPin> = Some(FaucetPin {
       origin: "https://faucet.plzgib.info",
       address: "<verified-64-char-lowercase-goose1-address>",
       rocket_unit_base: 1_000_000, // 0.01 GOOSE base price
   });
   ```

   Network mapping (no cross-network fallback):
   - `goosecoin-main` -> `MAIN_FAUCET`
   - `goosecoin-3-test` -> `TEST_FAUCET` (applies only with empty `--test-param` and standard `TEST_NET_GENESIS` `1_796_216_400`; custom test chains stay unconfigured unless overridden)
   - All other networks remain unconfigured (`None`).

6. Update the unconfigured-pin assertions in `node/crates/goose-wallet-app/src/faucet.rs`
   (`all_compiled_pins_stay_none_until_explicit_assignment`) and
   `node/crates/goose-wallet-app/tests/faucet.rs`
   (`unconfigured_networks_have_no_pins_make_no_requests_and_expose_desktop_capability`) for the
   network you pinned, then run `python3 -I tools/repo_policy.py` and the Rust test suite before
   releasing. Rotating the faucet receiving address requires a new reviewed wallet change updating
   the pin. Never commit the faucet wallet file, password, signing secret, or deployment credentials
   to this repository.

## Development testing (`goosecoin-3-test` only)

For local testing against a standalone faucet server on `goosecoin-3-test`, pass both
`--faucet-url` and `--faucet-address` together with `--dev-test-net`:

```bash
goosecoin-wallet \
  --dev-test-net \
  --net goosecoin-3-test \
  --own-node \
  --faucet-url http://127.0.0.1:8787 \
  --faucet-address "$TEST_FAUCET_ADDRESS"
```

Guards:
- Overrides are refused on `goosecoin-main` and all non-test networks, even with `--dev-test-net`.
- Both flags must be passed together, and overrides are never saved to `settings.json`.
- Plain `http://` is permitted only for numeric loopback (`127.0.0.1` or `[::1]`) and automatically
  disables real payment handoffs. Testing live rocket or donation payment handoffs requires a public
  `https://` faucet origin (private and loopback HTTPS IPs are refused).

## Browser UI preview (dev mock)

You can inspect and play the full Faucet tab in any browser without running a node or creating keys (with
`faucet=off` the tab is not there, as in a wallet with no faucet pinned):

```bash
python3 -m http.server 8080 --bind 127.0.0.1 --directory node/crates/goose-wallet-app/ui
```

Open `http://127.0.0.1:8080/dev/?wallet=open&edition=full&fast=1&bar=0&faucet=ready#faucet`.
Optional query switches: `faucet=ready|off|empty|cooldown|offline|mismatch|grace|uncertain`,
`egg=white|brown|speckled|bronze|silver|golden`, and `rocket=ko|miss|pad`.
