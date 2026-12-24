# Test fetchers: what every fetcher program must do on the test network

Three fetcher ("oracle") programs, `fetchers/a`, `fetchers/b` and `fetchers/c`, are written
independently from `spec/08-science-credit.md` §9 and §10 (with §2 to §5 for what the chain does).
They are run against each other on a private test network to show whether the rulebook is exact
enough that three programs written apart sign the same bytes. Nothing here is a chain rule. The
rulebook leaves "how the oracles know each other on the wire" to the operators; this file fixes it
for the test network only.

Where this file and `spec/08` differ, `spec/08` wins for anything the snapshot contains; this file
wins only for the wire, the configuration, the clock and the test knobs.

## 1. What a fetcher may reuse

A fetcher MAY import the reviewed rules library in `chain3/goose3` for:

- the chain: `goose3.apply_block_ex`, `goose3.difficulty.HeaderChain`, the state classes, the
  science state (`state.sci`, `sci.user(uid)`, `sci.oracles_at(h)`, `sci.last_export`),
  `goose3.science.check_snapshot` (to ask "would this snapshot pass
  §4 in a block on my tip");
- bytes: `goose3.codec.Snapshot` (with `.core`, `.encode()`), the snapshot decoder used in
  `fetchers/testnet/node.py` (`_Reader` + `_frame_snapshot`);
- the records of 08 §10.1 and §10.2: `goose3.records` (decode, verify, `agreement_counts`);
- crypto: `goose3.crypto` (ML-DSA-44 `sign`/`verify`), `goose3.params` (`get_params`, `CTX_SNAP`,
  `CHAIN_ID`, the public test oracle secrets in `params.ORACLE_SECRETS`), `goose3.hashing`;
- the network side in `fetchers/wire.py` (section 3a): signing and checking peer messages, the size
  caps, the bounded server, the address of a wallet record's sender, and who is who when the oracle list
  changes (section 3b). It builds no snapshot bytes.

A fetcher MUST write its own code for everything else in 08 §9 and §10.3: fetching and checking the
files, reading the XML, `code(addr)`, who is in the file, readiness, `base_height`, candidates and
confirms, the order when too many ask, entries and their order, turns, the fixed set of records,
proposals, checking and signing, answers, finishing, rebuilding, intake of records, setting aside,
limits per sender, holding and deleting records.

A builder MUST NOT read the other fetchers' folders, `fetchers/testnet/scenarios*`, or the harness's
own reference code. It MAY read everything else in the repository, including `chain3/` and its
tests, `spec/` and `fetchers/testnet/node.py`, `kessler.py`, `common.py`.

## 2. Running

```
python3 -m fetchers.a CONF.json        # from the repository root; likewise b and c
```

`CONF.json`:

```json
{
  "position": 0,                         // this fetcher's number (section 3b): its position in the launch list
  "secret_hex": "00..02",                // 32-byte wallet secret of its oracle key (crypto.wallet_keys)
  "listen": "127.0.0.1:7101",
  "peers": {"1": "http://127.0.0.1:7000/from/0/to/1", "2": "http://127.0.0.1:7000/from/0/to/2"},  // by number
  "node": "http://127.0.0.1:7200",
  "view": "a",                           // pass as ?view= on every node GET
  "kessler": "http://127.0.0.1:7300",    // files at /stats/tables.xml and /stats/user.gz
  "data_dir": "/tmp/run1/a",             // events.jsonl and the records on disk go here
  "net": "goosecoin-3-test",
  "genesis_time": 1800000000,
  "params_overrides": {"REBIND_BLOCKS": 240},     // pass to goose3.get_params(net, genesis_time=..., **overrides)
  "clock": {"v0": 1800000300, "r0": 1764000000.0, "scale": 60.0, "skew": 0.0},
  "trust_sender_header": false,          // true only in the harness: X-Goose-Sender names the sender (section 6)
  "client_ip_header": "X-Real-IP",       // optional: the header the hosting platform's proxy sets (section 6)
  "knobs": {
    "ready_delay": 1200,                 // 08 §9 Wait for requests: 20 minutes
    "turn_length": 300,                  // 08 §9 Propose: 5 minutes
    "copy_life": 300,                    // 08 §9 The records of a build: a signer's copy lives 5 minutes
    "export_period": 14400,              // 08 §9 Propose: the 14400 in (export_time / 14400 + t) mod n
    "fetch_every": 120,                  // 08 §9 Fetch: at least every 2 minutes
    "future_limit": 600,                 // 08 §9 Fetch: update_time at most 600 s ahead
    "base_step": 120,                    // 08 §9 State used: multiple of 120
    "base_depth": 12,                    // 08 §9 State used: at least 12 blocks below the tip
    "request_life_blocks": 40320,        // 08 §10.3 REQUEST_LIFE_BLOCKS
    "made_ahead": 12,                    // 08 §10.3: made at most 12 blocks above the tip
    "per_sender_queue": 4,               // 08 §10.3: a few waiting records per sender
    "fixed_set": true                    // false only in control runs: no fixed set of records, every
                                         // build uses all records held at that moment (before P3b-1)
  }
}
```

Every knob is in seconds of virtual time or in blocks. A fetcher MUST read them from the file and
MUST NOT hard-code the values; the defaults above are the rulebook's. The harness changes them
only for control runs (for example `copy_life` very long, to show that the attack of Q3b-1 works
without the 5-minute life).

**Time.** Every time a fetcher uses, its own clock included, is virtual:
`now = v0 + (time.time() - r0) * scale + skew`. With `scale` 60 a 5-minute turn takes 5 real
seconds. Timers, the 2-minute fetch, readiness, turns and the copy life all run on this clock.
HTTP dates from the Kessler stand-in are virtual times too.

Fetchers MUST NOT read the other fetchers' disk, memory or events; they learn only through the
wire below, the node and the Kessler stand-in.

## 3. The wire between fetchers

All messages are `POST` with a JSON body to `peers[j] + PATH`. The relay in front of the peers
answers `200 {"queued": true}` at once and delivers later, possibly after a delay, possibly never.
So every message is one-way: a fetcher never waits for or reads a reply, and keeps working if a
peer is down. The one thing it looks at is whether the message got in: one that a peer refused for want
of a place (`503`, also `429` or `502` from the proxy in front of it), closed without an answer, or could
not be reached for is sent again after 0.5, 1, 2, 4, 8 and 8 seconds, then given up. A message that timed
out is not: the peer may have it. The same message may so come twice, which changes nothing. A proposal
that waits to be sent again gives way to a newer one for the same peer. Bytes travel as lowercase hex. A record is `{"type": "request" | "keep", "hex": ...}`
with the exact bytes of 08 §10.1 or §10.2.

Every message carries `X-Goose-From: <position>` and a wire signature (section 3a). A fetcher uses the
position, once the signature checks, to find the sender of an answer, a signature, or a record passed
on; a proposal's proposer is still the key whose signature over the core verifies (08 §9 item 1). A
proposal is taken only from its proposer: one that another oracle sends is dropped, changes nothing and is
logged as a failed item 1.

| path | body | meaning |
|---|---|---|
| `/oracle/proposal` | `{"export_time", "t", "core", "sig", "b_hash", "records": []}` | 08 §9 Propose: turn number, `core` of the snapshot, the proposer's signature over `CHAIN_ID ‖ core` with `CTX_SNAP`, the hash (block id) of block `B`. It carries no records |
| `/oracle/proposal` | the same with `"user_ids": [...], "records": [record...]` | the proposal sent back to the oracle that answered: `user_ids` are those of the answer, in ascending order (the lowest 128 if it named more), and `records` the request and the keep record the proposer's build chose for each, without those the answer brought |
| `/oracle/answer` | `{"export_time", "t", "core", "user_ids": [...], "records": [record...]}` | 08 §9 Check and sign, item 5 failed: sent to the proposer only. `core` is the proposal's core it answers, `user_ids` at most 128 of the user IDs for which the builds differ, in ascending order, and `records` the request and the keep record the signer's build chose for each, without those the proposer sent |
| `/oracle/signature` | `{"core", "position", "sig"}` | a signer's signature over `CHAIN_ID ‖ core`, sent to all the other oracles |
| `/oracle/snapshot` | `{"hex"}` | a finished snapshot (08 §3.2, `k` signatures), sent to the other oracles |
| `/oracle/records` | `{"records": [record...]}` | 08 §10.3: a record taken or set aside, passed on once |

**Parts.** 128 user IDs (`wire.PART_USERS`) bring at most 256 records, about 3 MB of JSON, so every
message stays well under the 8 MB of section 3a, also with the largest `core` (217 kB as hex). What does
not fit waits for the next answer. A signer sends that one when a proposal with exactly the `user_ids` of
its last answer has come, or, when its tip has moved first, sends the last one again. It answers only the
newest proposal of the turn. A proposal without `user_ids` (the first one, one with a new `core` that goes
to everybody, or one from a program older than this rule) does not count as the reply to an answer; its
records are used like any others.

Programs from before this rule put the record behind every confirm into the proposal and name every user
ID in one answer. The messages have the same form, so old and new understand each other, with two limits:
an old proposer is still refused when its proposal is over 8 MB, and an old signer that lacks the records
of more than 128 user IDs gets 128 of them in one turn, and the next 128 in a later one. So all the
fetchers of a network are to be updated together.

### 3a. Signed messages and limits

The `/oracle/*` routes share a port with `/submit`, so they are open to anyone who can reach it. A
message is taken only if it carries `X-Goose-Wire`: the hex of an ML-DSA-44 signature, made with the
sender's oracle key under the context `NET_ID + "/fetcher-wire"`, over

```
CHAIN_ID ‖ "fetcher-wire" ‖ byte(from) ‖ byte(to) ‖ path ‖ "\n" ‖ SHA3-256(canonical JSON of the body)
```

where `from` is `X-Goose-From`, `to` the receiver's position, `path` the route (for example
`/oracle/answer`) and the canonical JSON has sorted keys and no spaces, so a relay that parses and
re-encodes the body leaves the signature valid. Once an oracle key has been replaced (section 3b), the SHA3-256 of
the keys of the list in force, one after the other, follows at the end of the signed bytes. So a message of one list
never counts under another, where the same positions can name other oracles. The receiver checks it with the key at position
`from` of the oracle list in force at its tip. A message without a signature that checks is answered
`403` and changes nothing. The relay passes the sender's signature on; a message it changes or makes
(an attack hook) is signed again with the test key of the oracle it is sent as. These signatures are
not a chain rule: the node never sees them. On the test network the oracle keys are public, so they
keep out only those who do not use them.

