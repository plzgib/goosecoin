//! Building a block (07 §3): what `build_template` puts in a block and in what order, the bounds on
//! the count and the size, the time, target and parent it uses, and when it gives no template. Every
//! template here is also given a nonce and offered back to the core, which must take it.

use std::ops::{Deref, DerefMut};
use std::path::PathBuf;
use std::sync::Arc;

use goose_node::core::{Core, Tip};
use goose_node::limits::Limits;
use goose_node::template::{Template, HEADER_NO_NONCE};
use goose_node::testnet::test_values;
use goose_rules::bigint::U512;
use goose_rules::codec::{decode_body, Body, Header, OracleSetTx, Send, Tx};
use goose_rules::crypto::{self, SecretKey};
use goose_rules::hash::{address_of, Addr, BURN};
use goose_rules::params::{Params, TEST_SECRET};
use goose_rules::pow;
use goose_rules::state::{Account, Pk, State};

const START_TARGET: &str = "904625697166532776746648320380374280103671755200316906558262375061821325311";
const POW_LIMIT: &str = "7237005577332262213973186563042994240829374041602535252466099000494570602495";
const GENESIS: u64 = 1_800_000_000;
const NOW: u64 = GENESIS + 1_000;
const BALANCE: u64 = 1_000_000_000;

struct Wallet {
    addr: Addr,
    pk: Vec<u8>,
    sk: SecretKey,
}

fn wallet(i: u16) -> Wallet {
    let mut secret = [0u8; 32];
    secret[30..].copy_from_slice(&(i + 100).to_be_bytes());
    let (pk, sk) = crypto::wallet_keys(&secret);
    Wallet {
        addr: address_of(&pk),
        pk,
        sk,
    }
}

/// A core in its own data folder (which goes away with it) on a network whose first state gives
/// `n` wallets a balance each.
struct Rig {
    core: Option<Core>,
    dir: PathBuf,
    p: Arc<Params>,
    ws: Vec<Wallet>,
}

impl Deref for Rig {
    type Target = Core;
    fn deref(&self) -> &Core {
        self.core.as_ref().unwrap()
    }
}

impl DerefMut for Rig {
    fn deref_mut(&mut self) -> &mut Core {
        self.core.as_mut().unwrap()
    }
}

