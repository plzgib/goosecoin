//! The calls: /p2p/ (INTERFACE §2, net/p2p.py), /api/ (§3, net/api.py) and /local/ (§5,
//! net/local.py). A call that needs only the tip is answered from one value of the published tip
//! and never waits for the core thread.

use std::net::IpAddr;
use std::sync::Arc;

use serde_json::{json, Map, Value};

use goose_rules::codec::HEADER_LEN;
use goose_rules::params::{Params, REORG_LIMIT};
use goose_rules::state::State;

use crate::{Id, Res};

use super::guard::Kind;
use super::jobs::Class;
use super::json::{ListSpec, Parsed};
use super::limits::NetLimits;
use super::mining;
use super::node::{Node, TxStatus};
use super::server::{Request, Route};
use super::wire::{self, bad, Refused, W};

pub const PROTO: u64 = 1;
const U64: u64 = u64::MAX;
/// Offers that cost the core work and the sender no points (07 §5) still slow their sender: a
/// `dropped` header sequence counts as one more post for each this many headers, ...
const DROPPED_HEADERS_PER_POST: f64 = 100.0;
/// ... a snapshot refused without points as one more post, and one for each this many bytes, ...
const REFUSED_SNAPSHOT_BYTES_PER_POST: f64 = 10_000.0;
/// ... and a proof of work that failed in the version probe as this many posts.
const VERSION_PROBE_POSTS: f64 = 5.0;

/// The sender of an offer that cost the core work and costs no points waits as for `posts` more
/// posts, at most a full burst.
fn slow(n: &Node, req: &Request, posts: f64) {
    n.guard
        .slow(&req.addr, Kind::Post, posts.min(n.lim.rate_post * n.lim.burst_factor));
}

type Ans = W<(u16, Value)>;

fn hexs(b: Option<&[u8]>) -> Value {
    match b {
        None => Value::Null,
        Some(b) => Value::String(crate::hex(b)),
    }
}

fn hex(b: &[u8]) -> String {
    crate::hex(b)
}

/// The body as one object with exactly these keys.
fn body(n: &Node, req: &Request, keys: &[&str]) -> W<Map<String, Value>> {
    let obj = wire::parse_object(&req.body, n.lim.json_depth_max)?;
    wire::exact_keys(&obj, keys)?;
    Ok(obj)
}

/// [`body`] for a call whose list of hex texts is read straight into bytes.
fn body_lists(n: &Node, req: &Request, keys: &[&str], specs: &[ListSpec]) -> W<Parsed> {
    let p = wire::parse_object_lists(&req.body, n.lim.json_depth_max, specs)?;
    wire::exact_keys(&p.obj, keys)?;
    Ok(p)
}

fn no_args(req: &Request) -> W<()> {
    if !req.query.is_empty() {
        return Err(bad("this call takes no query"));
    }
    Ok(())
}

fn q<'a>(req: &'a Request, names: &[&str]) -> W<&'a std::collections::BTreeMap<String, String>> {
    wire::query_names(&req.query, names)?;
    Ok(&req.query)
}

/// The answer of an offer: `status`, `code` if any, and what the call adds.
fn result_obj(res: &Res, extra: Vec<(&str, Value)>) -> Value {
    let mut d = Map::new();
    d.insert("ok".into(), json!(true));
    d.insert("status".into(), json!(res.status));
    if let Some(c) = &res.code {
        d.insert("code".into(), json!(c));
    }
    for (k, v) in extra {
        d.insert(k.into(), v);
    }
    Value::Object(d)
}

// ================================================================ /p2p/

fn p2p_gate(n: &Arc<Node>, _req: &Request) -> W<()> {
    if !n.public {
        return Err(Refused::new("not_found", "this node does not answer peers", 404));
    }
    Ok(())
}

/// A node that is not public answers `/api/` to this PC only: a request that carries an `Origin` header
/// comes from a web page, and a page must not read this node or post to it. The `Host` must name this
/// PC too, so that a web page whose own name was made to point at this PC cannot read the node.
fn api_gate(n: &Arc<Node>, req: &Request) -> W<()> {
    if n.public {
        return Ok(());
    }
    if req.header("origin").is_some() {
        return Err(Refused::new("not_allowed", "Origin", 403));
    }
    let host = req.header("host").unwrap_or("").to_ascii_lowercase();
    // this PC's names, and the loopback address the node listens on (`--listen`)
    let mut listen = n.server.host.to_ascii_lowercase();
    if listen.contains(':') {
        listen = format!("[{listen}]");
    }
    let named = ["127.0.0.1", "localhost", "[::1]", listen.as_str()].iter().any(|h| {
        host.strip_prefix(h)
            .is_some_and(|rest| rest == format!(":{}", req.port) || (rest.is_empty() && req.port == 80))
    });
    if !named {
        return Err(Refused::new("not_allowed", "Host", 403));
    }
    Ok(())
}

