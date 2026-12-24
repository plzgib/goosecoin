//! The explorer's index (`goosenode --explorer`): on a test chain with mining alone and in splits, sends, sends to
//! the chain's own addresses, and payout days with real science snapshots, every address's lines add up to its
//! balance, and the index is the same however it was made: in one go, over a restart, over a reorganisation, or
//! again after its file was lost or damaged.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use goose_node::addr;
use goose_node::core::{Core, Tip};
use goose_node::explorer::{self, first, Index};
use goose_node::limits::Limits;
use goose_node::net::explorer::{Explorer, CALLS};
use goose_node::net::jobs::Class;
use goose_node::net::limits::NetLimits;
use goose_node::net::node::{Node, Options};
use goose_node::store::{Store, VALID};
use goose_node::testnet::test_values;
use goose_rules::bigint::U512;
use goose_rules::block::compute_next_state;
use goose_rules::codec::{block_id, body_root, Body, Header, Send, Snapshot, Tx};
use goose_rules::crypto;
use goose_rules::difficulty::HeaderChain;
use goose_rules::hash::{address_of, Addr, BURN, POOL, VAULT};
use goose_rules::params::{Params, ORACLE_SECRETS};
use goose_rules::pow;
use goose_rules::state::{state_root, Account, State};
use serde_json::Value;

const START_TARGET: &str = "904625697166532776746648320380374280103671755200316906558262375061821325311";
const POW_LIMIT: &str = "7237005577332262213973186563042994240829374041602535252466099000494570602495";
const GENESIS: u64 = 1_797_000_000;

/// A payout day of 20 blocks and short locks, so that a small chain sees several of each.
fn small() -> Vec<&'static str> {
    vec![
        "DAY_BLOCKS=20",
        "HOLD_BLOCKS=6",
        "VAULT_DRIP_BLOCKS=30",
        "SNAP_AGE_BLOCKS=20",
    ]
}

fn params(more: &[&str]) -> Arc<Params> {
    let mut tp = vec![format!("START_TARGET={START_TARGET}"), format!("POW_LIMIT={POW_LIMIT}")];
    tp.extend(more.iter().map(|x| x.to_string()));
    Arc::new(Params::new(test_values("goosecoin-3-test", &tp, Some(GENESIS as i128)).unwrap()).unwrap())
}

fn dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("goose-explorer-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    d
}

struct Wallet {
    sk: crypto::SecretKey,
    pk: Vec<u8>,
    addr: Addr,
}

fn wallet(n: u8) -> Wallet {
    let (pk, sk) = crypto::wallet_keys(&[n; 32]);
    let addr = address_of(&pk);
    Wallet { sk, pk, addr }
}

struct Rng(u64);

impl Rng {
    fn below(&mut self, n: u64) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        (z ^ (z >> 31)) % n
    }
}

/// What a block holds: a snapshot, sends, its miner and its split.
type Next = (Option<Snapshot>, Vec<Tx>, Addr, Vec<(Addr, u32)>);

/// Makes the blocks. Its choices come from the seed alone, so two of one seed make the same chain.
struct Maker {
    wallets: Vec<Wallet>,
    rng: Rng,
    /// seconds between blocks
    gap: u64,
    /// how many wallets do science, and how many at most share a split
    science: u32,
    split: u64,
}

impl Maker {
    fn new(seed: u64, gap: u64) -> Maker {
        Maker {
            wallets: (1..=6).map(wallet).collect(),
            rng: Rng(seed),
            gap,
            science: 4,
            split: 4,
        }
    }

    /// The clock of the next block.
    fn now(&self, tip: &Tip) -> u64 {
        (GENESIS + self.gap * (tip.height + 1)).max(tip.time + 1)
    }

    fn any(&mut self) -> usize {
        self.rng.below(self.wallets.len() as u64) as usize
    }

    /// A signed send. `ahead`: how many sends of the same wallet wait before it.
    fn send(&mut self, p: &Params, tip: &Tip, from: usize, ahead: u64, to: Addr, amount: u64) -> Tx {
        let w = &self.wallets[from];
        let nonce = tip.state.get(&w.addr).nonce + ahead;
        let mut s = Send {
            from: w.addr,
            to,
            amount,
            fee: p.min_fee + self.rng.below(100),
            nonce,
            pk: (nonce == 0).then(|| w.pk.clone()),
            sig: Vec::new(),
        };
        let mut msg = p.chain_id().to_vec();
        msg.extend_from_slice(&s.core());
        s.sig = crypto::sign(&w.sk, &msg, &p.ctx_tx, &[9u8; 32]);
        Tx::Send(s)
    }

    /// The first wallets do science; more of it each time. The snapshot is signed with the public test keys.
    fn snapshot(&mut self, p: &Params, tip: &Tip) -> Snapshot {
        let pr = tip.state.sci.proj(1);
        let team = p.sci_projects[0].1;
        let mut sn = Snapshot {
            ver: 1,
            kind: 1,
            project: 1,
            export_time: tip.time,
            base_height: tip.height,
            file_hash: [9; 32],
            confirms: vec![],
            entries: vec![],
            signers: 3,
            sigs: vec![],
        };
        for uid in 1..=self.science {
            let milli = pr.user(uid).map_or(0, |u| u.milli) + 2_000 + self.rng.below(5_000);
            if pr.user(uid).is_none() {
                sn.confirms.push((uid, self.wallets[uid as usize - 1].addr, 0));
            }
            sn.entries.push((uid, milli, team));
        }
        let mut msg = p.chain_id().to_vec();
        msg.extend_from_slice(&sn.core());
        let keys = &tip.state.sci.oracles.1;
        let mine: Vec<_> = ORACLE_SECRETS.iter().map(crypto::wallet_keys).collect();
        for pos in sn.signer_positions() {
            let sk = &mine.iter().find(|(pk, _)| pk[..] == keys[pos][..]).unwrap().1;
            sn.sigs.push(crypto::sign(sk, &msg, &p.ctx_snap, &[0; 32]));
        }
        sn
    }