impl Drop for Rig {
    fn drop(&mut self) {
        // the store's connection is closed before its folder is removed
        self.core.take();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// `changes`: parameters of the test network to set, as NAME and a value.
fn rig(name: &str, n: u16, changes: &[(&str, u64)]) -> Rig {
    rig_with(name, n, changes, |_, _| {})
}

/// As [`rig`], `extra` may change the accounts of the first state (the wallets are given).
fn rig_with(
    name: &str,
    n: u16,
    changes: &[(&str, u64)],
    extra: impl FnOnce(&mut Vec<(Addr, Account)>, &[Wallet]),
) -> Rig {
    let tp = vec![format!("START_TARGET={START_TARGET}"), format!("POW_LIMIT={POW_LIMIT}")];
    let mut v = test_values("goosecoin-3-test", &tp, Some(GENESIS as i128)).unwrap();
    for (k, x) in changes {
        assert!(v.set(k, *x), "{k} is not a parameter");
    }
    let base = Params::new(v).unwrap();
    let ws: Vec<Wallet> = (0..n).map(wallet).collect();
    let mut accounts: Vec<(Addr, Account)> = ws
        .iter()
        .map(|w| {
            let a = Account {
                balance: BALANCE,
                ..Default::default()
            };
            (w.addr, a)
        })
        .collect();
    extra(&mut accounts, &ws);
    let mined = accounts.iter().map(|(_, a)| a.balance).sum();
    let state = State::from_accounts(accounts, mined, 0, base.genesis_state().unwrap().sci);
    let p = Arc::new(base.with_first_state(state).unwrap());
    let dir = std::env::temp_dir().join(format!("goose-template-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let core = Core::open(p.clone(), &dir, None, &[], U512::ZERO, Limits::default()).unwrap();
    Rig {
        core: Some(core),
        dir,
        p,
        ws,
    }
}

/// A signed send (01 §7.1).
fn send(p: &Params, w: &Wallet, amount: u64, fee: u64, nonce: u64) -> Vec<u8> {
    let mut s = Send {
        from: w.addr,
        to: BURN,
        amount,
        fee,
        nonce,
        pk: (nonce == 0).then(|| w.pk.clone()),
        sig: Vec::new(),
    };
    let mut msg = p.chain_id().to_vec();
    msg.extend_from_slice(&s.core());
    s.sig = crypto::sign(&w.sk, &msg, &p.ctx_tx, &[0u8; 32]);
    Tx::Send(s).encode()
}

/// An admin entry that names the launch oracle keys again (01 §7.4), signed with the test admin key.
fn admin_entry(p: &Params, n: u64) -> Vec<u8> {
    let (_, sk) = crypto::wallet_keys(&TEST_SECRET);
    let keys: Vec<Vec<u8>> = (0..3).map(|i| vec![0x10 + i as u8; 1312]).collect();
    let mut o = OracleSetTx {
        n,
        k: 2,
        keys,
        sig: Vec::new(),
    };
    let mut msg = p.chain_id().to_vec();
    msg.extend_from_slice(&Tx::OracleSet(o.clone()).core());
    o.sig = crypto::sign(&sk, &msg, &p.ctx_admin, &[0u8; 32]);
    Tx::OracleSet(o).encode()
}

fn offer(core: &mut Core, raw: &[u8], now: u64) {
    let r = core.offer_tx(&None, raw, now).unwrap();
    assert_eq!(r.status, "accepted", "{:?}", r.code);
}

fn miner() -> Addr {
    [0x11; 32]
}

fn make(c: &mut Core, now: u64) -> Template {
    c.template(miner(), &[(miner(), 1)], now, 0).unwrap()
}

/// The body of a template: its entries as the bytes that were offered.
fn txs_of(p: &Params, t: &Template) -> Vec<Vec<u8>> {
    let hdr = Header::decode(&[t.header.clone().unwrap(), vec![0u8; 8]].concat()).unwrap();
    decode_body(p, hdr.version, t.body.as_ref().unwrap())
        .unwrap()
        .txs
        .iter()
        .map(|x| x.encode())
        .collect()
}

/// Gives the template a nonce and offers the block: the core must take it.
fn take_back(c: &mut Core, t: &Template) {
    let p = c.params.clone();
    let mut hdr = t.header.clone().unwrap();
    hdr.extend_from_slice(&[0u8; 8]);
    let mut target = [0u8; 32];
    target.copy_from_slice(&hdr[50..82]);
    let mut nonce = 0u64;
    loop {
        hdr[186..194].copy_from_slice(&nonce.to_le_bytes());
        if pow::meets_target(&pow::pow_hash(&p, &hdr), &target) {
            break;
        }
        nonce += 1;
    }
    hdr.extend_from_slice(t.body.as_ref().unwrap());
    let before = c.tip.height;
    let r = c.offer_block(&None, &hdr, NOW + 10_000).unwrap();
    assert_eq!((r.status, r.code), ("accepted", None));
    assert_eq!(c.tip.height, before + 1);
}

// ------------------------------------------------------------ order (07 §3)

#[test]
fn sends_go_in_by_fee_highest_first() {
    let mut c = rig("fees", 6, &[]);
    let fee = c.p.min_fee;
    let extra = [30, 10, 50, 20, 60, 40];
    let raws: Vec<Vec<u8>> = (0..6).map(|i| send(&c.p, &c.ws[i], 100, fee + extra[i], 0)).collect();
    for r in &raws {
        offer(&mut c, r, NOW);
    }
    let t = make(&mut c, NOW);
    assert!(t.ok(), "{:?}", t.error);
    let want: Vec<Vec<u8>> = [4, 2, 5, 0, 3, 1].iter().map(|i| raws[*i].clone()).collect();
    assert_eq!(txs_of(&c.p, &t), want);
    take_back(&mut c, &t);
    assert!(c.waiting_txs().is_empty());
}

#[test]
fn of_equal_fees_the_one_that_waited_longest_goes_first() {
    let mut c = rig("ties", 4, &[]);
    let fee = c.p.min_fee + 7;
    let raws: Vec<Vec<u8>> = (0..4).map(|i| send(&c.p, &c.ws[i], 100, fee, 0)).collect();
    for i in [2usize, 0, 3, 1] {
        offer(&mut c, &raws[i], NOW + i as u64);
    }
    let t = make(&mut c, NOW + 100);
    let want: Vec<Vec<u8>> = [2, 0, 3, 1].iter().map(|i| raws[*i].clone()).collect();
    assert_eq!(txs_of(&c.p, &t), want);
}

#[test]
fn a_senders_nonces_stay_in_order_whatever_they_pay() {
    let mut c = rig("nonces", 2, &[]);
    let fee = c.p.min_fee;
    let a: Vec<Vec<u8>> = [5, 900, 3]
        .iter()
        .enumerate()
        .map(|(n, f)| send(&c.p, &c.ws[0], 100, fee + f, n as u64))
        .collect();
    let b = send(&c.p, &c.ws[1], 100, fee + 100, 0);
    for r in a.iter().chain([&b]) {
        offer(&mut c, r, NOW);
    }
    let t = make(&mut c, NOW);
    // b pays more than a's first send; a's second pays most but cannot go before its first
    assert_eq!(
        txs_of(&c.p, &t),
        vec![b.clone(), a[0].clone(), a[1].clone(), a[2].clone()]
    );
    take_back(&mut c, &t);
}

#[test]
fn admin_entries_go_in_before_sends_that_pay_more() {
    let mut c = rig("admin", 2, &[]);
    let fee = c.p.min_fee;
    let rich = send(&c.p, &c.ws[0], 100, fee + 5_000, 0);
    let (a0, a1) = (admin_entry(&c.p, 0), admin_entry(&c.p, 1));
    offer(&mut c, &rich, NOW);
    offer(&mut c, &a0, NOW);
    offer(&mut c, &a1, NOW);
    let t = make(&mut c, NOW);
    assert!(t.ok(), "{:?}", t.error);
    assert_eq!(txs_of(&c.p, &t), vec![a0, a1, rich]);
    take_back(&mut c, &t);
}

// ------------------------------------------------------------ bounds (07 §3)

#[test]
fn a_template_holds_no_more_than_max_txs_and_the_highest_fees_stay() {
    let mut c = rig("cap-small", 12, &[("MAX_TXS", 5)]);
    let fee = c.p.min_fee;
    let raws: Vec<Vec<u8>> = (0..12)
        .map(|i| send(&c.p, &c.ws[i], 100, fee + 10 * i as u64, 0))
        .collect();
    for r in &raws {
        offer(&mut c, r, NOW);
    }
    let t = make(&mut c, NOW);
    let want: Vec<Vec<u8>> = (7..12).rev().map(|i| raws[i].clone()).collect();
    assert_eq!(txs_of(&c.p, &t), want);
    // what is left out stays in the list
    assert_eq!(c.waiting_txs().len(), 12);
    take_back(&mut c, &t);
    assert_eq!(c.waiting_txs().len(), 7);
}

#[test]
fn eighty_entries_are_the_most_in_a_block_on_the_default_rules() {
    let mut c = rig("cap-80", 85, &[]);
    assert_eq!(c.p.max_txs, 80);
    let fee = c.p.min_fee;
    let raws: Vec<Vec<u8>> = (0..85).map(|i| send(&c.p, &c.ws[i], 100, fee + i as u64, 0)).collect();
    for r in &raws {
        offer(&mut c, r, NOW);
    }
    let t = make(&mut c, NOW);
    assert!(t.ok(), "{:?}", t.error);
    assert!(t.body.as_ref().unwrap().len() as u64 <= c.p.max_body_bytes);
    let got = txs_of(&c.p, &t);
    assert_eq!(got.len(), 80);
    let want: Vec<Vec<u8>> = (5..85).rev().map(|i| raws[i].clone()).collect();
    assert_eq!(got, want);
    take_back(&mut c, &t);
    assert_eq!(c.waiting_txs().len(), 5);
}

/// The number of bytes of a body with the split of `make` and nothing else.
fn bare_body() -> u64 {
    Body::new(vec![(miner(), 1)], vec![], vec![]).encode().len() as u64
}

#[test]
fn a_template_stays_within_the_size_bound() {
    let probe = rig("size-probe", 1, &[]);
    let one = send(&probe.p, &probe.ws[0], 100, probe.p.min_fee, 0).len() as u64;
    drop(probe);
    // room for exactly three entries: the bound is "not over", so the third that fills it goes in
    for (room, want) in [(3 * one, 3), (3 * one - 1, 2), (3 * one + one / 2, 3)] {
        let mut c = rig(&format!("size-{room}"), 6, &[("MAX_BODY_BYTES", bare_body() + room)]);
        let fee = c.p.min_fee;
        let raws: Vec<Vec<u8>> = (0..6)
            .map(|i| send(&c.p, &c.ws[i], 100, fee + 10 * i as u64, 0))
            .collect();
        for r in &raws {
            offer(&mut c, r, NOW);
        }
        let t = make(&mut c, NOW);
        assert!(t.ok(), "{:?}", t.error);
        assert_eq!(txs_of(&c.p, &t).len(), want, "room for {room} bytes");
        assert!(t.body.as_ref().unwrap().len() as u64 <= c.p.max_body_bytes);
        let top: Vec<Vec<u8>> = (6 - want..6).rev().map(|i| raws[i].clone()).collect();
        assert_eq!(txs_of(&c.p, &t), top);
        assert_eq!(
            c.waiting_txs().len(),
            6,
            "an entry left out for its size is not dropped"
        );
        take_back(&mut c, &t);
    }
}

#[test]
fn an_entry_that_does_not_fit_is_left_out_and_a_smaller_one_after_it_still_goes_in() {
    // the first send of an account carries its public key and is the larger one
    let probe = rig("fit-probe", 1, &[]);
    let big = send(&probe.p, &probe.ws[0], 100, probe.p.min_fee, 0).len() as u64;
    let small = send(&probe.p, &probe.ws[0], 100, probe.p.min_fee, 1).len() as u64;
    drop(probe);
    assert!(small < big);
    let room = big + small + 1;
    let mut c = rig_with("fit", 3, &[("MAX_BODY_BYTES", bare_body() + room)], |accounts, ws| {
        // wallet 2 has sent before: its account holds its key and its next send is the small one
        let a = &mut accounts[2].1;
        a.nonce = 1;
        a.pk = Some(Pk::from(&ws[2].pk[..]));
    });
    let fee = c.p.min_fee;
    let a = send(&c.p, &c.ws[0], 100, fee + 300, 0);
    let b = send(&c.p, &c.ws[1], 100, fee + 200, 0); // does not fit after a
    let s = send(&c.p, &c.ws[2], 100, fee + 100, 1);
    assert_eq!(s.len() as u64, small);
    for r in [&a, &b, &s] {
        offer(&mut c, r, NOW);
    }
    let t = make(&mut c, NOW);
    assert!(t.ok(), "{:?}", t.error);
    assert_eq!(txs_of(&c.p, &t), vec![a, s]);
    assert_eq!(c.waiting_txs().len(), 3);
    take_back(&mut c, &t);
}

// ------------------------------------------------------------ the header (07 §3)

#[test]
fn the_header_has_the_time_the_parent_the_height_and_the_target_the_rules_ask_for() {
    let mut c = rig("header", 1, &[]);
    let first = make(&mut c, NOW);
    take_back(&mut c, &first);
    for _ in 0..4 {
        let t = make(&mut c, NOW);
        take_back(&mut c, &t);
    }
    let tip_time = c.tip.time;
    let tip_id = c.tip.id;
    let want_target = c.next_target(&tip_id).unwrap().unwrap();
    for (now, time) in [
        (tip_time - 1000, tip_time + 1),
        (tip_time, tip_time + 1),
        (tip_time + 1, tip_time + 1),
        (tip_time + 7, tip_time + 7),
        (tip_time + 1_000_000, tip_time + 1_000_000),
    ] {
        let t = make(&mut c, now);
        assert!(t.ok(), "{:?}", t.error);
        let raw = t.header.unwrap();
        assert_eq!(raw.len(), HEADER_NO_NONCE);
        let h = Header::decode(&[raw, vec![0u8; 8]].concat()).unwrap();
        assert_eq!(h.time, time, "clock {now}");
        assert_eq!((h.height, h.prev, h.target), (c.tip.height + 1, tip_id, want_target));
        assert_eq!(h.miner, miner());
    }
    // the extranonce is the caller's
    let t = c.template(miner(), &[(miner(), 1)], NOW, 77).unwrap();
    let h = Header::decode(&[t.header.unwrap(), vec![0u8; 8]].concat()).unwrap();
    assert_eq!(h.extranonce, 77);
}

#[test]
fn building_a_template_changes_neither_the_chain_nor_the_waiting_list_and_is_repeatable() {
    let mut c = rig("pure", 3, &[("MAX_TXS", 2)]);
    let fee = c.p.min_fee;
    for i in 0..3 {
        let r = send(&c.p, &c.ws[i], 100, fee + i as u64, 0);
        offer(&mut c, &r, NOW);
    }
    let (tip, waiting) = (c.tip.id, c.waiting_txs());
    let a = make(&mut c, NOW);
    let b = make(&mut c, NOW);
    assert_eq!((a.header.clone(), a.body.clone()), (b.header, b.body));
    assert_eq!((c.tip.id, c.tip.height), (tip, 0));
    assert_eq!(c.waiting_txs(), waiting);
}

#[test]
fn the_state_root_in_the_header_is_the_state_the_block_makes() {
    // a block that carries sends is taken back by the rules, which check the state root
    let mut c = rig("root", 3, &[]);
    let fee = c.p.min_fee;
    for i in 0..3 {
        let r = send(&c.p, &c.ws[i], 1_000 * (i as u64 + 1), fee + i as u64, 0);
        offer(&mut c, &r, NOW);
    }
    let t = make(&mut c, NOW);
    assert_eq!(txs_of(&c.p, &t).len(), 3);
    take_back(&mut c, &t);
    let t2 = make(&mut c, NOW);
    assert!(t2.ok());
    take_back(&mut c, &t2);
}

// ------------------------------------------------------------ the split and no template at all

#[test]
fn a_split_is_sorted_and_one_with_too_many_newcomers_is_refused_with_a_reason_not_cut() {
    let mut c = rig("split", 2, &[]);
    let max = c.p.max_new_members as usize;
    let new: Vec<Addr> = (0..=max).map(|i| [i as u8 + 1; 32]).collect();
    let t = c
        .template(miner(), &new.iter().map(|a| (*a, 1)).collect::<Vec<_>>(), NOW, 0)
        .unwrap();
    assert_eq!(t.code.as_deref(), Some("E_NEW_MEMBERS"));
    assert!(t.header.is_none() && t.body.is_none() && t.error.is_some() && !t.ok());
    // as many newcomers as the rules allow is fine, in any order, and the block has them sorted
    let mut split: Vec<(Addr, u32)> = new[..max].iter().rev().map(|a| (*a, 1)).collect();
    let t = c.template(miner(), &split, NOW, 0).unwrap();
    assert!(t.ok(), "{:?}", t.error);
    let h = Header::decode(&[t.header.clone().unwrap(), vec![0u8; 8]].concat()).unwrap();
    let body = decode_body(&c.p, h.version, t.body.as_ref().unwrap()).unwrap();
    split.sort();
    assert_eq!(body.split, split);
    // members that are already in the state are not newcomers
    let mut known: Vec<(Addr, u32)> = c.ws.iter().map(|w| (w.addr, 1)).collect();
    known.extend(new[..max].iter().map(|a| (*a, 1)));
    assert!(c.template(miner(), &known, NOW, 0).unwrap().ok());
    take_back(&mut c, &t);
    // a reserved address in the split is refused by the rules and told as that
    let t = c.template(miner(), &[(BURN, 1)], NOW, 0).unwrap();
    assert_eq!(t.code.as_deref(), Some("E_SPLIT"));
    assert!(t.header.is_none());
}

#[test]
fn no_template_when_the_parent_has_the_last_time_there_is() {
    let mut c = rig("time-max", 1, &[]);
    let tip = Tip {
        time: u64::MAX,
        ..(*c.tip).clone()
    };
    c.tip = Arc::new(tip);
    let t = make(&mut c, NOW);
    assert_eq!(t.code.as_deref(), Some("E_TIME"));
    assert!(t.header.is_none() && t.body.is_none());
}

#[test]
fn no_template_while_the_node_is_catching_up() {
    let mut c = rig("catching-up", 1, &[]);
    c.min_work = U512::from_u64(u64::MAX).mul_u64(u64::MAX);
    assert!(c.catching_up());
    let t = make(&mut c, NOW);
    assert_eq!(t.code.as_deref(), Some("NOT_READY"));
    assert!(t.header.is_none() && t.body.is_none());
    c.min_work = U512::ZERO;
    assert!(make(&mut c, NOW).ok());
}

#[test]
fn no_work_at_height_zero_before_genesis_but_work_goes_on_when_a_later_tip_is_ahead_of_the_clock() {
    // 07 §3, node policy: a producer asks `not_yet`; the template itself is as before (see the header test)
    let mut c = rig("not-yet", 1, &[]);
    assert_eq!((c.tip.height, c.tip.time), (0, GENESIS));
    assert!(c.not_yet(GENESIS - 1) && c.not_yet(0));
    assert!(!c.not_yet(GENESIS) && !c.not_yet(NOW));
    assert!(make(&mut c, NOW).ok());
    let first = make(&mut c, NOW);
    take_back(&mut c, &first);
    let t = c.tip.time;
    assert_eq!(c.tip.height, 1);
    // above height 0 a tip ahead of the clock (within FUTURE_LIMIT) holds no one back
    assert!(!c.not_yet(t - 1) && !c.not_yet(t) && !c.not_yet(t + 1));
    // the clock before the tip's time still gives the same template as it always did: not a chain rule
    let h = Header::decode(&[make(&mut c, t - 1).header.unwrap(), vec![0u8; 8]].concat()).unwrap();
    assert_eq!(h.time, t + 1);
}