pub fn info_obj(n: &Node) -> Value {
    let tip = n.tip();
    let v = n.view();
    json!({
        "ok": true, "proto": PROTO, "net_id": n.params.net_id, "chain_id": hex(&n.params.chain_id()),
        "versions": hex(&n.versions), "height": tip.height.to_string(), "tip": hex(&tip.id),
        "work": tip.work.to_decimal(), "time": n.clock.now().to_string(), "ready": n.ready_now(&v),
        "agent": n.agent,
    })
}

fn info(n: &Arc<Node>, req: &Request) -> Ans {
    no_args(req)?;
    Ok((200, info_obj(n)))
}

fn locate(n: &Arc<Node>, req: &Request) -> Ans {
    let mut spec = ListSpec::new("ids", n.lim.locate_ids_max);
    spec.exact = Some(32);
    let ids = body_lists(n, req, &["ids"], &[spec])?.take("ids")?;
    let ids: Vec<Id> = ids.into_iter().map(|x| x.try_into().unwrap()).collect();
    let r = n.run(Class::Reads, move |c| c.locate(&ids))?;
    let Some((id, h)) = r else { return Err(bad("ids")) };
    Ok((200, json!({"ok": true, "id": hex(&id), "height": h.to_string()})))
}

fn headers_get(n: &Arc<Node>, req: &Request) -> Ans {
    let a = q(req, &["from", "count"])?;
    let from = wire::decimal_str(&a["from"], "from", 19, None)?;
    let count = wire::decimal_str(&a["count"], "count", 5, Some(n.lim.headers_max as u64))?;
    if count == 0 {
        return Ok((200, json!({"ok": true, "headers": []})));
    }
    let hs = n.run(Class::Reads, move |c| c.headers_from(from, count))?;
    Ok((200, json!({"ok": true, "headers": hs.iter().map(|h| hex(h)).collect::<Vec<_>>()})))
}

fn block_get(n: &Arc<Node>, req: &Request) -> Ans {
    let a = q(req, &["id"])?;
    let id = wire::id32_str(&a["id"], "id")?;
    let b = n.run(Class::Reads, move |c| c.block(&id))?;
    let Some(b) = b else { return Err(Refused::new("not_found", "no body for that block", 404)) };
    Ok((200, json!({"ok": true, "block": hex(&b)})))
}

fn blocks_get(n: &Arc<Node>, req: &Request) -> Ans {
    let a = q(req, &["from", "bytes"])?;
    let from = wire::decimal_str(&a["from"], "from", 19, None)?;
    let bytes = wire::decimal_str(&a["bytes"], "bytes", 8, Some(n.lim.blocks_bytes_max))?;
    // the answer's room is taken before the work, and what it does not use is given back when it is written
    if !n.server.answers.reserve(req, 2 * bytes as usize + 4096) {
        return Err(Refused::new("busy", "too many large answers are waiting", 503));
    }
    let bs = n.run(Class::Reads, move |c| c.blocks_from(from, bytes.max(1) as usize))?;
    Ok((200, json!({"ok": true, "blocks": bs.iter().map(|b| hex(b)).collect::<Vec<_>>()})))
}

fn headers_post(n: &Arc<Node>, req: &Request) -> Ans {
    let mut spec = ListSpec::new("headers", n.lim.headers_max);
    spec.exact = Some(194);
    spec.min_items = 1;
    let hs = body_lists(n, req, &["headers"], &[spec])?.take("headers")?;
    let peer = n.peer_id(&req.addr);
    let now = n.clock.now();
    let hs2 = hs.clone();
    let res = n.run_offer_headers(&peer, hs2, now)?;
    n.after(&req.addr, &res, "headers", &[]);
    if res.status == "dropped" {
        slow(n, req, hs.len() as f64 / DROPPED_HEADERS_PER_POST);
    }
    if res.costly {
        slow(n, req, VERSION_PROBE_POSTS);
    }
    let want: Vec<String> = res.want.iter().map(|w| hex(w)).collect();
    Ok((200, result_obj(&res, vec![("want", json!(want))])))
}

fn block_post(n: &Arc<Node>, req: &Request) -> Ans {
    let a = body(n, req, &["block"])?;
    let b = wire::hexbytes(&a["block"], "block", None, Some(n.params.max_body_bytes as usize + HEADER_LEN), 1)?;
    let peer = n.peer_id(&req.addr);
    let now = n.clock.now();
    let b2 = b.clone();
    let res = n.run(Class::Blocks, move |c| c.offer_block(&peer, &b2, now))?;
    n.after(&req.addr, &res, "block", &b);
    if res.costly {
        slow(n, req, VERSION_PROBE_POSTS);
    }
    Ok((200, result_obj(&res, vec![])))
}