    /// One block on the tip, with what waits. Gives its bytes.
    fn mine(&self, core: &mut Core, miner: Addr, split: &[(Addr, u32)]) -> Vec<u8> {
        let p = core.params.clone();
        let now = self.now(&core.tip);
        let t = core.template(miner, split, now, 0).unwrap();
        assert!(t.error.is_none(), "{:?}", t.error);
        let mut hdr = t.header.unwrap();
        hdr.extend_from_slice(&[0u8; 8]);
        let target: [u8; 32] = hdr[50..82].try_into().unwrap();
        for nonce in 0u64.. {
            hdr[186..194].copy_from_slice(&nonce.to_le_bytes());
            if pow::meets_target(&pow::pow_hash(&p, &hdr), &target) {
                break;
            }
        }
        hdr.extend_from_slice(&t.body.unwrap());
        assert_eq!(core.offer_block(&None, &hdr, now).unwrap().status, "accepted");
        hdr
    }

    /// What the next block holds: two snapshots a payout day, sends also to BURN and POOL.
    fn next(&mut self, p: &Params, tip: &Tip) -> Next {
        let snapshot = ((tip.height + 1) % (p.day_blocks / 2) == 3).then(|| self.snapshot(p, tip));
        let mut txs = Vec::new();
        if self.rng.below(2) == 0 {
            let from = self.any();
            let have = tip.state.balance(&self.wallets[from].addr);
            for ahead in 0..1 + self.rng.below(3) {
                let to = match self.rng.below(10) {
                    0 => BURN,
                    1 => POOL,
                    2 => [0x70 + self.rng.below(9) as u8; 32],
                    x => self.wallets[(from + 1 + x as usize % 5) % self.wallets.len()].addr,
                };
                let amount = 1 + self.rng.below(1 + have / 5);
                if have > 4 * p.min_fee + 400 {
                    txs.push(self.send(p, tip, from, ahead, to, amount));
                }
            }
        }
        let miner = self.any();
        let mut split = BTreeMap::new();
        if self.rng.below(2) == 0 {
            for _ in 0..1 + self.rng.below(self.split) {
                let i = self.any();
                split.insert(self.wallets[i].addr, 1 + self.rng.below(1000) as u32);
            }
        }
        (snapshot, txs, self.wallets[miner].addr, split.into_iter().collect())
    }

    /// `n` blocks, offered to the core as the network would. Gives their bytes.
    fn grow(&mut self, core: &mut Core, n: u64) -> Vec<Vec<u8>> {
        let mut out = Vec::new();
        for _ in 0..n {
            let now = self.now(&core.tip);
            let (snapshot, txs, miner, split) = self.next(&core.params.clone(), &core.tip.clone());
            if let Some(sn) = snapshot {
                let r = core.offer_snapshot(&None, &sn.encode(), now).unwrap();
                assert_eq!(r.status, "accepted", "{:?}", r.code);
            }
            for tx in txs {
                assert_eq!(core.offer_tx(&None, &tx.encode(), now).unwrap().status, "accepted");
            }
            out.push(self.mine(core, miner, &split));
        }
        out
    }
}

/// Blocks made by the rules and written to a store without work: a store is not asked for its work again, so any
/// network's chain can be made, and thousands of blocks in seconds.
struct Writer {
    p: Arc<Params>,
    store: Store,
    chain: HeaderChain,
    /// the tip after each block, from the first one on
    tips: Vec<Tip>,
}

impl Writer {
    fn new(p: &Arc<Params>, d: &Path) -> Writer {
        let first = open(p, d).tip;
        let store = Store::open(d, &p.chain_id(), &p.params_hash).unwrap();
        Writer {
            p: p.clone(),
            store,
            chain: HeaderChain::new(p),
            tips: vec![Arc::into_inner(first).unwrap()],
        }
    }

    fn tip(&self) -> &Tip {
        self.tips.last().unwrap()
    }

    fn block(&mut self, time: u64, miner: Addr, body: Body) {
        let (p, height) = (&self.p, self.tip().height + 1);
        let mut hdr = Header {
            version: p.version_at(height).unwrap() as u16,
            height,
            prev: self.tip().id,
            time,
            target: self.chain.next_target(p),
            miner,
            body_root: body_root(p, &body),
            state_root: [0; 32],
            extranonce: 0,
            nonce: 0,
        };
        let state = compute_next_state(p, &self.tip().state, &hdr, &body, false).unwrap().0;
        hdr.state_root = state_root(p, &state);
        let header = hdr.encode_for(p.header_format).unwrap();
        let id = block_id(p, &header);
        self.chain.append(id, time, hdr.target);
        let work = self.chain.work;
        let write = |s: &Store| {
            s.insert_header(&id, height, &hdr.prev, &header, &work, VALID, time, None)?;
            s.put_body(&id, &body.encode())?;
            s.set_best(height as i64 - 1, &[id])
        };
        self.store.tx(false, write).unwrap();
        self.tips.push(Tip {
            id,
            height,
            time,
            work,
            header,
            state: Arc::new(state),
        });
    }

    fn grow(&mut self, m: &mut Maker, n: u64) {
        for _ in 0..n {
            let (snapshot, txs, miner, split) = m.next(&self.p, self.tip());
            self.block(
                m.now(self.tip()),
                miner,
                Body::new(split, snapshot.into_iter().collect(), txs),
            );
        }
    }

    /// Takes the blocks above `height` out of the chain and of the store.
    fn cut(&mut self, height: u64) {
        self.chain = self.chain.truncated(height);
        let gone = self.tips.split_off(height as usize + 1);
        let write = |s: &Store| {
            s.set_best(height as i64, &[])?;
            gone.iter()
                .try_for_each(|t| s.delete_header(&t.id).and_then(|_| s.drop_body(&t.id)))
        };
        self.store.tx(false, write).unwrap();
    }
}

fn open(p: &Arc<Params>, d: &Path) -> Core {
    Core::open(p.clone(), d, None, &[], U512::ZERO, Limits::default()).unwrap()
}