A message also carries `X-Goose-Body`, the hex of the same SHA3-256 of the body, and its body is sent as
that canonical JSON. So its head alone shows who sent it, and the receiver knows that before it reads the
body. If the body is byte for byte what was signed, it is decoded only after both have checked. Any other body
is decoded before its signature is checked, whoever sent it: one whose head does not show an oracle's
signature (the header is missing, as from a fetcher of an earlier version, or does not check), and one that a
relay encoded again. The limits below keep that cheap. A message whose head shows no oracle counts as a
visitor's.

An `/oracle/*` body over 64 kB is read only when `X-Goose-From` names a peer, and only a few are worked on at
once: 2 from each oracle whose signature is in the head, and 1 from everyone else together. One more is
answered `503`. Fetchers of an earlier version are part of everyone else and do not send again, so all the
fetchers should be updated together. A peer message has at most 50,000 commas, `[` and `{` together, or it is answered `400`.

**Places.** A fetcher works on a limited number of requests at once. When the head of a request is there, the
request gets a place or is answered `503` and closed:

- each other oracle has 16 places of its own, for messages whose head it signed. Nobody else can take them,
  except on the test networks, whose oracle keys are public;
- everyone else shares 96. One visitor holds at most 8 of them (`max_per_address` in the configuration
  changes that number, 0 is no limit), and the last 24 go only to a visitor that holds none. A visitor is
  one IPv4 address or one IPv6 `/48`, taken from `client_ip_header` as in section 6. Loopback is not counted
  as one visitor when no proxy names an address.