fn tx_post(n: &Arc<Node>, req: &Request) -> Ans {
    let a = body(n, req, &["tx"])?;
    let raw = wire::hexbytes(&a["tx"], "tx", None, Some(n.lim.body_entry / 2), 1)?;
    let peer = n.peer_id(&req.addr);
    let now = n.clock.now();
    let r2 = raw.clone();
    let res = n.run(Class::Entries, move |c| c.offer_tx(&peer, &r2, now))?;
    n.after(&req.addr, &res, "tx", &raw);
    Ok((200, result_obj(&res, vec![("id", hexs(res.id.as_ref().map(|x| &x[..])))])))
}

fn snapshot_post(n: &Arc<Node>, req: &Request) -> Ans {
    let a = body(n, req, &["snapshot"])?;
    let raw = wire::hexbytes(&a["snapshot"], "snapshot", None, Some(n.lim.body_entry / 2), 1)?;
    let peer = n.peer_id(&req.addr);
    let now = n.clock.now();
    let r2 = raw.clone();
    let res = n.run(Class::Entries, move |c| c.offer_snapshot(&peer, &r2, now))?;
    n.after(&req.addr, &res, "snapshot", &raw);
    if res.status == "rejected" && res.penalty == 0 {
        slow(n, req, 1.0 + raw.len() as f64 / REFUSED_SNAPSHOT_BYTES_PER_POST);
    }
    Ok((200, result_obj(&res, vec![("id", hexs(res.id.as_ref().map(|x| &x[..])))])))
}

fn waiting_get(n: &Arc<Node>, req: &Request) -> Ans {
    no_args(req)?;
    let v = n.view();
    let ids: Vec<String> = v.ids.iter().take(n.lim.waiting_max).map(|i| hex(i)).collect();
    Ok((200, json!({"ok": true, "txs": ids, "snapshot": hexs(v.snapshot.as_ref().map(|x| &x[..]))})))
}

fn tx_get(n: &Arc<Node>, req: &Request) -> Ans {
    let a = q(req, &["id"])?;
    let id = wire::id32_str(&a["id"], "id")?;
    let raw = n.waiting_tx(id)?;
    let Some(raw) = raw else { return Err(Refused::new("not_found", "that entry does not wait", 404)) };
    Ok((200, json!({"ok": true, "tx": hex(&raw)})))
}

fn snapshot_get(n: &Arc<Node>, req: &Request) -> Ans {
    no_args(req)?;
    let v = n.view();
    Ok((200, json!({"ok": true, "snapshot": hexs(v.snapshot_raw.as_deref())})))
}

/// Minimum age before an already-verified announced peer is re-probed.
const ANNOUNCE_FRESH_SECONDS: f64 = 300.0;
/// Per-caller-IP cooldown between non-fresh `POST /p2p/peers` announcements.
const ANNOUNCE_COOLDOWN_SECONDS: f64 = 60.0;

fn peers_get(n: &Arc<Node>, req: &Request) -> Ans {
    no_args(req)?;
    Ok((200, json!({"ok": true, "peers": n.peers.addresses_for_answer()})))
}

/// Accept a self-announcement from another public node (`POST /p2p/peers`, `{"url": "..."}`).
/// Anti-SSRF / anti-amplification: performs zero blocking DNS on HTTP request workers; literal-IP
/// mismatches and non-public addresses are rejected immediately, and accepted candidates are queued
/// under global + network-prefix rate limits for async DNS verification and pinned `/p2p/info`
/// probing on dedicated probe workers before entering `known` or `/p2p/peers`.
/// Note: when `--proxy` is configured, trusted reverse proxies must overwrite or append the true
/// client IP in `X-Forwarded-For` (rightmost entry is used).
fn peers_post(n: &Arc<Node>, req: &Request) -> Ans {
    no_args(req)?;
    if !n.discovery {
        return Err(Refused::new("not_found", "peer discovery is off", 404));
    }
    let a = body(n, req, &["url"])?;
    let url = a["url"].as_str().ok_or_else(|| bad("url: text"))?;
    let (_scheme, host, _port) = wire::peer_address(url).ok_or_else(|| bad("url: not a peer address"))?;
    let caller_ip = req
        .addr
        .parse::<IpAddr>()
        .map(super::client::canonical_ip)
        .map_err(|_| bad("caller address"))?;
    if !n.allow_private && !super::client::is_public(&caller_ip) {
        return Err(bad("announced address must be public"));
    }
    if !n.allow_private && host == "localhost" {
        return Err(bad("announced address must be public"));
    }
    if let Ok(ip) = host.parse::<IpAddr>() {
        let ip = super::client::canonical_ip(ip);
        if !n.allow_private && !super::client::is_public(&ip) {
            return Err(bad("announced address must be public"));
        }
        if ip != caller_ip {
            return Err(bad("announced address does not match caller"));
        }
    }
    match n
        .peers
        .enqueue_announce(url, caller_ip, ANNOUNCE_FRESH_SECONDS, ANNOUNCE_COOLDOWN_SECONDS)
    {
        super::peers::AnnounceAdmission::Queued => {
            if let Some(s) = &n.sync {
                s.wake_probes();
            }
            Ok((200, json!({"ok": true, "accepted": true})))
        }
        super::peers::AnnounceAdmission::AlreadyFresh => Ok((200, json!({"ok": true, "accepted": false}))),
        super::peers::AnnounceAdmission::RateLimited => {
            Err(Refused::new("busy", "too many peer announcements", 429))
        }
        super::peers::AnnounceAdmission::Busy => {
            Err(Refused::new("busy", "peer announcement queue is busy", 503))
        }
    }
}

