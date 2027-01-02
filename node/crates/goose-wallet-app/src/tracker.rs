//! Sends on their way: where each one is, asked of the node by its id.
//!
//! A send is in one of three states ([`Status`]): on its way, in a block, or refused. The node answers
//! "where is this id?" in one call (`GET /api/tx`, or [`goose_node::net::node::Node::tx_status`] when the
//! node runs inside this wallet), so the answer does not depend on how long the wallet was away.
//!
//! - "Not found" never means "refused". A send is refused only when the node itself says so (see
//!   `Backend::resend`); until then it stays on its way and is offered again. A node that has not come as far as
//!   this wallet's last look (one that is syncing) refuses nothing: it may not have the money yet.
//! - A send that landed keeps its signed bytes until its block is [`DEEP`] blocks down (the most a node
//!   will reorganise), so a chain reorganisation that drops it puts it back on its way and it is offered
//!   again. A node that has not reached the send's block never undoes it.
//! - If the block was replaced while the wallet was closed, and the wallet looks only after [`DEEP`] blocks, the
//!   account's number tells: a number that is still free puts the send back on its way.
//! - A send's block that the chain has not reached after [`DEEP`] blocks' time, or that was before this chain
//!   began (a test network that started again), holds nothing back: see [`let_go_unreached`].
//! - A pool that has no such call (an older node) is looked at block by block over a short span: that
//!   can find a send, and decides nothing else.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use goose_node::net::jobs::Class;
use goose_node::net::node::{Node, TxStatus};
use goose_rules::params::Params;
use goose_wallet::node::{CallError, NodeClient};
use serde_json::Value;

use crate::store::{Item, RefusalCheck};

/// A send is "settled" when its block is this many blocks down, the most a node reorganises (07 §5): its
/// signed bytes are let go.
pub const DEEP: u64 = goose_rules::params::REORG_LIMIT;
/// A height above this is no real chain's: an answer not to trust.
pub const HEIGHT_BELIEVABLE: u64 = 1 << 48;
/// The most blocks an older pool is looked through, one request each, when a block comes.
pub const SCAN_MAX: u64 = 100;
/// An older pool is looked through this many times for one send; after that it stays on its way, unlooked.
pub const SCAN_TRIES: u32 = 3;
/// The most sends in a block that one look asks about (a node's request budget is 60 at once).
const IN_BLOCK_MAX: usize = 24;
/// Sends refused over their number are asked about again, this many at a look.
const RECHECK_PER_LOOK: usize = 16;
/// How long to keep asking before an exact unknown can close a refusal.
const RECHECK_BLOCKS: u64 = 120;

pub(crate) fn definitive_send_refusal(code: &str) -> bool {
    matches!(code, "E_TX_AMOUNT" | "E_TX_FEE" | "E_TX_ADDR" | "E_TX_KEY" | "E_TX_SIG")
}

/// What the activity list says of a send (`wallet.activity`, UI-CONTRACT.md), kept as a value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Status {
    /// "on its way"
    OnItsWay,
    /// "in block N"
    InBlock(u64),
    /// "refused (CODE)"
    Refused(String),
    /// Anything else a file may hold: kept as it is.
    Other(String),
}

impl Status {
    pub fn parse(s: &str) -> Status {
        if s == "on its way" {
            return Status::OnItsWay;
        }
        if let Some(n) = s.strip_prefix("in block ").and_then(|n| n.parse().ok()) {
            return Status::InBlock(n);
        }
        if let Some(c) = s.strip_prefix("refused (").and_then(|c| c.strip_suffix(')')) {
            return Status::Refused(c.to_string());
        }
        Status::Other(s.to_string())
    }

    pub fn text(&self) -> String {
        match self {
            Status::OnItsWay => "on its way".into(),
            Status::InBlock(n) => format!("in block {n}"),
            Status::Refused(c) => format!("refused ({c})"),
            Status::Other(s) => s.clone(),
        }
    }

    /// A refusal that can be corrected when the original send is found in a block.
    pub fn refused_over_number(&self) -> bool {
        matches!(self, Status::Refused(code) if !definitive_send_refusal(code))
    }

    pub fn is_pending(&self) -> bool {
        *self == Status::OnItsWay
    }
}

/// What the node said of one id.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    /// In this block of its best chain; `confirmations` counts that block.
    Mined { height: u64, confirmations: u64 },
    /// On its waiting list.
    Waiting,
    /// In no block and not waiting there.
    Unknown,
}

/// Why there is no answer.
#[derive(Debug)]
pub enum Fail {
    /// The node has no such call (an older pool).
    NoCall,
    Offline,
    /// Its answer cannot be trusted: ask again.
    Down(String),
}

/// What a look at the node came back with.
#[derive(Default, Debug)]
pub struct Looked {
    pub answers: HashMap<String, Answer>,
    attempted: Vec<String>,
    skipped: Vec<String>,
    /// Every id was answered: nothing is left undecided.
    pub complete: bool,
    /// The answers come from the node's own lookup, so "unknown" is the node's word. False when only
    /// the older pool's blocks were looked through: then "unknown" says nothing.
    pub exact: bool,
    /// The node's tip height as the look began.
    pub tip: u64,
    /// Sends that an older pool was looked through for (and not found, unless they are in `answers`).
    pub scanned: Vec<String>,
}

/// What the node is asked through: the node inside this wallet, or the pool's over the wire.
pub struct Eyes<'a> {
    pub client: &'a NodeClient,
    pub local: Option<&'a Arc<Node>>,
    pub p: &'a Params,
}

/// A height the wallet will act on.
pub fn believable(h: u64) -> bool {
    h <= HEIGHT_BELIEVABLE
}

/// A send's id as its 32 bytes: 64 hex characters.
fn id_bytes(id: &str) -> Option<[u8; 32]> {
    goose_rules::codec::from_hex(id).ok()?.try_into().ok()
}

fn num(o: &serde_json::Map<String, Value>, k: &str) -> Option<u64> {
    o.get(k)
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty() && s.len() <= 20 && s.bytes().all(|c| c.is_ascii_digit()))
        .and_then(|s| s.parse().ok())
}

