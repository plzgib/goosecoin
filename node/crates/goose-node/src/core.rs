//! Core: the node around the rules library (07), from chain3/goosenode/core.py.
//!
//! It stores, chooses a chain, holds what waits and builds templates. It decides nothing about
//! validity: every verdict comes from `goose-rules`. One thread at a time; no sockets, no clock of
//! its own: time enters as `now`, whole seconds. No call fails for anything a peer or a wallet can
//! send; a fault of the node itself is an `Err(Fault)` and leaves the store as it was.
//!
//! STATUSES (`Res.status`), each with the sentence of 07 or 02 it stands for, are those of the
//! Python core (see the top of chain3/goosenode/core.py): accepted, known, unknown_parent,
//! pending_parent, waiting_epoch (reserved), held, hold_full, too_far, dropped, refused_deep,
//! checkpoint, invalid_header, wrong_body, invalid_block, invalid_known, not_a_block, malformed,
//! unknown_header, rejected, replaced (reserved), too_cheap, early, limited, busy (reserved), error.

use std::cmp::Reverse;
use std::collections::{BTreeMap, BinaryHeap, HashMap, HashSet, VecDeque};
use std::path::Path;
use std::sync::Arc;

use goose_rules::bigint::U512;
use goose_rules::block::{self, apply_block_ex, check_header_opts, check_unparented, ParentIs};
use goose_rules::codec::{self, Header, Tx, HEADER_LEN};
use goose_rules::difficulty::HeaderChain;
use goose_rules::errors::{ApplyError, BlockError, Outcome};
use goose_rules::hash::Addr;
use goose_rules::offer;
use goose_rules::params::Params;
use goose_rules::state::{state_root_fresh, State};
use goose_rules::statefile;
use indexmap::IndexMap;
use serde_json::{json, Value};

use crate::hold::{Held, Orphans};
use crate::limits::{unit_work, Limits};
use crate::side::SideSet;
use crate::states::States;
use crate::store::{self as st, Id, Store};
use crate::template::{build_template, Template};
use crate::tree::{extended, Hdr, Tree};
use crate::waiting::{TipRef, Waiting};
use crate::{Event, Fault, Peer, Res};

/// One immutable value, replaced as a whole, never edited: safe to hand to another thread.
#[derive(Clone)]
pub struct Tip {
    pub id: Id,
    pub height: u64,
    pub time: u64,
    pub work: U512,
    pub header: Vec<u8>,
    pub state: Arc<State>,
}

/// `asked`: block id -> (retry_at, fails) for the bodies this peer was asked for on this
/// connection. `retry_at` is None while the ask is open (07 §5).
pub struct PeerInfo {
    pub outgoing: bool,
    pub since: u64,
    pub clock: Option<i64>,
    pub asked: HashMap<Id, (Option<u64>, u32)>,
    /// where the next look through `missing` for this peer starts (`wanted_for`)
    wanted_at: usize,
}

pub struct Missing {
    pub seen: u64,
    pub out: IndexMap<Peer, u64>,
    pub from: IndexMap<Peer, ()>,
}

impl Missing {
    fn new(seen: u64, from: &Peer) -> Missing {
        let mut f = IndexMap::new();
        if from.is_some() {
            f.insert(from.clone(), ());
        }
        Missing {
            seen,
            out: IndexMap::new(),
            from: f,
        }
    }
}

#[derive(Clone, Debug)]
pub struct Alarm {
    pub kind: String,
    pub text: String,
    pub key: Value,
    pub blocking: Option<bool>,
}