// ================================================================ /api/

const RULE_NAMES: [&str; 11] = [
    "COIN",
    "MAX_SUPPLY",
    "EMISSION_K",
    "BLOCK_TIME",
    "RETARGET_WINDOW",
    "DAY_BLOCKS",
    "MIN_FEE",
    "HOLD_BLOCKS",
    "VAULT_DRIP_BLOCKS",
    "MAX_TXS",
    "REORG_LIMIT",
];

fn rules_obj(p: &Params) -> Value {
    let mut out = Map::new();
    for name in RULE_NAMES {
        let v = if name == "REORG_LIMIT" { REORG_LIMIT } else { p.values.get(name).unwrap_or(0) };
        out.insert(name.into(), json!(v.to_string()));
    }
    Value::Object(out)
}

pub fn status_obj(n: &Node) -> Map<String, Value> {
    let tip = n.tip();
    let v = n.view();
    let p = &n.params;
    let mut d = Map::new();
    d.insert("ok".into(), json!(true));
    d.insert("net_id".into(), json!(p.net_id));
    d.insert("chain_id".into(), json!(hex(&p.chain_id())));
    d.insert("height".into(), json!(tip.height.to_string()));
    d.insert("tip".into(), json!(hex(&tip.id)));
    d.insert("time".into(), json!(tip.time.to_string()));
    d.insert("work".into(), json!(tip.work.to_decimal()));
    d.insert("ready".into(), json!(n.ready_now(&v)));
    d.insert("peers".into(), json!(n.peers.count()));
    d.insert("waiting".into(), json!(v.waiting));
    d.insert("agent".into(), json!(n.agent));
    d.insert("rules".into(), rules_obj(p));
    d.insert("next_reward".into(), json!(((p.max_supply - tip.state.mined) / p.emission_k).to_string()));
    d.insert("mined".into(), json!(tip.state.mined.to_string()));
    d.insert("alarms".into(), json!(n.alarm_words(&v)));
    d
}

fn status(n: &Arc<Node>, req: &Request) -> Ans {
    no_args(req)?;
    Ok((200, Value::Object(status_obj(n))))
}

pub fn account_obj(state: &State, addr: &[u8; 32]) -> Map<String, Value> {
    let a = state.get(addr);
    let mut d = Map::new();
    d.insert("balance".into(), json!(a.balance.to_string()));
    d.insert("nonce".into(), json!(a.nonce.to_string()));
    d.insert("has_key".into(), json!(a.pk.is_some() || a.nonce > 0));
    d.insert(
        "vesting".into(),
        json!(a.vesting.iter().map(|(x, y)| json!({"orig": x.to_string(), "left": y.to_string()})).collect::<Vec<_>>()),
    );
    d.insert(
        "held".into(),
        json!(a.held.iter().map(|(x, y)| json!({"gross": x.to_string(), "release": y.to_string()})).collect::<Vec<_>>()),
    );
    // "science": the user of project 1 (as the Python node answers); on a network with more than one
    // science project (08a), "science_projects" lists the user of each project that pays this address
    let user_of = |pr: &goose_rules::state::Proj| pr.uid_of(addr).and_then(|uid| pr.user(uid)).cloned();
    let obj = |u: &goose_rules::state::User| {
        json!({
            "user_id": u.uid.to_string(), "since": u.since.to_string(), "milli": u.milli.to_string(),
            "team": u.team.to_string(),
            "move_to": if u.move_to == [0u8; 32] { Value::Null } else { json!(hex(&u.move_to)) },
            "move_at": u.move_at.to_string(),
        })
    };
    let projs = &state.sci.projs;
    if let Some(u) = projs.get(&1).and_then(user_of) {
        d.insert("science".into(), obj(&u));
    }
    if projs.len() > 1 {
        let list: Vec<Value> = projs
            .iter()
            .filter_map(|(&id, pr)| {
                user_of(pr).map(|u| {
                    let mut o = obj(&u);
                    o["project"] = json!(id);
                    o
                })
            })
            .collect();
        d.insert("science_projects".into(), json!(list));
    }
    d
}