impl Eyes<'_> {
    /// The block at this height of the best chain. None also when it could not be read.
    pub fn block_at(&self, height: u64) -> Option<Vec<u8>> {
        match self.local {
            Some(n) => n
                .run(Class::Reads, move |c| match c.id_at(height)? {
                    Some(id) => c.block(&id),
                    None => Ok(None),
                })
                .ok()?,
            None => self.client.block_at(height).ok()?,
        }
    }

    /// Where one id is, by the node's own lookup.
    pub fn ask(&self, id: &str, tip: u64) -> Result<Answer, Fail> {
        let Some(raw) = id_bytes(id) else {
            return Err(Fail::Down("not an id".into()));
        };
        let a = match self.local {
            Some(n) => match n.tx_status(raw).map_err(|e| Fail::Down(e.detail))? {
                TxStatus::Mined {
                    height, confirmations, ..
                } => Answer::Mined { height, confirmations },
                TxStatus::Waiting => Answer::Waiting,
                TxStatus::Unknown => Answer::Unknown,
            },
            None => {
                let o = self
                    .client
                    .call_with_status("GET", &format!("/api/tx?id={id}"), None)
                    .map_err(|error| match error {
                        CallError::NoAnswer(_) => Fail::Offline,
                        CallError::Refused { status, ref code }
                            if matches!((status, code.as_str()), (404, "not_found") | (400, "bad_request")) => Fail::NoCall,
                        _ => Fail::Down(error.to_string()),
                    })?;
                if o.get("id").is_some_and(|echo| !echo.as_str().is_some_and(|echo| echo.eq_ignore_ascii_case(id))) {
                    return Err(Fail::Down("the node's answer does not identify this transaction".into()));
                }
                if o.get("ok").is_some_and(|ok| ok != &Value::Bool(true)) {
                    return Err(Fail::Down("the node's answer is not believable".into()));
                }
                if o.get("block").is_some_and(|block| !block.as_str().is_some_and(|id| id_bytes(id).is_some())) {
                    return Err(Fail::Down("the node's answer has an invalid block ID".into()));
                }
                match o.get("status").and_then(Value::as_str) {
                    Some("mined") => match (num(&o, "height"), num(&o, "confirmations")) {
                        (Some(height), Some(confirmations)) => Answer::Mined { height, confirmations },
                        _ => return Err(Fail::Down("the node's answer has no height".into())),
                    },
                    Some(status @ ("waiting" | "unknown")) if !["height", "confirmations", "block"].iter().any(|k| o.contains_key(*k)) => {
                        if status == "waiting" { Answer::Waiting } else { Answer::Unknown }
                    }
                    _ => return Err(Fail::Down("the node's transaction answer is incomplete".into())),
                }
            }
        };
        match a {
            // a block above the tip, or at a height no chain has, is not an answer to act on
            Answer::Mined { height, confirmations } => {
                let claimed_tip = confirmations.checked_sub(1).and_then(|n| height.checked_add(n));
                let valid = height > self.p.genesis_height && claimed_tip.is_some_and(|claimed| {
                    believable(claimed) && (claimed == tip || claimed > tip && self.client.status().ok()
                        .and_then(|latest| num(&latest, "height"))
                        .is_some_and(|current| claimed == current))
                });
                if valid { Ok(a) } else { Err(Fail::Down("the node's answer is not believable".into())) }
            }
            a => Ok(a),
        }
    }

    /// Where each of these sends is: `(id, time it was made)`. One lookup each; a pool that has no such
    /// call is looked through block by block instead (for the sends `scan_ok` allows), which can only
    /// find sends.
    pub fn look(&self, sends: &[(String, u64)], tip: u64, scan_ok: &dyn Fn(&str) -> bool, offer_tips: &HashMap<String, u64>) -> Looked {
        let mut out = Looked {
            answers: HashMap::new(),
            attempted: vec![],
            skipped: vec![],
            complete: true,
            exact: true,
            tip,
            scanned: vec![],
        };
        let mut missing_route = 0;
        for (index, (id, _)) in sends.iter().enumerate() {
            // a stored send whose id is not an id (a damaged file) is never asked about, and keeps no other
            // send from being asked about
            if id_bytes(id).is_none() {
                continue;
            }
            out.attempted.push(id.clone());
            match self.ask(id, tip) {
                Ok(Answer::Mined { height, .. }) if offer_tips.get(id).is_some_and(|&floor| height < floor) => {
                    out.complete = false;
                }
                Ok(a) => {
                    out.answers.insert(id.clone(), a);
                }
                Err(Fail::NoCall) => {
                    missing_route += 1;
                    out.complete = false;
                }
                Err(Fail::Offline) => {
                    out.complete = false;
                    out.skipped.extend(sends[index + 1..].iter().map(|(id, _)| id.clone()));
                    return out;
                }
                Err(Fail::Down(_)) => out.complete = false,
            }
        }
        if missing_route != 0 && missing_route == out.attempted.len() {
            let some: Vec<_> = sends.iter().filter(|s| scan_ok(&s.0)).cloned().collect();
            let mut scanned = self.scan(&some, tip);
            let found = scanned.answers.len();
            scanned.answers.retain(|id, answer| {
                !matches!(answer, Answer::Mined { height, .. } if offer_tips.get(id).is_some_and(|floor| *height < *floor))
            });
            scanned.complete &= scanned.answers.len() == found;
            scanned.attempted = out.attempted;
            return scanned;
        }
        out
    }

    /// The older pool: its last blocks, one request each, for the ids of these sends.
    fn scan(&self, sends: &[(String, u64)], tip: u64) -> Looked {
        let mut out = Looked {
            answers: HashMap::new(),
            attempted: vec![],
            skipped: vec![],
            complete: true,
            exact: false,
            tip,
            scanned: sends.iter().map(|s| s.0.clone()).collect(),
        };
        if sends.is_empty() {
            return out;
        }
        let oldest = sends.iter().map(|s| s.1).min().unwrap_or(0);
        let span = (crate::backend::now().saturating_sub(oldest) / 10)
            .saturating_add(10)
            .min(SCAN_MAX);
        let mut left: Vec<&str> = sends.iter().map(|s| s.0.as_str()).collect();
        for back in 0..=span {
            if left.is_empty() {
                break;
            }
            // the first block holds no sends, and a node answers it as a header with no body to read
            let Some(h) = tip.checked_sub(back).filter(|h| *h > self.p.genesis_height) else {
                break;
            };
            match self.client.block_at(h) {
                Err(_) => {
                    out.complete = false;
                    break;
                }
                Ok(None) => {}
                Ok(Some(bytes)) => {
                    if let Ok((_, body)) = crate::explorer::read(self.p, &bytes, Some(h)) {
                        for t in &body.txs {
                            let id = goose_rules::codec::to_hex(&t.txid(self.p));
                            if let Some(k) = left.iter().position(|x| *x == id) {
                                left.swap_remove(k);
                                let confirmations = tip.saturating_sub(h).saturating_add(1);
                                out.answers.insert(
                                    id,
                                    Answer::Mined {
                                        height: h,
                                        confirmations,
                                    },
                                );
                            }
                        }
                    } else {
                        // nothing more is asked of a pool that gives a block that does not check out. The look
                        // counts as done until the next block, so that received lines are still written, and
                        // it spends none of the send's tries
                        out.scanned.clear();
                        break;
                    }
                }
            }
        }
        out
    }
}