impl Alarm {
    pub fn to_json(&self) -> Value {
        let mut v = json!({"kind": self.kind, "text": self.text, "key": self.key});
        if let Some(b) = self.blocking {
            v["blocking"] = json!(b);
        }
        v
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum BadKind {
    Checkpoint,
    Version,
    Pow,
    Parent,
    /// a header whose proof of work failed in the version probe: never hashed again, no points
    VersionPow,
}

pub struct Core {
    pub params: Arc<Params>,
    pub limits: Limits,
    pub min_work: U512,
    pub checkpoints: BTreeMap<u64, Id>,
    pub g0: u64,
    events: Vec<Event>,
    alarms: Vec<Alarm>,
    pub peers: IndexMap<Peer, PeerInfo>,
    pub orphans: Orphans,
    pub held: Held,
    bad: IndexMap<Id, (String, BadKind)>,
    far_seen: IndexMap<Id, ()>,
    pub missing: IndexMap<Id, Missing>,
    clock_warned: bool,
    release_queue: VecDeque<Id>,
    resume: Vec<Id>,
    pub waiting: Waiting,
    pub side: SideSet,
    fresh: HashSet<Id>,
    version_work: U512,
    version_seen: IndexMap<Id, ()>,
    /// while a block offered whole is taken: its body comes in the same call, so the bound on
    /// headers without a body does not hold its header back
    body_follows: bool,
    pow_ok: IndexMap<Id, ()>,
    pow_hashed: u64,
    slice: Option<usize>,
    pub store: Store,
    pub tree: Tree,
    pub states: States,
    pub tip: Arc<Tip>,
    pub max_unit: U512,
}

type R<T> = Result<T, Fault>;

/// How many times a sequence cut to fit the bound on headers without a body is judged again; after
/// that it is cut to the room left (each judgement reads the whole side set). The bound holds per
/// job: a sequence whose proofs of work take several jobs (`POW_SLICE`) is judged afresh in each,
/// since what is stored can change between jobs. The count is not carried over on purpose: a later
/// job that started with rounds already used would stop at another cut than the first job did, and
/// the offer would no longer get the answer it gets in one job. Each such job also hashes up to
/// `POW_SLICE` headers, so the reads stay in proportion to the hashing.
const CUT_ROUNDS: usize = 8;

/// How many proofs of work one job of an offer of headers checks at most (a RandomX hash takes
/// tens of milliseconds, so a long sequence is checked in several jobs, and what else waits for the
/// core thread gets its turn between them).
pub const POW_SLICE: usize = 32;

/// The fault that says "this job's share of hashing is used up"; it never leaves `offer_headers_part`.
const SLICE_USED: &str = "the hashing of this job is used up";

/// An offer of headers that is checked in several jobs: what the jobs before have done.
#[derive(Default)]
pub struct HeaderOffer {
    started: bool,
    finished: bool,
    next: usize,
    out: Option<Res>,
    accepted: bool,
    events: Vec<Event>,
    fresh: HashSet<Id>,
}

impl HeaderOffer {
    /// The answer of an offer whose headers are all dealt with and only the release of what waited
    /// for them is left (that stays queued for the next drain): its penalty and events are not lost.
    pub fn answer_if_checked(&mut self) -> Option<Res> {
        if !self.finished {
            return None;
        }
        let mut res = self.out.take()?;
        let mut ev = std::mem::take(&mut self.events);
        ev.append(&mut res.events);
        res.events = ev;
        self.fresh.clear();
        Some(res)
    }

    /// The answer `answer_if_checked` would give, left in place: what to answer if the next job of
    /// an offer whose headers are all checked does not run in time.
    pub fn checked(&self) -> Option<Res> {
        if !self.finished {
            return None;
        }
        let mut res = self.out.clone()?;
        let mut ev = self.events.clone();
        ev.append(&mut res.events);
        res.events = ev;
        Some(res)
    }
}

/// The answer of one job of an offer of headers.
pub enum Part {
    Done(Res),
    More(HeaderOffer),
}

fn u33(w: &U512) -> Vec<u8> {
    let b = w.to_be_min();
    let mut out = vec![0u8; 33usize.saturating_sub(b.len())];
    out.extend_from_slice(&b);
    out
}

fn target_of(raw: &[u8]) -> [u8; 32] {
    let mut t = [0u8; 32];
    t.copy_from_slice(&raw[50..82]);
    t
}

/// What the rules said about a block or a header.
enum Verdict<T> {
    Ok(T),
    Bad(BlockError),
    UnknownParent,
    PendingParent,
}

fn verdict<T>(r: Result<T, ApplyError>) -> R<Verdict<T>> {
    match r {
        Ok(v) => Ok(Verdict::Ok(v)),
        Err(ApplyError::Block(e)) => Ok(Verdict::Bad(e)),
        Err(ApplyError::UnknownParent) => Ok(Verdict::UnknownParent),
        Err(ApplyError::PendingParent) => Ok(Verdict::PendingParent),
        Err(ApplyError::NodeFault(s)) => Err(Fault(s)),
    }
}

impl Core {
    // ------------------------------------------------------------ start (S-1, S-4, S-6)

    /// Opens the node's data folder. `first_state`: a state file for a test network (05 §5), or None.
    pub fn open(
        params: Arc<Params>,
        data_dir: &Path,
        first_state: Option<&[u8]>,
        checkpoints: &[(u64, Id)],
        min_work: U512,
        limits: Limits,
    ) -> R<Core> {
        let p = params.clone();
        let first = Arc::new(Self::first_state(&p, first_state)?);
        let store = Store::open(data_dir, &p.chain_id(), &p.params_hash)?;
        let mut core = Core {
            g0: p.genesis_height,
            min_work,
            checkpoints: checkpoints.iter().copied().collect(),
            events: Vec::new(),
            alarms: Vec::new(),
            peers: IndexMap::new(),
            orphans: Orphans::new(limits.orphans_per_peer, limits.orphans_total),
            held: Held::new(limits.hold_max),
            bad: IndexMap::new(),
            far_seen: IndexMap::new(),
            missing: IndexMap::new(),
            clock_warned: false,
            release_queue: VecDeque::new(),
            resume: Vec::new(),
            waiting: Waiting::new(),
            side: SideSet::default(),
            fresh: HashSet::new(),
            version_work: U512::ZERO,
            version_seen: IndexMap::new(),
            body_follows: false,
            pow_ok: IndexMap::new(),
            pow_hashed: 0,
            slice: None,
            tree: Tree::new(&p, 8192),
            states: States::new(&p, first.clone()),
            tip: Arc::new(Tip {
                id: p.chain_id(),
                height: p.genesis_height,
                time: p.genesis_time,
                work: U512::ZERO,
                header: p.genesis_header().to_vec(),
                state: first.clone(),
            }),
            max_unit: U512::ZERO,
            store,
            limits,
            params,
        };
        core.open_store(first)?;
        Ok(core)
    }

    fn first_state(p: &Params, data: Option<&[u8]>) -> R<State> {
        let state = match data {
            None => p.first_state(),
            Some(b) => {
                let (s, h) =
                    statefile::read_state(p, b, None).map_err(|e| Fault(format!("the first state is refused: {e}")))?;
                if h != p.genesis_height {
                    return Err(Fault(
                        "the first state is refused: its height is not GENESIS_HEIGHT".into(),
                    ));
                }
                statefile::check_first_state(p, &s).map_err(|e| Fault(format!("the first state is refused: {e}")))?;
                s
            }
        };
        if state_root_fresh(p, &state)[..] != p.genesis_header()[146..178] {
            return Err(Fault(
                "the first state does not have the root of the first block".into(),
            ));
        }
        Ok(state)
    }

    fn open_store(&mut self, first: Arc<State>) -> R<()> {
        let p = self.params.clone();
        let cid = p.chain_id();
        if self.store.header(&cid)?.is_none() {
            let gh = p.genesis_header();
            let mu = u33(&unit_work(&p.start_target));
            let g0 = self.g0;
            self.store.tx(true, |s| {
                s.insert_header(&cid, g0, &[0u8; 32], &gh, &U512::ZERO, st::VALID, 0, None)?;
                s.set_best(g0 as i64 - 1, &[cid])?;
                s.set_meta("max_unit", &mu)
            })?;
        }
        self.max_unit = U512::from_be_slice(&self.store.meta("max_unit")?.unwrap_or_default()).unwrap_or_default();
        self.checkpoints_at_start()?;
        self.txindex_catch_up()?;
        for (bid, parent, work, size) in self.store.side_rows()? {
            self.side.add(bid, parent, work, size);
        }
        self.states.load_listed(&self.store)?;
        self.store.sweep_unlisted_files()?;
        let (_, bid) = self
            .store
            .best_tip()?
            .ok_or_else(|| Fault("the store has no best chain".into()))?;
        let rec = self.tree.must(&self.store, &bid)?;
        if rec.height > self.g0 && !self.store.has_body(&bid)? {
            return Err(Fault("the tip has no body in the store".into()));
        }
        // S-6: the newest listed state file on the best chain, then the blocks after it
        let mut files: Vec<(Id, u64)> = self.states.files.iter().map(|(i, (h, _))| (*i, *h)).collect();
        files.sort_by_key(|x| std::cmp::Reverse(x.1));
        let mut base: Option<(Arc<Hdr>, Arc<State>)> = None;
        for (fid, _) in files {
            let Some(fr) = self.tree.get(&self.store, &fid)? else {
                continue;
            };
            if fr.height > rec.height || !self.tree.on_best(&self.store, &fr)? {
                continue;
            }
            if let Some(s) = self.states.load_file(&p, &self.store, &fr) {
                base = Some((fr, s));
                break;
            }
        }
        let (base_rec, base) = match base {
            Some(b) => b,
            None => (self.tree.must(&self.store, &cid)?, first),
        };
        let mut chain = Vec::new();
        let mut cur = rec.clone();
        while cur.id != base_rec.id {
            chain.push(cur.clone());
            cur = self.tree.must(&self.store, &cur.parent)?;
        }
        let mut view = self.tree.view_of(&p, &self.store, &base_rec)?;
        let mut state = base.clone();
        self.states.window.insert(base_rec.id, base);
        for r in chain.iter().rev() {
            let (ns, nv) = crate::states::apply_rec(&p, &self.store, &state, &view, r)?;
            state = ns;
            view = nv;
            self.states.set_tip(self.limits.keep_states, r, state.clone());
        }
        while self.states.window.len() > self.limits.keep_states + 1 {
            self.states.window.shift_remove_index(0);
        }
        self.states.window.insert(rec.id, state.clone());
        self.tip = Arc::new(Tip {
            id: rec.id,
            height: rec.height,
            time: rec.time,
            work: rec.work,
            header: rec.raw.clone(),
            state,
        });
        for row in self.store.headers_with_status(st::HEADER)? {
            if self.store.has_body(&row.id)? {
                self.resume.push(row.id);
            } else {
                self.missing.insert(row.id, Missing::new(row.seen, &None));
            }
        }
        self.prune_files()
    }

    /// 07 §2, checkpoint bullet: a stored best chain with another id at a checkpoint height gives up
    /// its blocks from the lowest such height on (see the Python core for the full text).
    fn checkpoints_at_start(&mut self) -> R<()> {
        let old = self.store.ids_with_status_code(st::INVALID, "CHECKPOINT")?;
        if !old.is_empty() {
            self.store.tx(false, |s| {
                for b in &old {
                    s.delete_header(b)?;
                }
                Ok(())
            })?;
            for b in &old {
                self.tree.drop_id(b);
            }
        }
        let cps: Vec<(u64, Id)> = self.checkpoints.iter().map(|(h, i)| (*h, *i)).collect();
        for (h, want) in cps {
            if h <= self.g0 {
                continue;
            }
            let Some(have) = self.store.best_id(h)? else { continue };
            if have == want {
                continue;
            }
            let below = h - 1;
            let ids = self.descendants(&have)?;
            self.store.tx(false, |s| {
                for b in &ids {
                    s.delete_header(b)?;
                    s.drop_statefile(b)?;
                }
                s.set_best(below as i64, &[])
            })?;
            for b in &ids {
                self.tree.drop_id(b);
            }
            self.remember_bad(have, "CHECKPOINT", BadKind::Checkpoint);
            let wh = if below <= self.g0 {
                "the node starts again from its first state".to_string()
            } else {
                format!("the node's best chain now ends at height {below}")
            };
            self.alarm(
                "checkpoint",
                format!(
                    "the stored best chain has another block than the checkpoint at height {h}; its blocks from there on are given up; {wh}"
                ),
                json!(h),
                None,
            );
            return Ok(());
        }
        Ok(())
    }

    fn descendants(&self, root: &Id) -> R<Vec<Id>> {
        let mut todo = vec![*root];
        let mut ids = Vec::new();
        let mut seen: HashSet<Id> = [*root].into_iter().collect();
        while let Some(b) = todo.pop() {
            ids.push(b);
            for c in self.store.child_ids(&b)? {
                if seen.insert(c) {
                    todo.push(c);
                }
            }
        }
        Ok(ids)
    }

    // ------------------------------------------------------------ helpers

    fn ev(&mut self, e: Event) {
        self.events.push(e);
    }

    fn finish(&mut self, mut res: Res) -> Res {
        res.events = std::mem::take(&mut self.events);
        self.fresh.clear();
        res
    }

    fn res(&self, status: &'static str, code: Option<&str>, id: Option<Id>) -> Res {
        let lim = &self.limits;
        let penalty = match status {
            "not_a_block" => lim.pen_not_a_block,
            "malformed" => lim.pen_malformed,
            "wrong_body" => lim.pen_wrong_body,
            "invalid_block" => lim.pen_invalid_block,
            "invalid_header" => {
                if matches!(code, Some("E_PARENT") | Some("E_VERSION")) {
                    0
                } else {
                    lim.pen_invalid_header
                }
            }
            _ => 0,
        };
        Res {
            status,
            code: code.map(String::from),
            id,
            penalty,
            ..Default::default()
        }
    }

    fn alarm(&mut self, kind: &str, text: String, key: Value, blocking: Option<bool>) {
        const REORG_ALARMS_MAX: usize = 4;
        if self.alarms.iter().any(|a| a.kind == kind && a.key == key) {
            return;
        }
        if kind == "reorg" {
            let mut reorgs = self.alarms.iter().filter(|a| a.kind == "reorg").count();
            while reorgs >= REORG_ALARMS_MAX {
                if let Some(pos) = self.alarms.iter().position(|a| a.kind == "reorg") {
                    self.alarms.remove(pos);
                    reorgs -= 1;
                } else {
                    break;
                }
            }
        }
        self.alarms.push(Alarm {
            kind: kind.into(),
            text: text.clone(),
            key: key.clone(),
            blocking,
        });
        if self.alarms.len() > self.limits.alarms {
            let n = self.alarms.len() - self.limits.alarms;
            self.alarms.drain(..n);
        }
        self.ev(Event::new("alarm")
            .with("alarm", kind)
            .with("key", key)
            .with("text", text));
    }

    pub fn alarms(&self) -> Vec<Alarm> {
        self.alarms.clone()
    }

    /// The operator has looked. A version alarm comes back with the next newer-version headers ahead.
    pub fn clear_alarm(&mut self, kind: Option<&str>) {
        match kind {
            None => self.alarms.clear(),
            Some(k) => self.alarms.retain(|a| a.kind != k),
        }
        if kind.is_none() || kind == Some("version") {
            self.version_work = U512::ZERO;
        }
    }

    /// Adds an alarm from a layer around the core (no_peers, pool_work, ...).
    pub fn raise_alarm(&mut self, kind: &str, text: &str) {
        self.alarm(kind, text.into(), json!(kind), None);
    }

    /// 07 §2: the tip's chain work is below `min_work`, or checkpoints were given and the tip is below the highest.
    pub fn catching_up(&self) -> bool {
        self.tip.work < self.min_work
            || self
                .checkpoints
                .keys()
                .next_back()
                .is_some_and(|h| self.tip.height < *h)
    }

    /// 07 §2 and §5: the node may build blocks and call itself in step.
    pub fn ready(&self) -> bool {
        !self.catching_up() && self.version_state() != Some("blocking")
    }

    /// 07 §3 (node policy, not a chain rule): at height 0 the tip is the genesis block, and the clock has not
    /// reached the genesis time yet: a block built now would carry a time later than the clock, and work on it
    /// would be wasted. A block producer hands out no work while this is true; [`Core::template`] itself is not
    /// changed. Above height 0 a tip a little ahead of the clock is valid (FUTURE_LIMIT) and work goes on, so
    /// that no one can make honest miners wait by stamping a block ahead.
    pub fn not_yet(&self, now: u64) -> bool {
        self.tip.height == 0 && now < self.tip.time
    }

    /// 07 §5 "Versions": None, "listed" or "blocking".
    pub fn version_state(&self) -> Option<&'static str> {
        let tip = &self.tip;
        if self.version_work <= tip.work {
            return None;
        }
        let lead = unit_work(&target_of(&tip.header)).mul_u64(self.limits.version_lead);
        if self.version_work > tip.work.add(&lead) {
            Some("blocking")
        } else {
            Some("listed")
        }
    }

    fn version_update(&mut self) {
        let state = self.version_state();
        let pos = self.alarms.iter().position(|a| a.kind == "version");
        let Some(state) = state else {
            self.version_work = U512::ZERO;
            if let Some(i) = pos {
                self.alarms.remove(i);
                self.ev(Event::new("alarm_cleared")
                    .with("alarm", "version")
                    .with("key", "version")
                    .with(
                        "text",
                        "no chain of newer-version headers has more work than the tip any more",
                    ));
            }
            return;
        };
        let blocking = state == "blocking";
        let text = format!(
            "headers that fail only the version check have more work than the tip; the software is probably out of date{}",
            if blocking {
                "; the node builds no blocks".to_string()
            } else {
                format!(
                    "; the node still builds blocks while that chain is at most {} blocks ahead",
                    self.limits.version_lead
                )
            }
        );
        match pos {
            None => self.alarm("version", text, json!("version"), Some(blocking)),
            Some(i) => {
                if self.alarms[i].blocking != Some(blocking) {
                    self.alarms[i].blocking = Some(blocking);
                    self.alarms[i].text = text.clone();
                    self.ev(Event::new("alarm")
                        .with("alarm", "version")
                        .with("key", "version")
                        .with("text", text));
                }
            }
        }
    }

    fn guard(&mut self, r: R<Res>) -> R<Res> {
        if r.is_err() {
            self.events.clear();
            self.fresh.clear();
        }
        r
    }

    fn remember_bad(&mut self, bid: Id, code: &str, kind: BadKind) {
        self.bad.shift_remove(&bid);
        self.bad.insert(bid, (code.into(), kind));
        while self.bad.len() > self.limits.bad_headers {
            self.bad.shift_remove_index(0);
        }
    }

    fn get(&self, bid: &Id) -> R<Option<Arc<Hdr>>> {
        self.tree.get(&self.store, bid)
    }

    fn view_of(&self, rec: &Arc<Hdr>) -> R<HeaderChain> {
        self.tree.view_of(&self.params, &self.store, rec)
    }

    // ------------------------------------------------------------ offer_headers

    /// The whole offer in one job (the node's own callers; the network layer uses `offer_headers_part`).
    pub fn offer_headers(&mut self, peer: &Peer, headers: &[Vec<u8>], now: u64) -> R<Res> {
        let mut st = HeaderOffer::default();
        loop {
            match self.offer_headers_part(peer, headers, now, st, usize::MAX)? {
                Part::Done(r) => return Ok(r),
                Part::More(s) => st = s,
            }
        }
    }

    /// One job of an offer of headers: at most `budget` proofs of work are checked. Past that the offer
    /// is handed back as `More`, to go on in a later job. Everything the job did until then stays; the
    /// answer of the last job is the one the single job would have given.
    pub fn offer_headers_part(
        &mut self,
        peer: &Peer,
        hbs: &[Vec<u8>],
        now: u64,
        st: HeaderOffer,
        budget: usize,
    ) -> R<Part> {
        // the budget never outlives the job, not even when the job panics
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            self.offer_headers_inner(peer, hbs, now, st, budget)
        }));
        self.slice = None;
        let r = match r {
            Ok(r) => r,
            Err(p) => std::panic::resume_unwind(p),
        };
        if r.is_err() {
            self.events.clear();
            self.fresh.clear();
        }
        r
    }

    fn offer_headers_inner(
        &mut self,
        peer: &Peer,
        hbs: &[Vec<u8>],
        now: u64,
        mut st: HeaderOffer,
        budget: usize,
    ) -> R<Part> {
        self.body_follows = false; // also after a call that ended in a panic
        if st.started {
            let mut ev = std::mem::take(&mut st.events);
            ev.append(&mut self.events);
            self.events = ev;
            self.fresh.extend(st.fresh.drain());
        } else {
            self.resume_pending(now)?;
            if hbs.len() > self.limits.max_headers_per_offer {
                let r = self.res("malformed", Some("TOO_MANY"), None);
                return Ok(Part::Done(self.finish(r)));
            }
            st.started = true;
        }
        let mut out = st.out.take().unwrap_or_else(|| Res::new("known"));
        self.slice = Some(budget);
        // Headers stored by an earlier job of this offer can be trimmed (`trim_side`) before a later
        // job: the rest then answers unknown_parent, as if the offer had been made in two.
        while !st.finished && st.next < hbs.len() {
            let (used, item) = match self.header_run(peer, hbs, st.next, now) {
                Ok(x) => x,
                Err(f) if f.0 == SLICE_USED => return Ok(self.more(st, out)),
                Err(f) => return Err(f),
            };
            st.next += used;
            out.costly |= item.costly;
            let status = item.status;
            if status == "accepted" {
                st.accepted = true;
                out.relay = out.relay || item.relay;
            } else if status != "known" {
                out.penalty += item.penalty;
                out.items.push(item);
                break;
            }
            out.items.push(item);
        }
        st.finished = true;
        let fail = out
            .items
            .iter()
            .find(|it| it.status != "accepted" && it.status != "known")
            .cloned();
        if let Some(f) = &fail {
            out.status = f.status;
            out.code = f.code.clone();
            out.id = f.id;
            out.want = f.want.clone();
        } else if st.accepted {
            out.status = "accepted";
        }
        if fail.is_none() {
            if let Some(last) = out.items.last() {
                out.id = last.id;
            }
        }
        // what the offer released goes on in the same budget; what is left waits for the next job
        match self.drain_releases(now) {
            Ok(()) => {}
            Err(f) if f.0 == SLICE_USED => return Ok(self.more(st, out)),
            Err(f) => return Err(f),
        }
        Ok(Part::Done(self.finish(out)))
    }

    /// The offer is handed back to go on in a later job.
    fn more(&mut self, mut st: HeaderOffer, out: Res) -> Part {
        st.out = Some(out);
        st.events = std::mem::take(&mut self.events);
        st.fresh = std::mem::take(&mut self.fresh);
        Part::More(st)
    }

    /// 02 §3.1 on one header, within the hashing this job has left. A header whose proof of work
    /// passed before costs nothing, so an offer that goes on in a later job (or is made again) does
    /// not repeat the hashing.
    fn pow_step(&mut self, hdr: &Header, hb: &[u8], bid: &Id) -> R<Result<(), BlockError>> {
        if self.pow_ok.contains_key(bid) {
            return Ok(Ok(()));
        }
        if let Some(left) = self.slice.as_mut() {
            if *left == 0 {
                return Err(Fault(SLICE_USED.into()));
            }
            *left -= 1;
        }
        self.pow_hashed += 1;
        let r = block::check_pow(&self.params, hdr, hb);
        if r.is_ok() {
            self.pow_ok.insert(*bid, ());
            while self.pow_ok.len() > 4 * self.limits.max_headers_per_offer {
                self.pow_ok.shift_remove_index(0);
            }
        }
        Ok(r)
    }

    /// How many proofs of work of headers the core has hashed so far.
    pub fn pow_checks(&self) -> u64 {
        self.pow_hashed
    }

    /// Length, decoding and 02 §2.1 to §2.3.
    fn pre(&self, hb: &[u8]) -> Result<(Header, Id), Res> {
        if hb.len() < HEADER_LEN {
            return Err(self.res("not_a_block", Some("E_SIZE"), None));
        }
        if hb.len() > HEADER_LEN {
            return Err(self.res("malformed", Some("HEADER_SIZE"), None));
        }
        check_unparented(&self.params, hb).map_err(|e| self.res("invalid_header", Some(e.code.as_str()), None))
    }

    /// 07 §2: over the bound, the leaf with the least chain work goes first (see the Python core).
    fn trim_side(&mut self) -> R<()> {
        let (mb, mbytes) = (self.limits.side_blocks, self.limits.side_bytes);
        if !self.side.over(mb, mbytes) {
            return Ok(());
        }
        let mut ahead = self.ahead_chain();
        loop {
            let over_bytes = self.side.size > mbytes;
            if !over_bytes && self.side.len() - ahead.len() <= mb {
                return Ok(());
            }
            let skip: HashSet<Id> = if over_bytes {
                self.fresh.clone()
            } else {
                self.fresh.union(&ahead).copied().collect()
            };
            let Some(leaf) = self.side.weakest_leaf(&skip) else {
                return Ok(());
            };
            self.ev(Event::new("side_trimmed").with_id("id", &leaf));
            self.forget(&leaf)?;
            if ahead.contains(&leaf) {
                ahead.retain(|a| self.side.contains(a));
            }
        }
    }

    fn ahead_chain(&self) -> HashSet<Id> {
        self.ahead_ids().into_iter().collect()
    }

    /// The kept branch with more work than the tip (its heaviest leaf and the ancestors kept here), lowest first.
    fn ahead_ids(&self) -> Vec<Id> {
        match self.side.heaviest() {
            Some(top) if self.side.work(&top).is_some_and(|w| w > self.tip.work) => self.side.chain_up(top),
            _ => Vec::new(),
        }
    }

    /// Takes the header at hbs[i], or the whole sequence that starts there. Returns (used, Res).
    fn header_run(&mut self, peer: &Peer, hbs: &[Vec<u8>], i: usize, now: u64) -> R<(usize, Res)> {
        let hb = &hbs[i];
        let (hdr, bid) = match self.pre(hb) {
            Ok(x) => x,
            Err(r) => return Ok((1, r)),
        };
        if let Some(rec) = self.get(&bid)? {
            if rec.status == st::INVALID {
                if rec.code.as_deref() == Some("CHECKPOINT") {
                    return Ok((1, self.res("checkpoint", Some("CHECKPOINT"), Some(bid))));
                }
                return Ok((1, self.res("invalid_known", rec.code.as_deref(), Some(bid))));
            }
            self.note_offer(&rec.id, peer);
            return Ok((1, Res::new("known").id(bid)));
        }
        if let Some((code, kind)) = self.bad.get(&bid).cloned() {
            let mut costly = false;
            if kind == BadKind::Version && i + 1 < hbs.len() {
                if let Some(parent) = self.get(&hdr.prev)? {
                    if parent.status != st::INVALID {
                        let v = self.view_of(&parent)?;
                        costly = self.version_probe(&parent, &hbs[i..], v)?;
                    }
                }
            }
            if kind == BadKind::Checkpoint {
                return Ok((1, self.res("checkpoint", Some(&code), Some(bid)).penalty(0)));
            }
            let mut r = self.res("invalid_header", Some(&code), Some(bid));
            r.costly = costly;
            return Ok((1, r));
        }
        if let Some(cp) = self.checkpoints.get(&hdr.height) {
            if *cp != bid {
                self.remember_bad(bid, "CHECKPOINT", BadKind::Checkpoint);
                return Ok((1, self.res("checkpoint", Some("CHECKPOINT"), Some(bid))));
            }
        }
        if self.far_seen.contains_key(&bid) && hdr.time > now.saturating_add(self.limits.future_keep) {
            return Ok((1, Res::new("too_far").id(bid)));
        }
        let Some(parent) = self.get(&hdr.prev)? else {
            if let Some((pc, pk)) = self.bad.get(&hdr.prev).cloned() {
                if pk == BadKind::Checkpoint || pk == BadKind::Parent {
                    self.remember_bad(bid, &pc, pk);
                    let r = if pk == BadKind::Checkpoint {
                        self.res("checkpoint", Some(&pc), Some(bid))
                    } else {
                        self.res("invalid_header", Some("E_PARENT"), Some(bid))
                    };
                    return Ok((1, r.penalty(0)));
                }
            }
            return Ok(self.take_orphan(peer, hbs, i, bid, &hdr));
        };
        if parent.status == st::INVALID {
            self.remember_bad(bid, "E_PARENT", BadKind::Parent);
            return Ok((1, self.res("invalid_header", Some("E_PARENT"), Some(bid))));
        }
        if hdr.time > now.saturating_add(self.limits.future_keep) {
            self.far_seen.insert(bid, ());
            while self.far_seen.len() > self.limits.far_seen {
                self.far_seen.shift_remove_index(0);
            }
            return Ok((1, Res::new("too_far").id(bid)));
        }
        if parent.id == self.tip.id {
            let r = self.single(peer, hb, &hdr, bid, &parent, now, &hbs[i..])?;
            return Ok((1, r));
        }
        self.fork_run(peer, hbs, i, &parent, now)
    }

    fn note_offer(&mut self, bid: &Id, peer: &Peer) {
        if let Some(m) = self.missing.get_mut(bid) {
            if peer.is_some() && m.from.len() < 16 {
                m.from.insert(peer.clone(), ());
            }
        }
    }

    /// 07 §5: a header with an unknown parent is kept in the bounded list; never a proof of work.
    fn take_orphan(&mut self, peer: &Peer, hbs: &[Vec<u8>], i: usize, bid: Id, hdr: &Header) -> (usize, Res) {
        let mut added = 0;
        let mut j = i;
        while j < hbs.len() && added < self.limits.orphans_per_peer {
            let (b2, p2) = if j > i {
                if hbs[j].len() != HEADER_LEN {
                    break;
                }
                let Ok((h2, b2)) = check_unparented(&self.params, &hbs[j]) else {
                    break;
                };
                if self.get(&b2).ok().flatten().is_some() {
                    break;
                }
                (b2, h2.prev)
            } else {
                (bid, hdr.prev)
            };
            if self.orphans.add(b2, peer.clone(), hbs[j].clone(), p2) {
                added += 1;
            }
            j += 1;
        }
        let mut r = Res::new("unknown_parent").id(bid);
        r.want = vec![hdr.prev];
        (hbs.len() - i, r)
    }

    /// One header that extends the tip; its epoch is the tip's or the next.
    fn single(
        &mut self,
        peer: &Peer,
        hb: &[u8],
        hdr: &Header,
        bid: Id,
        parent: &Arc<Hdr>,
        now: u64,
        rest: &[Vec<u8>],
    ) -> R<Res> {
        let view = self.view_of(parent)?;
        match verdict(check_header_opts(&self.params, hb, &view, false, false, false))? {
            Verdict::Ok(_) => {}
            Verdict::Bad(e) => {
                if e.code.as_str() == "E_VERSION" {
                    let run: Vec<Vec<u8>> = if rest.is_empty() {
                        vec![hb.to_vec()]
                    } else {
                        rest.to_vec()
                    };
                    let costly = self.version_probe(parent, &run, view)?;
                    if !self.bad.contains_key(&bid) {
                        self.remember_bad(bid, "E_VERSION", BadKind::Version);
                    }
                    let mut r = self.res("invalid_header", Some(e.code.as_str()), Some(bid));
                    r.costly = costly;
                    return Ok(r);
                }
                return Ok(self.res("invalid_header", Some(e.code.as_str()), Some(bid)));
            }
            _ => return Err(Fault("a header's parent view does not end in its parent".into())),
        }
        let w = parent.work.add(&unit_work(&hdr.target));
        let (ends, room) = match self.body_follows {
            true => (Vec::new(), 1), // its body comes with it: no room is made for it
            false => self.missing_room(1, &parent.id, hdr.height, &w)?,
        };
        if room == 0 {
            // too many headers wait for their bodies: this one is taken when they have come
            return Ok(Res::new("limited").code("MISSING_FULL").id(bid));
        }
        if let Err(e) = self.pow_step(hdr, hb, &bid)? {
            self.remember_bad(bid, e.code.as_str(), BadKind::Pow);
            return Ok(self.res("invalid_header", Some(e.code.as_str()), Some(bid)));
        }
        self.forget_ends(&ends)?;
        self.store_headers(peer, &[(hb.to_vec(), hdr.clone(), bid)], parent, now)?;
        Ok(Res::new("accepted").id(bid).relay(true))
    }

    /// Store passed headers in one transaction, then mark their bodies wanted.
    fn store_headers(&mut self, peer: &Peer, items: &[(Vec<u8>, Header, Id)], parent: &Hdr, now: u64) -> R<()> {
        let mut work = parent.work;
        let mut rows = Vec::new();
        let mut mx = self.max_unit;
        for (hb, hdr, bid) in items {
            let u = unit_work(&hdr.target);
            work = work.add(&u);
            if u > mx {
                mx = u;
            }
            rows.push((*bid, hdr.height, hdr.prev, hb.clone(), work));
        }
        let changed = mx != self.max_unit;
        let mxb = u33(&mx);
        self.store.tx(false, |s| {
            for (bid, h, prev, hb, w) in &rows {
                s.insert_header(bid, *h, prev, hb, w, st::HEADER, now, None)?;
            }
            if changed {
                s.set_meta("max_unit", &mxb)?;
            }
            Ok(())
        })?;
        self.max_unit = mx;
        for (bid, _, prev, hb, w) in rows {
            self.fresh.insert(bid);
            self.side.add(bid, prev, w, hb.len() as u64);
            self.tree.refresh(&self.store, &bid)?;
            self.missing.insert(bid, Missing::new(now, peer));
            self.release_queue.push_back(bid);
        }
        self.trim_side()
    }

    /// Room for `n` more headers without a body (`max_missing`), for headers that would end at
    /// `height` with chain work `work`. Over the bound, the far ends of other branches make room,
    /// least work first: a branch with less work than the new headers from its far end down, any
    /// other branch only above `height`, and only when at that height it has no more work than the
    /// new headers. A far end is a header without a body that no kept header builds on, taken with
    /// the ancestors that only it builds on. Never `parent` (the header being extended) nor a header
    /// this offer took. Returns those cuts (their lowest header) and how many of the `n` fit.
    fn missing_room(&self, n: usize, parent: &Id, height: u64, work: &U512) -> R<(Vec<Id>, usize)> {
        let max = self.limits.max_missing;
        let mut free = max.saturating_sub(self.missing.len());
        let mut ends = Vec::new();
        if free >= n {
            return Ok((ends, n));
        }
        let items = &self.side.items;
        let mut kids: HashMap<Id, usize> = HashMap::new();
        for e in items.values() {
            *kids.entry(e.parent).or_insert(0) += 1;
        }
        let keep = |b: &Id| b == parent || self.fresh.contains(b);
        let far_end = |b: &Id, kids: &HashMap<Id, usize>| {
            !kids.get(b).is_some_and(|k| *k > 0) && self.missing.contains_key(b) && !keep(b)
        };
        // least work first; of equal work the one taken last
        let mut heap: BinaryHeap<Reverse<(U512, Reverse<usize>, Id)>> = BinaryHeap::new();
        for (i, (b, e)) in items.iter().enumerate() {
            if far_end(b, &kids) {
                heap.push(Reverse((e.work, Reverse(i), *b)));
            }
        }
        while free < n {
            let Some(Reverse((w, _, leaf))) = heap.pop() else {
                break;
            };
            let Some(top) = self.get(&leaf)?.map(|r| r.height) else {
                continue;
            };
            // how far down this branch may be cut
            let floor = if w < *work {
                0
            } else {
                if top <= height {
                    continue;
                }
                let (mut a, mut h) = (leaf, top);
                while h > height {
                    match items.get(&a) {
                        Some(e) => (a, h) = (e.parent, h - 1),
                        None => break,
                    }
                }
                // a branch that starts above `height` is the node's own chain at that height, with
                // at most the tip's work there; the new headers have more than the tip (each caller
                // checked it), so such a branch never has more work at that height
                if h == height && items.get(&a).is_some_and(|e| e.work > *work) {
                    continue; // at that height it has more work than the new headers
                }
                height
            };
            let (mut low, mut h) = (leaf, top);
            free += 1;
            while free < n && h > floor + 1 {
                let up = items[&low].parent;
                if keep(&up) || !self.missing.contains_key(&up) || kids.get(&up) != Some(&1) {
                    break;
                }
                (low, h) = (up, h - 1);
                free += 1;
            }
            ends.push(low);
            // what the cut leaves becomes a far end when nothing else builds on it
            let up = items[&low].parent;
            if let Some(k) = kids.get_mut(&up) {
                *k -= 1;
            }
            if let Some(e) = items.get(&up) {
                if far_end(&up, &kids) {
                    heap.push(Reverse((e.work, Reverse(items.get_index_of(&up).unwrap_or(0)), up)));
                }
            }
        }
        Ok((ends, free.min(n)))
    }

    fn forget_ends(&mut self, ends: &[Id]) -> R<()> {
        for e in ends {
            self.ev(Event::new("side_trimmed").with_id("id", e));
            self.forget(e)?;
        }
        Ok(())
    }

    /// A sequence that forks off a stored block (07 §2, B-3).
    fn fork_run(&mut self, peer: &Peer, hbs: &[Vec<u8>], i: usize, parent: &Arc<Hdr>, now: u64) -> R<(usize, Res)> {
        let p = self.params.clone();
        let tip = self.tip.clone();
        let (fork, _) = self.tree.fork_of(&self.store, parent)?;
        let fork = fork.ok_or_else(|| Fault("a stored header does not descend from the first block".into()))?;
        // (1) the fork is where the reorg limit still lets the node leave its chain
        let own = tip.work.sub(&fork.work);
        if !self.catching_up() && self.limits.reorg_refused(&own, &fork.unit_work()) {
            let bid = codec::block_id(&p, &hbs[i][..HEADER_LEN]);
            let key = json!(crate::hex(&fork.id));
            let already = self.alarms.iter().any(|a| a.kind == "reorg" && a.key == key);
            if !already && self.deep_fork_has_pow(&p, parent, &hbs[i..], &tip.work, now)? {
                self.alarm(
                    "reorg",
                    "a chain forks off deeper than the reorg limit".into(),
                    key,
                    None,
                );
            }
            return Ok((1, Res::new("refused_deep").code("REORG_LIMIT").id(bid)));
        }
        // (2) 02 §2 on the whole sequence, without any proof of work
        let mut run: Vec<(Vec<u8>, Header, Id)> = Vec::new();
        let mut view = self.view_of(parent)?;
        let mut cur_parent = parent.id;
        let mut j = i;
        while j < hbs.len() && run.len() < self.limits.max_headers_per_offer {
            let hb = &hbs[j];
            if hb.len() != HEADER_LEN {
                break;
            }
            let Ok((hdr, bid)) = check_unparented(&p, hb) else {
                break;
            };
            if hdr.prev != cur_parent || self.get(&bid)?.is_some() {
                break;
            }
            if let Some(cp) = self.checkpoints.get(&hdr.height) {
                if *cp != bid {
                    self.remember_bad(bid, "CHECKPOINT", BadKind::Checkpoint);
                    return Ok((hbs.len() - i, self.res("checkpoint", Some("CHECKPOINT"), Some(bid))));
                }
            }
            if hdr.time > now.saturating_add(self.limits.future_keep) {
                return Ok((hbs.len() - i, Res::new("too_far").id(bid)));
            }
            match verdict(check_header_opts(&p, hb, &view, false, false, false))? {
                Verdict::Ok(_) => {}
                Verdict::Bad(e) => {
                    if e.code.as_str() == "E_VERSION" {
                        let mut probe: Vec<Vec<u8>> = run.iter().map(|r| r.0.clone()).collect();
                        probe.extend(hbs[j..].iter().cloned());
                        let pv = self.view_of(parent)?;
                        let costly = self.version_probe(parent, &probe, pv)?;
                        let mut r = self.res("invalid_header", Some(e.code.as_str()), Some(bid));
                        r.costly = costly;
                        return Ok((hbs.len() - i, r));
                    }
                    return Ok((
                        hbs.len() - i,
                        self.res("invalid_header", Some(e.code.as_str()), Some(bid)),
                    ));
                }
                _ => return Err(Fault("a header's parent view does not end in its parent".into())),
            }
            view = extended(&p, &view, bid, hdr.time, hdr.target);
            cur_parent = bid;
            run.push((hb.clone(), hdr, bid));
            j += 1;
        }
        if run.is_empty() {
            return Ok((1, self.res("malformed", Some("SEQUENCE"), None)));
        }
        // (3) the chain work the sequence would have
        let mut total = parent.work;
        for (_, h, _) in &run {
            total = total.add(&unit_work(&h.target));
        }
        if total <= tip.work {
            return Ok((run.len(), Res::new("dropped").id(run.last().unwrap().2)));
        }
        // the headers without a body are bounded: what does not fit now is taken when bodies have
        // come, and only a part that still puts the branch ahead is kept on its own
        let used = run.len();
        let top = run.last().unwrap().1.height;
        let (mut ends, mut room) = match self.body_follows {
            true => (Vec::new(), run.len()), // its body comes with it: no room is made for it
            false => self.missing_room(run.len(), &parent.id, top, &total)?,
        };
        let mut rounds = 0;
        while room < run.len() {
            // judged again for the part that fits, which ends lower and has less work
            let first_left = run[room].2;
            run.truncate(room);
            let mut kept = parent.work;
            for (_, h, _) in &run {
                kept = kept.add(&unit_work(&h.target));
            }
            if run.is_empty() || kept <= tip.work {
                return Ok((used, Res::new("limited").code("MISSING_FULL").id(first_left)));
            }
            rounds += 1;
            if rounds == CUT_ROUNDS {
                break; // the room made for the longer part holds this one
            }
            let top = run.last().unwrap().1.height;
            (ends, room) = self.missing_room(run.len(), &parent.id, top, &kept)?;
        }
        // (4) the proofs of work, in order; the first failure drops the whole sequence
        for (hb, hdr, bid) in &run {
            if let Err(e) = self.pow_step(hdr, hb, bid)? {
                self.remember_bad(*bid, e.code.as_str(), BadKind::Pow);
                return Ok((used, self.res("invalid_header", Some(e.code.as_str()), Some(*bid))));
            }
        }
        // (5) store them; their bodies are wanted
        self.forget_ends(&ends)?;
        self.store_headers(peer, &run, parent, now)?;
        Ok((run.len(), Res::new("accepted").id(run.last().unwrap().2).relay(true)))
    }

    /// The version alarm (07 §5, B-9): headers from `parent` on of which the first failed only 02 §2.5.
    /// It costs no points (07 §5). A header whose proof of work fails here is remembered, so it is
    /// never hashed again; true if one failed in this call (the work its sender made the node do).
    fn version_probe(&mut self, parent: &Arc<Hdr>, hbs: &[Vec<u8>], view: HeaderChain) -> R<bool> {
        let p = self.params.clone();
        let mut work = parent.work;
        let mut v = view;
        let mut run = Vec::new();
        for hb in hbs.iter().take(self.limits.max_headers_per_offer) {
            let Verdict::Ok((hdr, bid)) = verdict(check_header_opts(&p, hb, &v, false, false, true))? else {
                break;
            };
            work = work.add(&unit_work(&hdr.target));
            v = extended(&p, &v, bid, hdr.time, hdr.target);
            run.push((hb, hdr, bid, work));
        }
        if work <= self.tip.work {
            return Ok(false);
        }
        let mut best = parent.work;
        let mut failed = false;
        for (hb, hdr, bid, w) in run {
            if !self.version_seen.contains_key(&bid) {
                if matches!(self.bad.get(&bid), Some((_, BadKind::Pow | BadKind::VersionPow))) {
                    break;
                }
                if self.pow_step(&hdr, hb, &bid)?.is_err() {
                    self.remember_bad(bid, "E_VERSION", BadKind::VersionPow);
                    failed = true;
                    break;
                }
                self.version_seen.insert(bid, ());
                while self.version_seen.len() > self.limits.bad_headers {
                    self.version_seen.shift_remove_index(0);
                }
            }
            best = w;
        }
        if best > self.version_work {
            self.version_work = best;
        }
        self.version_update();
        Ok(failed)
    }

    /// The headers stored since the last drain: what waited for them takes the normal path (07 §5).
    fn drain_releases(&mut self, now: u64) -> R<()> {
        let mut guard = 0;
        while guard < 10000 {
            let Some(bid) = self.release_queue.front().copied() else {
                break;
            };
            guard += 1;
            // a header that is gone again (forgotten, or trimmed since) has nothing to release; what
            // waited for it keeps waiting, and it is queued again if it is stored again
            if self.get(&bid)?.is_none() {
                self.release_queue.pop_front();
                continue;
            }
            // the orphan stays listed until it is dealt with, so that a job that runs out of hashing
            // leaves everything where it was
            let Some((oid, o)) = self.orphans.first_child(&bid) else {
                self.release_queue.pop_front();
                continue;
            };
            let (_, item) = self.header_run(&o.peer, std::slice::from_ref(&o.hb), 0, now)?;
            self.orphans.drop_entry(&oid);
            if item.status == "unknown_parent" {
                // its parent is gone (trimmed): it waits again, as it did when it was taken out first
                self.orphans.add(oid, o.peer, o.hb, o.parent);
                // (unknown_parent cannot happen while the header is still stored, so popping it here is
                // only defensive)
                self.release_queue.pop_front();
            }
        }
        Ok(())
    }

    // ------------------------------------------------------------ offer_block / offer_body

    pub fn offer_block(&mut self, peer: &Peer, block: &[u8], now: u64) -> R<Res> {
        self.slice = None;
        let r = self.offer_block_inner(peer, block, now);
        self.guard(r)
    }

    fn offer_block_inner(&mut self, peer: &Peer, bb: &[u8], now: u64) -> R<Res> {
        self.body_follows = false; // also after a call that ended in a panic
        self.resume_pending(now)?;
        if bb.len() < HEADER_LEN {
            let r = self.res("not_a_block", Some("E_SIZE"), None);
            return Ok(self.finish(r));
        }
        let (hb, body) = bb.split_at(HEADER_LEN);
        let bid = match self.pre(hb) {
            Ok((_, b)) => b,
            Err(r) => return Ok(self.finish(r)),
        };
        let rec = match self.get(&bid)? {
            Some(r) => r,
            None => {
                self.body_follows = true;
                let r = self.header_run(peer, &[hb.to_vec()], 0, now);
                self.body_follows = false;
                let (_, item) = r?;
                self.drain_releases(now)?;
                if item.status != "accepted" {
                    return Ok(self.finish(item));
                }
                match self.get(&bid)? {
                    Some(r) => r,
                    None => {
                        let r = Res::new("dropped").id(bid);
                        return Ok(self.finish(r));
                    }
                }
            }
        };
        let r = self.take_body(peer, &rec, body, now)?;
        if self.fresh.contains(&bid) && self.missing.contains_key(&bid) && self.missing.len() > self.limits.max_missing
        {
            // taken past the bound for its body, which did not belong to it
            self.forget(&bid)?;
        }
        Ok(self.finish(r))
    }

    pub fn offer_body(&mut self, peer: &Peer, block_id: &Id, body: &[u8], now: u64) -> R<Res> {
        let r = self.offer_body_inner(peer, block_id, body, now);
        self.guard(r)
    }

    fn offer_body_inner(&mut self, peer: &Peer, block_id: &Id, body: &[u8], now: u64) -> R<Res> {
        self.resume_pending(now)?;
        let Some(rec) = self.get(block_id)? else {
            let r = Res::new("unknown_header").id(*block_id);
            return Ok(self.finish(r));
        };
        let r = self.take_body(peer, &rec, body, now)?;
        Ok(self.finish(r))
    }

    /// A body for a header that passed 02 §2 and §3: 02 §4 first, then what the parent allows.
    /// True when a refused deep fork is a syntactically valid header sequence claiming more chain work
    /// than `tip_work` whose first `DEEP_ALARM_POW` headers carry real proof of work. Checks the
    /// lightweight total-work bound first and validates/PoW-checks `tail[0..DEEP_ALARM_POW]` BEFORE
    /// running `check_header_opts` on the rest of `tail`, preventing both zero-PoW alarm spoofing and
    /// core-thread validation amplification.
    fn deep_fork_has_pow(
        &mut self,
        p: &Params,
        parent: &Arc<Hdr>,
        tail: &[Vec<u8>],
        tip_work: &U512,
        now: u64,
    ) -> R<bool> {
        const DEEP_ALARM_POW: usize = 4;
        let mut bound = parent.work;
        let mut prev_id = parent.id;
        let mut count = 0usize;
        for hb in tail {
            if count >= self.limits.max_headers_per_offer || hb.len() != HEADER_LEN {
                break;
            }
            let Ok((hdr, bid)) = check_unparented(p, hb) else {
                break;
            };
            if hdr.prev != prev_id || self.get(&bid)?.is_some() {
                break;
            }
            if hdr.time > now.saturating_add(self.limits.future_keep) {
                return Ok(false);
            }
            bound = bound.add(&unit_work(&hdr.target));
            prev_id = bid;
            count += 1;
        }
        if count == 0 || bound <= *tip_work {
            return Ok(false);
        }
        let pow_need = count.min(DEEP_ALARM_POW);
        let mut view = self.view_of(parent)?;
        let mut total = parent.work;
        for (idx, hb) in tail[..count].iter().enumerate() {
            let (hdr, bid) = check_unparented(p, hb).map_err(|_| Fault("prechecked header".into()))?;
            if !matches!(
                verdict(check_header_opts(p, hb, &view, false, false, false))?,
                Verdict::Ok(_)
            ) {
                return Ok(false);
            }
            if idx < pow_need {
                if self.pow_step(&hdr, hb, &bid)?.is_err() {
                    return Ok(false);
                }
            }
            total = total.add(&unit_work(&hdr.target));
            view = extended(p, &view, bid, hdr.time, hdr.target);
        }
        Ok(total > *tip_work)
    }

    fn take_body(&mut self, _peer: &Peer, rec: &Arc<Hdr>, body: &[u8], now: u64) -> R<Res> {
        if rec.status == st::INVALID {
            return Ok(self.res("invalid_known", rec.code.as_deref(), Some(rec.id)));
        }
        if rec.status == st::VALID || self.store.has_body(&rec.id)? {
            return Ok(Res::new("known").id(rec.id));
        }
        let hdr = Header::decode(&rec.raw).map_err(|e| Fault(e.0.into()))?;
        match block::check_body(&self.params, &hdr, body) {
            Ok(_) => {}
            Err(ApplyError::Block(e)) => return Ok(self.res("wrong_body", Some(e.code.as_str()), Some(rec.id))),
            Err(e) => return Err(Fault(e.to_string())),
        }
        // 07 §1: a block ahead of the clock is held, not connected
        if rec.time > now.saturating_add(self.limits.future_limit) {
            return self.hold(rec, body, now);
        }
        let parent = self.tree.must(&self.store, &rec.parent)?;
        if parent.status == st::VALID {
            let mut res = self.connect(rec, body, now)?;
            res.relay = res.status == "accepted" && self.tip.id == rec.id;
            return Ok(res);
        }
        if parent.status == st::INVALID {
            self.mark_invalid(rec, "E_PARENT", "E_PARENT")?;
            return Ok(self.res("invalid_header", Some("E_PARENT"), Some(rec.id)));
        }
        // V-8: the parent is not fully checked: 2.1 to 5.7 now, the rest when its state exists
        let view = self.view_of(&parent)?;
        let mut block = rec.raw.clone();
        block.extend_from_slice(body);
        let first = self.states.first.clone();
        match verdict(apply_block_ex(
            &self.params,
            &first,
            &view,
            &block,
            ParentIs::Pending,
            true,
            None,
        ))? {
            Verdict::PendingParent => {
                self.put_body(rec, body)?;
                Ok(Res::new("pending_parent").id(rec.id))
            }
            Verdict::Bad(e) => self.block_failed(rec, e),
            _ => Err(Fault("a block was valid without a state".into())),
        }
    }

    fn put_body(&mut self, rec: &Hdr, body: &[u8]) -> R<()> {
        self.store.tx(false, |s| s.put_body(&rec.id, body))?;
        self.side.set_size(&rec.id, (rec.raw.len() + body.len()) as u64);
        self.missing.shift_remove(&rec.id);
        for pi in self.peers.values_mut() {
            pi.asked.remove(&rec.id);
        }
        self.trim_side()
    }

    fn hold(&mut self, rec: &Hdr, body: &[u8], now: u64) -> R<Res> {
        if !self.held.contains(&rec.id) {
            self.put_body(rec, body)?;
        }
        if !self.hold_existing(rec, now)? {
            return Ok(Res::new("hold_full").id(rec.id));
        }
        Ok(Res::new("held").id(rec.id))
    }

    /// Add an already-stored body to the future-hold set, cleaning up any evicted entry's stored body,
    /// side-branch size accounting, stale peer ask records, and bounded `missing` admission.
    /// Returns `false` when `rec` itself was evicted (`hold_full`) or already trimmed from storage.
    fn hold_existing(&mut self, rec: &Hdr, now: u64) -> R<bool> {
        if self.get(&rec.id)?.is_none() {
            return Ok(false);
        }
        if let Some(dropped) = self.held.add(rec.id, rec.time) {
            self.store.tx(false, |s| s.drop_body(&dropped))?;
            for pi in self.peers.values_mut() {
                pi.asked.remove(&dropped);
            }
            if let Some(r) = self.get(&dropped)? {
                self.side.set_size(&dropped, r.raw.len() as u64);
                if r.status == st::HEADER {
                    let (cuts, room) = self.missing_room(1, &r.parent, r.height, &r.work)?;
                    if room > 0 {
                        self.forget_ends(&cuts)?;
                        if self.get(&dropped)?.is_some_and(|x| x.status == st::HEADER) {
                            self.missing.shift_remove(&dropped);
                            self.missing.insert(dropped, Missing::new(now, &None));
                        }
                    } else {
                        self.forget(&dropped)?;
                    }
                }
            }
            if dropped == rec.id {
                return Ok(false);
            }
        }
        Ok(true)
    }

    fn block_failed(&mut self, rec: &Hdr, e: BlockError) -> R<Res> {
        let code = e.code.as_str();
        match e.outcome() {
            Outcome::WrongBody => Ok(self.res("wrong_body", Some(code), Some(rec.id))),
            Outcome::InvalidHeader => {
                self.mark_invalid(rec, code, "E_PARENT")?;
                Ok(self.res("invalid_header", Some(code), Some(rec.id)))
            }
            _ => {
                self.mark_invalid(rec, code, "E_PARENT")?;
                Ok(self.res("invalid_block", Some(code), Some(rec.id)))
            }
        }
    }

    /// Remembered for good, with its code; everything built on it is E_PARENT (V-3).
    pub fn mark_invalid(&mut self, rec: &Hdr, code: &str, child_code: &str) -> R<()> {
        let ids = self.descendants(&rec.id)?;
        let rid = rec.id;
        self.store.tx(false, |s| {
            for b in &ids {
                s.set_status(b, st::INVALID, Some(if *b == rid { code } else { child_code }))?;
                s.drop_body(b)?;
            }
            Ok(())
        })?;
        for b in &ids {
            self.side.remove(b);
            self.tree.refresh(&self.store, b)?;
            self.missing.shift_remove(b);
            self.held.remove(b);
        }
        Ok(())
    }

    /// Forget a header and everything built on it (07 §5); it can be learned again.
    fn forget(&mut self, bid: &Id) -> R<()> {
        let ids = self.descendants(bid)?;
        self.store.tx(false, |s| {
            for b in &ids {
                s.delete_header(b)?;
            }
            Ok(())
        })?;
        for b in &ids {
            self.side.remove(b);
            self.tree.drop_id(b);
            self.missing.shift_remove(b);
            self.held.remove(b);
            for pi in self.peers.values_mut() {
                pi.asked.remove(b);
            }
        }
        Ok(())
    }

    // ------------------------------------------------------------ connecting a block

    fn connect(&mut self, rec: &Arc<Hdr>, body: &[u8], now: u64) -> R<Res> {
        let res = self.connect_one(rec, body, now)?;
        if res.status == "accepted" {
            self.connect_children(rec, now)?;
        }
        Ok(res)
    }

    fn connect_children(&mut self, rec: &Hdr, now: u64) -> R<()> {
        let mut queue = VecDeque::from([rec.id]);
        let mut guard = 0;
        while guard < 100000 {
            let Some(pid) = queue.pop_front() else { break };
            guard += 1;
            for c in self.tree.children(&self.store, &pid)? {
                if c.status != st::HEADER || !self.store.has_body(&c.id)? {
                    continue;
                }
                if c.time > now.saturating_add(self.limits.future_limit) {
                    if !self.held.contains(&c.id) {
                        self.hold_existing(&c, now)?;
                    }
                    continue;
                }
                self.held.remove(&c.id);
                let body = self.store.body(&c.id)?.unwrap_or_default();
                let r = self.connect_one(&c, &body, now)?;
                if r.status == "accepted" {
                    queue.push_back(c.id);
                }
            }
        }
        Ok(())
    }

    fn connect_one(&mut self, rec: &Arc<Hdr>, body: &[u8], now: u64) -> R<Res> {
        let p = self.params.clone();
        let parent = self.tree.must(&self.store, &rec.parent)?;
        let pstate = self.states.get(&p, &self.store, &self.tree, &parent)?;
        let view = self.view_of(&parent)?;
        let mut block = rec.raw.clone();
        block.extend_from_slice(body);
        match verdict(apply_block_ex(&p, &pstate, &view, &block, ParentIs::Known, true, None))? {
            Verdict::Ok(a) => {
                self.commit_valid(rec, body, Arc::new(a.state), now)?;
                Ok(Res::new("accepted").id(rec.id).relay(true))
            }
            Verdict::Bad(e) => self.block_failed(rec, e),
            _ => Err(Fault("a block's parent view does not end in its parent".into())),
        }
    }

    fn commit_valid(&mut self, rec: &Arc<Hdr>, body: &[u8], state: Arc<State>, now: u64) -> R<()> {
        let p = self.params.clone();
        let tip = self.tip.clone();
        let mut becomes_best = rec.work > tip.work; // B-1: on equal work the first chain stays
        let mut fork: Option<Arc<Hdr>> = None;
        let mut path: Vec<Arc<Hdr>> = Vec::new();
        if becomes_best {
            if rec.parent == tip.id {
                fork = Some(self.tree.must(&self.store, &tip.id)?);
                path = vec![rec.clone()];
            } else {
                let (f, pa) = self.tree.fork_of(&self.store, rec)?;
                let f = f.ok_or_else(|| Fault("a block does not descend from the first block".into()))?;
                let own = tip.work.sub(&f.work);
                if !self.catching_up() && self.limits.reorg_refused(&own, &f.unit_work()) {
                    self.alarm(
                        "reorg",
                        "a chain with more work forks off deeper than the reorg limit".into(),
                        json!(crate::hex(&f.id)),
                        None,
                    );
                    becomes_best = false;
                }
                fork = Some(f);
                path = pa;
            }
        }
        if becomes_best {
            // more than one block on top of the old tip (a switch of branch, or a stored branch that
            // grows past it) may pass over a multiple of the interval: checked as well
            self.check_fresh_root(rec, &state, rec.parent != tip.id)?;
        }
        let fname = if becomes_best {
            self.states.write_file(&p, &self.store, &self.limits, rec, &state)?
        } else {
            None
        };
        let mut rolled: Vec<Id> = Vec::new();
        if becomes_best {
            let f = fork.as_ref().unwrap();
            if f.id != tip.id {
                for h in f.height + 1..=tip.height {
                    if let Some(b) = self.store.best_id(h)? {
                        rolled.push(b);
                    }
                }
            }
        }
        let path_ids: Vec<Id> = path.iter().map(|r| r.id).collect();
        let fork_h = fork.as_ref().map(|f| f.height as i64).unwrap_or(0);
        // the transactions of every block that joins the best chain, for the lookup by transaction id
        let mut indexed: Vec<(u64, Vec<Id>)> = Vec::new();
        if becomes_best {
            for r in &path {
                let ids = if r.id == rec.id {
                    self.txids_in(&rec.raw, body)?
                } else {
                    self.txids_stored(&r.id)?
                };
                indexed.push((r.height, ids));
            }
        }
        self.store.tx(true, |s| {
            s.put_body(&rec.id, body)?;
            s.set_status(&rec.id, st::VALID, None)?;
            if becomes_best {
                s.set_best(fork_h, &path_ids)?;
                for (h, ids) in &indexed {
                    s.txindex_add(*h, ids)?;
                }
                s.txindex_mark(rec.height, &rec.id)?;
                if let Some(n) = &fname {
                    s.add_statefile(&rec.id, rec.height, n)?;
                }
            }
            Ok(())
        })?;
        self.tree.refresh(&self.store, &rec.id)?;
        self.missing.shift_remove(&rec.id);
        self.held.remove(&rec.id);
        if !becomes_best {
            self.side.set_size(&rec.id, (rec.raw.len() + body.len()) as u64);
            self.states.remember_side(rec.id, state);
            return self.trim_side();
        }
        for r in &path {
            self.side.remove(&r.id); // on the best chain now: never trimmed
        }
        for bid in &rolled {
            let r = self.tree.must(&self.store, bid)?;
            let n = r.raw.len() + self.store.body(bid)?.map_or(0, |b| b.len());
            self.side.add(*bid, r.parent, r.work, n as u64);
        }
        let old = tip;
        let new = self.tree.must(&self.store, &rec.id)?;
        self.tip = Arc::new(Tip {
            id: new.id,
            height: new.height,
            time: new.time,
            work: new.work,
            header: new.raw.clone(),
            state: state.clone(),
        });
        if let Some(n) = fname.clone() {
            self.states.listed(rec, n);
        }
        if rec.parent == old.id {
            self.states.set_tip(self.limits.keep_states, &new, state.clone());
        } else {
            self.states
                .rebuild_window(&p, &self.store, &self.tree, &self.limits, &new, state.clone())?;
        }
        let f = fork.unwrap();
        let depth = old.height.saturating_sub(f.height);
        if depth > 0 {
            self.ev(Event::new("reorg")
                .with("depth", depth)
                .with_id("fork", &f.id)
                .with_id("old_tip", &old.id));
        }
        self.ev(Event::new("tip").with_id("id", &new.id).with("height", new.height));
        self.on_new_tip(old.height, &path, &rolled, now)?;
        if !self.version_work.is_zero() {
            self.version_update();
        }
        if fname.is_some() {
            self.prune_files()?;
        }
        self.trim_side()
    }

    /// 05 §4: every `fresh_root_every` blocks, and whenever the tip moves by more than one block
    /// (`jumped`: a switch of branch, or a stored branch that grows past the old tip), the root of
    /// the new tip's state is worked out again from nothing (every remembered hash ignored) and
    /// compared with the root the tip's header commits to, which the rules matched against the
    /// remembered hashes when they applied the block. A difference means the node's own state can
    /// no longer be trusted: a fault, before the block becomes the tip, so the node stops rather
    /// than serve that state.
    fn check_fresh_root(&self, rec: &Hdr, state: &State, jumped: bool) -> R<()> {
        if !jumped && !rec.height.is_multiple_of(self.limits.fresh_root_every.max(1)) {
            return Ok(());
        }
        if state_root_fresh(&self.params, state)[..] != rec.raw[146..178] {
            return Err(Fault(format!(
                "the state after block {} at height {}, worked out from nothing, does not have the root \
                 its header commits to: the node's remembered state hashes cannot be trusted",
                crate::hex(&rec.id),
                rec.height
            )));
        }
        Ok(())
    }

    fn txs_of(&self, bid: &Id) -> R<Vec<Tx>> {
        let r = self.tree.must(&self.store, bid)?;
        let body = self.store.body(bid)?.unwrap_or_default();
        let mut b = r.raw.clone();
        b.extend_from_slice(&body);
        let (_, body) = block::decode_block(&self.params, &b)
            .map_err(|e| Fault(format!("a stored block does not decode: {}", e.0)))?;
        Ok(body.txs)
    }

    /// The ids of the transactions of a block, from its header and body bytes.
    fn txids_in(&self, header: &[u8], body: &[u8]) -> R<Vec<Id>> {
        let mut b = header.to_vec();
        b.extend_from_slice(body);
        let (_, body) =
            block::decode_block(&self.params, &b).map_err(|e| Fault(format!("a block does not decode: {}", e.0)))?;
        Ok(body.txs.iter().map(|t| t.txid(&self.params)).collect())
    }

    /// The same for a block that the store holds.
    fn txids_stored(&self, bid: &Id) -> R<Vec<Id>> {
        let row = self
            .store
            .header(bid)?
            .ok_or_else(|| Fault("a block of the best chain has no header".into()))?;
        let body = self.store.body(bid)?.unwrap_or_default();
        self.txids_in(&row.raw, &body)
    }

    /// At start: the lookup by transaction id is brought up to the tip of the best chain. A data folder
    /// that has none yet (or that another node moved on, or whose chain was cut back) gets it made from
    /// the blocks it holds; one that is complete up to a block still on the best chain only adds what
    /// came after. A stop in the middle is picked up where the last piece ended.
    fn txindex_catch_up(&mut self) -> R<()> {
        const PIECE: u64 = 256;
        let Some((tip_h, _)) = self.store.best_tip()? else {
            return Ok(());
        };
        let mut from = self.g0.saturating_add(1);
        match self.store.txindex_marked()? {
            Some((h, id)) if self.store.best_id(h)? == Some(id) => {
                from = h.saturating_add(1);
                self.store.tx(false, |s| {
                    s.txindex_forget(Some(h))?;
                    s.txindex_mark(h, &id)
                })?;
            }
            _ => self.store.tx(false, |s| s.txindex_forget(None))?,
        }
        while from <= tip_h {
            let to = tip_h.min(from.saturating_add(PIECE - 1));
            let ids = self.store.best_range(from, to)?;
            let mut got: Vec<(u64, Vec<Id>)> = Vec::with_capacity(ids.len());
            for (h, bid) in &ids {
                got.push((*h, self.txids_stored(bid)?));
            }
            let Some((last_h, last_id)) = ids.last().copied() else {
                return Err(Fault("the best chain has a gap".into()));
            };
            self.store.tx(false, |s| {
                for (h, t) in &got {
                    s.txindex_add(*h, t)?;
                }
                s.txindex_mark(last_h, &last_id)
            })?;
            from = last_h.saturating_add(1);
        }
        Ok(())
    }

    /// Where a transaction is on the best chain: (height, block id). None if it is in no block of it.
    pub fn tx_on_best(&self, txid: &Id) -> R<Option<(u64, Id)>> {
        let Some(h) = self.store.txindex_height(txid)? else {
            return Ok(None);
        };
        Ok(self.store.best_id(h)?.map(|b| (h, b)))
    }

    /// Hooks that follow a new tip: the waiting list (B-5, W-8).
    fn on_new_tip(&mut self, old_height: u64, path: &[Arc<Hdr>], rolled: &[Id], now: u64) -> R<()> {
        let mut path_txs = Vec::new();
        for r in path {
            path_txs.extend(self.txs_of(&r.id)?);
        }
        let rolled_txs = if rolled.is_empty() {
            None
        } else {
            let mut v = Vec::new();
            for b in rolled {
                v.extend(self.txs_of(b)?);
            }
            Some(v)
        };
        let tip = self.tip.clone();
        let next = offer::next_state(&self.params, &tip.state, tip.height);
        let t = TipRef {
            p: &self.params,
            lim: &self.limits,
            state: &tip.state,
            next: &next,
            height: tip.height,
            time: tip.time,
        };
        let evs = self.waiting.on_new_tip(&t, old_height, &path_txs, rolled_txs, Some(now))?;
        self.events.extend(evs);
        Ok(())
    }

    // ------------------------------------------------------------ state files and their pruning (ST-3)

    /// The lowest height at which a reorg can still leave the best chain.
    pub fn lowest_fork_height(&self) -> R<u64> {
        let tip = &self.tip;
        if self.catching_up() {
            return Ok(self.g0);
        }
        let mut lowest = tip.height;
        let mut hi = tip.height as i64;
        while hi >= self.g0 as i64 {
            let lo = (self.g0 as i64).max(hi - 511);
            for (h, w, raw) in self.store.best_chain_desc(lo as u64, hi as u64)? {
                let own = tip.work.sub(&w);
                if self.limits.reorg_refused(&own, &self.max_unit) {
                    return Ok(lowest);
                }
                if !self.limits.reorg_refused(&own, &unit_work(&target_of(&raw))) {
                    lowest = h;
                }
            }
            hi = lo - 1;
        }
        Ok(lowest)
    }

    fn prune_files(&mut self) -> R<()> {
        let l = self.lowest_fork_height()?;
        let mut best = Vec::new();
        for (i, (h, n)) in &self.states.files {
            if self.store.best_id(*h)? == Some(*i) {
                best.push((*h, *i, n.clone()));
            }
        }
        let mut keep: HashSet<Id> = best.iter().filter(|x| x.0 > l).map(|x| x.1).collect();
        if let Some(m) = best
            .iter()
            .filter(|x| x.0 <= l)
            .max_by(|a, b| (a.0, a.1).cmp(&(b.0, b.1)))
        {
            keep.insert(m.1);
        }
        let drop: Vec<(Id, String)> = self
            .states
            .files
            .iter()
            .filter(|(i, _)| !keep.contains(*i))
            .map(|(i, (_, n))| (*i, n.clone()))
            .collect();
        if drop.is_empty() {
            return Ok(());
        }
        self.store.tx(false, |s| {
            for (i, _) in &drop {
                s.drop_statefile(i)?;
            }
            Ok(())
        })?;
        for (i, n) in drop {
            self.states.files.remove(&i);
            self.states.bad_files.remove(&i);
            self.store.remove_file(&n)?;
        }
        Ok(())
    }

    // ------------------------------------------------------------ pending work at start

    fn resume_pending(&mut self, now: u64) -> R<()> {
        if self.resume.is_empty() {
            return Ok(());
        }
        let ids = std::mem::take(&mut self.resume);
        for bid in ids {
            let Some(rec) = self.get(&bid)? else { continue };
            if rec.status != st::HEADER {
                continue;
            }
            let Some(parent) = self.get(&rec.parent)? else { continue };
            if parent.status == st::VALID {
                if rec.time > now.saturating_add(self.limits.future_limit) {
                    if !self.held.contains(&rec.id) {
                        self.hold_existing(&rec, now)?;
                    }
                } else {
                    let body = self.store.body(&rec.id)?.unwrap_or_default();
                    let r = self.connect_one(&rec, &body, now)?;
                    if r.status == "accepted" {
                        self.connect_children(&rec, now)?;
                    }
                }
            }
        }
        self.events.clear();
        Ok(())
    }

    // ------------------------------------------------------------ tick (07 §1, §5)

    pub fn tick(&mut self, now: u64) -> R<Vec<Event>> {
        let r = self.tick_inner(now);
        Ok(self.guard(r)?.events)
    }

    fn tick_inner(&mut self, now: u64) -> R<Res> {
        self.resume_pending(now)?;
        for bid in self.held.due(now.saturating_add(self.limits.future_limit)) {
            self.held.remove(&bid);
            let Some(rec) = self.get(&bid)? else { continue };
            if rec.status != st::HEADER {
                continue;
            }
            let body = self.store.body(&bid)?;
            let parent = self.get(&rec.parent)?;
            if let (Some(body), Some(parent)) = (body, parent) {
                if parent.status == st::VALID {
                    let r = self.connect_one(&rec, &body, now)?;
                    if r.status == "accepted" {
                        self.connect_children(&rec, now)?;
                    }
                }
            }
        }
        // 07 §5: forget a header that has had no body for 24 hours
        let ids: Vec<Id> = self.missing.keys().copied().collect();
        for bid in ids {
            let Some(m) = self.missing.get(&bid) else { continue };
            if m.seen.saturating_add(self.limits.missing_seconds) > now {
                break;
            }
            self.forget(&bid)?;
        }
        self.waiting.tick(&self.limits, now);
        let w = self.clock_warning();
        if let Some(sec) = w {
            if !self.clock_warned {
                self.ev(Event::new("clock_warning").with("seconds", sec));
            }
        }
        self.clock_warned = w.is_some();
        Ok(self.finish(Res::new("known")))
    }

    // ------------------------------------------------------------ peers (07 §1, §5)

    pub fn peer_connected(&mut self, peer: &Peer, outgoing: bool, now: u64) {
        if self.peers.contains_key(peer) || self.peers.len() < self.limits.max_peers {
            self.peers.insert(
                peer.clone(),
                PeerInfo {
                    outgoing,
                    since: now,
                    clock: None,
                    asked: HashMap::new(),
                    wanted_at: 0,
                },
            );
        }
    }

    pub fn peer_gone(&mut self, peer: &Peer) {
        let Some(pi) = self.peers.shift_remove(peer) else {
            return;
        };
        for bid in pi.asked.keys() {
            if let Some(m) = self.missing.get_mut(bid) {
                m.out.shift_remove(peer);
            }
        }
    }

    pub fn peer_clock(&mut self, peer: &Peer, their_clock: i64, now: u64) {
        if let Some(pi) = self.peers.get_mut(peer) {
            pi.clock = Some(clock_diff(their_clock, now));
        }
    }

    /// 07 §1: with at least CLOCK_MIN_PEERS outgoing peers that stated a clock, the middle value; the
    /// node's clock minus the peers' when it is more than CLOCK_OFF seconds away.
    pub fn clock_warning(&self) -> Option<i64> {
        let mut vals: Vec<i64> = self
            .peers
            .values()
            .filter(|p| p.outgoing)
            .filter_map(|p| p.clock)
            .collect();
        if vals.len() < self.limits.clock_min_peers {
            return None;
        }
        vals.sort();
        let mid = vals[(vals.len() - 1) / 2];
        clock_offset_warning(mid, self.limits.clock_off)
    }

    /// 07 §5, B-8: the missing bodies to ask `peer` for now, with at most WANT_PEERS peers in all asked
    /// for each body at a time.
    ///
    /// Headers are taken without their bodies, so a peer can fill `missing` with headers whose bodies it
    /// never sends. So the bodies of the kept branch with the most work come first (lowest first), and a
    /// quarter of the batch is kept for every other missing body, looked through from where this peer's
    /// last look stopped. Each call looks at no more than `wanted_scan` bodies of that branch and twice
    /// `wanted_scan` of the rest, however `missing` is filled. (Idea from SidGrip, community PR #74.)
    pub fn wanted_for(&mut self, peer: &Peer, now: u64) -> Vec<Id> {
        let lim = self.limits.clone();
        if !self.peers.contains_key(peer) || self.missing.is_empty() {
            return Vec::new();
        }
        let connected: Vec<Peer> = self.peers.keys().cloned().collect();
        let mut ahead: Vec<Id> = self.ahead_ids().into_iter().filter(|b| self.missing.contains_key(b)).collect();
        let total = self.missing.len();
        let has_other = total > ahead.len();
        let skip: HashSet<Id> = if has_other { ahead.iter().copied().collect() } else { HashSet::new() };
        ahead.truncate(lim.wanted_scan);
        let reserve = if has_other { lim.wanted_batch / 4 } else { 0 };
        let mut out = Vec::new();
        let mut next = 0;
        // 1. the branch with the most work, leaving the reserve for the rest
        while next < ahead.len() && out.len() < lim.wanted_batch.saturating_sub(reserve) {
            if self.want_one(&ahead[next], peer, now, &connected, &lim) {
                out.push(ahead[next]);
            }
            next += 1;
        }
        // 2. the rest, from where this peer's last look stopped
        if has_other {
            let start = self.peers[peer].wanted_at % total;
            let mut steps = 0;
            while steps < total && steps < 2 * lim.wanted_scan && out.len() < lim.wanted_batch {
                // `want_one` never takes an id out of `missing`, so `total` and the indexes hold
                let bid = *self.missing.get_index((start + steps) % total).unwrap().0;
                steps += 1;
                if !skip.contains(&bid) && self.want_one(&bid, peer, now, &connected, &lim) {
                    out.push(bid);
                }
            }
            self.peers.get_mut(peer).unwrap().wanted_at = (start + steps) % total;
        }
        // 3. room left: more of the branch with the most work
        while next < ahead.len() && out.len() < lim.wanted_batch {
            if self.want_one(&ahead[next], peer, now, &connected, &lim) {
                out.push(ahead[next]);
            }
            next += 1;
        }
        out
    }

    /// Ends the asks for `bid` that timed out, then says whether `peer` is one of the peers to ask for it now:
    /// peers that offered it first, then the others connected; peers not asked yet before peers whose retry
    /// time has come; no more than WANT_PEERS out at once. Never removes `bid` from `missing`.
    fn want_one(&mut self, bid: &Id, peer: &Peer, now: u64, connected: &[Peer], lim: &Limits) -> bool {
        let over: Vec<(Peer, u64)> = self.missing[bid]
            .out
            .iter()
            .filter(|(_, t)| *t + lim.ask_timeout <= now)
            .map(|(p, t)| (p.clone(), *t))
            .collect();
        for (pr, t) in over {
            self.ask_over(&pr, bid, t + lim.ask_timeout);
        }
        let m = &self.missing[bid];
        let slots = lim.want_peers.saturating_sub(m.out.len());
        if slots == 0 || m.out.contains_key(peer) {
            return false;
        }
        let mut cands: Vec<&Peer> = Vec::new();
        for again in [false, true] {
            for pr in m.from.keys().chain(connected.iter()) {
                if cands.len() >= slots {
                    break;
                }
                let Some(pi) = self.peers.get(pr) else { continue };
                if m.out.contains_key(pr) || cands.contains(&pr) {
                    continue;
                }
                let a = pi.asked.get(bid);
                if a.is_some() != again {
                    continue;
                }
                if let Some((retry, _)) = a {
                    if retry.is_none_or(|r| r > now) {
                        continue;
                    }
                }
                cands.push(pr);
            }
        }
        cands.contains(&peer)
    }

    pub fn asked(&mut self, peer: &Peer, bid: &Id, now: u64) {
        if !self.missing.contains_key(bid) || !self.peers.contains_key(peer) {
            return;
        }
        let max = 2 * self.limits.max_missing;
        let missing = &self.missing;
        let pi = self.peers.get_mut(peer).unwrap();
        if pi.asked.len() >= max {
            pi.asked.retain(|k, _| missing.contains_key(k));
        }
        let a = pi.asked.entry(*bid).or_insert((None, 0));
        a.0 = None;
        self.missing.get_mut(bid).unwrap().out.insert(peer.clone(), now);
    }

    /// 07 §5: the ask of `peer` for this body ended without the body.
    pub fn ask_failed(&mut self, peer: &Peer, bid: &Id, now: u64) {
        if self.missing.get(bid).is_some_and(|m| m.out.contains_key(peer)) {
            self.ask_over(peer, bid, now);
        }
    }

    fn ask_over(&mut self, peer: &Peer, bid: &Id, now: u64) {
        if let Some(m) = self.missing.get_mut(bid) {
            m.out.shift_remove(peer);
        }
        let lim = &self.limits;
        let Some(pi) = self.peers.get_mut(peer) else { return };
        let Some(a) = pi.asked.get_mut(bid) else { return };
        if a.0.is_some() {
            return;
        }
        a.0 = Some(now + lim.ask_retry_max.min(lim.ask_retry << a.1.min(20)));
        a.1 += 1;
    }

    // ------------------------------------------------------------ reading

    pub fn status(&self, bid: &Id) -> R<&'static str> {
        let Some(rec) = self.get(bid)? else {
            return Ok("unknown");
        };
        Ok(if rec.status == st::INVALID {
            "invalid"
        } else if rec.status == st::VALID {
            if self.tree.on_best(&self.store, &rec)? {
                "best"
            } else {
                "valid"
            }
        } else if self.held.contains(&rec.id) {
            "held"
        } else {
            "header"
        })
    }

    pub fn header(&self, bid: &Id) -> R<Option<Vec<u8>>> {
        Ok(self.get(bid)?.map(|r| r.raw.clone()))
    }

    pub fn block(&self, bid: &Id) -> R<Option<Vec<u8>>> {
        let Some(rec) = self.get(bid)? else { return Ok(None) };
        if rec.status != st::VALID {
            return Ok(None);
        }
        let mut b = rec.raw.clone();
        if rec.height == self.g0 {
            return Ok(Some(b));
        }
        b.extend_from_slice(&self.store.body(bid)?.unwrap_or_default());
        Ok(Some(b))
    }

    /// The target that the node's header chain demands of a block built on `parent_id` (02 §2.7), or
    /// None when the node does not hold that header as passed.
    pub fn next_target(&self, parent_id: &Id) -> R<Option<[u8; 32]>> {
        let Some(rec) = self.get(parent_id)? else {
            return Ok(None);
        };
        if rec.status == st::INVALID {
            return Ok(None);
        }
        Ok(Some(self.view_of(&rec)?.next_target(&self.params)))
    }

    /// Whether the state the next block reads (S' of 01 §9 at a version change, else the tip's
    /// state) holds the address, as 02 §6.1 counts it for MAX_NEW_MEMBERS.
    pub fn knows(&self, addr: &Addr) -> bool {
        offer::next_state(&self.params, &self.tip.state, self.tip.height).contains(addr)
    }

    pub fn id_at(&self, height: u64) -> R<Option<Id>> {
        self.store.best_id(height)
    }

    pub fn headers_from(&self, height: u64, count: u64) -> R<Vec<Vec<u8>>> {
        let count = count.min(self.limits.max_headers_per_offer as u64);
        if count == 0 {
            return Ok(Vec::new());
        }
        let rows = self.store.best_chain_desc(height, height.saturating_add(count - 1))?;
        Ok(rows.into_iter().rev().map(|r| r.2).collect())
    }

    pub fn blocks_from(&self, height: u64, max_bytes: usize) -> R<Vec<Vec<u8>>> {
        let mut out = Vec::new();
        let mut total = 0;
        for (_, bid) in self.store.best_range(height, height.saturating_add(4095))? {
            let Some(b) = self.block(&bid)? else { break };
            if !out.is_empty() && total + b.len() > max_bytes {
                break;
            }
            total += b.len();
            out.push(b);
        }
        Ok(out)
    }

    // ------------------------------------------------------------ the waiting list and templates

    pub fn offer_tx(&mut self, peer: &Peer, raw: &[u8], now: u64) -> R<Res> {
        let tip = self.tip.clone();
        let next = offer::next_state(&self.params, &tip.state, tip.height);
        let t = TipRef {
            p: &self.params,
            lim: &self.limits,
            state: &tip.state,
            next: &next,
            height: tip.height,
            time: tip.time,
        };
        let r = self.waiting.offer_tx(&t, peer, raw, now);
        let r = r.map(|x| self.finish(x));
        self.guard(r)
    }

    pub fn offer_snapshot(&mut self, _peer: &Peer, raw: &[u8], now: u64) -> R<Res> {
        let tip = self.tip.clone();
        let next = offer::next_state(&self.params, &tip.state, tip.height);
        let t = TipRef {
            p: &self.params,
            lim: &self.limits,
            state: &tip.state,
            next: &next,
            height: tip.height,
            time: tip.time,
        };
        let r = self.waiting.offer_snapshot(&t, raw, now);
        let r = r.map(|x| self.finish(x));
        self.guard(r)
    }

    pub fn waiting_txs(&self) -> Vec<Vec<u8>> {
        self.waiting.txs()
    }

    pub fn waiting_snapshot(&self) -> Option<Vec<u8>> {
        self.waiting.snapshot()
    }

    pub fn waiting_ids(&self, limit: usize) -> Vec<Id> {
        self.waiting.ids_in_order(limit)
    }

    pub fn waiting_tx(&self, txid: &Id) -> Option<Vec<u8>> {
        self.waiting.by_id(txid)
    }

    pub fn waiting_info(&self, limit: usize) -> Vec<(Id, u8, usize, u64, u64)> {
        self.waiting.info(limit)
    }

    /// The first of at most 64 block ids that is on the best chain, as (id, height); the first block
    /// of the chain if none is. None for more than 64 ids.
    pub fn locate(&self, ids: &[Id]) -> R<Option<(Id, u64)>> {
        if ids.len() > 64 {
            return Ok(None);
        }
        for i in ids {
            if let Some(rec) = self.get(i)? {
                if rec.status == st::VALID && self.tree.on_best(&self.store, &rec)? {
                    return Ok(Some((rec.id, rec.height)));
                }
            }
        }
        Ok(self.store.best_id(self.g0)?.map(|i| (i, self.g0)))
    }

    pub fn template(&mut self, miner: Addr, split: &[(Addr, u32)], now: u64, extranonce: u64) -> R<Template> {
        build_template(self, miner, split, now, extranonce)
    }

    /// For tests: the bid of header bytes.
    pub fn bid(&self, hb: &[u8]) -> Id {
        codec::block_id(&self.params, &hb[..HEADER_LEN])
    }
}