/// `GET /api/stats` (Rust node addition): what the chain did today and the balances of the burn and
/// dev addresses. Read-only; kept for STATS_CACHE seconds.
const STATS_CACHE: u64 = 20;

fn api_stats(n: &Arc<Node>, req: &Request) -> Ans {
    no_args(req)?;
    let now = n.clock.now();
    let cached = n.stats_cache.lock().unwrap().clone();
    if let Some((t, v)) = &cached {
        if now >= *t && now - *t < STATS_CACHE {
            return Ok((200, v.clone()));
        }
    }
    // one scan at a time: while one runs, the others get the last answer (or `busy` when there is none)
    let Ok(_one) = n.stats_busy.try_lock() else {
        return match cached {
            Some((_, v)) => Ok((200, v)),
            None => Err(Refused::new("busy", "the numbers are being made, try again", 503)),
        };
    };
    // the day and the tip's numbers are read in one job, from the same tip
    let p = n.params.clone();
    let (day, tip) = n.run(Class::Reads, move |c| Ok((crate::chainstats::day(c, now)?, c.tip.clone())))?;
    let burned_all = tip.state.get(&goose_rules::hash::BURN).balance;
    let mut d = Map::new();
    d.insert("ok".into(), json!(true));
    d.insert("net_id".into(), json!(p.net_id));
    d.insert("height".into(), json!(tip.height.to_string()));
    d.insert("time".into(), json!(now.to_string()));
    d.insert("day_start".into(), json!((now - now % crate::chainstats::DAY).to_string()));
    d.insert("complete".into(), json!(day.complete));
    d.insert("blocks_today".into(), json!(day.blocks.to_string()));
    d.insert("txs_today".into(), json!(day.txs.to_string()));
    d.insert("sent_today".into(), json!(day.sent.to_string()));
    d.insert("fees_today".into(), json!(day.fees.to_string()));
    d.insert("burned_today".into(), json!(day.burned.to_string()));
    d.insert("burned_all".into(), json!(burned_all.to_string()));
    d.insert("active_addresses_today".into(), json!(day.active.to_string()));
    d.insert("mined".into(), json!(tip.state.mined.to_string()));
    d.insert("circulating".into(), json!((tip.state.mined - burned_all.min(tip.state.mined)).to_string()));
    d.insert("dev_addr".into(), json!(hex(&p.dev_addr)));
    d.insert("dev_balance".into(), json!(tip.state.get(&p.dev_addr).balance.to_string()));
    // whether the dev wallet takes a share on this network (DEV_SHARE, 06 §1): false on goosecoin-main
    d.insert("dev_share".into(), json!(p.dev_share));
    let v = Value::Object(d);
    *n.stats_cache.lock().unwrap() = Some((now, v.clone()));
    Ok((200, v))
}

fn account(n: &Arc<Node>, req: &Request) -> Ans {
    let a = q(req, &["addr"])?;
    let addr = wire::id32_str(&a["addr"], "addr")?;
    let tip = n.tip();
    let mut d = account_obj(&tip.state, &addr);
    d.insert("ok".into(), json!(true));
    Ok((200, Value::Object(d)))
}

fn quote(n: &Arc<Node>, req: &Request) -> Ans {
    let a = q(req, &["from", "amount", "fee"])?;
    let from = wire::id32_str(&a["from"], "from")?;
    let amount = wire::decimal_str(&a["amount"], "amount", 20, Some(U64))?;
    let fee = wire::decimal_str(&a["fee"], "fee", 20, Some(U64))?;
    let p = &n.params;
    let tip = n.tip();
    // the state the next block reads (S' of 01 §9 at a version change, else the tip's own state)
    let state = goose_rules::offer::next_state(p, &tip.state, tip.height);
    let total = amount as u128 + fee as u128;
    let enough_funds = state.get(&from).balance as u128 >= total;
    // the checks of 02 §5.4 a and b that POST /api/tx would refuse the send for, with the same codes
    let code = if !((1..=p.max_supply).contains(&amount) && fee <= p.max_supply) {
        Some("E_TX_AMOUNT")
    } else if fee < p.min_fee {
        Some("E_TX_FEE")
    } else if !enough_funds {
        Some("E_TX_FUNDS")
    } else {
        None
    };
    let mut d = Map::new();
    d.insert("ok".into(), json!(true));
    d.insert("total".into(), json!(total.to_string()));
    d.insert("enough".into(), json!(code.is_none()));
    d.insert("height".into(), json!((tip.height + 1).to_string()));
    if let Some(c) = code {
        d.insert("code".into(), json!(c));
    }
    Ok((200, Value::Object(d)))
}

