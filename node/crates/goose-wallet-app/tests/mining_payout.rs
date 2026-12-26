//! What mining for a goose pool pays a light wallet, in its activity. A real pool's node on the loopback address, on a
//! test chain where every hash is a block: the test makes the blocks, the chain's own rules pay them, and nothing is
//! mined. A pool's block names the members it pays (`Body::split`), so a payout is never a guess; what the chain does
//! not say is mining must not be listed as mining.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use goose_node::core::Core;
use goose_node::limits::Limits;
use goose_node::net::jobs::Class;
use goose_node::net::limits::NetLimits;
use goose_node::net::node::{Node, Options};
use goose_rules::bigint::U512;
use goose_wallet_app::backend::{Backend, Config, Edition};
use serde_json::{json, Value};

const NET: &str = "goosecoin-3-test";
const COIN: u64 = 100_000_000;
/// The pool's own wallet: the miner its blocks name.
const POOL: [u8; 32] = [7; 32];
/// Another member of the pool.
const MEMBER: [u8; 32] = [8; 32];

fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs()
}

fn ok(v: Value) -> Value {
    assert_eq!(v["ok"], Value::Bool(true), "{v}");
    v
}

/// Every hash meets this target.
fn test_params() -> Vec<String> {
    let any = U512::pow2(256).sub(&U512::from_u64(1)).to_decimal();
    vec![format!("START_TARGET={any}"), format!("POW_LIMIT={any}")]
}

/// One line of the activity: kind, amount, sender, block.
type Line = (String, String, Option<String>, Option<u64>);

struct World {
    tmp: PathBuf,
    genesis: i128,
    node: Arc<Node>,
    /// The wallet under test: light, its goose pool is `node`.
    w: Arc<Backend>,
    me: [u8; 32],
    words: String,
}

impl Drop for World {
    fn drop(&mut self) {
        self.w.stop_engines();
        self.node.request_stop("the test ends");
        self.node.stop();
        let _ = std::fs::remove_dir_all(&self.tmp);
    }
}

fn light(dir: &Path, genesis: i128, node: &Node) -> Arc<Backend> {
    std::fs::create_dir_all(dir).unwrap();
    std::fs::write(dir.join("settings.json"), json!({"start_mining": false}).to_string()).unwrap();
    let b = Backend::open(Config {
        edition: Some(Edition::Mini),
        data: dir.to_path_buf(),
        net: NET.into(),
        test_params: test_params(),
        genesis_time: Some(genesis),
        peers: vec![],
        pool_url: Some(format!("http://127.0.0.1:{}", node.port())),
        allow_private_peers: true,
    })
    .unwrap();
    b.set_science_port(9); // never a real BOINC on the PC that runs this
    b
}

fn address_of(made: &Value) -> [u8; 32] {
    goose_wallet::addr::decode(made["address"].as_str().unwrap()).unwrap()
}

