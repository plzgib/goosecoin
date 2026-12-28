# The node's interface on goosecoin-3 (draft, work package 1.2b)

What a goosecoin-3 node says to other nodes, to wallets, the explorer and the bridge
guardian, and to miners of a pool. It is not part of the chain rules: nothing here decides
whether a block is valid. It completes `spec/07` §5, §6 and §8, which leave the shapes
open. The Python node implements it first; the Rust node must answer the same way, and
the tests of this file are written so that they can run against either.

Status: a draft. Nothing here is approved, and goosecoin-2 nodes speak none of it. This file
is the lead's: a builder who needs it changed says so in a report and does not edit it.

## 1. Conventions

- HTTP/1.1 with keep-alive. Requests and answers are JSON in UTF-8 with
  `Content-Type: application/json` and `Cache-Control: no-store`.
- **Bytes** (a header, a block, a transaction, a snapshot, an id, an address, a key) are
  lowercase hex (01 §10). A node refuses anything else; it never repairs it.
- **Numbers** that the rulebook defines (amounts in base units, heights, nonces, times,
  credit, chain work) are decimal strings without sign, blanks or leading zeros, as in the
  test vectors. No amount is ever a fraction or a floating point number. Counts that
  belong to this interface only (how many peers, seconds of age) are JSON numbers.
- An answer is always a JSON object. A request that fails gives
  `{"ok": false, "error": <one word>, "detail": <text for a person>}` with a status of
  400 (the request is wrong), 403 (not allowed), 404 (not known), 413 (too large), 429
  (too many requests) or 503 (the node is busy or not in step). `error` is from a fixed
  list (§7); programs read `error` and never `detail`.
- A reason code of 02 §9 travels as `"code"`, unchanged.
- Unknown keys in a request are refused (`bad_request`). Unknown keys in an answer are
  ignored by the reader, so that fields can be added.

## 2. Between nodes (`/p2p/`)

A node behind a home router makes requests and receives none; a public node (the pool, a
seed) also answers them. So every exchange is started by the node that wants something,
and news is both pushed (to the peers a node was told about) and pulled (a node asks its
peers every few seconds).

| call | request | answer |
|---|---|---|
| `GET /p2p/info` | | `proto` (number, 1 for this document), `net_id` (text), `chain_id` (hex 32), `versions` (hex 32, below), `height`, `tip` (hex 32), `work`, `time` (the node's clock), `ready` (bool), `agent` (text, at most 64 characters), `nonce` (optional, 32 hex digits: a fresh random salt and a tag only the answering node can make from it; a node that reads back a nonce of its own has reached itself and drops that address. It is new in every answer, so it does not link a node's addresses) |
| `POST /p2p/locate` | `ids`: at most 64 block ids of the asker's chain, newest first | `id`, `height`: the first of them that is on the answerer's chain (the first block of the chain if none is) |
| `GET /p2p/headers?from=<height>&count=<n>` | `count` at most 3,000 | `headers`: list of hex 194, the answerer's chain from that height on, in order; empty past the tip |
| `GET /p2p/block?id=<hex 32>` | | `block`: hex. 404 if the node has no body for it |
| `GET /p2p/blocks?from=<height>&bytes=<n>` | `bytes` at most 4,000,000 | `blocks`: list of hex, the answerer's chain from that height on, as many whole blocks as fit into `bytes` bytes of block (at least one) |
| `POST /p2p/headers` | `headers`: list of hex 194 (at most 3,000), one sequence in order | `status`, `code` (if any), `want`: list of block ids whose bodies the node now wants |
| `POST /p2p/block` | `block`: hex | `status`, `code` (if any) |
| `POST /p2p/tx` | `tx`: hex | `status`, `code` (if any), `id` |
| `POST /p2p/snapshot` | `snapshot`: hex | `status`, `code` (if any), `id` |
| `GET /p2p/waiting` | | `txs`: list of ids, every entry that waits (at most 5,008: 5,000 sends, 8 admin entries), admin entries first, then sends, each in the order they came; `snapshot`: id or null |
| `GET /p2p/tx?id=<hex 32>` | | `tx`: hex. 404 if it does not wait |
| `GET /p2p/snapshot` | | `snapshot`: hex, or null |
| `GET /p2p/peers` | | `peers`: at most 32 addresses of public nodes this node reached itself in the last day |

- `versions = SHA3-256( ASCII("goosecoin|versions|") || u32(count) || count x (u64 height || u16 version) )`
  over the node's `VERSION_SCHEDULE` (07 §5, "Versions"), the integers little-endian as
  everywhere (01 §1).
- The `id` of a transaction is its `txid` (01 §7). The `id` of a snapshot, which the rules
  do not need and so do not define, is
  `SHA3-256( ASCII("goosecoin|snapshot|") || the snapshot's bytes )`, in the answer to
  `POST /p2p/snapshot`, in `waiting` and in the node's own log alike.
- `status` is the word the core gives. The list, with the sentence of 07 or 02 each word
  stands for, is at the top of `chain3/goosenode/core.py`: `accepted`, `known`,
  `unknown_parent`, `pending_parent`, `waiting_epoch`, `held`, `hold_full`, `too_far`,
  `dropped`, `refused_deep`, `checkpoint`, `invalid_header`, `wrong_body`, `invalid_block`,
  `invalid_known`, `not_a_block`, `malformed`, `unknown_header`, `rejected`, `too_cheap`,
  `limited`, `early` (a snapshot kept aside, 07 §4). A block or an entry that is refused
  by a rule is still HTTP 200: the request was understood.