fn api_tx_post(n: &Arc<Node>, req: &Request) -> Ans {
    let a = body(n, req, &["tx"])?;
    let raw = wire::hexbytes(&a["tx"], "tx", None, Some(n.lim.body_entry / 2), 1)?;
    let peer = Some(format!("api:{}", req.addr));
    let now = n.clock.now();
    let r2 = raw.clone();
    let res = n.run(Class::Entries, move |c| c.offer_tx(&peer, &r2, now))?;
    n.after(&req.addr, &res, "tx", &raw);
    let mut d = Map::new();
    d.insert("ok".into(), json!(matches!(res.status, "accepted" | "known")));
    d.insert("status".into(), json!(res.status));
    d.insert("id".into(), hexs(res.id.as_ref().map(|x| &x[..])));
    if let Some(c) = &res.code {
        d.insert("code".into(), json!(c));
    }
    Ok((200, Value::Object(d)))
}

/// Where a transaction is: `mined` (`height`, `block`, `confirmations`), `waiting`, or `unknown`.
/// "unknown" is an answer (HTTP 200), so that it is never taken for a node without this call.
fn api_tx_get(n: &Arc<Node>, req: &Request) -> Ans {
    let a = q(req, &["id"])?;
    let id = wire::id32_str(&a["id"], "id")?;
    let mut d = Map::new();
    d.insert("ok".into(), json!(true));
    d.insert("id".into(), json!(hex(&id)));
    match n.tx_status(id)? {
        TxStatus::Mined {
            height,
            block,
            confirmations,
        } => {
            d.insert("status".into(), json!("mined"));
            d.insert("height".into(), json!(height.to_string()));
            d.insert("block".into(), json!(hex(&block)));
            d.insert("confirmations".into(), json!(confirmations.to_string()));
        }
        TxStatus::Waiting => {
            d.insert("status".into(), json!("waiting"));
        }
        TxStatus::Unknown => {
            d.insert("status".into(), json!("unknown"));
        }
    }
    Ok((200, Value::Object(d)))
}

fn api_waiting(n: &Arc<Node>, req: &Request) -> Ans {
    no_args(req)?;
    let (txs, snap) = n.waiting_detail(n.lim.api_waiting_max);
    Ok((200, json!({"ok": true, "txs": txs, "snapshot": snap})))
}

fn api_block(n: &Arc<Node>, req: &Request) -> Ans {
    let (by_h, by_id) = if wire::query_names(&req.query, &["height"]).is_ok() {
        (Some(wire::decimal_str(&req.query["height"], "height", 19, None)?), None)
    } else if wire::query_names(&req.query, &["id"]).is_ok() {
        (None, Some(wire::id32_str(&req.query["id"], "id")?))
    } else {
        return Err(bad("query: the names of the call are expected, each once"));
    };
    let tip = n.tip();
    let r = n.run(Class::Reads, move |c| {
        let bid = match by_id {
            Some(i) => Some(i),
            None => c.id_at(by_h.unwrap())?,
        };
        let Some(bid) = bid else { return Ok(None) };
        if c.status(&bid)? != "best" {
            return Ok(None);
        }
        Ok(c.block(&bid)?.map(|b| (bid, b)))
    })?;
    let Some((bid, b)) = r else { return Err(Refused::new("not_found", "no such block on the chain", 404)) };
    let h = u64::from_le_bytes(b[2..10].try_into().unwrap());
    Ok((
        200,
        json!({
            "ok": true, "id": hex(&bid), "height": h.to_string(), "header": hex(&b[..HEADER_LEN]),
            "block": hex(&b), "confirmations": (tip.height + 1).saturating_sub(h).to_string(),
        }),
    ))
}

// ================================================================ /local/

/// All four conditions on every call, before the body is read: the same machine, a `Host` of
/// `127.0.0.1:<port>` or `localhost:<port>`, no `Origin` (or one the operator listed), and the
/// secret in `X-Goose-Token`. Anything else is 403.
fn local_check(n: &Arc<Node>, req: &Request) -> W<()> {
    let lo = |s: &str| s.parse::<IpAddr>().map(|a| a.is_loopback()).unwrap_or(false);
    let loop_ = lo(&req.sock_addr) && lo(&req.addr);
    // a reverse proxy on this machine would show a loopback address for a stranger
    if !loop_ || req.header("x-forwarded-for").is_some() || req.header("forwarded").is_some() {
        return Err(Refused::new("not_allowed", "this call is for the machine the node runs on", 403));
    }
    let host = req.header("host").unwrap_or("").to_ascii_lowercase();
    if host != format!("127.0.0.1:{}", req.port) && host != format!("localhost:{}", req.port) {
        return Err(Refused::new("not_allowed", "Host", 403));
    }
    if let Some(o) = req.header("origin") {
        if !n.origins.contains(&o.to_ascii_lowercase()) {
            return Err(Refused::new("not_allowed", "Origin", 403));
        }
    }
    match req.header("x-goose-token") {
        Some(t) if super::node::same_secret(t.as_bytes(), n.local_token.as_bytes()) => Ok(()),
        _ => Err(Refused::new("not_allowed", "token", 403)),
    }
}