One connection carries one request: the fetcher closes it after the answer. Until its head is there, a
connection has no place and takes one of the server's connections, which the oracles and everyone else share.
So the places hold only behind a front end that connects to the fetcher once it has the whole head.

Beyond that, every fetcher also:

- takes an answer only for a core it proposed in that turn;
- keeps a proposal only after item 1 (the proposer's signature) has checked, and a finished snapshot
  only when its `k` signatures check;
- caps bodies (64 kB on `/submit`, 8 MB on `/oracle/*`, see above), downloads (4 MB for `tables.xml`, 64 MB for
  `user.gz` and 256 MB unpacked), and the threads or connections of its server, with a timeout on
  every read.

A finished snapshot is also sent to the node: `POST {node}/snapshot` with `{"hex": ...}`. A fetcher
hands it in again if it is still not in the chain after a few blocks and still passes §4.

### 3b. When the oracle list changes

The admin can replace oracle keys (08 §3.3), and the chain keeps its list in ascending key order, so a new key
can move the others to other positions. A position therefore always comes from the oracle list that signs at the
height after a fetcher's own tip, never from the config: its own and its peers', for turns, `X-Goose-From`, the
receiver's position, `position` in `/oracle/signature` and the bits of `signers`.

The config names fetchers by *number*, which says only whose address is whose. At launch a fetcher's number is
its position. A number stays with its key, and a new key takes the number of the key it replaces; keys that come
in together take the free numbers in ascending key order. Every fetcher works this out from the blocks, so all of
them agree, also after a restart, and no config has to change when a key does.

When another list comes into force, on a fetcher's own copy of the chain:

- it ends the copies, the waiting proposals and its own turn, which name old positions. The turn that runs at that
  moment can be lost, also because two fetchers can see the change a block apart; the next one is ordinary;
- the signatures it holds still count for the keys that stay. A finished snapshot that no longer passes is dropped,
  and every snapshot that has its `k` signatures under this list is put together from them, with the positions of
  this list;
- a message that still waits to be sent, for the first time or again, is given up. Only `/oracle/records` belongs
  to no turn: it is signed again with the new positions and goes to the oracle that is at the same address now;
- a message it has taken but not read yet stays from the key that signed it, whatever that key's position is now.
  It is dropped if the key is not in the list any more;
- the places and the large messages of section 3a are counted for the key, so a new oracle does not find those of
  the one before it in use.

A fetcher whose key is not in the list in force runs all the same: before its list is in force, or after its key
was replaced. It follows the chain and the files and takes wallet records, but signs nothing, sends the others
nothing, not even those records, and refuses their messages (`403`, or `413` for one over 64 kB): to it they come
from a visitor. It logs a `note` and says on stderr what it waits for, and
`position` in its `/status` is `null`.

## 4. The node

One node mines the test chain at one block per `BLOCK_TIME` (30 s virtual). Fetchers read it:

| call | answer |
|---|---|
| `GET /tip?view=V` | `{"height", "id", "time"}` of the tip as this fetcher sees it |
| `GET /block/H?view=V` | `{"height", "id", "prev", "hex"}` of the block at height `H` on the best chain |
| `GET /blocks?from=H&max=N&view=V` | `{"blocks": [ ...the same, ascending... ]}` |
| `POST /snapshot` | `{"hex"}`: a finished snapshot to include |

A fetcher keeps its own copy of the chain by applying every block with `goose3.apply_block_ex` from
`params.genesis_state()` and `HeaderChain(params)`. A whole state takes megabytes on a chain in use,
so it keeps only the states it needs: the tip's, those of a few blocks below it (the three programs
keep 12), and those at the multiples of `base_step` less than `SNAP_AGE_BLOCKS` below the tip, the
only ones a snapshot can be built on. The three programs keep these multiples for twice
`SNAP_AGE_BLOCKS`. The chain can reorganise: a block it holds can be replaced. A fetcher finds this
by comparing `prev` and `id` with what it holds, goes back to the last common block, and applies the
new ones. If it no longer has the states needed there, it goes back further, to the newest height
where it has them or else to the first block, and applies the node's blocks from that height again.
Until it has caught up, its copy is one that lags. Lag between fetchers' views is made by the harness.