- First contact (07 §5): a node asks `info` and goes no further if `chain_id` differs or
  `proto` is one it does not speak. It warns its operator if `versions` differs.
- `ready` is false while the node is catching up (07 §2: the work of its tip is below the
  minimum chain work, or its chain does not hold the highest checkpoint yet), while the
  version alarm blocks (07 §5: a newer-version chain more than 6 blocks of work ahead of the
  tip; an alarm within that margin is listed but does not block), and while it has had no answer
  from any peer of its chain for 60 seconds, which is also the case when it starts (the
  alarm `no_peers`). A request that reaches the node from outside does not count: anyone
  can send one. A node that is not ready builds no blocks, so a machine that has lost its
  connection does not mine a chain of its own. The first node of a network, and a public
  node that others come to and that has nobody to ask, is started by its operator to run
  alone (`--alone`): the last condition then does not apply to it. A node never takes
  another node's `ready`, `height` or `work` on trust: they only decide whom it asks for
  headers.
- **Catching up.** If a peer's `work` is above the node's own, or its `tip` is a block the
  node does not know: `locate` with ids of its own
  chain (the tip, then steps back that double: 1, 2, 4, ... and the first block); then
  `headers` from the height after the answer. If the answer is the node's tip, the headers
  extend it and are offered in batches. If it is below the tip, the first 3,000 headers
  after it are one side sequence from the fork point (07 §2). They are taken if they
  already hold more work than the node's tip, and the rest then extends them. If they do
  not, the node cannot follow that peer through this call (see the open points). Bodies
  are then asked for with `blocks` or `block`, at most 3 peers at a time for one body
  (07 §5).
- **News.** A node that has a new tip posts the block to its peers; a node that took a new
  entry into its waiting list posts it. Nothing is posted back to the peer it came from. A
  block that is valid but does not become the tip (a side branch, one of equal work) is not
  news, and of a run of blocks fetched while catching up only the last is, when it is the new
  tip. Headers alone are not posted as news.
- **A peer that is behind.** A node behind a home router can be asked nothing, so what it
  has that a public node lacks must be pushed. If a peer's `work` is below the node's own,
  or a block the node posted is answered `unknown_parent`: the node sends that peer
  `locate`, posts its own headers from the height after the answer (`POST /p2p/headers`, at
  most 3,000 a call, in order), and posts the blocks the answers `want`. The peer judges
  them as it judges anything offered (07 §2: a side sequence is taken only if it is ahead).
  The core of the peer fills `want` only when it refuses the headers (`unknown_parent`
  names the parent it lacks), never for headers it took. So when the headers are taken
  (`accepted` or `known`) with an empty `want`, the node posts the bodies of the headers
  it just sent, in order, from the fork point: the answer of `locate`. Only when the tip
  the peer stated in `info` is a block of the node's own chain does it start above that
  tip, since the peer has those bodies. When two miners found a block at the same
  height, the peer's tip is on the other branch, and the bodies start at the fork point.
  `unknown_parent` means the peer's chain is not what `locate` said: nothing more is
  sent, and the next round locates again. Any other word: the peer does not follow this
  chain.
- A peer that states more work than the node has and then gives no headers for it costs
  itself points; a peer the operator named is never dropped for that, only asked less
  often (the wait doubles, up to a minute).
- **Peer addresses** are `http://` or `https://` followed by a host and an optional port:
  no path, no user, lowercase, at most 128 characters. An address learned from `peers` is
  used only if it resolves to a public address (not loopback, private, link-local or
  multicast), unless the operator allows private peers for a test network. The peers the
  operator named are always kept.