fn world(name: &str) -> World {
    let tmp = std::env::temp_dir().join(format!("goose-payout-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    let genesis = now() as i128 - 1800; // room for 60 blocks
    let p = Arc::new(goose_wallet::params_for(NET, &test_params(), Some(genesis)).unwrap());
    let dir = tmp.join("pool");
    let core = Core::open(p, &dir, None, &[], U512::ZERO, Limits::default()).unwrap();
    let mut lim = NetLimits::default();
    (lim.rate_read, lim.rate_post, lim.rate_pool) = (lim.rate_read * 50.0, lim.rate_post * 50.0, lim.rate_pool * 50.0);
    let opts = Options {
        host: "127.0.0.1".into(),
        port: 0,
        public: true,
        peers: vec![],
        proxies: vec![],
        allow_private: true,
        origins: vec![],
        alone: true,
        discovery: false,
        start_sync: true,
        clock_offset: 0,
    };
    let node = Node::new(core, lim, opts, Some(&dir)).unwrap();
    node.serve_pool(POOL, &dir.join("pool"), "pool.test").unwrap();
    node.start();
    let w = light(&tmp.join("w"), genesis, &node);
    let made = ok(w.call("wallet.create", &json!({"password": null, "passphrase": null})));
    w.tick(); // the balance it measures changes from
    let (me, words) = (address_of(&made), made["words"].as_str().unwrap().to_string());
    World { tmp, genesis, node, w, me, words }
}

impl World {
    /// The next block of the chain, with the sends that wait; returns its height.
    fn block(&self, miner: [u8; 32], split: &[([u8; 32], u32)]) -> u64 {
        let (mut split, at) = (split.to_vec(), now());
        split.sort();
        let made = self.node.job(Class::Control, 120.0, move |c| {
            let t = c.template(miner, &split, c.tip.time + 30, 0)?;
            let block = [t.header.unwrap(), vec![0; 8], t.body.unwrap()].concat();
            let said = c.offer_block(&None, &block, at)?.status;
            Ok((said.to_string(), c.tip.height))
        });
        let (said, height) = made.unwrap();
        assert_eq!(said, "accepted");
        // the job's answer comes before the node publishes its new tip, and a wallet reads the published one
        let t0 = std::time::Instant::now();
        while self.node.tip().height < height {
            assert!(t0.elapsed().as_secs() < 10, "the node did not publish block {height}");
            std::thread::yield_now();
        }
        height
    }

    /// A block of the goose pool that pays this wallet a quarter and another member the rest.
    fn pool_block(&self) -> u64 {
        self.block(POOL, &[(self.me, 1), (MEMBER, 3)])
    }

    /// Another wallet, with the reward of one block to spend.
    fn payer(&self) -> (Arc<Backend>, String) {
        let b = light(&self.tmp.join("payer"), self.genesis, &self.node);
        let made = ok(b.call("wallet.create", &json!({"password": null, "passphrase": null})));
        self.block(address_of(&made), &[]);
        self.w.tick();
        (b, made["address"].as_str().unwrap().to_string())
    }

    fn balance(&self) -> u64 {
        ok(self.w.call("wallet.balance", &json!({})))["balance_base"].as_str().unwrap().parse().unwrap()
    }

    /// The activity, oldest first.
    fn lines(&self) -> Vec<Line> {
        let a = ok(self.w.call("wallet.activity", &json!({})));
        let line = |x: &Value| {
            let text = |k: &str| x[k].as_str().map(String::from);
            (text("kind").unwrap(), text("amount_goose").unwrap(), text("other"), x["height"].as_u64())
        };
        a["items"].as_array().unwrap().iter().rev().map(line).collect()
    }
}

/// What the rules (03 §4.1) pay a member with `weight` of `all` for the block at `height`: every block mines the same
/// part of what is left, so the height alone gives the reward.
fn share(w: &World, height: u64, weight: u64, all: u64) -> u64 {
    let p = goose_wallet::params_for(NET, &test_params(), Some(w.genesis)).unwrap();
    let (mut mined, mut reward) = (0, 0);
    for _ in 0..height {
        reward = (p.max_supply - mined) / p.emission_k;
        mined += reward;
    }
    (goose_rules::block::miners_part(reward, p.dev_share) as u128 * weight as u128 / all as u128) as u64
}

/// The lines without their blocks, in the order of their kinds.
fn kinds(w: &World) -> Vec<(String, String)> {
    let mut k: Vec<_> = w.lines().into_iter().map(|l| (l.0, l.1)).collect();
    k.sort();
    k
}

fn kind(kind: &str, amount: u64) -> (String, String) {
    (kind.into(), goose_wallet::send::show_amount(amount, COIN))
}

fn line(kind: &str, amount: u64, from: Option<&str>, height: u64) -> Line {
    (kind.into(), goose_wallet::send::show_amount(amount, COIN), from.map(String::from), Some(height))
}

fn my_address(w: &World) -> String {
    goose_wallet::addr::encode(&w.me)
}

#[test]
fn a_pool_blocks_payout_is_a_payout_line() {
    let w = world("plain");
    let h = w.pool_block();
    w.w.tick();
    let paid = w.balance();
    assert!(paid > 0, "the chain's rules paid the member");
    assert_eq!(paid, share(&w, h, 1, 4), "the block and its height say the amount");
    assert_eq!(w.lines(), [line("payout", paid, None, h)]);
}

/// The pool's operator mines in its own pool: its blocks name it as the miner and as a member.
#[test]
fn a_pool_blocks_payout_to_the_miner_its_header_names_is_a_payout() {
    let w = world("operator");
    let h = w.block(w.me, &[(w.me, 1), (MEMBER, 3)]);
    w.w.tick();
    assert_eq!(w.lines(), [line("payout", share(&w, h, 1, 4), None, h)]);
}

#[test]
fn a_block_mined_alone_and_a_pool_payout_in_one_look_are_told_apart() {
    let w = world("mixed");
    let alone = w.block(w.me, &[]);
    let pool = w.pool_block();
    w.w.tick();
    assert_eq!(w.balance(), share(&w, alone, 1, 1) + share(&w, pool, 1, 4));
    assert_eq!(kinds(&w), [kind("mined", share(&w, alone, 1, 1)), kind("payout", share(&w, pool, 1, 4))]);
}

/// A pool's block that pays only others says nothing of what came in with it.
#[test]
fn a_pool_block_that_does_not_pay_this_wallet_is_no_payout() {
    let w = world("others");
    let alone = w.block(w.me, &[]);
    w.block(POOL, &[(MEMBER, 1)]);
    w.w.tick();
    assert_eq!(kinds(&w), [kind("mined", share(&w, alone, 1, 1))]);
}

#[test]
fn a_payment_and_a_pool_payout_in_one_look_are_two_right_lines() {
    let w = world("both");
    let (payer, from) = w.payer();
    ok(payer.call("wallet.send", &json!({"to": my_address(&w), "amount": "0.1"})));
    let h = w.pool_block(); // it holds the payment and pays the members
    w.w.tick();
    payer.stop_engines();
    let paid = w.balance() - COIN / 10;
    assert!(paid > 0);
    assert_eq!(w.lines(), [line("received", COIN / 10, Some(&from), h), line("payout", paid, None, h)]);
}

#[test]
fn a_payment_stays_received_with_its_sender() {
    let w = world("payment");
    let (payer, from) = w.payer();
    ok(payer.call("wallet.send", &json!({"to": my_address(&w), "amount": "0.1"})));
    let h = w.block(MEMBER, &[]);
    w.w.tick();
    payer.stop_engines();
    assert_eq!(w.balance(), COIN / 10);
    assert_eq!(w.lines(), [line("received", COIN / 10, Some(&from), h)]);
}

/// A faucet pays with an ordinary send. The pool's block that holds it does not pay this wallet.
#[test]
fn a_faucet_payout_in_a_pools_block_stays_received_with_its_sender() {
    let w = world("faucet");
    let (faucet, from) = w.payer();
    ok(faucet.call("wallet.send", &json!({"to": my_address(&w), "amount": "0.02"})));
    let h = w.block(POOL, &[(MEMBER, 1)]);
    w.w.tick();
    faucet.stop_engines();
    assert_eq!(w.balance(), COIN / 50);
    assert_eq!(w.lines(), [line("received", COIN / 50, Some(&from), h)]);
}

#[test]
fn a_block_mined_alone_stays_mined() {
    let w = world("alone");
    let h = w.block(w.me, &[]);
    w.w.tick();
    let paid = w.balance();
    assert!(paid > 0);
    assert_eq!(w.lines(), [line("mined", paid, None, h)]);
}

/// Another copy of the wallet sends in the block that also pays a payout: the balance grows by less than the payout,
/// and that difference is no payout. Nothing is listed, or the payout as the chain paid it.
#[test]
fn what_another_copy_of_the_wallet_does_is_not_counted_as_mining() {
    let w = world("copy");
    w.block(w.me, &[]);
    w.w.tick();
    let (before, had) = (w.lines(), w.balance());
    let copy = light(&w.tmp.join("copy"), w.genesis, &w.node);
    ok(copy.call("wallet.restore", &json!({"words": w.words, "password": null, "passphrase": null})));
    let sent = ok(copy.call("wallet.send", &json!({"to": goose_wallet::addr::encode(&MEMBER), "amount": "0.01"})));
    let fee = goose_wallet::params_for(NET, &test_params(), Some(w.genesis)).unwrap().min_fee;
    assert!(sent["id"].is_string(), "{sent}");
    let h = w.pool_block();
    w.w.tick();
    copy.stop_engines();
    assert!(w.balance() > had, "the payout is more than the send");
    let paid = w.balance() + COIN / 100 + fee - had;
    let new = w.lines().split_off(before.len());
    assert!(new.is_empty() || new == [line("payout", paid, None, h)], "{new:?}");
}

/// More blocks than one look at a pool reads: what came in is listed whole and once, and never as a block found alone.
#[test]
fn a_payout_in_a_gap_too_long_to_read_is_listed_once() {
    let w = world("gap");
    w.pool_block();
    for _ in 0..goose_wallet_app::income::RECEIPT_BLOCKS + 1 {
        w.block(MEMBER, &[]);
    }
    w.w.tick();
    let lines = w.lines();
    assert_eq!(lines.len(), 1, "{lines:?}");
    assert_eq!(lines[0].1, goose_wallet::send::show_amount(w.balance(), COIN));
    assert_eq!(lines[0].0, "received");
}

/// The wallet says what mining has paid it, apart from the list: payments are not in it, and a restart keeps it.
#[test]
fn mining_totals_are_saved_and_payments_are_not_in_them() {
    let mut w = world("totals");
    let mining = |w: &World| {
        let a = ok(w.w.call("wallet.activity", &json!({})));
        (a["totals"]["all"]["mining"].clone(), a["totals"]["week"]["mining"].clone(), a["totals"]["since"].clone())
    };
    let goose = |n: u64| Value::from(goose_wallet::send::show_amount(n, COIN));
    let alone = w.block(w.me, &[]);
    w.w.tick();
    let pool = w.pool_block();
    w.w.tick();
    let paid = share(&w, alone, 1, 1) + share(&w, pool, 1, 4);
    let first = mining(&w);
    assert_eq!((&first.0, &first.1), (&goose(paid), &goose(paid)));
    assert!(first.2.as_u64().is_some_and(|t| t <= now()));
    let (payer, _) = w.payer();
    ok(payer.call("wallet.send", &json!({"to": my_address(&w), "amount": "0.01"})));
    w.block(MEMBER, &[]);
    w.w.tick();
    payer.stop_engines();
    assert!(w.lines().iter().any(|l| l.0 == "received"));
    assert_eq!(mining(&w), first, "a payment is not mining");
    w.w.stop_engines();
    w.w = light(&w.tmp.join("w"), w.genesis, &w.node);
    ok(w.w.call("wallet.unlock", &json!({"password": null})));
    w.w.tick();
    assert_eq!(mining(&w), first);
}