## 5. The Kessler stand-in

`GET {kessler}/stats/tables.xml` and `GET {kessler}/stats/user.gz` behave as 08 §9 Fetch
describes, with `Last-Modified` headers. Either can answer 503 for a while. The user file is the
real Kessler layout (see `fetchers/testnet/data/users-2026-11-30.xml`, an anonymised copy).

## 6. Wallets

| call | body | answer |
|---|---|---|
| `POST /submit` | `{"type": "request" \| "keep", "hex": ...}` | `{"result": "taken" \| "set_aside" \| "refused" \| "known", "reason": "..."}` |

The sender of a wallet record (08 §10.3 Limits) is the socket's peer address. Behind a hosting
platform's proxy, `client_ip_header` names the header that proxy sets (Railway: `X-Real-IP`; for
`X-Forwarded-For` the right-most entry is used, and of a header that comes more than once the last). It must
be one the proxy sets whatever the caller sent. Only with `trust_sender_header` on, which the
harness sets to play many senders from one machine, does the header `X-Goose-Sender` name it. Either
value is used only if it is an IPv4 or IPv6 address, so a caller can never pick a label such as
`oracle:1` (the label the programs give records passed on by a checked peer). Intake MAY answer before the signature check is
done (`"queued"`), as long as the result is then logged.