/// The sends to look for, as `(id, time)`: the ones on their way, and the ones in a block that is not yet
/// [`DEEP`] (their signed bytes are still kept) when a look at them is due ([`Schedule::in_block`]).
pub fn watched(items: &[Item], sched: &Schedule, tip: u64) -> Vec<(String, u64)> {
    let mut v: Vec<(String, u64)> = items
        .iter()
        .filter(|x| x.kind == "sent" && x.status.is_pending())
        .filter_map(|x| Some((x.id.clone()?, x.time)))
        .collect();
    v.extend(sched.in_block(items, tip));
    v
}

/// How many blocks deep a block at `at` is under a tip at `tip` (1 for the tip itself), from the heights, not
/// from what a node says about confirmations.
fn depth(tip: u64, at: u64) -> u64 {
    tip.saturating_sub(at).saturating_add(1)
}

/// The highest block of this wallet's own sends (their numbers are the node's word, kept by this wallet): a node
/// below it has not reached the place a send would be. Nothing else in the activity counts (a line for money
/// that came in carries a height too, but it is only the tip the wallet saw then).
pub fn own_send_floor(items: &[Item]) -> u64 {
    items
        .iter()
        .filter(|x| x.kind == "sent")
        .filter_map(|x| x.height)
        .filter(|h| believable(*h))
        .max()
        .unwrap_or(0)
}

/// Lets go of the blocks of this wallet's sends that the chain it now talks to cannot have: a block above the
/// node's tip `tip`, for a send made before this chain began (`genesis_time`: a test network that started
/// again, in the same folder), or [`DEEP`] blocks' time (`block_time` each) before the tip's time (`tip_time`).
/// A node that is syncing has an older tip time, so it is still waited for. The send keeps its line ("in block
/// N"), and its height and signed bytes go: it is no longer asked about, and it no longer makes the wallet wait
/// for a node to reach it. True when something changed.
pub fn let_go_unreached(
    items: &mut [Item],
    tip: u64,
    tip_time: Option<u64>,
    genesis_time: u64,
    block_time: u64,
) -> bool {
    let mut changed = false;
    for x in items.iter_mut().filter(|x| x.kind == "sent") {
        let at = match x.status {
            Status::InBlock(at) if x.raw.is_some() => Some(at),
            _ => None,
        };
        let Some(high) = x.height.max(at) else { continue };
        let gone = x.time < genesis_time
            || tip_time.is_some_and(|t| t >= x.time.saturating_add(DEEP.saturating_mul(block_time)));
        if high > tip && gone {
            x.height = None;
            if matches!(x.status, Status::InBlock(_)) {
                x.raw = None;
            }
            changed = true;
        }
    }
    changed
}

/// What a look changed.
#[derive(Default, Debug)]
pub struct Moves {
    /// Sends that are now in a block: (id, height).
    pub landed: Vec<(String, u64)>,
    /// Sends that were in a block and are on their way again (the block left the best chain).
    pub undone: Vec<String>,
    /// The base units the account's balance lost to sends that landed in this look, less those that left a
    /// block: what the balance change explains.
    pub out: i128,
    /// Net account numbers explained by the costs in out.
    pub numbers: i128,
    /// A send is in a block by the node's word but the account read just before does not show it yet:
    /// it is taken up at the next look.
    pub deferred: bool,
    /// The node says a send is in no block that this wallet saw it in, and yet the node is behind that block:
    /// what it says about the balance cannot be trusted this time either.
    pub conflict: bool,
    /// Something in the activity changed: it is saved.
    pub changed: bool,
}

