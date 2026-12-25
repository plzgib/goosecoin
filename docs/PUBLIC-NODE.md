# Running a public node

A public node is a `goosenode` that other nodes and wallets can reach. Every one makes the network harder to take
down: wallets learn public nodes from the seeds and fetch blocks from them, not only from the seeds. A public node
earns nothing and holds no coins; it only passes the chain on. The idea and first code came from SidGrip's PR #76.

## How a node gets listed

1. You start the node with `--public` and `--advertise ADDRESS`, where ADDRESS is how the internet reaches it.
2. Every 30 minutes the node asks each peer it talks to (the seeds first) to list it.
3. Each peer checks the node itself before it hands the address to anyone: it must be on this chain, near the tip,
   and show the same block header as the peer at a random height. A copy of another node's answers does not pass.
4. Once it passes, the peer hands the address out with its other peers, and wallets that ask that peer may connect
   to your node. Every peer checks it again every 20 minutes; a node that went away drops out by itself.

Nothing you send is trusted: a node that fails the check is forgotten, never banned, and can ask again later.

## What you need

- A computer that stays on, with a public address: a server, or a home PC with port 8475 forwarded on the router.
- The address in one of these forms, written exactly like this (no path, no `/` at the end):
  - `http://203.0.113.7:8475`: your public IP address, port 8475 open to the internet.
  - `https://node.example.org`: a host name with HTTPS in front of the node (any reverse proxy; Caddy gets a
    certificate by itself). Leave out `:443`.
  Other ports are refused: one machine cannot pose as many nodes.
- The node program: build the Docker image from the repository root with
  `docker build -f node/deploy/Dockerfile -t goosenode .`, or build `goosenode` with `cargo build --release -p goose-node`
  in `node/` (see [node/README.md](../node/README.md)).

## Start it

Without Docker, port 8475 open:

```sh
goosenode --net goosecoin-main --data ~/goose-node --public --listen 0.0.0.0:8475 \
  --peer https://seeds.plzgib.info --peer https://seeds.gary.is \
  --advertise http://203.0.113.7:8475
```

With Docker (the image runs `node/deploy/start.sh`; `EXTRA_ARGS` passes `--advertise` on):

```sh
docker run -d --name goose-node --restart always -v goose-node:/data -p 8475:8475 \
  -e NET_ID=goosecoin-main -e CHAIN_ID=d573647720d59a061d9f9df3838f85980bce5f563dc4509a3df0f4a0d9afe810 \
  -e NODE_ROLE=node -e PEERS="https://seeds.plzgib.info https://seeds.gary.is" \
  -e EXTRA_ARGS="--advertise http://203.0.113.7:8475" goosenode
```

Behind a reverse proxy on the same server, publish the port on `127.0.0.1:8475:8475` only, add
`-e TRUSTED_PROXY=172.17.0.1` (Docker's bridge; `127.0.0.1` without Docker), and advertise `https://node.example.org`.
Without the right `TRUSTED_PROXY` every visitor looks like one address to the node's limits; the node's log says
which address to name if it is wrong (the same as for a pool, see [PRIVATE-POOL.md](PRIVATE-POOL.md)).

## Is it listed?

Watch the node's log (`docker logs goose-node`, or the terminal):

- `asked peer https://seeds.plzgib.info to list this node: accepted`: the seed took the address and will check it.
- `... waiting`: the check is still to come. The node asks again in 2 minutes (three times, then every 10).
- `... listed`: it passed; the seed hands your address out.
- `this node is public and checked: listed by 2 of 3 asked peers`: the summary. It changes when a peer's answer does.
- `... known`: the peer knows your address but does not hand it out now, for example it has not reached it yet (or runs a build from before this
  answer existed).
- `... full`: that peer holds as many asked-for addresses as it takes (16, at most 2 per network), or your network
  already has one address waiting or two listed there. Asked again in 10 minutes; nothing is wrong with your node.
- `... refused`: the address is not one the peer takes (a private address, another port, or this peer itself).
- `... unknown call`: that peer runs an older version without listing. Asked again once a day.
- `... no answer`: the peer could not be reached or its server failed. Asked again in 10 minutes.

If it stays at `waiting`, or goes back to `accepted`, the check failed: from outside, open
`http://203.0.113.7:8475/p2p/info` (or your HTTPS address). It must answer, and its `height` must be within 100
blocks of the explorer's. A node still catching up passes once it has caught up.

A program on the same computer can read the same from the node's `/local/status` (it needs the token in the
node's data folder): the field `advertise` holds `asked`, `listed` and each peer's last answer.

`/local/status` also includes a counts-only `net` object (`open_conns`, `max_conns`, `open_addrs`, counts of
distinct normalized client addresses that received 2xx answers on `/p2p/`, `/api/` and `/pool/` in the last
5 minutes up to `inbound_max_addrs` per surface, outbound peer table counts, and refusal counters; no visitor
addresses are returned).

## Good to know

- A node that does not advertise still helps: it follows the chain and serves anyone who names it with `--peer`.
- A wallet with its own node starts from the seeds and the goose pool and fills the rest of its 8 peer slots from
  what they hand out, so a listed node gets wallets without anyone typing its address.
- The listing is node policy, not a chain rule: it does not change blocks, rewards or anyone's coins.

## Tested

13 December 2026, on a local test net (never mainnet): three seeds that name each other, two community nodes with
`--advertise`, and a node set up as a wallet's own node (only the seeds named). Every seed checked and listed both
community nodes, each community node's own log loop heard `listed` from all three, and the wallet's node connected
to both community nodes. `node/deploy/start.sh` with `--advertise` in `EXTRA_ARGS` started a rehearsal-net node (before this fix it stopped at the chain id step). The
test is `three_seeds_hand_out_two_checked_community_nodes_and_a_wallet_dials_them` in
`node/crates/goose-node/tests/peer_announce.rs`. Real DNS, HTTPS and the live seeds were not part of that test.
