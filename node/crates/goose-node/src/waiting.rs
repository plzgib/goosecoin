//! The waiting list (07 §4), from chain3/goosenode/waiting.py: sends, admin entries and one snapshot.
//!
//! Every entry is judged by the rules (`offer::check_tx`) against the tip's state plus the same
//! sender's entries that already wait. Every signature is checked once: an entry judged again after
//! a block is judged with `sig_checked`, per sender, and only for the senders the block touched.
//!
//! Every view starts from the state the next block reads (`TipRef::next`, `offer::next_state`): S'
//! of 01 §9 when the next block is the first of a version with a one-time change. A snapshot is
//! judged with the tip's own state, from which `offer::check_snapshot` makes S' itself.

use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, BinaryHeap, HashMap, HashSet};

use goose_rules::codec::{Snapshot, Tx};
use goose_rules::errors::{ApplyError, Code};
use goose_rules::hash::Addr;
use goose_rules::offer::{self, OfferError};
use goose_rules::params::Params;
use goose_rules::state::{State, View};
use sha2::{Digest, Sha256};
use sha3::Sha3_256;

use crate::limits::Limits;
use crate::store::Id;
use crate::{Event, Fault, Peer, Res};

/// Codes that say the sender did something wrong (they cost points); the others depend on the state.
const STATELESS_CODES: &[&str] = &[
    "E_TX_AMOUNT",
    "E_TX_FEE",
    "E_TX_ADDR",
    "E_TX_KEY",
    "E_TX_SIG",
    "E_ADMIN_SIG",
    "E_SNAP_ADDR",
];

/// INTERFACE §2: the `id` of a snapshot: SHA3-256( ASCII("goosecoin|snapshot|") || its bytes ).
pub fn snapshot_id(raw: &[u8]) -> Id {
    let mut h = Sha3_256::new();
    h.update(b"goosecoin|snapshot|");
    h.update(raw);
    h.finalize().into()
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Send,
    Admin,
}

#[derive(Clone)]
pub struct Entry {
    pub raw: Vec<u8>,
    pub tx: Tx,
    pub kind: Kind,
    pub key: Addr,
    pub nonce: u64,
    pub fee: u64,
    pub seen: u64,
    pub seq: u64,
    pub digest: [u8; 32],
    pub txid: Id,
}

pub fn kind_of(tx: &Tx) -> Kind {
    match tx {
        Tx::Send(_) => Kind::Send,
        _ => Kind::Admin,
    }
}

/// (raw, snapshot, seq)
#[derive(Clone)]
pub struct Slot {
    pub raw: Vec<u8>,
    pub snap: Snapshot,
    pub seq: u64,
}

fn rank(s: &Slot) -> (u64, u64, Reverse<u64>) {
    (s.snap.export_time, s.snap.base_height, Reverse(s.seq))
}

/// What the waiting list reads of the tip.
pub struct TipRef<'a> {
    pub p: &'a Params,
    pub lim: &'a Limits,
    /// The tip's own state.
    pub state: &'a State,
    /// The state the next block reads (`offer::next_state`): where every view starts.
    pub next: &'a State,
    pub height: u64,
    pub time: u64,
}

enum Judged {
    Ok,
    Bad(String),
    NotAnEntry,
}

fn judge(t: &TipRef, view: &mut View, raw: &[u8], sig_checked: bool) -> Result<Judged, Fault> {
    match offer::check_tx(t.p, view, t.height, raw, sig_checked) {
        Ok(_) => Ok(Judged::Ok),
        Err(OfferError::NotAnEntry(_)) => Ok(Judged::NotAnEntry),
        Err(OfferError::Rejected(ApplyError::Block(e))) => Ok(Judged::Bad(e.code.as_str().to_string())),
        Err(OfferError::Rejected(ApplyError::NodeFault(s))) => Err(Fault(s)),
        Err(OfferError::Rejected(e)) => Err(Fault(e.to_string())),
    }
}