/// A peer's stated clock minus ours, in seconds. A peer may state any value, so this never overflows.
fn clock_diff(their_clock: i64, now: u64) -> i64 {
    their_clock.saturating_sub(i64::try_from(now).unwrap_or(i64::MAX))
}

/// The warning for a middle peer offset: our clock minus theirs, when it is more than `off` seconds away.
fn clock_offset_warning(mid: i64, off: i64) -> Option<i64> {
    if mid.unsigned_abs() > off.unsigned_abs() {
        Some(mid.saturating_neg())
    } else {
        None
    }
}

#[cfg(test)]
mod clock_tests {
    use super::*;

    #[test]
    fn extreme_peer_clocks_do_not_overflow() {
        assert_eq!(clock_diff(i64::MIN, 1_000), i64::MIN);
        assert_eq!(clock_diff(i64::MAX, 0), i64::MAX);
        assert_eq!(clock_diff(i64::MIN, u64::MAX), i64::MIN);
        assert_eq!(clock_diff(1_060, 1_000), 60);
        assert_eq!(clock_offset_warning(i64::MIN, 60), Some(i64::MAX));
        assert_eq!(clock_offset_warning(i64::MAX, 60), Some(i64::MIN + 1));
    }

    #[test]
    fn warning_only_beyond_the_limit() {
        assert_eq!(clock_offset_warning(60, 60), None);
        assert_eq!(clock_offset_warning(-60, 60), None);
        assert_eq!(clock_offset_warning(61, 60), Some(-61));
        assert_eq!(clock_offset_warning(-61, 60), Some(61));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testnet::test_values;
    use goose_rules::pow;

    /// A budget left over from a job that did not end normally must not reach a later call.
    #[test]
    fn a_leftover_hashing_budget_does_not_stop_a_block() {
        let t0 = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs()
            - 10_000;
        let tp = vec![
            "START_TARGET=904625697166532776746648320380374280103671755200316906558262375061821325311".to_string(),
            "POW_LIMIT=7237005577332262213973186563042994240829374041602535252466099000494570602495".to_string(),
        ];
        let p = Arc::new(Params::new(test_values("goosecoin-3-test", &tp, Some(t0 as i128)).unwrap()).unwrap());
        let dir = std::env::temp_dir().join(format!("goose-core-slice-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut core = Core::open(p.clone(), &dir, None, &[], U512::ZERO, Limits::default()).unwrap();
        let mut h = Header {
            version: p.version_at(p.genesis_height + 1).unwrap_or(0) as u16,
            height: p.genesis_height + 1,
            prev: p.chain_id(),
            time: t0 + 30,
            target: p.start_target,
            miner: [0x22; 32],
            body_root: [0x33; 32],
            state_root: [0x44; 32],
            extranonce: 0,
            nonce: 0,
        };
        while !pow::meets_target(&pow::pow_hash(&p, &h.encode()), &h.target) {
            h.nonce += 1;
        }
        core.slice = Some(0);
        let r = core.offer_block(&None, &h.encode(), t0 + 100);
        let _ = std::fs::remove_dir_all(&dir);
        assert!(r.is_ok(), "{r:?}");
    }
}