/// Puts what the look found into the activity. `acc_nonce` is the account's number as read just before
/// the look: a send counts as landed only once the account shows its number used, so that the balance
/// and the list agree.
pub fn apply(items: &mut [Item], looked: &Looked, acc_nonce: u64) -> Moves {
    let mut m = Moves::default();
    for x in items.iter_mut().filter(|x| x.kind == "sent") {
        let Some(a) = x.id.as_ref().and_then(|id| looked.answers.get(id)).copied() else {
            continue;
        };
        let cost = x.amount as i128 + x.fee as i128;
        let before = (x.status.clone(), x.height, x.raw.is_some());
        match (x.status.clone(), a) {
            (Status::OnItsWay, Answer::Mined { height, .. }) => {
                if !x.nonce.is_some_and(|n| n < acc_nonce) {
                    m.deferred = true;
                    continue;
                }
                x.status = Status::InBlock(height);
                x.height = Some(height);
                if depth(looked.tip, height) >= DEEP {
                    x.raw = None;
                }
                // a send whose cost an earlier tick already took into the balance it measures from (the
                // account's number passed it and nothing found it then) adds nothing again
                if !x.absorbed {
                    m.out += cost;
                    m.numbers += 1;
                }
                x.absorbed = false;
                m.landed.push((x.id.clone().unwrap_or_default(), height));
            }
            (Status::InBlock(_), Answer::Mined { height, .. }) => {
                // a reorganisation can put it in another block
                x.status = Status::InBlock(height);
                x.height = Some(height);
                if depth(looked.tip, height) >= DEEP {
                    x.raw = None;
                }
            }
            (Status::InBlock(at), Answer::Waiting | Answer::Unknown)
                if looked.exact
                    && looked.tip >= at
                    && (depth(looked.tip, at) < DEEP || x.raw.is_some() && x.nonce.is_some_and(|n| n >= acc_nonce)) =>
            {
                // its block left the best chain: the node has reached the block's height and does not have
                // it. It is on its way again, and offered again; if the number was taken by another send,
                // the offer is refused by the node and the send is marked so (Backend::resend). A node that
                // has not reached the block undoes nothing. At a depth of DEEP or more the node's word is not
                // enough: the account must also not have used the send's number (the block was replaced soon
                // after it came, and the wallet was closed until now), and the bytes must still be there.
                x.status = Status::OnItsWay;
                x.height = None;
                m.out -= cost;
                m.numbers -= 1;
                m.undone.push(x.id.clone().unwrap_or_default());
            }
            (Status::InBlock(at), Answer::Waiting | Answer::Unknown) if depth(looked.tip, at) >= DEEP => {
                // the account has used the number and no chain is replaced this far down, or the send's bytes or
                // its number are gone and it cannot be offered again, or the answer is not the node's own lookup
                // and proves nothing: the send stays in its block, and its bytes are let go
                x.raw = None;
            }
            (Status::InBlock(_), Answer::Waiting | Answer::Unknown) if looked.exact => m.conflict = true,
            (Status::Refused(_), Answer::Mined { height, .. }) if x.status.refused_over_number() => {
                // a send called refused (over its number, or for lack of funds) that the node has in a block:
                // it landed after all
                // (an earlier version did not look far enough back, or the node was behind). Its cost counts
                // as for any send that lands, unless the balance this is measured from already has it.
                if !x.nonce.is_some_and(|n| n < acc_nonce) {
                    m.deferred = true;
                    continue;
                }
                x.status = Status::InBlock(height);
                x.height = Some(height);
                x.refusal_check = None;
                if !x.absorbed {
                    m.out += cost;
                    m.numbers += 1;
                }
                x.absorbed = false;
                m.landed.push((x.id.clone().unwrap_or_default(), height));
            }
            _ => {}
        }
        m.changed |= before != (x.status.clone(), x.height, x.raw.is_some());
    }
    m
}

/// What a look is keyed by: it is due again when any of these changes (a new block, a block of another
/// chain at the same height, or the account's number moving).
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Key {
    pub height: u64,
    pub tip: Option<String>,
    pub nonce: u64,
}

/// When the next look is due, and what the looks have learned so far.
#[derive(Default)]
pub struct Schedule {
    done_at: Option<Key>,
    scans: HashMap<String, u32>,
    /// Asked in a complete look since the account number last changed.
    covered: HashSet<String>,
    /// Lookups cut off by a lost connection, in their original order.
    skipped: Vec<String>,
    /// The tip height, tip id and account number the last tick saw.
    seen: Option<(u64, Option<String>, u64)>,
    /// The highest tip this run has seen.
    high: u64,
    /// The chain may have changed under the sends in a block (a tip that is lower than the last or more than
    /// one higher, another block at the same height, or an account number that went down): all of them are
    /// asked about, a few at a look.
    reorg: bool,
    checked: HashSet<String>,
}

fn next_recheck_position(items: &[Item]) -> u64 {
    items.iter()
        .filter_map(|item| item.refusal_check.map(|check| check.position))
        .max()
        .unwrap_or(0)
        .saturating_add(1)
}

/// After `apply`, rotate attempted refusals. Only a direct negative answer can end the watch.
pub fn rechecked(items: &mut [Item], looked: &Looked) -> bool {
    let attempted: HashSet<&str> = looked.attempted.iter().chain(&looked.scanned).map(String::as_str).collect();
    if attempted.is_empty() {
        return false;
    }
    let position = next_recheck_position(items);
    let mut changed = false;
    for item in items {
        let (Some(id), Some(check)) = (&item.id, &mut item.refusal_check) else { continue };
        if attempted.contains(id.as_str()) {
            if looked.exact && looked.tip >= check.until && matches!(looked.answers.get(id), Some(Answer::Unknown)) {
                check.closed = true;
            }
            check.position = position;
            changed = true;
        }
    }
    changed
}

impl Schedule {
    pub fn due(&self, k: &Key) -> bool {
        self.done_at.as_ref() != Some(k)
    }

    /// Every tick: whether the tip or the account moved in a way that a new block on the same chain does not.
    /// The same tip again (most ticks: the wallet ticks every few seconds, a block comes about every 30) is
    /// no sign; another block at the same height (`tip`, the tip's id) is.
    pub fn note(&mut self, height: u64, tip: Option<&str>, nonce: u64) {
        if self.seen.as_ref().is_some_and(|(_, _, n)| *n != nonce) {
            self.covered.clear();
        }
        let signal = match &self.seen {
            None => true,
            Some((h, t, n)) => {
                height < *h || height > h.saturating_add(1) || (height == *h && t.as_deref() != tip) || nonce < *n
            }
        };
        if signal {
            self.reorg = true;
            self.checked.clear();
        }
        self.seen = Some((height, tip.map(str::to_string), nonce));
        self.high = self.high.max(height);
    }

    /// The sends in a block (their signed bytes kept) to ask about now: all of them after a sign of a
    /// reorganisation (a few at a look, the shallowest first), otherwise a send only when its block is
    /// 1, 2, 4, 8 ... blocks down, so a busy wallet's looks stay small.
    pub fn in_block(&self, items: &[Item], tip: u64) -> Vec<(String, u64)> {
        // shallow sends first (a reorganisation reaches them), the deep ones that are only to let go of their
        // bytes after: they never keep the others from being asked about
        let mut v: Vec<(bool, u64, String, u64)> = items
            .iter()
            .filter(|x| x.kind == "sent" && matches!(x.status, Status::InBlock(_)) && x.raw.is_some())
            .filter_map(|x| {
                let (Status::InBlock(at), Some(id)) = (&x.status, &x.id) else {
                    return None;
                };
                let depth = depth(tip, *at);
                // a send whose block is deep enough is asked about once more, so that its signed bytes are let go
                let deep = depth >= DEEP;
                let due = deep || (self.reorg && !self.checked.contains(id)) || depth.is_power_of_two();
                due.then(|| (deep, depth, id.clone(), x.time))
            })
            .collect();
        v.sort();
        v.into_iter().take(IN_BLOCK_MAX).map(|(_, _, id, t)| (id, t)).collect()
    }