fn snap_check(t: &TipRef, time: u64, raw: &[u8]) -> Result<Result<Snapshot, Option<Code>>, Fault> {
    match offer::check_snapshot(t.p, t.state, t.height, time, raw) {
        Ok(s) => Ok(Ok(s)),
        Err(OfferError::NotAnEntry(_)) => Ok(Err(None)),
        Err(OfferError::Rejected(ApplyError::Block(e))) => Ok(Err(Some(e.code))),
        Err(OfferError::Rejected(ApplyError::NodeFault(s))) => Err(Fault(s)),
        Err(OfferError::Rejected(e)) => Err(Fault(e.to_string())),
    }
}

#[derive(Default)]
pub struct Waiting {
    ents: HashMap<u64, Entry>,
    /// sends in the order they were taken
    by_seq: BTreeSet<u64>,
    ids: HashMap<[u8; 32], u64>,
    by_txid: HashMap<Id, u64>,
    by_sender: HashMap<Addr, BTreeMap<u64, u64>>,
    /// admin entries, ascending nonce
    admin: Vec<u64>,
    heap: BinaryHeap<Reverse<(u64, Reverse<u64>)>>,
    heap_seqs: HashSet<u64>,
    expiry: BinaryHeap<Reverse<(u64, u64)>>,
    expiry_seqs: HashSet<u64>,
    pub nsend: usize,
    /// of sends only: admin entries wait apart from these bounds
    pub bytes: usize,
    seq: u64,
    pub snap: Option<Slot>,
    pub aside: Option<Slot>,
}

impl Waiting {
    pub fn new() -> Waiting {
        Waiting::default()
    }

    // ------------------------------------------------------------ reading

    /// What waits, as bytes: sends in the order they came, then admin entries.
    pub fn txs(&self) -> Vec<Vec<u8>> {
        let mut out: Vec<Vec<u8>> = self.by_seq.iter().map(|s| self.ents[s].raw.clone()).collect();
        out.extend(self.admin.iter().map(|s| self.ents[s].raw.clone()));
        out
    }

    pub fn snapshot(&self) -> Option<Vec<u8>> {
        self.snap.as_ref().map(|s| s.raw.clone())
    }

    /// GET /p2p/waiting: admin entries first (by nonce), then sends in the order they came.
    pub fn ids_in_order(&self, limit: usize) -> Vec<Id> {
        self.admin
            .iter()
            .chain(self.by_seq.iter())
            .take(limit)
            .map(|s| self.ents[s].txid)
            .collect()
    }

    pub fn by_id(&self, txid: &Id) -> Option<Vec<u8>> {
        self.by_txid.get(txid).map(|s| self.ents[s].raw.clone())
    }

    /// (txid, type, size, fee, first_seen) of at most `limit` entries, highest fee first; admin
    /// entries (no fee) after every send, by nonce.
    pub fn info(&self, limit: usize) -> Vec<(Id, u8, usize, u64, u64)> {
        let mut sends: Vec<&Entry> = self.by_seq.iter().map(|s| &self.ents[s]).collect();
        sends.sort_by_key(|e| (Reverse(e.fee), e.seq));
        sends.truncate(limit);
        let n = sends.len();
        let mut out: Vec<&Entry> = sends;
        if n < limit {
            out.extend(self.admin.iter().take(limit - n).map(|s| &self.ents[s]));
        }
        out.iter()
            .map(|e| (e.txid, e.tx.type_byte(), e.raw.len(), e.fee, e.seen))
            .collect()
    }