## 7. What a fetcher reports

`GET /status` answers at least:

```json
{"position": 0, "tip": 123, "newest_export": 1800014400, "ready": true,
 "held": {"requests": 10, "keeps": 1}, "set_aside": 0,
 "finished": [{"export_time": 1800014400, "core_sha3": "...", "signers": 3}]}
```

`position` is the one in the list in force, `null` for a fetcher that is not in it (section 3b). A fetcher
answers `/status` during its first sync too. Until its copy of the chain has caught up, a fetcher MAY
answer `503` to everything else (fetcher C does).

Every fetcher appends one JSON object per line to `{data_dir}/events.jsonl`, with at least `"ev"`
and `"vt"` (its virtual time). The harness reads these. The file is at most 16 MiB: the line that would
bring it over that starts a new one, and the full file becomes `events.jsonl.1`, in place of the one before.
In place of a line over 128 KiB there is one with only `"ev"`, `"vt"` and `"too_long"`, its length. For a
record whose type is not `request` or `keep`, A and C log the type `unknown`; B does not log it. A line that
cannot be written, on a full disk for example, is lost, and the fetcher goes on. B ends with exit code 1 when one
of the threads it needs has ended, so that its host starts it again. Required events:

| `ev` | fields |
|---|---|
| `files` | `export_time`, `file_hash`, `users_in_file` (number) |
| `ready` | `export_time` |
| `copy` | `role` (`proposer`/`signer`), `export_time`, `t`, `proposer`, `records` (number) |
| `copy_dropped` | `export_time`, `t`, `proposer`, `why` |
| `propose` | `export_time`, `t`, `base_height`, `core_sha3`, `confirms`, `entries`, `to` (positions) |
| `check` | `export_time`, `t`, `proposer`, `core_sha3`, `result` (`signed`/`answer`/`wait`/`drop`), `item` (the failing item 1 to 5, if any), `user_ids` (for an answer) |
| `signed` | `export_time`, `t`, `proposer`, `core_sha3` |
| `finished` | `export_time`, `core_sha3`, `signers` (bitmask), `confirms`, `entries` |
| `handed_in` | `export_time`, `core_sha3` (to the node) |
| `record` | `type`, `user_id`, `result`, `reason`, `sender` |
| `abuse` | see §8 |

`core_sha3` is the hex of plain SHA3-256 of `core`.

## 8. Abuse report (g, 2026-11-30: no limit on Kessler accounts, fetchers check for abuse)

Report only: nothing in this section changes what a fetcher builds or signs. Once per export, when
it first proposes or checks for it, a fetcher logs `{"ev": "abuse", "export_time", ...}` with:

- `first_links`: candidates for first links in this export's build;
- `first_links_low_credit`: of those, how many have a total below 1,000 credit (1,000,000 milli);
- `moves_waiting`: users with a waiting move in the state after `B`;
- `top_senders`: the 5 senders that handed in records for the most distinct user IDs since the last
  export, as `[[sender, user_ids], ...]`. The count stops at 1,000 user IDs of a sender, and at 1,000 senders.

## 9. Tests

Each fetcher has its own tests in `fetchers/<x>/tests/`, run with
`python3 -m pytest fetchers/<x>/tests -q`, and keeps them fast (under a minute). They cover at least:
the XML rules of 08 §9 "Who is in the file" (CDATA, comments, entities, `]]>` in text, two `id` children,
`007`, duplicates, a doctype), `code(addr)`, the decimal reading of `total_credit`, the order of confirms
when more than `MAX_SNAP_CONFIRMS` ask, the order of entries when more than `MAX_SNAP_ENTRIES`
qualify, and `base_height`.