    pub fn after_look(&mut self, looked: &Looked) {
        self.skipped.clone_from(&looked.skipped);
        if looked.complete {
            self.covered.extend(looked.attempted.iter().cloned());
        }
    }

    pub fn skipped_first(&self, asks: &mut [(String, u64)]) {
        if !self.skipped.is_empty() {
            asks.sort_by_key(|(id, _)| self.skipped.iter().position(|s| s == id).unwrap_or(usize::MAX));
        }
    }

    /// Keep the baseline until every refusal for a newly used number has had a whole look.
    pub fn owes_look(&self, items: &[Item], base: Option<u64>, acc_nonce: u64) -> bool {
        let Some(base) = base.filter(|&n| n < acc_nonce) else { return false };
        items.iter().any(|item| {
            item.kind == "sent" && item.status.refused_over_number()
                && item.nonce.is_some_and(|n| base <= n && n < acc_nonce)
                && item.refusal_check.is_some_and(|check| !check.closed)
                && item.id.as_ref().is_some_and(|id| id_bytes(id).is_some() && !self.covered.contains(id))
        })
    }

    /// After a whole look: these sends in a block were asked about.
    pub fn looked_in_block(&mut self, items: &[Item], tip: u64, asked: &[(String, u64)]) {
        if !self.reorg {
            return;
        }
        self.checked.extend(asked.iter().map(|a| a.0.clone()));
        if self.in_block(items, tip).iter().all(|a| self.checked.contains(&a.0)) {
            self.reorg = false;
            self.checked.clear();
        }
    }

    /// `decided`: nothing was left undecided, so the next look waits for a change of key.
    pub fn done(&mut self, k: Key, decided: bool) {
        self.done_at = decided.then_some(k);
    }

    /// An older pool is not looked through for a send that it has not shown after [`SCAN_TRIES`] looks.
    pub fn scan_ok(&self, id: &str) -> bool {
        self.scans.get(id).copied().unwrap_or(0) < SCAN_TRIES
    }

    /// After a look: the sends an older pool was looked through for and that it did not show.
    pub fn scanned(&mut self, looked: &Looked) {
        for id in looked.scanned.iter().filter(|i| !looked.answers.contains_key(*i)) {
            *self.scans.entry(id.clone()).or_insert(0) += 1;
        }
    }

