# Running your own RandomX pool

Anyone can run a RandomX mining pool for goosecoin-main (the node calls it pool mode: `NODE_ROLE=pool`). The chain has no list of allowed pools: a block found by your pool
pays its members by the same chain rules as any other pool. This page says how to run one and what your members
need to know.

## What a pool does, and what it does not

- Members mine RandomX for the pool and hand in shares. When the pool finds a block, the miners' 20% of the reward is
  split by share count between the addresses in the pool's last 512 shares (up to 1,024 addresses, at most 16
  new ones per block). The chain pays them directly; the pool
  never holds anyone's coins.
- The pool takes no fee. `POOL_OPERATOR` is paid the miners' 20% only for a block found before any member's share
  counts (a pool's first minutes), or if the node refuses the split.
- The goose pool's 30% (GPU science) and the science vault's 50% are chain-wide. GPU science (Kessler@Home team 79) is paid on
  payout days to everyone with linked credit, whichever pool they mine for. A member's science credit is booked when
  their address is in a block's split, so a small pool that finds blocks rarely books it less often; nothing is lost.
- Members trust their pool to count their shares fairly. A light (Mini) wallet also shows the balance its pool
  reports and sends through it.

## What you need

- A Linux server that stays on, with a public host name (for example `pool.example.org`).
- HTTPS in front of the node. `goosenode` speaks plain HTTP; wallets only sign in to a pool over `https://` (or on
  the same computer). Any reverse proxy works; Caddy gets a certificate by itself.
- The node program: build the Docker image from the repository root with
  `docker build -f node/deploy/Dockerfile -t goosenode .`, or build `goosenode` with `cargo build --release -p goose-node`
  in `node/` (see [node/README.md](../node/README.md)).

## Start it

The image runs `node/deploy/start.sh`, which reads these variables:

| Variable | Value |
|---|---|
| `NET_ID` | `goosecoin-main` |
| `CHAIN_ID` | `d573647720d59a061d9f9df3838f85980bce5f563dc4509a3df0f4a0d9afe810` (spec 06 §2; the node refuses to start if its built-in chain differs) |
| `NODE_ROLE` | `pool` |
| `POOL_NAME` | exactly the host name members type, lowercase, no `https://`, port or path: `pool.example.org` |
| `POOL_OPERATOR` | an address of yours as 64 hex digits (`goosewallet --file wallet.key address` prints it as `hex`) |
| `PEERS` | `https://seeds.plzgib.info https://seeds.gary.is` |
| `TRUSTED_PROXY` | the address your proxy's requests come from, as the node sees it (`172.17.0.1`, Docker's bridge, for the command below) |
| `GOOSE_REPORT_WEBHOOK` | optional: a Discord webhook link for your pool's report desk |
| `GOOSE_REPORT_RELAY` | optional: an HTTPS relay link whose path starts `/report-relay/`; used instead of the webhook when set (for hosts whose shared address Discord refuses) |

```sh
docker run -d --name goose-pool --restart always -v goose-pool:/data -p 127.0.0.1:8475:8475 \
  -e NET_ID=goosecoin-main -e CHAIN_ID=d573647720d59a061d9f9df3838f85980bce5f563dc4509a3df0f4a0d9afe810 \
  -e NODE_ROLE=pool -e POOL_NAME=pool.example.org -e POOL_OPERATOR=<64 hex digits> \
  -e PEERS="https://seeds.plzgib.info https://seeds.gary.is" -e TRUSTED_PROXY=172.17.0.1 goosenode
```

Keep a webhook or relay link off the command line (shell history, `docker inspect`): put it in a file only you can
read (`chmod 600 pool.env`, one `GOOSE_REPORT_WEBHOOK=...` line) and add `--env-file pool.env` to the command.

Caddy, in `/etc/caddy/Caddyfile`:

```
pool.example.org {
    reverse_proxy 127.0.0.1:8475
}
```

Keep port 8475 closed to the internet (the `127.0.0.1:` in `-p` does that) so every member comes through the proxy.
Without the right `TRUSTED_PROXY` every member looks like one address to the node's limits and bans. If it is wrong,
the node's log says so on the first request: "a request with X-Forwarded-For came from ADDRESS: if that is your own
proxy, name it with --proxy ADDRESS". Put that address in `TRUSTED_PROXY` and restart. (Run without Docker, a proxy
on the same server is `127.0.0.1`.)

Check it from anywhere:

- `curl https://pool.example.org/pool/info` answers with `"name": "pool.example.org"`.
- `curl https://pool.example.org/pool/stats` lists members once shares arrive.
- The node's log says `the goose pool pool.example.org is open on /pool/` and, after a minute, shows the chain's
  height catching up from the seeds.

## Pointing wallets at it

- **Wallet with its own node:** Mine tab, "RandomX pool address": type `https://pool.example.org` and Save. Mining
  moves over at once. If you start with `--pool`, the choice counts for that run only,
  unless you turn on light mode during it: a light wallet saves the pool it uses.
- **Light (Mini) wallet:** the box is hidden in light mode. Start the wallet once with
  `--pool https://pool.example.org` (on Windows, add it to the shortcut's Target). The choice is saved and kept.
  With a mistyped address the wallet says so and does not start; the pool saved before stays.

The wallet refuses to sign in when the pool's name is not the host in its address ("the pool at X calls itself Y"),
so a pool cannot collect sign-ins meant for another pool.

## Good to know

- **Names:** the node's log and the wallet's messages call this a "goose pool"; it is the RandomX pool.

- **Bug reports go to your desk.** A member's "Report a problem" goes to the pool they mine for. Without
  `GOOSE_REPORT_WEBHOOK` the wallet says the desk is closed. Point members at the project's Discord for wallet bugs.
- **Team pages:** on goosecoin-main your pool reads where Kessler@Home team 79 stands (at most hourly) for the
  wallet's Pool tab, like the project's pool.
- **Small pools are lumpy:** a pool with a small share of the network's hashrate finds blocks rarely; members are
  paid in bigger, rarer amounts.

## Tested

11 December 2026, on a throwaway local test chain (never mainnet): `goosenode` run as its own program with
`--pool-name localhost`, a light wallet started with `--pool`, a wallet with its own node switched over on the Mine tab,
both paid and listed in the pool's stats, the report desk closed without a webhook, and a misnamed pool refused.
The test is `node/crates/goose-wallet-app/tests/private_pool.rs`. HTTPS was not part of the local test; the wallet
uses the same HTTPS code for every pool, the project's own included. `start.sh` with the variables above was also
run on goosecoin-main: it checked the chain id, opened the pool and answered `/pool/info` and `/pool/stats`. Following
the seeds was not tried there (that machine has no DNS); it is the same sync every node and wallet uses.