fn local_status(n: &Arc<Node>, req: &Request) -> Ans {
    no_args(req)?;
    let mut d = status_obj(n);
    n.local_extra(&mut d);
    Ok((200, Value::Object(d)))
}

fn local_mining(n: &Arc<Node>, req: &Request) -> Ans {
    let a = body(n, req, &["on", "threads", "miner"])?;
    let on = wire::boolean(&a["on"], "on")?;
    let threads = wire::count(&a["threads"], "threads", 0, 1024)? as usize;
    let miner = wire::id32(&a["miner"], "miner")?;
    mining::local_mining(n, on, threads, miner)
}

fn local_pool(n: &Arc<Node>, req: &Request) -> Ans {
    let a = body(n, req, &["url", "hello"])?;
    match &a["url"] {
        Value::Null => {}
        Value::String(s) if wire::peer_address(s).is_some() => {}
        _ => return Err(bad("url: an address like https://host:port or null")),
    }
    if !(a["hello"].is_null() || a["hello"].is_object()) {
        return Err(bad("hello: an object or null"));
    }
    mining::local_pool(n, a["url"].as_str().map(str::to_string), a["hello"].as_object())
}

// ================================================================ /pool/ (INTERFACE §4)

fn pool_hello(n: &Arc<Node>, req: &Request) -> Ans {
    let a = body(n, req, &["addr", "pk", "expiry", "sig"])?;
    mining::pool_hello(n, &a, &req.addr)
}

/// A bug report from a wallet, passed on to the maintainer's Discord (see net/desk.rs). It needs the
/// sender's live pool session (`session`, as `/pool/hello` gave it): the limits count the signed-in address,
/// not the peer address, and a session that has done work counts for more. The address is kept in memory for
/// up to an hour for the rate limit only; it is never sent or written. A web page may not post here (the
/// native wallet sends no Origin).
fn pool_report(n: &Arc<Node>, req: &Request) -> Ans {
    if req.header("origin").is_some() {
        return Err(Refused::new("not_allowed", "Origin", 403));
    }
    // a newer wallet adds `more` (issue #198); an older one sends the three keys only
    let a = wire::parse_object(&req.body, n.lim.json_depth_max)?;
    if !n.desk().is_open() {
        return Err(Refused::new("not_ready", "the report desk is closed", 503));
    }
    // no session, no report (a wallet from before the sign-in rule gets the 401 and its words)
    let Some(session) = a.get("session") else {
        return Err(Refused::new("no_session", "sign in to the pool to send a report", 401));
    };
    let keys: &[&str] = if a.contains_key("more") {
        &["text", "app", "os", "more", "session"]
    } else {
        &["text", "app", "os", "session"]
    };
    wire::exact_keys(&a, keys)?;
    let session = mining::session_text(session, "session", 64)?;
    // the desk answers 503 / 404 without a lookup when it is closed; the lookup comes before any text work
    let (who, proven) = mining::report_sender(n, session)?;
    let s = |k: &str| a[k].as_str().ok_or_else(|| bad(format!("{k}: text")));
    n.desk().report(
        s("text")?,
        s("app")?,
        s("os")?,
        a.get("more"),
        (&who, &mining::peer_key(&req.addr)),
        proven,
    )?;
    Ok((200, json!({"ok": true})))
}

/// The pool's name, which a wallet signs into its sign-in (a Rust addition to INTERFACE §4: a
/// wallet without a node of its own learns the name here).
fn pool_info(n: &Arc<Node>, req: &Request) -> Ans {
    no_args(req)?;
    let name = n.mining().pool.as_ref().map(|p| p.name.clone());
    match name {
        Some(name) => Ok((200, json!({"ok": true, "name": name, "share_work": "1/64 of a block"}))),
        None => Err(Refused::new("not_found", "no such call", 404)),
    }
}

fn pool_stats(n: &Arc<Node>, req: &Request) -> Ans {
    no_args(req)?;
    mining::pool_stats(n)
}

fn pool_team(n: &Arc<Node>, req: &Request) -> Ans {
    no_args(req)?;
    Ok(mining::pool_team(n))
}