    /// New provisional refusals join the back of the Activity lookup queue. Their window is kept
    /// even after it expires. A node still syncing starts no window.
    pub fn recheck(&self, items: &mut [Item], tip: Option<u64>, floor: u64) -> (Vec<(String, u64)>, bool) {
        let Some(tip) = tip.filter(|t| *t >= floor) else {
            return (Vec::new(), false);
        };
        let until = self.high.max(tip).saturating_add(RECHECK_BLOCKS);
        let position = next_recheck_position(items);
        let mut changed = false;
        let mut v: Vec<_> = items
            .iter_mut()
            .filter(|x| x.kind == "sent" && x.nonce.is_some() && x.status.refused_over_number())
            .filter_map(|x| {
                let id = x.id.as_ref().filter(|id| id_bytes(id).is_some())?;
                let check = x.refusal_check.get_or_insert_with(|| {
                    changed = true;
                    RefusalCheck { until, position, closed: false }
                });
                (!check.closed).then(|| (check.position, x.time, id.clone()))
            })
            .collect();
        v.sort_unstable();
        let asks = v.into_iter().take(RECHECK_PER_LOOK).map(|(_, time, id)| (id, time)).collect();
        (asks, changed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(status: Status, nonce: u64, raw: bool) -> Item {
        Item {
            kind: "sent".into(),
            amount: 100,
            fee: 1,
            other: None,
            id: Some("aa".repeat(32)),
            nonce: Some(nonce),
            height: None,
            time: 0,
            status,
            refusal_check: None,
            offer_tip: None,
            raw: raw.then(|| "00".into()),
            absorbed: false,
            send_intents: vec![],
            faucet_invoice: None,
            faucet_invoice_expires_at: None,
            faucet_sender: None,
        }
    }

    fn looked(a: Answer, exact: bool) -> Looked {
        looked_at(a, exact, 100)
    }

    fn looked_at(a: Answer, exact: bool, tip: u64) -> Looked {
        Looked {
            answers: [("aa".repeat(32), a)].into(),
            attempted: vec![],
            skipped: vec![],
            complete: true,
            exact,
            tip,
            scanned: vec![],
        }
    }

    #[test]
    fn status_text_round_trips() {
        for s in ["on its way", "in block 17", "refused (E_TX_FUNDS)", "something else"] {
            assert_eq!(Status::parse(s).text(), s);
        }
        assert_eq!(Status::parse("in block 17"), Status::InBlock(17));
        assert_eq!(Status::parse("in block x"), Status::Other("in block x".into()));
    }

    #[test]
    fn a_send_in_a_block_waits_for_the_account_to_show_it() {
        let mut v = vec![item(Status::OnItsWay, 3, true)];
        let m = apply(
            &mut v,
            &looked(
                Answer::Mined {
                    height: 9,
                    confirmations: 1,
                },
                true,
            ),
            3,
        );
        assert!(m.deferred && m.landed.is_empty() && v[0].status == Status::OnItsWay);
        let m = apply(
            &mut v,
            &looked(
                Answer::Mined {
                    height: 9,
                    confirmations: 1,
                },
                true,
            ),
            4,
        );
        assert_eq!((m.landed.len(), m.out), (1, 101));
        assert_eq!(v[0].status, Status::InBlock(9));
        assert!(v[0].raw.is_some(), "kept until the block is deep");
    }

    #[test]
    fn a_deep_send_lets_go_of_its_bytes_and_is_no_longer_watched() {
        let mut v = vec![item(Status::InBlock(9), 3, true)];
        assert_eq!(watched(&v, &Schedule::default(), 9).len(), 1);
        // a block one short of deep keeps the bytes (the depth comes from the heights, not from what the
        // node says about confirmations)
        let mined = Answer::Mined {
            height: 9,
            confirmations: DEEP * 2,
        };
        apply(&mut v, &looked_at(mined, true, 9 + DEEP - 2), 4);
        assert!(v[0].raw.is_some());
        apply(&mut v, &looked_at(mined, true, 9 + DEEP - 1), 4);
        assert!(v[0].raw.is_none());
        assert!(watched(&v, &Schedule::default(), 9).is_empty());
    }

    #[test]
    fn a_deep_send_whose_number_is_used_is_never_undone_by_a_node_that_does_not_have_it() {
        for a in [Answer::Unknown, Answer::Waiting] {
            // an older pool's "not found" proves nothing, whatever the account's number says
            for (exact, acc_nonce) in [(true, 4), (false, 4), (false, 3)] {
                let mut v = vec![item(Status::InBlock(9), 3, true)];
                let m = apply(&mut v, &looked_at(a, exact, 9 + DEEP), acc_nonce);
                assert!(m.undone.is_empty() && !m.conflict && m.out == 0);
                assert_eq!(v[0].status, Status::InBlock(9));
                assert!(v[0].raw.is_none(), "only its bytes are let go");
                assert!(m.changed, "and that is saved");
                // and it is not offered again
                assert!(watched(&v, &Schedule::default(), 9 + DEEP).is_empty());
            }
        }
        // one that is not deep is still undone by a node that has reached its block
        let mut v = vec![item(Status::InBlock(9), 3, true)];
        let m = apply(&mut v, &looked_at(Answer::Unknown, true, 9 + DEEP - 2), 3);
        assert_eq!(m.undone.len(), 1);
    }

    #[test]
    fn a_deep_send_whose_number_is_still_free_is_on_its_way_again() {
        // its block was replaced while the wallet was closed, and the wallet was opened long after
        for a in [Answer::Unknown, Answer::Waiting] {
            let mut v = vec![item(Status::InBlock(9), 3, true)];
            let m = apply(&mut v, &looked_at(a, true, 9 + DEEP + 50), 3);
            assert_eq!((m.undone.len(), m.out, m.changed), (1, -101, true), "{a:?}");
            assert_eq!((&v[0].status, v[0].height), (&Status::OnItsWay, None));
            assert!(v[0].raw.is_some(), "so that it can be offered again");
            // without its bytes it could never be offered again, and would hold up the sends after it
            let mut v = vec![item(Status::InBlock(9), 3, false)];
            let m = apply(&mut v, &looked_at(a, true, 9 + DEEP + 50), 3);
            assert!(m.undone.is_empty() && m.out == 0 && !m.changed);
            assert_eq!(v[0].status, Status::InBlock(9));
        }
    }

    #[test]
    fn deep_sends_do_not_keep_the_shallow_ones_from_being_asked_about() {
        let mut v: Vec<Item> = (0..IN_BLOCK_MAX + 5)
            .map(|k| {
                let mut x = item(Status::InBlock(10 + k as u64), 3, true);
                x.id = Some(format!("{k:064x}"));
                x
            })
            .collect();
        // one shallow send (its block is the tip)
        let tip = 10 + DEEP + 100;
        v.push(item(Status::InBlock(tip), 3, true));
        let asked = Schedule::default().in_block(&v, tip);
        assert_eq!(asked.len(), IN_BLOCK_MAX);
        assert_eq!(asked[0].0, "aa".repeat(32), "the shallow one first");
    }

    #[test]
    fn a_block_that_left_the_best_chain_puts_the_send_back_on_its_way() {
        let mut v = vec![item(Status::InBlock(9), 3, true)];
        let m = apply(&mut v, &looked(Answer::Unknown, true), 3);
        assert_eq!((m.undone.len(), m.out), (1, -101));
        assert_eq!(v[0].status, Status::OnItsWay);
        assert!(v[0].raw.is_some(), "so that it can be offered again");
    }

    #[test]
    fn a_look_through_an_older_pool_never_undoes_a_send() {
        let mut v = vec![item(Status::InBlock(9), 3, true)];
        let m = apply(&mut v, &looked(Answer::Unknown, false), 4);
        assert!(m.undone.is_empty());
        assert_eq!(v[0].status, Status::InBlock(9));
    }

    #[test]
    fn not_found_is_never_refused() {
        let mut v = vec![item(Status::OnItsWay, 3, true)];
        for exact in [true, false] {
            apply(&mut v, &looked(Answer::Unknown, exact), 9);
            assert_eq!(v[0].status, Status::OnItsWay);
        }
    }

    #[test]
    fn the_schedule_looks_once_for_each_change_and_again_after_a_miss() {
        let k = |height, tip: &str, nonce| Key {
            height,
            tip: Some(tip.into()),
            nonce,
        };
        let mut s = Schedule::default();
        assert!(s.due(&k(5, "a", 0)));
        s.done(k(5, "a", 0), true);
        assert!(!s.due(&k(5, "a", 0)));
        assert!(s.due(&k(6, "a", 0)), "a new block");
        assert!(s.due(&k(5, "b", 0)), "another chain's block at the same height");
        assert!(s.due(&k(5, "a", 1)), "the account's number moved");
        s.done(k(6, "a", 0), false);
        assert!(s.due(&k(6, "a", 0)));
    }

    #[test]
    fn a_node_that_is_behind_undoes_nothing_and_one_that_is_not_frees_a_send_whose_number_went_elsewhere() {
        // the node's tip (100) is below the send's block
        let mut v = vec![item(Status::InBlock(150), 3, true)];
        let m = apply(&mut v, &looked(Answer::Unknown, true), 3);
        assert!(m.undone.is_empty() && m.conflict);
        assert_eq!(v[0].status, Status::InBlock(150));
        // the node has reached the block and its account says the number is used: another send holds it
        let mut v = vec![item(Status::InBlock(90), 3, true)];
        let m = apply(&mut v, &looked(Answer::Unknown, true), 4);
        assert_eq!((m.undone.len(), m.conflict), (1, false));
        assert_eq!(v[0].status, Status::OnItsWay);
    }

    #[test]
    fn a_send_an_earlier_version_called_refused_is_found_in_its_block() {
        let mut v = vec![item(Status::Refused("nonce_used_elsewhere".into()), 3, false)];
        assert_eq!(Schedule::default().recheck(&mut v, Some(100), 0).0.len(), 1);
        v[0].absorbed = true;
        let m = apply(
            &mut v,
            &looked(
                Answer::Mined {
                    height: 9,
                    confirmations: 1,
                },
                true,
            ),
            4,
        );
        assert_eq!(v[0].status, Status::InBlock(9));
        assert_eq!((m.out, m.landed.len()), (0, 1), "the balance changed long ago");
        // another refusal is left alone
        let mut v = vec![item(Status::Refused("E_TX_AMOUNT".into()), 3, false)];
        assert!(Schedule::default().recheck(&mut v, Some(100), 0).0.is_empty());
        apply(
            &mut v,
            &looked(
                Answer::Mined {
                    height: 9,
                    confirmations: 1,
                },
                true,
            ),
            4,
        );
        assert_eq!(v[0].status, Status::Refused("E_TX_AMOUNT".into()));
    }

    #[test]
    fn a_send_refused_for_lack_of_funds_that_lands_later_is_shown_so_and_counted_once() {
        let mined = Answer::Mined {
            height: 9,
            confirmations: 1,
        };
        let mut v = vec![item(Status::Refused("E_TX_FUNDS".into()), 3, false)];
        assert_eq!(Schedule::default().recheck(&mut v, Some(100), 0).0.len(), 1, "it is asked about again");
        let m = apply(&mut v, &looked(mined, true), 4);
        assert_eq!((m.out, m.landed.len()), (101, 1));
        assert_eq!(v[0].status, Status::InBlock(9));
        // looked at again, it is not counted twice
        let m = apply(&mut v, &looked(mined, true), 4);
        assert_eq!((m.out, m.landed.len()), (0, 0));
    }

    #[test]
    fn an_older_pool_is_looked_through_a_few_times_for_a_send() {
        let mut s = Schedule::default();
        let l = Looked {
            scanned: vec!["x".into()],
            ..Default::default()
        };
        for _ in 0..SCAN_TRIES {
            assert!(s.scan_ok("x"));
            s.scanned(&l);
        }
        assert!(!s.scan_ok("x") && s.scan_ok("y"));
    }

    #[test]
    fn a_send_in_a_deep_block_is_asked_about_once_more_to_let_go_of_its_bytes() {
        let v = vec![item(Status::InBlock(9), 3, true)];
        let s = Schedule::default();
        // not at a depth of 1, 2, 4, 8 ... and no sign of a reorganisation: not asked
        assert!(s.in_block(&v, 9 + 5).is_empty());
        assert_eq!(s.in_block(&v, 9 + DEEP + 5).len(), 1);
    }

    fn close_after_deadline(s: &Schedule, items: &mut [Item], tip: u64, floor: u64) {
        let (asks, _) = s.recheck(items, Some(tip), floor);
        assert_eq!(asks.len(), 1);
        assert!(rechecked(items, &Looked {
            attempted: vec![asks[0].0.clone()],
            ..looked_at(Answer::Unknown, true, tip)
        }));
        assert!(s.recheck(items, Some(tip), floor).0.is_empty());
    }

    #[test]
    fn a_send_refused_over_its_number_is_asked_about_for_a_while() {
        let mut v = vec![item(Status::Refused("E_TX_NONCE".into()), 3, false)];
        let s = Schedule::default();
        assert_eq!(s.recheck(&mut v, Some(100), 0).0.len(), 1);
        assert_eq!(s.recheck(&mut v, Some(100 + RECHECK_BLOCKS), 0).0.len(), 1);
        close_after_deadline(&s, &mut v, 100 + RECHECK_BLOCKS + 1, 0);
        assert_eq!(Schedule::default().recheck(&mut v, Some(300), 0), (vec![], false));
    }

    #[test]
    fn a_refusal_loaded_after_its_window_gets_one_last_check() {
        let mut v = vec![item(Status::Refused("E_TX_FUNDS".into()), 3, false)];
        v[0].refusal_check = Some(RefusalCheck { until: 320, position: 1, closed: false });
        let s = Schedule::default();
        let (asks, _) = s.recheck(&mut v, Some(400), 0);
        assert_eq!(asks.len(), 1);
        assert!(rechecked(&mut v, &Looked {
            attempted: vec![asks[0].0.clone()],
            ..looked_at(Answer::Unknown, true, 400)
        }));
        let check = v[0].refusal_check.unwrap();
        assert!(check.closed);
        assert_eq!(s.recheck(&mut v, Some(401), 0), (vec![], false));

        let dir = std::env::temp_dir().join(format!("goose-closed-refusal-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut activity = crate::store::Activity::default();
        activity.items = v;
        activity.save(&dir).unwrap();
        let mut reopened = crate::store::Activity::load(&dir);
        assert_eq!(reopened.items.len(), 1);
        assert_eq!(Schedule::default().recheck(&mut reopened.items, Some(402), 0), (vec![], false));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn an_activity_record_can_be_rechecked() {
        for status in ["refused ()", "refused (?)", "refused (busy)", "refused (E_TX_BUSY)"] {
            let mut v = vec![item(Status::parse(status), 3, true)];
            let s = Schedule::default();
            assert!(watched(&v, &s, 100).is_empty());
            assert_eq!(s.recheck(&mut v, Some(100), 0).0.len(), 1, "{status}");
            close_after_deadline(&s, &mut v, 100 + RECHECK_BLOCKS + 1, 0);
            let answer = Answer::Mined { height: 101, confirmations: 1 };
            assert_eq!(apply(&mut v, &looked(answer, true), 4).landed.len(), 1);
            assert_eq!(v[0].status, Status::InBlock(101));
            assert!(v[0].refusal_check.is_none());
        }
    }

    #[test]
    fn receipt_lookup_order_tracks_completed_attempts() {
        let mut items: Vec<_> = (1..=17)
            .rev()
            .map(|time| {
                let mut receipt = item(Status::Refused("busy".into()), 3, false);
                receipt.id = Some(format!("{time:064x}"));
                receipt.time = time;
                receipt
            })
            .collect();
        let mut invalid = item(Status::Refused("busy".into()), 3, false);
        invalid.id = Some("invalid".into());
        items.push(invalid);

        let s = Schedule::default();
        let (first, changed) = s.recheck(&mut items, Some(100), 0);
        assert!(changed);
        assert_eq!(first.len(), RECHECK_PER_LOOK);
        assert_eq!(first[0].1, 1);
        assert_eq!(s.recheck(&mut items, Some(100), 0), (first.clone(), false));

        assert!(rechecked(&mut items, &Looked {
            answers: [(first[0].0.clone(), Answer::Unknown)].into(),
            attempted: vec![first[0].0.clone(), first[1].0.clone()],
            ..Looked::default()
        }));
        let (next, _) = s.recheck(&mut items, Some(101), 0);
        assert_eq!(
            next.iter().map(|(_, time)| *time).collect::<Vec<_>>(),
            (3u64..=17).chain([1]).collect::<Vec<_>>(),
        );

        assert!(rechecked(&mut items, &Looked { scanned: vec![next[0].0.clone()], ..Looked::default() }));
        let (after_scan, _) = s.recheck(&mut items, Some(102), 0);
        assert_eq!(
            after_scan.iter().map(|(_, time)| *time).collect::<Vec<_>>(),
            (4u64..=17).chain([1, 2]).collect::<Vec<_>>(),
        );
    }

    #[test]
    fn only_the_wallets_own_sends_set_how_far_a_node_must_have_come() {
        let mut v = vec![item(Status::InBlock(40), 3, true)];
        let mut line = item(Status::InBlock(1 << 40), 0, false);
        line.kind = "received".into();
        line.height = Some(1 << 40);
        v.push(line);
        v[0].height = Some(40);
        assert_eq!(own_send_floor(&v), 40);
        v[0].height = Some(HEIGHT_BELIEVABLE + 1);
        assert_eq!(own_send_floor(&v), 0);
    }

    #[test]
    fn a_node_that_is_still_syncing_starts_no_window() {
        let mut v = vec![item(Status::Refused("E_TX_NONCE".into()), 3, false)];
        let mut s = Schedule::default();
        // the tip is not known, or is below the highest block the wallet has seen
        assert_eq!(s.recheck(&mut v, None, 0), (vec![], false));
        assert_eq!(s.recheck(&mut v, Some(50), 400), (vec![], false));
        assert!(v[0].refusal_check.is_none());
        // the node catches up: the window starts then, from the highest tip seen
        s.note(400, None, 0);
        assert_eq!(s.recheck(&mut v, Some(400), 400).0.len(), 1);
        assert_eq!(s.recheck(&mut v, Some(400 + RECHECK_BLOCKS), 400).0.len(), 1);
        close_after_deadline(&s, &mut v, 400 + RECHECK_BLOCKS + 1, 400);
    }

    #[test]
    fn a_refused_send_found_in_a_block_costs_what_a_send_that_lands_costs() {
        let mined = Answer::Mined {
            height: 9,
            confirmations: 1,
        };
        // its cost is not in the balance yet: it counts
        let mut v = vec![item(Status::Refused("E_TX_NONCE".into()), 3, false)];
        let m = apply(&mut v, &looked(mined, true), 4);
        assert_eq!((m.out, m.landed.len(), v[0].absorbed), (101, 1, false));
        assert_eq!(v[0].status, Status::InBlock(9));
        // the account has not shown the number used yet: taken up at the next look
        let mut v = vec![item(Status::Refused("E_TX_NONCE".into()), 3, false)];
        let m = apply(&mut v, &looked(mined, true), 3);
        assert!(m.deferred && m.landed.is_empty() && m.out == 0);
        assert_eq!(v[0].status, Status::Refused("E_TX_NONCE".into()));
    }

    #[test]
    fn the_same_tip_again_is_no_sign_of_a_reorganisation_and_another_at_its_height_is() {
        let mut s = Schedule::default();
        s.note(100, Some("a"), 3);
        s.reorg = false;
        for _ in 0..3 {
            s.note(100, Some("a"), 3);
            assert!(!s.reorg, "a tick with no new block");
        }
        s.note(101, Some("b"), 3);
        assert!(!s.reorg, "the next block");
        s.note(101, Some("c"), 3);
        assert!(s.reorg, "another block at the same height");
        s.reorg = false;
        s.note(100, Some("d"), 3);
        assert!(s.reorg, "a lower tip");
        s.reorg = false;
        s.note(100, Some("d"), 2);
        assert!(s.reorg, "the account's number went down");
    }

    #[test]
    fn a_block_the_chain_cannot_have_is_let_go_and_one_a_syncing_node_has_not_reached_is_waited_for() {
        let day = DEEP * 30;
        let sent = |time| {
            let mut x = item(Status::InBlock(9000), 3, true);
            x.height = Some(9000);
            x.time = time;
            x
        };
        // a node that is syncing: its tip is older than the send
        let mut v = vec![sent(10_000)];
        assert!(!let_go_unreached(&mut v, 5000, Some(9_000), 0, 30));
        assert!(!let_go_unreached(&mut v, 5000, None, 0, 30));
        assert!(!let_go_unreached(&mut v, 5000, Some(10_000 + day - 1), 0, 30));
        // nor is a block the node has reached ever let go here
        assert!(!let_go_unreached(&mut v, 9000, Some(10_000 + day), 0, 30));
        assert_eq!((v[0].height, v[0].raw.is_some()), (Some(9000), true));
        // the chain's tip is a day of blocks past the send and still below its block
        assert!(let_go_unreached(&mut v, 5000, Some(10_000 + day), 0, 30));
        assert_eq!((v[0].height, v[0].raw.is_some()), (None, false));
        assert_eq!(v[0].status, Status::InBlock(9000), "the line stays");
        assert_eq!(own_send_floor(&v), 0);
        // a send made before this chain began
        let mut v = vec![sent(10_000)];
        assert!(let_go_unreached(&mut v, 5, Some(20_000), 20_000, 30));
        assert!(v[0].height.is_none());
    }
}