- **Requests a node makes.** No redirect is followed. Every answer has a size bound for its
  call (the request bound of §6, or what the call's own bound allows) and is read with the
  timeouts of §6; an answer that is larger, slower, not JSON or not an object costs the peer
  points like a bad offer. Certificates are checked for `https://`.

## 3. For wallets, the explorer and the bridge guardian (`/api/`)

Read-only, and open to anyone who can reach the node, except where it says "local".

| call | answer |
|---|---|
| `GET /api/status` | `net_id`, `chain_id`, `height`, `tip`, `time` of the tip, `work`, `ready`, `peers` (count), `waiting` (count), `agent`, `rules` (the numbers of 06 §1 a wallet shows or computes with: `COIN`, `BLOCK_TIME`, `MIN_FEE`, `DAY_BLOCKS`, `HOLD_BLOCKS`, ...), `next_reward`, `mined`, `alarms` (list of words) |
| `GET /api/account?addr=<hex 32>` | the account as the state has it at the tip: `balance`, `nonce`, `has_key` (bool), `vesting`: list of `{orig, left}`, `held`: list of `{gross, release}`; and, if a science user is paid at this address, `science`: `{user_id, since, milli, team, move_to, move_at}`. An address the state does not hold gives the default account (all zero), not 404 |
| `GET /api/quote?from=<hex 32>&amount=<n>&fee=<n>` | `total` (amount + fee, 03 §3.1), `enough` (bool: the send passes 02 §5.4 a and b and the balance covers it in the state the next block starts from), `code` when it is false (`E_TX_AMOUNT`, `E_TX_FEE` or `E_TX_FUNDS`: what `POST /api/tx` would answer), `height` (the block the quote is for) (07 §4) |
| `POST /api/tx` with `tx`: hex | `ok` (true if `status` is `accepted` or `known`), `status`, `code` (if any), `id`. HTTP 200 whenever the request was understood, as for `/p2p/tx` |
| `GET /api/waiting` | `txs`: list of `{id, type, bytes, seen}` (at most 500, highest fee first), `snapshot`: `{id, export_time, base_height}` or null |
| `GET /api/block?height=<n>` or `?id=<hex 32>` | `id`, `height`, `header` (hex), `block` (hex), `confirmations` |
| `GET /api/tx?id=<hex 32>` | where a transaction is, by its id: `status` is `mined` (it is in a block of the node's best chain: `height`, `block` (the block's id) and `confirmations`, which counts that block), `waiting` (it is on the node's waiting list) or `unknown` (in no block of the best chain and not waiting here: it may have been dropped or never sent here; the node cannot say more). `unknown` is an answer, HTTP 200, so that a wallet can tell it from a node that has no such call (404 or 400). One indexed read, however long the chain. The node keeps the index with its best chain: a block that leaves the chain takes its transactions out, and a data folder without the index gets it made at start from the blocks it holds (node policy, not a consensus rule). The Rust node has this call; the Python reference node does not yet |
| `GET /api/history?addr=<hex 32>` and optionally `&before=<n>` | `heights`: the heights of the best-chain blocks that hold a send from or to the address, as decimal strings, each once, newest first, at most 50, all below `before` (from the tip down when it is left out); `height`: the tip the list was read at. 50 entries: ask again with `before=` the last one; fewer: that was the end. An address no send names, or `before=0`, gives an empty list, not 404. Heights only: the reader fetches each block with `/api/block` and checks it, so the node can leave a block out but cannot make a send up. Not listed: block rewards, a miner's fees and the payouts of a block or of science, which are not sends (the balance of `/api/account` counts them). A reserved address is answered like any other. Counts as one read. Kept with the index of `/api/tx` and made with it at the node's first start on this version, before the node answers (one log line says so; node policy, not a consensus rule; Rust node addition) |
| `GET /api/stats` | The chain's numbers for the explorer's dashboard (Rust node addition). Whole numbers are decimal strings: `sent_today`, `fees_today`, `burned_today` (30% of each fee, and what was sent to the burn address), `burned_all` (the burn address's balance), `active_addresses_today` (addresses that sent or received a send, the burn address not counted), `txs_today`, `blocks_today`, `mined`, `circulating` (mined minus burned, 03 §5), `dev_addr`, `dev_balance`, `dev_share` (a JSON true or false: whether the dev wallet takes 1% of each reward and 30% of each fee on this network, false on goosecoin-main), plus `height`, `time`, `day_start`, `net_id` and `complete` (false when a block of the day could not be read, then the day's numbers are short). "Today" is the UTC day so far, read from the best chain's blocks (at most 10,000 blocks and 64 MiB; `complete` is false past that), one scan at a time, and the answer is kept for 20 s (a request that comes while a scan runs gets the last answer, or 503 `busy` when there is none). Read-only; it changes no rule |

- **Web pages.** Every answer of a public node under `/api/` and `/pool/`, a refusal too (400, 403, 404, 429, 502, 503),
  carries `Access-Control-Allow-Origin: *`, so a page may read it; no answer under `/local/` or `/p2p/` does. A
  refusal made before the request's head is read carries no header, so a page sees it as a failed request: a header
  name twice, a line too long or badly ended, too many connections, a banned address. There is no `OPTIONS`: a page
  posts `text/plain` with no header of its own. The answers hold nothing that is not public and the node knows no
  login, so a page learns nothing it could not ask for itself. A node that is not public refuses every request
  that carries an `Origin`, and none of its answers carries the header (Rust node). A public node refuses such a
  request under `/p2p/` (403 `not_allowed`, Rust node).
- A wallet builds and signs its own transactions (01 §7) and sends the bytes. The node
  holds no private key and has no call that signs or spends.
- JSON views of blocks and transactions for people (the explorer's pages, the history of
  an address) are a separate set of calls, below. They are made from the bytes and never
  turned back into bytes (01 §10).

### The explorer (`/api/explorer/`, Rust node only)

Only on a node started with `--explorer`; any other answers 404 `not_found`. The node then keeps
an index of its best chain in a file of its own, `<data>/explorer.sqlite3`. It replays each block with the
chain's rules, writes what every address got and sent, and checks on every block that these lines add up to
what the address's balance did (and every 1,000 blocks and on payout days that the state has the root of the
header). If they do not, or a file cannot be read, every call here answers 503 `explorer_stopped`, the log says
why once, and the node goes on. The file can be deleted at any time while the node is stopped; it is made again
from the first block.
Before the index has written anything the answer is 503 `not_ready`; while it catches up, `height` says how
far it is.

Addresses are `goose1` text both ways, numbers are decimal strings, amounts are base units, a day is the UTC day
by its first second. A sum can be more than 64 bits hold (a coin can be sent many times). Every answer has `ok`
and `height`. Lists come newest first (days: oldest first), 25 a page; `next` is the `before` of the next page, or
null, and only to be passed back. A name the call does not have, or a missing one, is `bad_request`.