fn pool_science(n: &Arc<Node>, req: &Request) -> Ans {
    no_args(req)?;
    Ok(mining::pool_science(n))
}

fn pool_work(n: &Arc<Node>, req: &Request) -> Ans {
    let a = q(req, &["session"])?;
    let s = mining::session_text(&Value::String(a["session"].clone()), "session", 64)?;
    mining::pool_work(n, s)
}

fn pool_share(n: &Arc<Node>, req: &Request) -> Ans {
    let a = body(n, req, &["session", "job", "nonce"])?;
    let s = mining::session_text(&a["session"], "session", 64)?;
    let j = mining::session_text(&a["job"], "job", 80)?;
    let nonce = wire::decimal(&a["nonce"], "nonce", 20, Some(U64))?;
    mining::pool_share(n, s, j, nonce)
}

fn local_quit(n: &Arc<Node>, req: &Request) -> Ans {
    body(n, req, &[])?;
    n.request_stop("asked on /local/quit");
    Ok((200, json!({"ok": true})))
}

// ================================================================ the table

fn r(method: &'static str, path: &'static str, handler: super::server::Handler, max_body: usize) -> Route {
    Route { method, path, handler, max_body, check: None, cors: false }
}

pub fn all(l: &NetLimits) -> Vec<Route> {
    let mut p2p = vec![
        r("GET", "/p2p/info", info, 0),
        r("POST", "/p2p/locate", locate, l.body_small),
        r("GET", "/p2p/headers", headers_get, 0),
        r("GET", "/p2p/block", block_get, 0),
        r("GET", "/p2p/blocks", blocks_get, 0),
        r("POST", "/p2p/headers", headers_post, l.body_max),
        r("POST", "/p2p/block", block_post, l.body_max),
        r("POST", "/p2p/tx", tx_post, l.body_entry),
        r("POST", "/p2p/snapshot", snapshot_post, l.body_entry),
        r("GET", "/p2p/waiting", waiting_get, 0),
        r("GET", "/p2p/tx", tx_get, 0),
        r("GET", "/p2p/snapshot", snapshot_get, 0),
        r("GET", "/p2p/peers", peers_get, 0),
        r("POST", "/p2p/peers", peers_post, l.body_small),
    ];
    for x in p2p.iter_mut() {
        x.check = Some(p2p_gate); // a node that is not public answers /p2p/ to nobody
    }
    let cors = |mut x: Route| {
        x.cors = true;
        x.check = Some(api_gate);
        x
    };
    let api = vec![
        cors(r("GET", "/api/status", status, 0)),
        cors(r("GET", "/api/stats", api_stats, 0)),
        cors(r("GET", "/api/account", account, 0)),
        cors(r("GET", "/api/quote", quote, 0)),
        {
            let mut x = r("POST", "/api/tx", api_tx_post, l.body_entry);
            x.check = Some(api_gate);
            x
        },
        cors(r("GET", "/api/tx", api_tx_get, 0)),
        cors(r("GET", "/api/waiting", api_waiting, 0)),
        cors(r("GET", "/api/block", api_block, 0)),
    ];
    let local = |mut x: Route| {
        x.check = Some(local_check);
        x
    };
    let loc = vec![
        local(r("GET", "/local/status", local_status, 0)),
        local(r("POST", "/local/mining", local_mining, l.body_small)),
        local(r("POST", "/local/pool", local_pool, l.body_small)),
        local(r("POST", "/local/quit", local_quit, l.body_small)),
    ];
    let pool = |mut x: Route| {
        x.check = Some(mining::pool_gate); // a node that is no pool has no pool calls
        x
    };
    let pools = vec![
        pool(r("GET", "/pool/info", pool_info, 0)),
        {
            // read-only numbers for web pages (the website, MiningBoard): a page may read them
            let mut x = pool(r("GET", "/pool/stats", pool_stats, 0));
            x.cors = true;
            x
        },
        {
            // where Kessler@Home team 79 stands: read by wallets and web pages, so that none asks Kessler itself
            let mut x = pool(r("GET", "/pool/team", pool_team, 0));
            x.cors = true;
            x
        },
        {
            // how fast each worker of the team does science (read from the same public statistics)
            let mut x = pool(r("GET", "/pool/science", pool_science, 0));
            x.cors = true;
            x
        },
        pool(r("POST", "/pool/hello", pool_hello, l.body_small)),
        pool(r("POST", "/pool/report", pool_report, l.body_small)),
        pool(r("GET", "/pool/work", pool_work, 0)),
        pool(r("POST", "/pool/share", pool_share, l.body_small)),
    ];
    p2p.into_iter().chain(api).chain(loc).chain(pools).collect()
}