    pub fn len(&self) -> usize {
        self.by_seq.len() + self.admin.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn entries(&self) -> impl Iterator<Item = &Entry> {
        self.ents.values()
    }

    pub fn admin_entries(&self) -> Vec<&Entry> {
        self.admin.iter().map(|s| &self.ents[s]).collect()
    }

    pub fn send_entries(&self) -> Vec<&Entry> {
        self.by_seq.iter().map(|s| &self.ents[s]).collect()
    }

    pub fn sender_entries(&self, key: &Addr) -> Vec<&Entry> {
        self.by_sender
            .get(key)
            .map(|m| m.values().map(|s| &self.ents[s]).collect())
            .unwrap_or_default()
    }

    // ------------------------------------------------------------ structure

    fn add(&mut self, e: Entry, lim: &Limits) {
        self.ids.insert(e.digest, e.seq);
        self.by_txid.insert(e.txid, e.seq);
        if e.kind == Kind::Admin {
            let pos = self
                .admin
                .iter()
                .position(|s| self.ents[s].nonce > e.nonce)
                .unwrap_or(self.admin.len());
            self.admin.insert(pos, e.seq);
            self.ents.insert(e.seq, e);
            return;
        }
        self.by_seq.insert(e.seq);
        if self.expiry_seqs.insert(e.seq) {
            self.expiry
                .push(Reverse((e.seen.saturating_add(lim.wait_seconds), e.seq)));
            if self.expiry.len() > 2 * self.by_seq.len() + 1000 {
                self.expiry = self
                    .by_seq
                    .iter()
                    .map(|s| {
                        let x = if *s == e.seq { &e } else { &self.ents[s] };
                        Reverse((x.seen.saturating_add(lim.wait_seconds), x.seq))
                    })
                    .collect();
                self.expiry_seqs = self.by_seq.iter().copied().collect();
            }
        }
        self.nsend += 1;
        self.bytes += e.raw.len();
        if self.heap_seqs.insert(e.seq) {
            self.heap.push(Reverse((e.fee, Reverse(e.seq))));
        }
        self.by_sender.entry(e.key).or_default().insert(e.nonce, e.seq);
        let seq = e.seq;
        self.ents.insert(seq, e);
        if self.heap.len() > 2 * self.nsend + 1000 {
            self.heap = self
                .by_seq
                .iter()
                .map(|s| Reverse((self.ents[s].fee, Reverse(*s))))
                .collect();
            self.heap_seqs = self.by_seq.iter().copied().collect();
        }
    }

    fn remove(&mut self, seq: u64) -> Option<Entry> {
        let digest = self.ents.get(&seq)?.digest;
        if self.ids.get(&digest) != Some(&seq) {
            return None;
        }
        let e = self.ents.remove(&seq).unwrap();
        self.ids.remove(&digest);
        self.by_txid.remove(&e.txid);
        if e.kind == Kind::Admin {
            self.admin.retain(|s| *s != seq);
            return Some(e);
        }
        self.by_seq.remove(&seq);
        self.nsend -= 1;
        self.bytes -= e.raw.len();
        if let Some(d) = self.by_sender.get_mut(&e.key) {
            d.remove(&e.nonce);
            if d.is_empty() {
                self.by_sender.remove(&e.key);
            }
        }
        Some(e)
    }

    /// The send with the lowest fee (the newest of them): the first to go when the list is full.
    fn lowest(&mut self) -> Option<u64> {
        while let Some(Reverse((_, Reverse(seq)))) = self.heap.peek().copied() {
            if self.by_seq.contains(&seq) {
                return Some(seq);
            }
            self.heap.pop();
            self.heap_seqs.remove(&seq);
        }
        None
    }

    fn full(&self, lim: &Limits, size: usize) -> bool {
        self.nsend >= lim.wait_txs || self.bytes + size > lim.wait_bytes
    }

    fn new_entry(&mut self, p: &Params, raw: Vec<u8>, tx: Tx, now: u64) -> Entry {
        self.seq += 1;
        let kind = kind_of(&tx);
        let (key, nonce, fee) = match &tx {
            Tx::Send(s) => (s.from, s.nonce, s.fee),
            Tx::OracleSet(o) => ([0u8; 32], o.n, 0),
        };
        Entry {
            digest: Sha256::digest(&raw).into(),
            txid: tx.txid(p),
            raw,
            tx,
            kind,
            key,
            nonce,
            fee,
            seen: now,
            seq: self.seq,
        }
    }

    // ------------------------------------------------------------ judging

    /// The state the next block reads with `entries` (already checked ones, in order) applied; None
    /// if one fails.
    fn view_with<'a>(&self, t: &TipRef<'a>, seqs: &[u64]) -> Result<Option<View<'a>>, Fault> {
        let mut view = View::new(t.next);
        for s in seqs {
            match judge(t, &mut view, &self.ents[s].raw, true)? {
                Judged::Ok => {}
                _ => return Ok(None),
            }
        }
        Ok(Some(view))
    }

    fn below(&self, key: &Addr, nonce: u64) -> Vec<u64> {
        self.by_sender
            .get(key)
            .map(|m| m.range(..nonce).map(|(_, s)| *s).collect())
            .unwrap_or_default()
    }

    /// The view of the sender's waiting entries below `nonce`. If one no longer passes, the sender
    /// is judged again first and what fails is dropped (F-2).
    fn view_below<'a>(&mut self, t: &TipRef<'a>, key: &Addr, nonce: u64) -> Result<View<'a>, Fault> {
        if let Some(v) = self.view_with(t, &self.below(key, nonce))? {
            return Ok(v);
        }
        self.rejudge_sender(t, key, Vec::new(), &HashSet::new())?;
        if let Some(v) = self.view_with(t, &self.below(key, nonce))? {
            return Ok(v);
        }
        Ok(View::new(t.next))
    }

    fn penalty(lim: &Limits, code: &str, snapshot: bool) -> u32 {
        if STATELESS_CODES.contains(&code) {
            if snapshot {
                lim.pen_bad_snapshot
            } else {
                lim.pen_bad_tx
            }
        } else {
            0
        }
    }

    // ------------------------------------------------------------ offers

    pub fn offer_tx(&mut self, t: &TipRef, _peer: &Peer, raw: &[u8], now: u64) -> Result<Res, Fault> {
        let lim = t.lim;
        if raw.len() as u64 > t.p.max_body_bytes {
            return Ok(Res::new("malformed").code("TOO_BIG").penalty(lim.pen_malformed));
        }
        let tx = match offer::decode_tx(t.p, t.height, raw) {
            Ok(tx) => tx,
            Err(_) => return Ok(Res::new("malformed").code("NOT_AN_ENTRY").penalty(lim.pen_malformed)),
        };
        let digest: [u8; 32] = Sha256::digest(raw).into();
        if self.ids.contains_key(&digest) {
            return Ok(Res::new("known").id(tx.txid(t.p)));
        }
        match kind_of(&tx) {
            Kind::Send => self.offer_send(t, raw, tx, now),
            Kind::Admin => self.offer_admin(t, raw, tx, now),
        }
    }

    fn offer_send(&mut self, t: &TipRef, raw: &[u8], tx: Tx, now: u64) -> Result<Res, Fault> {
        let (lim, p) = (t.lim, t.p);
        let Tx::Send(s) = &tx else { unreachable!() };
        let (key, nonce, fee) = (s.from, s.nonce, s.fee);
        let txid = tx.txid(p);
        let old = self.by_sender.get(&key).and_then(|m| m.get(&nonce)).copied();
        let mine_len = self.by_sender.get(&key).map_or(0, |m| m.len());
        if let Some(o) = old {
            if fee <= self.ents[&o].fee {
                return Ok(Res::new("too_cheap").code("REPLACE_FEE").id(txid));
            }
        } else if mine_len >= lim.wait_per_sender {
            return Ok(Res::new("limited").code("SENDER_FULL").id(txid));
        }
        if old.is_none() && self.full(lim, raw.len()) {
            let low = self.lowest();
            if low.is_none_or(|l| fee <= self.ents[&l].fee) {
                return Ok(Res::new("too_cheap").code("FULL").id(txid));
            }
        }
        let mut view = self.view_below(t, &key, nonce)?;
        match judge(t, &mut view, raw, false)? {
            Judged::Ok => {}
            Judged::Bad(code) => {
                let pen = Self::penalty(lim, &code, false);
                return Ok(Res::new("rejected").code(code).penalty(pen));
            }
            Judged::NotAnEntry => return Ok(Res::new("malformed").code("NOT_AN_ENTRY").penalty(lim.pen_malformed)),
        }
        // the sender's later entries are judged again on top of it (W-3), without a signature check
        let later: Vec<u64> = self
            .by_sender
            .get(&key)
            .map(|m| m.range(nonce + 1..).map(|(_, s)| *s).collect())
            .unwrap_or_default();
        let mut dropped = Vec::new();
        for (i, sq) in later.iter().enumerate() {
            if !matches!(judge(t, &mut view, &self.ents[sq].raw, true)?, Judged::Ok) {
                dropped = later[i..].to_vec();
                break;
            }
        }
        let entry = self.new_entry(p, raw.to_vec(), tx, now);
        let mut remove: Vec<u64> = old.into_iter().collect();
        remove.extend(dropped);
        let Some(evict) = self.plan_evictions(lim, &entry, &remove) else {
            return Ok(Res::new("too_cheap").code("FULL").id(txid));
        };
        for sq in remove.into_iter().chain(evict) {
            self.remove(sq);
        }
        self.add(entry, lim);
        Ok(Res::new("accepted").id(txid).relay(true))
    }

    /// The entries that go to make room for `entry` (07 §4: the lowest fee first, with it the same
    /// sender's later entries), or None if the newcomer does not get in.
    fn plan_evictions(&mut self, lim: &Limits, entry: &Entry, removed: &[u64]) -> Option<Vec<u64>> {
        let mut freed = removed.len();
        let mut freed_bytes: usize = removed.iter().map(|s| self.ents[s].raw.len()).sum();
        let mut gone: HashSet<u64> = removed.iter().copied().collect();
        let mut out = Vec::new();
        let mut popped = Vec::new();
        let mut ok = true;
        while self.nsend + 1 > lim.wait_txs + freed || self.bytes + entry.raw.len() > lim.wait_bytes + freed_bytes {
            let low = self.lowest_not(&gone, &mut popped);
            let Some(low) = low.filter(|l| self.ents[l].fee < entry.fee) else {
                ok = false;
                break;
            };
            let le = &self.ents[&low];
            if le.key == entry.key && le.nonce < entry.nonce {
                ok = false;
                break;
            }
            let mut victims = vec![low];
            victims.extend(
                self.by_sender[&le.key]
                    .range(le.nonce + 1..)
                    .map(|(_, s)| *s)
                    .filter(|s| !gone.contains(s)),
            );
            for v in victims {
                if gone.insert(v) {
                    out.push(v);
                    freed += 1;
                    freed_bytes += self.ents[&v].raw.len();
                }
            }
        }
        for item in popped {
            self.heap.push(item);
        }
        if ok {
            Some(out)
        } else {
            None
        }
    }

    fn lowest_not(&mut self, gone: &HashSet<u64>, popped: &mut Vec<Reverse<(u64, Reverse<u64>)>>) -> Option<u64> {
        while let Some(item) = self.heap.peek().copied() {
            let Reverse((_, Reverse(seq))) = item;
            if !self.by_seq.contains(&seq) {
                self.heap.pop();
                self.heap_seqs.remove(&seq);
                continue;
            }
            popped.push(self.heap.pop().unwrap());
            if gone.contains(&seq) {
                continue;
            }
            return Some(seq);
        }
        None
    }

    fn offer_admin(&mut self, t: &TipRef, raw: &[u8], tx: Tx, now: u64) -> Result<Res, Fault> {
        let lim = t.lim;
        let txid = tx.txid(t.p);
        if self.admin.len() >= lim.wait_admin {
            return Ok(Res::new("limited").code("ADMIN_FULL").id(txid));
        }
        let admin = self.admin.clone();
        let mut view = match self.view_with(t, &admin)? {
            Some(v) => v,
            None => {
                self.rejudge_admin(t, Vec::new())?;
                let admin = self.admin.clone();
                self.view_with(t, &admin)?.unwrap_or_else(|| View::new(t.next))
            }
        };
        match judge(t, &mut view, raw, false)? {
            Judged::Ok => {}
            Judged::Bad(code) => {
                let pen = Self::penalty(lim, &code, false);
                return Ok(Res::new("rejected").code(code).penalty(pen));
            }
            Judged::NotAnEntry => return Ok(Res::new("malformed").code("NOT_AN_ENTRY").penalty(lim.pen_malformed)),
        }
        let e = self.new_entry(t.p, raw.to_vec(), tx, now);
        self.add(e, lim);
        Ok(Res::new("accepted").id(txid).relay(true))
    }

    /// The snapshot (07 §4, W-7). The Result carries the snapshot's id (INTERFACE §2).
    pub fn offer_snapshot(&mut self, t: &TipRef, raw: &[u8], now: u64) -> Result<Res, Fault> {
        let mut r = self.offer_snapshot_inner(t, raw, now)?;
        if r.id.is_none() {
            r.id = Some(snapshot_id(raw));
        }
        Ok(r)
    }

    fn offer_snapshot_inner(&mut self, t: &TipRef, raw: &[u8], now: u64) -> Result<Res, Fault> {
        let lim = t.lim;
        if raw.len() as u64 > t.p.max_body_bytes {
            return Ok(Res::new("malformed").code("TOO_BIG").penalty(lim.pen_malformed));
        }
        if self.snap.as_ref().is_some_and(|s| s.raw == raw) || self.aside.as_ref().is_some_and(|s| s.raw == raw) {
            return Ok(Res::new("known"));
        }
        let mut early = false;
        let snap = match snap_check(t, t.time, raw)? {
            Ok(s) => s,
            Err(None) => return Ok(Res::new("malformed").code("NOT_AN_ENTRY").penalty(lim.pen_malformed)),
            Err(Some(code)) => {
                if code == Code::ESnapTime && self.passes(t, raw, now)? {
                    early = true;
                    match offer::decode_snapshot(t.p, t.height, raw) {
                        Ok(s) => s,
                        Err(_) => return Ok(Res::new("malformed").code("NOT_AN_ENTRY").penalty(lim.pen_malformed)),
                    }
                } else {
                    let c = code.as_str();
                    return Ok(Res::new("rejected").code(c).penalty(Self::penalty(lim, c, true)));
                }
            }
        };
        self.seq += 1;
        let slot = Slot {
            raw: raw.to_vec(),
            snap,
            seq: self.seq,
        };
        if early {
            if self.aside.as_ref().is_some_and(|a| rank(&slot) <= rank(a)) {
                return Ok(Res::new("dropped").code("NOT_BEST"));
            }
            self.aside = Some(slot);
            return Ok(Res::new("early"));
        }
        if self.snap.as_ref().is_some_and(|a| rank(&slot) <= rank(a)) {
            return Ok(Res::new("dropped").code("NOT_BEST"));
        }
        self.snap = Some(slot);
        Ok(Res::new("accepted").relay(true))
    }

    fn passes(&self, t: &TipRef, raw: &[u8], time: u64) -> Result<bool, Fault> {
        Ok(snap_check(t, time, raw)?.is_ok())
    }

    pub fn rank_of(s: &Slot) -> (u64, u64, Reverse<u64>) {
        rank(s)
    }

    // ------------------------------------------------------------ after a new tip (W-8, B-5) and time

    /// After a new tip: `old_height` is the height of the tip before it, `path_txs` the entries of
    /// the blocks that came on the best chain, `rolled` those of the blocks that left it (a reorg).
    pub fn on_new_tip(
        &mut self,
        t: &TipRef,
        old_height: u64,
        path_txs: &[Tx],
        rolled: Option<Vec<Tx>>,
        now: Option<u64>,
    ) -> Result<Vec<Event>, Fault> {
        let mut touched: Vec<Addr> = Vec::new();
        let mut admin_in = false;
        let mut in_new: HashSet<Vec<u8>> = HashSet::new();
        for tx in path_txs {
            in_new.insert(tx.encode());
            match tx {
                Tx::Send(s) => {
                    if !touched.contains(&s.from) {
                        touched.push(s.from);
                    }
                }
                _ => admin_in = true,
            }
        }
        if let Some(rolled) = rolled {
            let extra: Vec<Tx> = rolled.into_iter().filter(|tx| !in_new.contains(&tx.encode())).collect();
            self.rejudge_all(t, extra, now.unwrap_or(t.time))?;
        } else if t.p.state_change_at(old_height + 1).is_some() || t.p.state_change_at(t.height + 1).is_some() {
            // a one-time change of 01 §9 stood or stands between the state the entries were judged
            // against and the one the next block reads: anything may have changed, so everything is
            // judged again (07 §4, never a fault)
            self.rejudge_all(t, Vec::new(), now.unwrap_or(t.time))?;
        } else {
            for s in touched {
                self.rejudge_sender(t, &s, Vec::new(), &in_new)?;
            }
            if admin_in {
                self.rejudge_admin(t, Vec::new())?;
            }
        }
        self.judge_snapshot(t, now)
    }

    fn rejudge_sender(
        &mut self,
        t: &TipRef,
        key: &Addr,
        extra: Vec<Entry>,
        gone: &HashSet<Vec<u8>>,
    ) -> Result<(), Fault> {
        let seqs: Vec<u64> = self
            .by_sender
            .get(key)
            .map(|m| m.values().copied().collect())
            .unwrap_or_default();
        let mut mine: Vec<Entry> = seqs.into_iter().filter_map(|s| self.remove(s)).collect();
        mine.sort_by_key(|e| e.seq);
        let mut cands: BTreeMap<u64, Entry> = BTreeMap::new();
        for e in mine {
            if !gone.contains(&e.raw) {
                cands.entry(e.nonce).or_insert(e);
            }
        }
        for e in extra {
            match cands.get(&e.nonce) {
                Some(cur) if e.fee <= cur.fee => {}
                _ => {
                    cands.insert(e.nonce, e);
                }
            }
        }
        let mut view = View::new(t.next);
        for (_, e) in cands {
            if !matches!(judge(t, &mut view, &e.raw, true)?, Judged::Ok) {
                continue;
            }
            if self.by_sender.get(key).map_or(0, |m| m.len()) < t.lim.wait_per_sender {
                self.add(e, t.lim);
            }
        }
        Ok(())
    }

    fn rejudge_admin(&mut self, t: &TipRef, extra: Vec<Entry>) -> Result<(), Fault> {
        let mut cands: BTreeMap<u64, Entry> = BTreeMap::new();
        let seqs = self.admin.clone();
        for s in seqs {
            if let Some(e) = self.remove(s) {
                cands.insert(e.nonce, e);
            }
        }
        for e in extra {
            cands.entry(e.nonce).or_insert(e);
        }
        let mut view = View::new(t.next);
        for (_, e) in cands {
            if !matches!(judge(t, &mut view, &e.raw, true)?, Judged::Ok) {
                continue;
            }
            if self.admin.len() < t.lim.wait_admin {
                self.add(e, t.lim);
            }
        }
        Ok(())
    }

    /// After a switch (07 §4, B-5): the entries of the blocks given up come back, counted as taken at
    /// `now`, everything is judged again on the new state and the bounds hold (F-5).
    fn rejudge_all(&mut self, t: &TipRef, txs: Vec<Tx>, now: u64) -> Result<(), Fault> {
        let mut extra_send: Vec<(Addr, Vec<Entry>)> = Vec::new();
        let mut extra_admin = Vec::new();
        for tx in txs {
            let e = self.new_entry(t.p, tx.encode(), tx, now);
            if e.kind == Kind::Send {
                match extra_send.iter_mut().find(|(k, _)| *k == e.key) {
                    Some((_, v)) => v.push(e),
                    None => extra_send.push((e.key, vec![e])),
                }
            } else {
                extra_admin.push(e);
            }
        }
        // an order that does not depend on hashing: senders as they stand, then new ones
        let mut senders: Vec<Addr> = Vec::new();
        for s in self.by_seq.iter() {
            let k = self.ents[s].key;
            if !senders.contains(&k) {
                senders.push(k);
            }
        }
        for (k, _) in &extra_send {
            if !senders.contains(k) {
                senders.push(*k);
            }
        }
        for s in senders {
            let ex = extra_send
                .iter_mut()
                .find(|(k, _)| *k == s)
                .map(|(_, v)| std::mem::take(v))
                .unwrap_or_default();
            self.rejudge_sender(t, &s, ex, &HashSet::new())?;
        }
        self.rejudge_admin(t, extra_admin)?;
        self.enforce_bounds(t.lim);
        Ok(())
    }

    /// Where the bounds for sends are passed, the lowest fee leaves first, with it the same sender's
    /// later nonces.
    fn enforce_bounds(&mut self, lim: &Limits) {
        while self.nsend > lim.wait_txs || self.bytes > lim.wait_bytes {
            let Some(low) = self.lowest() else { return };
            let (key, nonce) = (self.ents[&low].key, self.ents[&low].nonce);
            let seqs: Vec<u64> = self.by_sender[&key].range(nonce..).map(|(_, s)| *s).collect();
            for s in seqs {
                self.remove(s);
            }
        }
    }

    /// After every new tip (07 §4): the waiting snapshot is judged again and dropped if it no longer
    /// passes; the one kept aside takes its place if it passes and ranks before it, stays if it fails
    /// only for its time, else it is dropped.
    fn judge_snapshot(&mut self, t: &TipRef, now: Option<u64>) -> Result<Vec<Event>, Fault> {
        let prev_snap = self.snap.take();
        let prev_aside = self.aside.take();
        let prev_snap_seq = prev_snap.as_ref().map(|s| s.seq);
        let mut best_live: Option<Slot> = None;
        let mut best_aside: Option<Slot> = None;
        for cand in [prev_snap, prev_aside].into_iter().flatten() {
            match snap_check(t, t.time, &cand.raw)? {
                Ok(_) => {
                    if best_live.as_ref().is_none_or(|cur| rank(&cand) > rank(cur)) {
                        best_live = Some(cand);
                    }
                }
                Err(Some(Code::ESnapTime)) => {
                    if let Some(n) = now {
                        if self.passes(t, &cand.raw, n)?
                            && best_aside.as_ref().is_none_or(|cur| rank(&cand) > rank(cur))
                        {
                            best_aside = Some(cand);
                        }
                    }
                }
                Err(_) => {}
            }
        }
        let promoted = best_live
            .as_ref()
            .filter(|s| Some(s.seq) != prev_snap_seq)
            .map(|s| snapshot_id(&s.raw));
        self.snap = best_live;
        self.aside = best_aside;
        if let Some(id) = promoted {
            return Ok(vec![Event::new("snapshot").with_id("id", &id)]);
        }
        Ok(Vec::new())
    }

    /// 07 §4: sends are dropped 24 hours after the node took them, each by its own time (admin
    /// entries do not expire); a sender's later nonces go with a send that expired.
    pub fn tick(&mut self, lim: &Limits, now: u64) {
        while let Some(Reverse((at, seq))) = self.expiry.peek().copied() {
            if at > now {
                break;
            }
            self.expiry.pop();
            self.expiry_seqs.remove(&seq);
            let Some(e) = self.ents.get(&seq) else { continue };
            if e.kind != Kind::Send || e.seen.saturating_add(lim.wait_seconds) > now {
                continue;
            }
            let (key, nonce) = (e.key, e.nonce);
            self.remove(seq);
            let later: Vec<u64> = self
                .by_sender
                .get(&key)
                .map(|m| m.range(nonce + 1..).map(|(_, s)| *s).collect())
                .unwrap_or_default();
            for s in later {
                self.remove(s);
            }
        }
    }

    /// For the template (P-5): an entry that failed goes, with the same sender's later nonces.
    pub fn drop_failed(&mut self, seq: u64) {
        let Some(e) = self.ents.get(&seq) else { return };
        let (kind, key, nonce) = (e.kind, e.key, e.nonce);
        self.remove(seq);
        if kind == Kind::Send {
            let later: Vec<u64> = self
                .by_sender
                .get(&key)
                .map(|m| m.range(nonce + 1..).map(|(_, s)| *s).collect())
                .unwrap_or_default();
            for s in later {
                self.remove(s);
            }
        }
    }
}