/// A node on `core` with the explorer on.
fn node(core: Core, d: &Path, explorer: bool) -> Arc<Node> {
    let opts = Options {
        host: "127.0.0.1".into(),
        port: 0,
        public: false,
        peers: vec![],
        proxies: vec![],
        allow_private: true,
        origins: vec![],
        alone: true,
        discovery: false,
        start_sync: false,
        clock_offset: 0,
    };
    let n = Node::new(core, NetLimits::default(), opts, Some(d)).unwrap();
    if explorer {
        let _ = n.explorer.set(Arc::new(Explorer::new(n.params.clone(), d)));
    }
    n.start();
    n
}

fn ask(n: &Node, call: &str) -> Result<Value, (u16, &'static str)> {
    let (what, q) = call.split_once('?').unwrap_or((call, ""));
    let q = q
        .split('&')
        .filter_map(|x| x.split_once('='))
        .map(|(a, b)| (a.into(), b.into()))
        .collect();
    let e = n.explorer.get().unwrap();
    e.answer(n, &format!("/api/explorer/{what}"), &q)
        .map_err(|e| (e.status, e.error))
}

/// Waits until the index is at the node's tip.
fn caught_up(n: &Node) {
    let t = Instant::now();
    while !ask(n, "blocks").is_ok_and(|v| n.tip().height == 0 || v["blocks"][0]["id"] == goose_node::hex(&n.tip().id)) {
        assert!(
            ask(n, "blocks").err().is_none_or(|e| e.1 == "not_ready"),
            "the explorer stopped"
        );
        assert!(
            t.elapsed() < Duration::from_secs(60),
            "the index does not get to the tip"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn num(v: &Value) -> i128 {
    v.as_str()
        .unwrap_or_else(|| panic!("a number as text: {v}"))
        .parse()
        .unwrap()
}

/// Every page of a list, from the one that `call` asks for on.
fn pages(n: &Node, call: &str, list: &str) -> Vec<Value> {
    let (mut out, mut ask_for) = (Vec::new(), call.to_string());
    let first = call.split("&before=").next().unwrap();
    let sep = if call.contains('?') { "&" } else { "?" };
    loop {
        let v = ask(n, &ask_for).unwrap();
        let page = v[list].as_array().unwrap().clone();
        assert!(page.len() <= 25 && (v["next"].is_null() || page.len() == 25));
        out.extend(page);
        match v["next"].as_str() {
            Some(x) => ask_for = format!("{first}{sep}before={x}"),
            None => return out,
        }
    }
}

/// Every address of the state.
fn addresses(n: &Node) -> Vec<Addr> {
    n.tip().state.accounts().map(|a| *a.0).collect()
}

/// Every answer the index can give, for comparing two of them.
fn everything(n: &Node) -> BTreeMap<String, Value> {
    caught_up(n);
    let mut out = BTreeMap::new();
    for call in ["overview", "days", "top"] {
        out.insert(call.to_string(), ask(n, call).unwrap());
    }
    out.insert("blocks".into(), pages(n, "blocks", "blocks").into());
    out.insert("sends".into(), pages(n, "sends", "sends").into());
    for h in 1..=n.tip().height {
        let call = format!("block?height={h}");
        out.insert(call.clone(), ask(n, &call).unwrap());
    }
    for a in addresses(n).iter().map(addr::encode) {
        for what in ["address", "days"] {
            out.insert(format!("{what}?addr={a}"), ask(n, &format!("{what}?addr={a}")).unwrap());
        }
        for kind in ["all", "in", "out", "mined", "science"] {
            let call = format!("history?addr={a}&kind={kind}");
            out.insert(call.clone(), pages(n, &call, "lines").into());
        }
    }
    out
}

/// Stops the node, which leaves no WAL in its folder.
fn stop(n: Arc<Node>, d: &Path) {
    n.request_stop("the test ends");
    n.stop();
    let left = |x: &str| d.join(format!("{x}-wal")).exists();
    assert!(!left(goose_node::store::DB_NAME) && !left(explorer::FILE));
}

/// A chain of `blocks` blocks in a data folder of its own.
fn chain(name: &str, blocks: u64, gap: u64) -> (Arc<Params>, PathBuf, Maker) {
    let (p, d) = (params(&small()), dir(name));
    let mut m = Maker::new(7, gap);
    m.grow(&mut open(&p, &d), blocks);
    (p, d, m)
}

/// What a node with a new index answers for the blocks in `d`.
fn fresh(p: &Arc<Params>, d: &Path) -> BTreeMap<String, Value> {
    for end in ["", "-wal", "-shm"] {
        let _ = std::fs::remove_file(d.join(format!("{}{end}", explorer::FILE)));
    }
    let n = node(open(p, d), d, true);
    let out = everything(&n);
    stop(n, d);
    out
}

fn same(a: &BTreeMap<String, Value>, b: &BTreeMap<String, Value>) {
    assert_eq!(a.keys().collect::<Vec<_>>(), b.keys().collect::<Vec<_>>());
    for (k, v) in a {
        assert_eq!(v, &b[k], "{k}");
    }
}

/// The lines of every address, over all pages, against its balance and its other answers. Gives the kinds of
/// lines and the ids of the sends that came by.
fn adds_up(n: &Node) -> (BTreeSet<String>, BTreeSet<String>) {
    caught_up(n);
    let state = n.tip().state.clone();
    let (mut kinds, mut ids) = (BTreeSet::new(), BTreeSet::new());
    for a in addresses(n) {
        let text = addr::encode(&a);
        let at = ask(n, &format!("address?addr={text}")).unwrap();
        assert_eq!(num(&at["balance"]), state.balance(&a) as i128);
        let lines = pages(n, &format!("history?addr={text}"), "lines");
        let mut sums: BTreeMap<&str, i128> = BTreeMap::new();
        let mut seen = BTreeSet::new();
        let mut last = i128::MAX;
        for l in &lines {
            let k = l["kind"].as_str().unwrap();
            kinds.insert(k.into());
            *sums.entry(k).or_default() += num(&l["amount"]);
            if k == "out" {
                *sums.entry("out_fees").or_default() += num(&l["fee"]);
            }
            if l["id"].is_string() {
                ids.insert(l["id"].to_string());
            }
            assert!(seen.insert(l.to_string()), "a line came twice: {l}");
            assert!(num(&l["height"]) <= last, "newest first");
            last = num(&l["height"]);
        }
        let s = |k: &str| sums.get(k).copied().unwrap_or(0);
        let gave = s("out") + s("out_fees") + s("paid");
        let got = s("in") + s("mined") + s("unlocked") + s("reward") + s("fees");
        assert_eq!(got - gave, state.balance(&a) as i128, "{text}");
        for (field, sum) in [
            ("sent", "out"),
            ("received", "in"),
            ("fees", "out_fees"),
            ("mined", "mined"),
            ("unlocked", "unlocked"),
            ("science_pool", "pool"),
            ("science_vault", "vault"),
        ] {
            assert_eq!(num(&at[field]), s(sum), "{text} {field}");
        }
        let locked = num(&at["locked_pool"]) + num(&at["locked_vault"]);
        assert_eq!(
            num(&at["science_pool"]) + num(&at["science_vault"]),
            num(&at["unlocked"]) + locked
        );
        // a filter gives the same lines as the whole list
        for (kind, of) in [
            ("in", &["in"][..]),
            ("out", &["out"]),
            ("mined", &["mined"]),
            ("science", &["pool", "vault", "unlocked"]),
        ] {
            let part = pages(n, &format!("history?addr={text}&kind={kind}"), "lines");
            let want: Vec<&Value> = lines
                .iter()
                .filter(|l| of.contains(&l["kind"].as_str().unwrap()))
                .collect();
            assert_eq!(part.iter().collect::<Vec<_>>(), want, "{text} {kind}");
        }
        let days = ask(n, &format!("days?addr={text}")).unwrap();
        let days = days["days"].as_array().unwrap();
        assert_eq!(num(&days.last().unwrap()["balance"]), state.balance(&a) as i128);
    }
    (kinds, ids)
}

/// 300 blocks of an hour each: over 12 UTC days, so some mined lines are per block and some per day.
#[test]
fn every_address_adds_up_and_every_page_gives_each_line_once() {
    let (p, d, _) = chain("adds-up", 300, 3_600);
    let n = node(open(&p, &d), &d, true);
    let (kinds, ids) = adds_up(&n);
    let state = n.tip().state.clone();
    let all: Vec<&str> = kinds.iter().map(String::as_str).collect();
    assert_eq!(
        all,
        ["fees", "in", "mined", "out", "paid", "pool", "reward", "unlocked", "vault"]
    );
    // the whole chain
    let o = ask(&n, "overview").unwrap();
    assert_eq!(num(&o["sends"]) as usize, ids.len());
    assert_eq!(pages(&n, "sends", "sends").len(), ids.len());
    assert_eq!(num(&o["mined"]), state.mined as i128);
    assert_eq!(num(&o["burned"]), state.balance(&BURN) as i128);
    let days = ask(&n, "days").unwrap()["days"].as_array().unwrap().clone();
    let sum = |k: &str| days.iter().map(|d| num(&d[k])).sum::<i128>();
    assert_eq!(
        (sum("blocks"), sum("mined"), sum("burned")),
        (300, state.mined as i128, state.balance(&BURN) as i128)
    );
    assert_eq!(sum("new"), num(&o["addresses"]));
    assert!(days.len() > 10 && sum("science") > 0);
    // what each block paid, read back from the block: the reward, and nothing but it
    let blocks = pages(&n, "blocks", "blocks");
    assert_eq!(blocks.len(), 300);
    assert!(blocks.iter().any(|b| b["pool"] == true) && blocks.iter().any(|b| b["pool"] == false));
    for b in &blocks {
        let v = ask(&n, &format!("block?height={}", b["height"].as_str().unwrap())).unwrap();
        let miners = v["miners"].as_array().unwrap();
        assert_eq!(miners.len() as i128, num(&b["paid"]));
        let dev = num(&v["reward"]) / 100;
        assert_eq!(
            miners.iter().map(|m| num(&m["amount"])).sum::<i128>() + num(&v["to_pool"]) + num(&v["to_vault"]) + dev,
            num(&v["reward"])
        );
    }
    let top = ask(&n, "top").unwrap()["top"].as_array().unwrap().clone();
    let held: i128 = top.iter().map(|t| num(&t["balance"]) + num(&t["locked"])).sum();
    assert_eq!(
        held,
        num(&o["circulating"]),
        "everything mined and not burned belongs to someone"
    );
    assert!(top.iter().any(|t| t["name"] == "vault"));
    let vault = ask(&n, &format!("address?addr={}", addr::encode(&VAULT))).unwrap();
    assert_eq!(vault["name"], "vault");
    stop(n, &d);
    let _ = std::fs::remove_dir_all(&d);
}

/// The same coins sent back and forth 1,600 times in a day: sums that 64 bits do not hold are exact, and nothing stops.
#[test]
fn a_day_with_more_than_64_bits_of_sends_is_exact() {
    let d = dir("large");
    let mut v = test_values("goosecoin-3-test", &[], Some(GENESIS as i128)).unwrap();
    (v.max_supply, v.emission_k) = (1 << 56, 1); // all of it in the first block
    let p = Arc::new(Params::new(v).unwrap());
    let (mut w, mut m) = (Writer::new(&p, &d), Maker::new(7, 30));
    let (a, b) = (m.wallets[0].addr, m.wallets[1].addr);
    w.block(m.now(w.tip()), a, Body::new(vec![], vec![], vec![]));
    let for_fees = m.send(&p, w.tip(), 0, 0, b, 5_000_000_000);
    w.block(m.now(w.tip()), [5; 32], Body::new(vec![], vec![], vec![for_fees]));
    let amount = w.tip().state.balance(&a) - 5_000_000_000;
    for _ in 0..20 {
        let there_and_back = |i| if i % 2 == 0 { (0, b) } else { (1, a) };
        let txs = (0..80)
            .map(|i| m.send(&p, w.tip(), there_and_back(i).0, i / 2, there_and_back(i).1, amount))
            .collect();
        w.block(m.now(w.tip()), [5; 32], Body::new(vec![], vec![], txs));
    }
    drop(w);
    let n = node(open(&p, &d), &d, true);
    adds_up(&n);
    let sent = amount as i128 * 800;
    assert!(sent > 1 << 63);
    let b = addr::encode(&b);
    let (all, day) = (
        ask(&n, &format!("address?addr={b}")).unwrap(),
        ask(&n, &format!("days?addr={b}")).unwrap(),
    );
    for v in [&all, &day["days"][0]] {
        assert_eq!((num(&v["sent"]), num(&v["received"])), (sent, sent + 5_000_000_000));
    }
    assert!(sent * 2 > 1 << 64);
    for v in [&ask(&n, "overview").unwrap(), &ask(&n, "days").unwrap()["days"][0]] {
        assert_eq!(num(&v["sent"]), sent * 2 + 5_000_000_000);
    }
    stop(n, &d);
    let _ = std::fs::remove_dir_all(&d);
}

/// Every page of an address's lines, read on after a UTC day has ended, is what it was before.
#[test]
fn a_history_read_over_midnight_goes_on_as_it_began() {
    let (p, d, mut m) = chain("midnight", 480, 1_800);
    let n = node(open(&p, &d), &d, true);
    caught_up(&n);
    let mut before = Vec::new();
    for a in addresses(&n).iter().map(addr::encode) {
        let call = format!("history?addr={a}");
        let (lines, mut read, mut next) = (pages(&n, &call, "lines"), 25, ask(&n, &call).unwrap()["next"].clone());
        while let Some(c) = next.as_str() {
            before.push((format!("{call}&before={c}"), lines[read..].to_vec()));
            (read, next) = (
                read + 25,
                ask(&n, &format!("{call}&before={c}")).unwrap()["next"].clone(),
            );
        }
    }
    let day = n.tip().time / 86_400;
    n.run(Class::Blocks, move |c| Ok(m.grow(c, 48))).unwrap();
    caught_up(&n);
    assert_eq!(n.tip().time / 86_400, day + 1);
    for (call, was) in before {
        assert_eq!(pages(&n, &call, "lines"), was, "{call}");
    }
    stop(n, &d);
    let _ = std::fs::remove_dir_all(&d);
}

/// The main chain's values, which have no dev share, over 29 UTC days: every kind of line is there, and the per-block
/// rows and states of days that no reorganisation can reach are gone. Then the longest reorganisation there can be,
/// to blocks a second apart, so that the newest 7 days are days of long ago: their rows must still be there.
#[test]
fn on_the_main_chains_values_old_rows_go_and_no_line_is_lost() {
    let d = dir("main");
    let p =
        Arc::new(Params::new(test_values("goosecoin-main-rehearsal", &[], Some(GENESIS as i128)).unwrap()).unwrap());
    let (mut w, mut m) = (Writer::new(&p, &d), Maker::new(7, 600));
    w.grow(&mut m, 4_300);
    let n = node(open(&p, &d), &d, true);
    let (kinds, _) = adds_up(&n);
    let all: Vec<&str> = kinds.iter().map(String::as_str).collect();
    assert_eq!(
        all,
        ["fees", "in", "mined", "out", "paid", "pool", "reward", "unlocked", "vault"]
    );
    let dev = ask(&n, &format!("address?addr={}", addr::encode(&p.dev_addr))).unwrap();
    assert_eq!(
        (&dev["name"], &dev["first"]),
        (&Value::Null, &Value::Null),
        "the dev wallet is an address like any other"
    );
    let db = explorer::read_only(&d.join(explorer::FILE)).unwrap();
    let count = |sql: &str| db.query_row(sql, [], |r| r.get::<_, i64>(0)).unwrap();
    let day = (n.tip().time / 86_400) as i64;
    let newest = count(&format!("SELECT first FROM chain WHERE day={}", day - 6));
    let kept = count("SELECT MIN(h) FROM mined");
    assert!(
        kept > 1 && kept <= newest,
        "the oldest per-block row is of block {kept}, the newest 7 days start at {newest}"
    );
    let oldest = count("SELECT MIN(h) FROM states");
    assert!(
        oldest > 1_000 && oldest <= 4_300 - 2_880,
        "the oldest state is of block {oldest}"
    );
    drop(db);
    // a page that was read so long ago that its per-block rows are gone
    let a = addr::encode(&m.wallets[0].addr);
    let next = ask(&n, &format!("history?addr={a}")).unwrap()["next"].clone();
    let days_ago = |x: u64| next.as_str().unwrap().parse::<u64>().unwrap() - (x << 46);
    assert!(ask(&n, &format!("history?addr={a}&before={}", days_ago(1))).is_ok());
    assert_eq!(
        ask(&n, &format!("history?addr={a}&before={}", days_ago(25))).unwrap_err(),
        (400, "bad_request")
    );
    n.stop(); // (the writer still has the store open)

    w.cut(4_300 - 2_800);
    m.gap = 1;
    w.grow(&mut m, 2_801);
    let n = node(open(&p, &d), &d, true);
    assert_eq!(n.tip().height, 4_301);
    let after = everything(&n);
    drop(w);
    stop(n, &d);
    same(&after, &fresh(&p, &d));
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn a_restart_a_lost_file_and_a_damaged_file_give_the_same_answers() {
    let (p, d, mut m) = chain("restart", 150, 3_600);
    let n = node(open(&p, &d), &d, true);
    caught_up(&n);
    stop(n, &d);
    // more blocks while the explorer is off
    m.grow(&mut open(&p, &d), 60);
    let n = node(open(&p, &d), &d, true);
    let carried_on = everything(&n);
    stop(n, &d);
    same(&carried_on, &fresh(&p, &d));
    // a file cut short, and one that is no database
    let file = d.join(explorer::FILE);
    let len = std::fs::metadata(&file).unwrap().len();
    std::fs::File::options()
        .write(true)
        .open(&file)
        .unwrap()
        .set_len(len / 2 / 4096 * 4096)
        .unwrap();
    let n = node(open(&p, &d), &d, true);
    same(&everything(&n), &carried_on);
    stop(n, &d);
    std::fs::write(
        &file,
        b"not a database, but long enough to look like something at first sight",
    )
    .unwrap();
    let n = node(open(&p, &d), &d, true);
    same(&everything(&n), &carried_on);
    stop(n, &d);
    // one of another version is made again: what else is in it goes
    let db = rusqlite::Connection::open(&file).unwrap();
    db.execute_batch("CREATE TABLE mark (x); PRAGMA user_version=99")
        .unwrap();
    drop(db);
    let marks = || {
        first(
            &explorer::read_only(&file).unwrap(),
            "SELECT COUNT(*) FROM sqlite_master WHERE name='mark'",
            &[],
        )
    };
    let n = node(open(&p, &d), &d, true);
    same(&everything(&n), &carried_on);
    stop(n, &d);
    assert_eq!(marks().unwrap(), Some(0.into()));
    // one that is only busy is kept, and opened when it is free again
    let db = rusqlite::Connection::open(&file).unwrap();
    db.execute_batch("CREATE TABLE mark (x); BEGIN IMMEDIATE").unwrap();
    let n = node(open(&p, &d), &d, true);
    std::thread::sleep(Duration::from_secs(6)); // SQLite itself waits 5
    assert_eq!(ask(&n, "blocks").unwrap_err(), (503, "not_ready"));
    drop(db);
    same(&everything(&n), &carried_on);
    stop(n, &d);
    assert_eq!(marks().unwrap(), Some(1.into()));
    let _ = std::fs::remove_dir_all(&d);
}

/// The best chain changes just after a start: the newest state's block is still on it, but no longer the last of its
/// UTC day, so the index must go further back and not write that day's rows a second time.
#[test]
fn a_day_that_goes_on_after_all_is_read_again() {
    let (p, d) = (params(&small()), dir("day-goes-on"));
    let (mut w, mut m) = (Writer::new(&p, &d), Maker::new(7, 3_600));
    w.grow(&mut m, 100);
    drop(replay(&p, &d).unwrap());
    let mut ix = Index::open(p.clone(), &d).unwrap();
    let at = ix.at;
    assert!(at.height > 48 && at.height < 100);
    w.cut(at.height);
    m.gap = 1;
    w.grow(&mut m, 5);
    assert_eq!(w.tip().time / 86_400, at.time / 86_400);
    while ix.step().unwrap() {}
    ix.commit().unwrap();
    drop(ix);
    let days = || {
        let (db, mut out) = (explorer::read_only(&d.join(explorer::FILE)).unwrap(), Vec::new());
        explorer::rows(
            &db,
            "SELECT n, day, last, mined, reward FROM days ORDER BY n, day",
            &[],
            &mut |r| {
                out.push((0..5).map(|i| r.get::<_, i64>(i)).collect::<Result<Vec<_>, _>>()?);
                Ok(())
            },
        )
        .unwrap();
        out
    };
    let carried_on = days();
    std::fs::remove_file(d.join(explorer::FILE)).unwrap();
    drop(replay(&p, &d).unwrap());
    assert_eq!(carried_on, days());
    let _ = std::fs::remove_dir_all(&d);
}

/// The running node's best chain is replaced from `depth` blocks down, over a UTC day's end or not.
#[test]
fn a_reorganisation_gives_the_same_answers_as_a_new_index() {
    for depth in [1u64, 15, 40, 110] {
        let (p, d, _) = chain(&format!("reorg-{depth}"), 120, 3_600);
        // another maker's blocks from the fork on, one more of them
        let other = dir(&format!("reorg-other-{depth}"));
        let mut b = open(&p, &other);
        let a = open(&p, &d);
        let mut m = Maker::new(99, 3_600);
        for h in 1..=120 - depth {
            let blk = a.block(&a.id_at(h).unwrap().unwrap()).unwrap().unwrap();
            assert_eq!(
                b.offer_block(&None, &blk, GENESIS + 3_600 * h).unwrap().status,
                "accepted"
            );
        }
        // its first blocks come within seconds: 15 blocks down is a day's last block, which then no longer is one
        m.gap = 3_500;
        let new = m.grow(&mut b, depth + 3);
        let n = node(a, &d, true);
        caught_up(&n);
        let was = n.tip().id;
        n.run(Class::Blocks, move |c| {
            let hs: Vec<Vec<u8>> = new.iter().map(|x| x[..194].to_vec()).collect();
            let now = GENESIS + 3_600 * 200;
            assert_eq!(c.offer_headers(&None, &hs, now).unwrap().status, "accepted");
            for blk in &new {
                assert_eq!(c.offer_block(&None, blk, now).unwrap().status, "accepted");
            }
            Ok(())
        })
        .unwrap();
        while n.tip().id == was {
            std::thread::sleep(Duration::from_millis(5)); // the tip is published after the job
        }
        assert_eq!(n.tip().height, 123);
        let after = everything(&n);
        stop(n, &d);
        same(&after, &fresh(&p, &d));
        let _ = (std::fs::remove_dir_all(&d), std::fs::remove_dir_all(&other));
    }
}

/// Replays the store in `d` to its end.
fn replay(p: &Arc<Params>, d: &Path) -> Result<Index, goose_node::Fault> {
    let mut ix = Index::open(p.clone(), d)?;
    while ix.step()? {}
    ix.commit()?;
    Ok(ix)
}

#[test]
fn a_changed_amount_stops_the_answers_and_not_the_node() {
    let (p, d, _) = chain("tampered", 80, 3_600);
    drop(replay(&p, &d).unwrap());
    // in the index: an old day of one miner
    let db = rusqlite::Connection::open(d.join(explorer::FILE)).unwrap();
    let one =
        "UPDATE days SET mined=mined+1 WHERE (n, day)=(SELECT n, day FROM days WHERE mined>0 ORDER BY day LIMIT 1)";
    assert_eq!(db.execute(one, []).unwrap(), 1);
    drop(db);
    let n = node(open(&p, &d), &d, true);
    caught_up(&n);
    let a = addresses(&n);
    let said: Vec<_> = a
        .iter()
        .map(|a| ask(&n, &format!("address?addr={}", addr::encode(a))))
        .collect();
    assert!(said
        .iter()
        .any(|r| r.as_ref().is_err_and(|e| *e == (503, "explorer_stopped"))));
    assert_eq!(
        ask(&n, "overview").unwrap_err(),
        (503, "explorer_stopped"),
        "nothing more is answered"
    );
    assert!(!n.stopping() && n.run(Class::Reads, |c| Ok(c.tip.height)).unwrap() == 80);
    stop(n, &d);
    // in the store: one byte of an old block, which the node itself does not read again
    std::fs::remove_file(d.join(explorer::FILE)).unwrap();
    let store = rusqlite::Connection::open(d.join(goose_node::store::DB_NAME)).unwrap();
    let (id, mut body): (Vec<u8>, Vec<u8>) = store
        .query_row(
            "SELECT id, body FROM bodies ORDER BY length(body) DESC LIMIT 1",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    *body.last_mut().unwrap() ^= 1;
    store
        .execute("UPDATE bodies SET body=?1 WHERE id=?2", rusqlite::params![body, id])
        .unwrap();
    drop(store);
    assert!(replay(&p, &d).is_err_and(|e| e.0.contains("E_BODY_ROOT")));
    let _ = std::fs::remove_dir_all(&d);
}

/// What a line for each change of a balance cannot show is looked at every payout day: a header with another state
/// root, and a balance that changed without a line.
#[test]
fn a_payout_day_checks_the_whole_state() {
    let (p, d) = (params(&small()), dir("whole-state"));
    let mut w = Writer::new(&p, &d);
    w.grow(&mut Maker::new(7, 3_600), 20);
    drop(w);
    let mut ix = Index::open(p.clone(), &d).unwrap();
    assert!(ix.step().unwrap());
    let mut accounts: Vec<_> = ix.state.accounts().map(|(a, x)| (*a, x.clone())).collect();
    accounts.push((
        [0xaa; 32],
        Account {
            balance: 1,
            ..Default::default()
        },
    ));
    ix.state = Arc::new(State::from_accounts(
        accounts,
        ix.state.mined,
        ix.state.admin_nonce,
        ix.state.sci.clone(),
    ));
    let to_the_end = |mut ix: Index| loop {
        match ix.step() {
            Ok(true) => {}
            r => break r.map_err(|e| e.0),
        }
    };
    assert_eq!(
        to_the_end(ix).unwrap_err(),
        "block 20: the lines do not add up to all balances"
    );
    let store = rusqlite::Connection::open(d.join(goose_node::store::DB_NAME)).unwrap();
    let mut raw: Vec<u8> = store
        .query_row("SELECT raw FROM headers WHERE height=20", [], |r| r.get(0))
        .unwrap();
    raw[146] ^= 1;
    store
        .execute("UPDATE headers SET raw=?1 WHERE height=20", [raw])
        .unwrap();
    let e = to_the_end(Index::open(p.clone(), &d).unwrap()).unwrap_err();
    assert_eq!(e, "block 20: the replayed state does not have the root of the header");
    let _ = std::fs::remove_dir_all(&d);
}

/// Coins from before the first block have no line, so there is nothing that could be shown of them.
#[test]
fn a_chain_that_starts_with_balances_is_not_followed() {
    let (p, d) = (params(&small()), dir("first-balances"));
    let none = p.first_state();
    let one = Account {
        balance: 1,
        ..Default::default()
    };
    let first = State::from_accounts(vec![([0xaa; 32], one)], 1, 0, none.sci.clone());
    let n = node(open(&p, &d), &d, false);
    let e = Explorer::new(Arc::new(p.with_first_state(first).unwrap()), &d);
    let _ = n.explorer.set(Arc::new(e));
    n.explorer.get().unwrap().clone().start(&n);
    let t = Instant::now();
    while ask(&n, "overview").unwrap_err().1 == "not_ready" {
        assert!(t.elapsed() < Duration::from_secs(20));
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(ask(&n, "overview").unwrap_err(), (503, "explorer_stopped"));
    stop(n, &d);
    let _ = std::fs::remove_dir_all(&d);
}

/// The lines of a block against the states before and after it, with one amount off by one.
#[test]
fn the_check_of_a_block_catches_a_line_that_is_off_by_one() {
    let (p, d, _) = chain("check", 60, 3_600);
    let store = explorer::read_only(&d.join(goose_node::store::DB_NAME)).unwrap();
    let mut state = p.genesis_state().unwrap();
    let mut checked = 0;
    for h in 1..=60 {
        let (_, hdr, raw) = explorer::block_at(&store, &p, h).unwrap().unwrap();
        let body = goose_rules::block::check_body(&p, &hdr, &raw).unwrap();
        let (new, _) = goose_rules::block::compute_next_state(&p, &state, &hdr, &body, false).unwrap();
        let good = explorer::lines(&p, &state, &new, &hdr, &body).unwrap();
        assert!(explorer::check(&good, &state, &new).is_ok());
        for (a, s) in &good {
            for k in 0..s.len() {
                let mut bad = good.clone();
                bad.get_mut(a).unwrap()[k] += 1;
                let counts = [
                    explorer::N_IN,
                    explorer::N_OUT,
                    explorer::BLOCKS,
                    explorer::TO_POOL_LOCK,
                    explorer::TO_VAULT_LOCK,
                ];
                assert_eq!(
                    explorer::check(&bad, &state, &new).is_ok(),
                    counts.contains(&k),
                    "block {h}, {}",
                    explorer::COLS[k]
                );
                checked += 1;
            }
        }
        state = new;
    }
    assert!(checked > 1_000);
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn only_a_node_with_the_flag_answers_and_a_bad_query_is_refused() {
    let (p, d, mut m) = chain("wire", 45, 3_600);
    let get = |n: &Node, q: &str| {
        let (st, v, _) = goose_node::net::client::fetch(
            "http",
            "127.0.0.1",
            n.port(),
            "GET",
            q,
            None,
            1 << 20,
            false,
            &NetLimits::default(),
        )
        .unwrap();
        (st, v)
    };
    let n = node(open(&p, &d), &d, false);
    for (path, _, _) in CALLS {
        assert_eq!(get(&n, path).0, 404, "{path}");
    }
    stop(n, &d);
    assert!(!d.join(explorer::FILE).exists());

    let mut core = open(&p, &d);
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let to = m.wallets[1].addr;
    let tx = m.send(&p, &core.tip.clone(), 0, 0, to, 5);
    assert_eq!(core.offer_tx(&None, &tx.encode(), now).unwrap().status, "accepted");
    let n = node(core, &d, true);
    caught_up(&n);
    let a = addr::encode(&m.wallets[0].addr);
    let (st, v) = get(&n, "/api/explorer/overview");
    assert_eq!(
        (st, &v["ok"], &v["height"], &v["tip"]),
        (200, &Value::Bool(true), &"45".into(), &"45".into())
    );
    for (q, want) in [
        ("", 1),
        (&*format!("?addr={a}"), 1),
        (&*format!("?addr={}", addr::encode(&[9; 32])), 0),
    ] {
        let (st, v) = get(&n, &format!("/api/explorer/waiting{q}"));
        assert_eq!((st, v["sends"].as_array().unwrap().len()), (200, want));
    }
    // an address that nothing ever touched
    let (st, v) = get(&n, &format!("/api/explorer/address?addr={}", addr::encode(&[9; 32])));
    assert_eq!(
        (st, &v["balance"], &v["first"], &v["first_from"]),
        (200, &"0".into(), &Value::Null, &Value::Null)
    );
    assert_eq!(get(&n, "/api/explorer/block?height=46").0, 404);
    for q in [
        "overview?x=1".into(),
        "address".into(),
        "address?addr=".into(),
        format!("address?addr={}", &a[..63]),
        format!("address?addr={}", goose_node::hex(&m.wallets[0].addr)),
        format!("address?addr={a}&addr={a}"),
        "history".into(),
        format!("history?addr={a}&kind=all%27"),
        format!("history?addr={a}&before=-1"),
        format!("history?addr={a}&before=99999999999999999999"),
        "block".into(),
        "block?height=x".into(),
        "blocks?before=01".into(),
        "sends?before=1.5".into(),
        "days?addr=goose1".into(),
        "waiting?addr=1".into(),
    ] {
        assert_eq!(get(&n, &format!("/api/explorer/{q}")).0, 400, "{q}");
    }
    assert_eq!(get(&n, "/api/explorer/nothing").0, 404);
    stop(n, &d);
    let _ = std::fs::remove_dir_all(&d);
}

/// Not a check but numbers: how long the replay takes, its memory and its file, on a chain with the main chain's
/// day, 60 miners (half of the blocks split among up to 40 of them) and 25 of them doing science.
/// `EXPLORER_BLOCKS=N cargo test --release -p goose-node --test explorer -- --ignored --nocapture`
#[test]
#[ignore]
fn measure() {
    let blocks: u64 = std::env::var("EXPLORER_BLOCKS").map_or(10_000, |x| x.parse().unwrap());
    let d = std::env::var("EXPLORER_CHAIN").map_or_else(|_| dir("measure"), PathBuf::from);
    let p = params(&["DAY_BLOCKS=2880", "HOLD_BLOCKS=1440", "VAULT_DRIP_BLOCKS=2880"]);
    let mut core = open(&p, &d);
    let mut m = Maker {
        wallets: (1..=60).map(wallet).collect(),
        rng: Rng(core.tip.height),
        gap: 30,
        science: 25,
        split: 40,
    };
    let t = Instant::now();
    let more = blocks.saturating_sub(core.tip.height);
    m.grow(&mut core, more);
    println!("made {} blocks in {:.0} s", core.tip.height, t.elapsed().as_secs_f64());
    drop(core);
    let _ = std::fs::remove_file(d.join(explorer::FILE));
    let memory = |k: &str| {
        let all = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
        all.lines()
            .find(|l| l.starts_with(k))
            .map(|l| l[k.len()..].trim().to_string())
            .unwrap_or_default()
    };
    let (t, mut last, mut ix) = (Instant::now(), 0.0, Index::open(p.clone(), &d).unwrap());
    println!("memory before: {}", memory("VmRSS:"));
    while ix.step().unwrap() {
        if ix.at.height % 1_000 == 0 {
            let now = t.elapsed().as_secs_f64();
            println!(
                "{} blocks: {:.2} s for the last 1,000, memory {}",
                ix.at.height,
                now - last,
                memory("VmRSS:")
            );
            last = now;
        }
        if ix.open.is_some_and(|n| n >= 5_000) {
            ix.commit().unwrap();
        }
    }
    ix.commit().unwrap();
    println!(
        "all of it: {:.1} s, {} addresses, most memory {}",
        t.elapsed().as_secs_f64(),
        ix.state.account_count(),
        memory("VmHWM:")
    );
    drop(ix);
    println!(
        "file: {} bytes, store: {} bytes",
        std::fs::metadata(d.join(explorer::FILE)).unwrap().len(),
        std::fs::metadata(d.join(goose_node::store::DB_NAME)).unwrap().len()
    );
    // the same chain's answers, and how long the longest of them takes
    let t = Instant::now();
    let n = node(open(&p, &d), &d, true);
    caught_up(&n);
    println!("a restart: {:.1} s", t.elapsed().as_secs_f64());
    adds_up(&n);
    let a = addr::encode(&m.wallets[0].addr);
    for call in [
        "overview",
        "days",
        "blocks",
        "sends",
        "top",
        "block?height=1",
        &format!("address?addr={a}"),
        &format!("days?addr={a}"),
        &format!("history?addr={a}"),
    ] {
        let t = Instant::now();
        ask(&n, call).unwrap();
        println!("{:.1} ms {call}", t.elapsed().as_secs_f64() * 1e3);
    }
    stop(n, &d);
}