| call | answer |
|---|---|
| `overview` | `id`, `time`, `tip` (the node's height), `mined`, `burned`, `circulating` (mined minus burned), `max_supply`, `next_reward`, `holders` (addresses with a balance or locked coins), `addresses` (ever seen), `sends`, `sent`, `fees`, `fees_burned`, `fees_to_pool`. `holders` and `addresses` leave out the goose pool, the vault and the burn address |
| `address?addr=` | `addr`, `name` (`pool`, `vault`, `burn`, `dev` where the network has a dev share, or null), `balance`, `locked_pool`, `locked_vault` (what is still to come out of each), `sends_out`, `sends_in`, `sent` (without fees), `received`, `fees`, `mined`, `blocks_mined`, `science_pool`, `science_vault` (granted so far), `unlocked` (come out of both so far), `first`, `last` (`{height, time}` of the first and the newest block with a line, or null), `first_from`: `{kind: "send", addr, id}`, `{kind: "mined"}`, `{kind: "science"}` or null |
| `history?addr=&kind=&before=` | `lines`: list of `{kind, height, time, amount}`. `kind` is `all` (or left out), `in`, `out`, `mined` or `science` (`pool`, `vault` and `unlocked` lines). `in` and `out` lines have `id`, `from`, `to`, `fee` (an `out` amount is without it). `pool` and `vault` are science grants, which start locked. `mined` is a line for each block in the newest 7 days; an older day is one line with `day` and `blocks`. `unlocked` is one line a day with `day`. The chain's own addresses also have `reward`, `fees` (their parts of rewards and fees) and `paid` (what went out to people), one line a day. The `height` of a day's line is the last block of that day that touched the address. While pages are read the day under way goes on: its lines change and move up on the first page only. The pages after it keep the 7 days of the first page; a `before` so old that these rows are gone (a day's blocks or more) is `bad_request`. For every address `in + mined + unlocked + reward + fees - out - out's fees - paid` is the balance |
| `days` | `days`: at most the newest 400, a day with no block is absent: `{day, blocks, sends, sent, fees, burned, mined, science, new, active, hashes}`: `burned` counts fees and sends to the burn address, `science` what was granted, `new` addresses first seen, `active` addresses that sent or received, `hashes` the sum of the blocks' work |
| `days?addr=` | the same of one address, days with a change only: `{day, balance (at its end), received, sent, fees, mined, unlocked}` |
| `blocks?before=` | `blocks`: `{height, id, time, miner, pool (true: a split block), paid (how many miners), sends, size, reward, fees}` |
| `block?height=` | `id`, `reward`, `miners`: every one paid, `{addr, amount}`, `to_pool`, `to_vault`, `fees`, `fees_burned`, `fees_to_pool`, `granted_pool`, `granted_vault` (not 0 on a payout day only); `height` is the block's own. No such block: 404 |
| `sends?before=` | `sends`: `{id, height, time, from, to, amount, fee}` |
| `top` | `top`: the 100 addresses with the most, locked coins counted: `{addr, name, balance, locked, share}`, `share` the percent of `circulating` with 4 decimals. The burn address is left out |
| `waiting`, `waiting?addr=` | `sends`: at most 100 sends that wait in this node, highest fee first: `{id, from, to, amount, fee}` |

## 4. Pool mode (`/pool/`), 07 §6

Only on a node started as a pool.

| call | request | answer |
|---|---|---|
| `POST /pool/hello` | `addr` (hex 32), `pk` (hex 1,312), `expiry` (time), `sig` (hex 2,420) | `ok`, `session` (text), `extranonce`, `until` (time) |
| `GET /pool/work?session=<text>` | | `job` (text), `header` (hex 194: the template with this miner's `extranonce` and `nonce` 0), `target` (hex 32), `share_target` (hex 32), `height` |
| `POST /pool/share` | `session`, `job`, `nonce` | `ok`, `block` (bool: the share was a block that the pool's node took); or `ok` false with `error` |
| `POST /pool/report` | `text`, `app`, `os`, `session`, optional `more` | `ok`; or `ok` false with `error` (Rust addition, see the report desk below) |

- `expiry`, `until`, `extranonce`, `height` and `nonce` are numbers of the rulebook:
  decimal strings (§1). `session` and `job` are short texts of lowercase hex digits and
  dots (at most 64 and 80 characters) that the member gives back unchanged.
- The words and their statuses: `bad_request`, `old_job` (the work is of a tip that is
  gone: ask again), `duplicate` and `low_share` are 400; `not_allowed` is 403;
  `no_session` (sign in again) is 404; `too_many` is 429; `busy` and `not_ready` are
  503.
- A block made of a share goes to the pool's own core and, when it is taken, to the
  pool's peers as news, as any block the node made.
- The Python node runs as a pool with `--pool-name NAME --pool-operator ADDRESS`: the
  pool's files go to `<data>/pool`, and a block whose split would be empty (no share
  yet) pays the operator's address.

- **The report desk** (`POST /pool/report`, Rust node only). A wallet sends a bug report only to its
  own pool, which passes it on as one Discord webhook message. `text` is 5 to 1,000 characters once
  trimmed, with no control character but the line break and the tab; `app` and `os` are at most 40 characters of
  letters, digits, space and `. _ + -`. A bad field is `bad_request`. A report needs `session`, a live session of this pool as `/pool/hello` gave it (none, or one that
  has ended: `no_session`, 401). One signed-in address may send 3 reports an
  hour and the pool 60; a session that has handed in no accepted share yet may use 20 of those 60 (`too_many`, 429). The link is read once: from `GOOSE_REPORT_RELAY` if set and valid (HTTPS, a
  public host name with no port, login or query, path starting `/report-relay/`; used first, for hosts whose shared address Discord refuses; an invalid one is
  logged and skipped), else from `GOOSE_REPORT_WEBHOOK`, which
  must be a Discord webhook link (host `discord.com` or `discordapp.com`, path of the form `/api/` + `webhooks/<id>/<token>`); with none the desk is
  closed and answers `not_ready` (503, "the report desk is closed"). The answer is `{"ok": true}` once
  the message is delivered, and `not_sent` (502) when it is not, or not within 4 s (the desk stops
  trying then). The message is one embed (no mention can fire). It holds the text, `app` and
  `os`, and from a newer wallet `more` (issue #198), an object with only these keys, each optional: `id` (four capital hex digits, the title's "Bug #"), `doing` (up to 500
  characters, the rule of `text`), `contact` (a Discord name the person chose to give), `edition`, `tab`, `mining`,
  `science`, `chain` and `cpu` (each as `app`), `uptime` (whole seconds) and `log` (up to 2,000 characters, the rule of `text`; the desk
  scrubs it again of addresses, long hex, e-mails, IPs, links and paths). Any other key or a bad value is `bad_request`.
  The texts sit in code blocks, the embed stays inside Discord's bounds; never the sender's address (the signed-in address stays in memory up to an hour for the limit only). A report counts toward the limits even if Discord refuses it. A call with an `Origin` header (a web page) is `not_allowed` (403). Many sessions that have done no work can use up only their 20 of the 60. `text` also holds no bidi override or isolate (U+202A-202E, U+2066-2069), no U+200B, U+2028/9 or other format or separator character; the joiners and direction marks U+200C-200F and the soft hyphen U+00AD are allowed. The link is never logged.
- **Sign-in.** `sig` is an ML-DSA-44 signature of the key whose address is `addr` over
  `CHAIN_ID || ASCII("pool-signin") || u16(len) || ASCII(pool name) || u64(expiry)`, with the
  context `ASCII(NET_ID) || ASCII("/pool")` (01 §4: different from the six contexts of the
  rules). `expiry` is at most 24 hours ahead. The pool name is the host of the pool's public
  address as the miner typed it, lowercase, without the scheme and without a port: a pool
  at `https://pool.example:8443` signs in as `pool.example`. A sign-in for another pool or
  another chain does not verify. A pool does not start with a name that is not lowercase
  or that holds a scheme, a port, a path or a blank: no sign-in would verify for it.
- **Sessions.** A session belongs to the peer address that opened it. The same sign-in
  from the same peer gives the same session again without a second check; from another
  peer it is a new session with its own check. An address has at most 4 live sessions. A
  fifth sign-in ends the one of them that has been silent longest, if that one has asked
  for no work for 90 seconds; if none has been silent that long it is refused (`busy`). A
  peer address holds at most 32 sessions. A session ends at the `expiry` of its sign-in,
  and when no share of it has been accepted for an hour: asking for work does not keep
  it.
- **Bad shares.** A share that misses `share_target` counts against the session it came
  on. At 20 in 10 minutes that session ends, and the peer that opened it may not sign in
  for 10 minutes. An address is never barred. A sign-in can be copied (next point), and
  its owner must not pay for what a copy does.
- **A sign-in can be replayed** by whoever sees it, until its `expiry`. The wallet signs
  it once and the node holds no key with which it could answer a fresh question. What a
  copy can do is bounded by the two points above: it can mine for the address, and it can
  hold sessions of the address that its owner then lacks. A node therefore sends a sign-in
  only over TLS, or to a pool on its own machine.
- A share that meets the block's target and that the pool's own node does not take as a
  valid block still counts as a share. `block` is false and the pool logs a fault.
- While the pool's node is not ready (§2) the pool hands out no work (`not_ready`). A
  share for work handed out before that still counts when it meets `share_target`, and no
  block is made of it.
- **Rust node addition:** the pool also answers `not_ready` to a call for work while a peer
  states a chain with more work and at least 3 blocks more height (a node mining alone waits
  then too). What peers state and do not back with headers or blocks counts for at most 60
  seconds in all. A job that was current when this wait began stays current until the tip of
  the pool's node moves: its shares count and a block found on it is offered.
- **A member checks its pool.** The header is 194 bytes, its parent is the node's own tip,
  another block of the tip's height (a race: two blocks were found at once and the pool saw
  the other first), or one block ahead of the tip, the target is what the node's own header
  chain demands for that parent when it knows the parent, and `share_target` is not harder
  than 1/64 of the block's work. Work on a parent that the node does not know is mined for at
  most 20 seconds. If the node has not learned that parent by then, it stops that work and
  raises the alarm `pool_ahead`; in a race (the node keeps no block of the same work as its
  tip, 07 §2) that is not a fault of the pool, and the alarm is over with the next work it
  can check. Work more than one block ahead of the tip means the node is behind (just after
  a restart): it waits, lists `pool_work` while that lasts, and mines again when it has
  caught up. A pool that sends anything else is reported (`pool_work`, until work that
  passes comes), and the node mines alone if its operator set that.
- A share is the header of the job with the miner's nonce whose proof-of-work hash meets
  `share_target`. The pool checks it with one RandomX hash, from a fixed number of
  worker VMs. A second share with the same job and nonce is refused.
- The split of a block (01 §6.1) is the pool's policy, as on goosecoin-2: a share is 1/64
  of a block's work, the members of a block are the addresses with shares among the last
  512 shares the pool took, and a member's weight is its number of those shares. At most
  `MAX_SPLIT` members, and at most `MAX_NEW_MEMBERS` that are not yet in the state: when
  more newcomers have shares, those whose first share is oldest go in first and the others
  come in with the following blocks (07 §3). If more than `MAX_SPLIT` addresses have
  shares in the window, those with the most shares go in, and of equal ones the address
  whose first share is oldest. With a window of 512 that cannot happen while `MAX_SPLIT`
  is 1,024.
- Known limit: the shares of a newcomer that leave the window before it was in a block
  are lost to it. With more than about 128 newcomers waiting that is real money, and it
  is not what 07 §3 promises (open point below).
- A pool does not report credit or labels for its members (07 §6).

**Rust node addition:** `GET /pool/info` (pool mode only, 404 otherwise) answers `name` (the pool's
name, which a sign-in signs) and `share_work`. A wallet with no node of its own (the Mini) learns the
name there before it signs in.

**Rust node addition:** `GET /pool/stats` (pool mode only, 404 otherwise; read-only; answers to web pages too)
answers the pool's numbers: `coin` ("GOOSE"), `name`, `time`, and `pool` with `hashrate` (H/s, a number),
`miners` (addresses with shares in the window, a number), `sessions`, `miners_all_time`, `window_shares`,
`blocks_found` and `shares` and `blocks` as `{day, week, all}`. `miners` lists up to 200 addresses with the
most shares: for each `shares`, `blocks` and `active_seconds` as `{day, week, all}`, `uptime` as
`{day, week}` (a fraction from 0 to 1) and `last_share`. "day" is the UTC day so far, "week" the last
7 UTC days with today. Time at work counts the gap between two shares of an address (all its sessions together) when it is at most 120 s.
`pool.hashrate` and `pool.miners` keep the names MiningBoard's listing format asks for. The numbers come from
the table `miner_days` in the pool's file (made when missing; the Python reference does not read it), and the
answer is kept for 15 s. It changes no rule of the chain.

The pool's history (Rust node addition, issue 130) adds to `pool`: `reward` (base units of the next block) and
`miners_part` (the miners' total of §4.1, `(r - r/100) // 5`, or `r // 5` on a network with DEV_SHARE 0);
`dev_share` (true when the network pays the dev share, false on goosecoin-main); `hours`, the UTC hours of the last day that have
shares, oldest first, each `{t (the hour's start), seconds (3600, or the time so far for the current hour),
work (hashes), blocks, expected (blocks the shares were worth)}`; `luck_24h` as `{blocks, expected}`, the sums
over `hours`; `recent_blocks`, the newest 10 as `{height, time, addr, effort, reward}` (`effort` is the blocks
worth of shares since the block before, 1.0 being average luck); and `paid_today` as `{blocks, miners}` (blocks
found on the UTC day so far and the miners' part of them). Each listed miner also has `cut`: an ESTIMATE of the
fraction of `miners_part` it would get if a block were found now (from the share counts of the pay window; it
does not know which addresses are new to the chain), 0 to 1, or null for a miner outside the top MAX_SPLIT.
The history is in the tables `pool_hours` (kept 8 days) and `pool_blocks` (the newest 200 and all of today's) of the pool's file, made
when missing; the Python reference does not read them.

`pool.vault` (Rust node addition, issue 147) is `{height, time, set_aside}` for the last payout day the pool saw, or
null before one. The vault pays nothing per block: on a payout day (tip height divisible by DAY_BLOCKS) the block
moves coins from the vault into held tranches for science workers (03 §2.5, §4.9). The pool only watches the vault's
balance across that block (it changes no rule) and works out `set_aside` (base units; 0 when no payout was made) as
what the vault would hold from the block's vault share of the reward (03 §4.1), less what it holds; the rounding
dust of the miners' division is ignored. A block the pool did not see one after the other, or a restart just before
the day, leaves no note. The last note is kept in the pool's file (`meta`, key `vault_last`).

**Rust node addition:** `GET /pool/team` (pool mode only, 404 otherwise; read-only; answers to web pages too)
answers where Kessler@Home team 79 (GOOSECOIN) stands: `team` (79), `ready` (false until the pool has read the
numbers; then the rest), `time`, `updated` (when the pool last read them), `rank` (by total credit, 1 is the
most; teams with the same credit share a place), `rank_recent` (by recent average credit), `teams` (how many
there are), `credit`, `recent_credit` (whole credit), `gap_ahead` (credit the team one place up has more; null
in first place), `created` (when the team was made, as the file says; may be null), `first`
(the pool's first sample) and `history` (its newest 30 daily samples, oldest first), each `{day, rank, teams,
credit}` with `day` the UTC day number, and `ladder` (the newest read's leaderboard, best first, 30 at most: the top
10 teams, the 2 on either side of team 79, and every team above it while it is in the top 28, each `{rank, name, credit, recent_credit, us}`; `name` is the team's public
name read back from the file and cleaned as worker names are (no control or invisible characters, 40 characters at
most) or null, `us` marks team 79; empty until the first read of a pool that kept no ladder). A name is plain
text that can hold `<`, `>` and `&`: a page escapes it before showing it. The pool of the public network reads the project's public statistics
file (`/stats/team.gz`) itself, on a thread of its own and at most once an hour while someone asks (again after
10 minutes when a read failed), and keeps one sample a UTC day in `team.json` in its folder; a pool of a test
chain asks nobody and answers `ready` false. Wallets and web pages read this call and never ask the statistics
site themselves. Only numbers are taken from the file. It changes no rule of the chain.

**Rust node addition:** `GET /pool/science` (pool mode only, 404 otherwise; read-only; answers to web pages too)
answers how fast each worker (host) of team 79 does science: `{ok, team, ready, time, updated, workers, count}`, with
`ready` false until the pool has read the numbers (then nothing else), `updated` the unix time of the read,
`count` the number of hosts of team 79 whose owner shows hosts (at most 200,000 are counted), `time` the node's
clock now (ready answers only) and `workers` the fastest 100, each `{name (the user's public Kessler@Home name:
XML entities read back, spacing made plain spaces, control and invisible characters dropped, then every link code
taken out (anything from `[goose` and a character that is no ASCII letter or digit, any case, so `[GOOSECOIN]`
stays, to its `]` within 48 characters, or to the end of the name when no `]`
comes), spaces collapsed, at most 40 characters; null when nothing is left), gpu (first card model, cleaned, or
null), credit (whole), credit_hour (recent average per hour, 1 decimal), last_seen (the last contact rounded down
to its UTC day start, or null), first_seen (the UTC day start of the first day this pool saw the host on team 79,
or null)}`, by `credit_hour` descending. The name is public text from the statistics site: show it as text, never
as markup. It is not an identity (two users can have the same or look-alike names): never use it to link, pay or
tell this PC's own GPU. No user id and no host id is served. The pool reads `/stats/user.gz` and `/stats/host.gz`
like the team file (same hourly cache and retry, a test chain asks nobody; each file up to 4 MiB packed). Kept in
memory: the team's user ids with their cleaned names (dropped after each read), the best 100 hosts, and the team's
host ids with their days. For `first_seen` the pool keeps `science.json` in its folder (read back only up to
8 MiB): the team's host ids (at most 50,000, never served) with the first and last UTC day it saw each on the
team. A host not seen for 30 days is forgotten and counts afresh when it comes back; above 50,000 team hosts the
newest are not kept and read as seen first that day. No first day is ever later than the day of the read.
Counting starts when a pool first runs this, so older workers read from that day. It changes no rule of the chain.

## 5. The node's own controls (`/local/`), 07 §8

Answered only to requests that (a) come from the same machine, (b) carry the header
`X-Goose-Token` with the secret that the node wrote into `<data>/local-token` (readable by
its owner only) at first start, (c) have a `Host` of `127.0.0.1:<port>` or
`localhost:<port>`, and (d) have no `Origin` header, or one from a list the operator set.
Everything else is 403.

| call | request | effect |
|---|---|---|
| `GET /local/status` | | what `/api/status` gives, and: `mining` (bool), `threads`, `hashrate`, `miner` (address), `pool` (address or null), `peers`: list of `{address, ok, height, seen}`, `net` (Rust addition, below), `log`: the last lines, `version_alarm`: null, `"listed"` or `"blocking"` (07 §5 "Versions"); for a member also `member`, for a pool also `pool_mode` (below) |
| `POST /local/mining` | `on` (bool), `threads`, `miner` (hex 32) | starts or stops mining to that address |
| `POST /local/pool` | `url` or null, `hello`: the fields of `/pool/hello` signed by the wallet | mine for that pool, or alone |
| `POST /local/quit` | | the node stops cleanly |

- `/local/mining`: `threads` is a count from 0 to 1,024 and at least 1 with `on`;
  `miner` is the address that mining alone pays, a plain one (not reserved). While a pool is set the node mines for the pool, which pays the address of
  the sign-in; `miner` is kept for when the pool is set to null. `on` false stops every
  thread. Both calls answer what `/local/status` adds (`ok`, `mining`, `threads`,
  `hashrate`, `miner`, `pool`, ...).
- `/local/pool`: a sign-in is sent only over `https://`, or `http://` to a pool on the
  node's own machine (§4); any other `url` is 403 `not_allowed`. With a `url`, `hello`
  is required and has exactly the four fields of `/pool/hello` in the same form; the
  node checks that `pk` is the key of `addr`, that the address can be paid and that
  `expiry` is ahead. It holds the sign-in, signs nothing, and signs in again with it
  when the pool ends the session. A new call replaces the sign-in (the wallet signs a
  new one before the old one runs out: `member.signin_expiring`). `url` null: the node
  mines alone again, to `miner`.
- `member`: `mode`, `signed_in`, `working`, `alarms` (words: `signin`, `pool_work`,
  `pool_ahead`, `pool_behind`, `pool_low_share`), `signin_expiring`, `shares` (sent),
  `accepted`, `blocks`. `pool_mode`: `name`, `members`, `sessions`, `shares` (in the
  window), `hashrate`, `blocks_found`, `faults`, `window`: list of `{addr, shares}`.
  `hashrate` is hashes a second as a decimal string.
- **Rust node addition (`net` on `GET /local/status`):** counts-only network and
  connection metrics (no visitor addresses are returned, and never exposed on
  `/api/status`): `{open_conns, max_conns, open_addrs, inbound_window_secs,
  inbound_max_addrs, inbound_p2p, inbound_api, inbound_pool, peers_active,
  peers_known, peers_proven, refused_too_many, refused_busy, refused_banned}`.
  `open_conns` and `open_addrs` count live TCP slots and distinct normalized
  address owners (including the loopback connection reading `/local/status`; IPv6
  `/64` counts as one address, IPv4-mapped IPv6 maps to plain IPv4, and an
  unclaimed named-proxy socket counts in `open_conns` before its first request
  assigns an owner in `open_addrs`). `inbound_p2p`, `inbound_api`, and
  `inbound_pool` count distinct normalized client addresses to which the node wrote
  a 2xx answer on `/p2p/`, `/api/`, and `/pool/` within the last
  `inbound_window_secs` (300 seconds; `/local/` is excluded). Each inbound surface
  keeps at most `inbound_max_addrs` (up to 16,384, bounded by the node's
  address-table limit) distinct addresses (evicting the least-recently-seen address
  when full), so `inbound_*` is capped at `inbound_max_addrs` during a flood.
  `peers_active` (selected outbound peers, matching the length of `peers` in the
  same response, including peers awaiting their first answer), `peers_known`, and
  `peers_proven` summarize the outbound peer table (`peers_proven` counts known
  peers on this chain that answered within the last 24 hours, and passed their
  check if they announced themselves). `refused_too_many`, `refused_busy`, and
  `refused_banned` are cumulative HTTP server refusal counts since node start
  across all surfaces (including `/local/`): 429 (`too_many`), 503 (`busy` — full
  connection slots, proxy share full, busy core/handler queue, pool session/sign-in
  busy, or answer budget full), and network-guard ban 403 refusals (excluding auth/Host/Origin/signature
  403s and pool-level share bars). Each refused request increments at most one
  counter matching its final response.
- The Python node also takes these on its command line: `--mine ADDRESS --threads N`
  (alone), `--join-pool ADDRESS --signin FILE` (a member; the file holds the JSON object
  of `/pool/hello`).

The node holds no key, so there is no call that spends, signs or shows a key.

## 6. Limits

Every call has all of these (07 §5, last bullet). The numbers are the Rust node's (`node/crates/goose-node`). The Python node keeps the same
bounds but has no eviction of idle connections, no reserved slots, no fading of penalty
points, no points for a late head or body, and an idle time of 30 seconds however full the table is.

- `Content-Length` is required on a `POST` and is a plain decimal number; chunked bodies,
  `Expect` and a body on a `GET` are refused. A wrong method, a missing length or a
  malformed request is 400 `bad_request`; a request line, a header or a body that is too
  long is 413 `too_large`.
- A request body of at most 1,200,000 bytes (a block of the largest size in hex is
  1,048,964); a transaction or snapshot call at most 600,000.
- The request line and headers must arrive within 5 seconds of the first byte, the body
  within 20, and an answer is written with a timeout of 20. A connection waiting for the
  first byte of a request is closed after 30 seconds (5 for a new connection), sooner as
  the table fills (down to a tenth when it is full). A head or body that runs out of time
  costs the sender 2 penalty points.
- At most 256 connections at a time, at most 16 from one address (behind a named proxy: from
  one address named in `X-Forwarded-For`). When the table is full, or an address holds its
  share, a new connection closes the connection that has waited longest for a request to
  arrive: first an idle one or one whose head is arriving, then the slowest body, never one
  being answered; an address at its share closes one of its own. The last 16 slots go only
  to addresses that hold no connection. If none can give way the node answers 503 and closes.
- For each address: 30 requests a second for reading and 5 for `POST`, counted with a
  bucket that holds twice that (60 and 10 at once after a pause); above that 429. Calls
  of `/pool/` have a bucket of their own, 100 a second (a member hands in several shares
  a second, and many members may share one address behind a router); the pool's own
  bounds of §4 come on top. Behind a proxy the address is taken from `X-Forwarded-For`
  only if the operator named the proxy.
- Penalty points from the core add up for each address and halve every hour; at 100 the
  address is refused for 24 hours (the ban itself does not shorten).
- No lock is held while a socket is read or written. An answer is built from one
  immutable view of the tip.
- Proof-of-work checks run on a fixed number of worker VMs, never one for each
  connection.

## 7. Words for `error`

`bad_request`, `bad_hex`, `too_large`, `not_found`, `not_allowed`, `too_many`, `busy`,
`not_ready`, `other_chain`, `no_session`, `old_job`, `duplicate`, `low_share`, `explorer_stopped`.

## Open points

- A side of a fork whose first 3,000 headers hold less work than the node's tip while
  the whole of it holds more (see §2).
- Whether `GET /p2p/blocks` should also be offered packed (the bytes, not hex).
- What the bridge guardian needs beyond `/api/account`, `/api/block` and `/p2p/blocks`.
- Whether the pool's window of 512 shares and the share of 1/64 stay as on goosecoin-2
  (they are what members are paid by today).
- What a newcomer loses by waiting. Measured on the pool as built: a flood of 200
  newcomers was paid 56% less for each share than the average, and 56 of them nothing.
  At a launch every miner is a newcomer. Two ways out: keep a waiting newcomer's shares
  beyond the 512 until it is in a block, or let the newcomers with the most shares go in
  first. Either changes what members are paid, so it is for the owner to decide.
- Binding a sign-in to one node, so that a copy is of no use (a key of the node's own
  that the wallet names in the sign-in, and one signature for each connection).
- `want` in the answer to `POST /p2p/headers`: the core fills it only when it refuses,
  so a sender posts the bodies from the fork point, some of which the peer may have
  (§2). A `want` for taken headers (the ids whose bodies the peer lacks) would save
  those bytes; the sender already reads it when it is there.
- (Closed in the fix round of 2026-12-01: a member more than one block behind its pool
  waits, and `pool_work` is listed only while that lasts.)
