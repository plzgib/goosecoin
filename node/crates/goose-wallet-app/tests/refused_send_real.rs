//! Refused sends against real nodes in this process: a reorganisation takes a wallet's income away for a block, its
//! node drops the sends that spent it and refuses them, and a peer that was on the other branch for longer still holds
//! them. Whatever is sent next, nobody is paid twice unless the person was asked first. Test proof of work: fast.

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use goose_node::core::Core;
use goose_node::limits::Limits;
use goose_node::net::jobs::Class;
use goose_node::net::limits::NetLimits;
use goose_node::net::node::{Node, Options};
use goose_rules::bigint::U512;
use goose_rules::codec::{to_hex, HEADER_LEN};
use goose_rules::hash::Addr;
use goose_rules::params::Params;
use goose_rules::pow;
use goose_wallet::keys::Keys;
use goose_wallet::node::NodeClient;
use goose_wallet_app::backend::{Backend, Config, Edition};
use serde_json::{json, Value};

const NET: &str = "goosecoin-3-test";

fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs()
}

fn ok(v: Value) -> Value {
    assert_eq!(v["ok"], Value::Bool(true), "{v}");
    v
}

fn wait(what: &str, mut f: impl FnMut() -> bool) {
    let t0 = Instant::now();
    while !f() {
        assert!(t0.elapsed() < Duration::from_secs(60), "timed out: {what}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn core(p: &Arc<Params>, dir: &Path) -> Core {
    Core::open(p.clone(), dir, None, &[], U512::ZERO, Limits::default()).unwrap()
}

fn node(p: &Arc<Params>, dir: &Path, peers: Vec<String>) -> (Arc<Node>, NodeClient) {
    let mut lim = NetLimits::default();
    (lim.rate_read, lim.rate_post, lim.conn_per_addr) = (lim.rate_read * 1000.0, lim.rate_post * 1000.0, lim.conn_max);
    let opts = Options {
        host: "127.0.0.1".into(),
        port: 0,
        public: true,
        alone: peers.is_empty(),
        peers,
        proxies: vec![],
        allow_private: true,
        origins: vec![],
        discovery: false,
        start_sync: true,
        clock_offset: 0,
    };
    let n = Node::new(core(p, dir), lim, opts, Some(dir)).unwrap();
    n.start();
    let c = NodeClient::new(&url(&n), p).unwrap();
    (n, c)
}

fn url(n: &Node) -> String {
    format!("http://127.0.0.1:{}", n.port())
}

/// The sends on the node's waiting list.
fn waiting(n: &Node) -> Vec<Vec<u8>> {
    n.run(Class::Reads, |c| Ok(c.waiting_txs())).unwrap()
}

/// The next block on `c`, paid to `miner`, with the time its height is due: two branches are equally heavy.
fn mine(c: &mut Core, miner: Addr) -> Vec<u8> {
    let at = c.params.genesis_time + (c.tip.height + 1) * c.params.block_time;
    let t = c.template(miner, &[], at, 0).unwrap();
    let mut block = t.header.unwrap();
    let target = block[50..82].try_into().unwrap();
    block.extend_from_slice(&[0; 8]);
    for nonce in 0u64.. {
        block[186..194].copy_from_slice(&nonce.to_le_bytes());
        if pow::meets_target(&pow::pow_hash(&c.params, &block), &target) {
            break;
        }
    }
    block.extend_from_slice(&t.body.unwrap());
    give(c, &block);
    block
}

fn give(c: &mut Core, block: &[u8]) {
    assert_eq!(c.offer_block(&None, block, now()).unwrap().status, "accepted");
}

/// A branch as a peer passes it on: its headers, then the blocks.
fn post(to: &NodeClient, blocks: &[Vec<u8>]) {
    let headers: Vec<_> = blocks.iter().map(|b| to_hex(&b[..HEADER_LEN])).collect();
    to.call("POST", "/p2p/headers", Some(&json!({"headers": headers})))
        .unwrap();
    for b in blocks {
        let r = to
            .call("POST", "/p2p/block", Some(&json!({"block": to_hex(b)})))
            .unwrap();
        assert!(r["status"] == "accepted" || r["status"] == "known", "{r:?}");
    }
}

/// The wallet's node `near` refused the first `sends` sends (to 1 and to 2, numbers 0 and 1), and has the income
/// again; `far` holds them all the same.
struct Stage {
    p: Arc<Params>,
    tmp: std::path::PathBuf,
    w: Arc<Backend>,
    near: (Arc<Node>, NodeClient),
    far: (Arc<Node>, NodeClient),
}

fn payee(n: u8) -> Keys {
    Keys::from_secret(&[n; 32])
}

fn stage(name: &str, sends: u8) -> Stage {
    let tmp = std::env::temp_dir().join(format!("goose-refused-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    let genesis = now() as i128 - 900;
    let p = Arc::new(goose_wallet::params_for(NET, &[], Some(genesis)).unwrap());
    let (near, far) = (node(&p, &tmp.join("near"), vec![]), node(&p, &tmp.join("far"), vec![]));
    std::fs::create_dir_all(tmp.join("w")).unwrap();
    std::fs::write(tmp.join("w/settings.json"), json!({"start_mining": false}).to_string()).unwrap();
    let w = Backend::open(Config {
        edition: Some(Edition::Mini),
        data: tmp.join("w"),
        net: NET.into(),
        test_params: vec![],
        genesis_time: Some(genesis),
        peers: vec![],
        pool_url: Some(url(&near.0)),
        allow_private_peers: true,
    })
    .unwrap();
    w.set_science_port(
        std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port(),
    );
    let made = ok(w.call("wallet.create", &json!({"password": null, "passphrase": null})));
    let me = goose_wallet::addr::decode(made["address"].as_str().unwrap()).unwrap();
    let other = payee(9).addr;

    // two branches from one block: the wallet's income is in the first, and comes one block later in the second
    let (mut a, mut b) = (core(&p, &tmp.join("a")), core(&p, &tmp.join("b")));
    let first = mine(&mut a, other);
    give(&mut b, &first);
    let ours: Vec<_> = (0..3).map(|_| mine(&mut a, me)).collect();
    let theirs: Vec<_> = [other, other, other, me].iter().map(|m| mine(&mut b, *m)).collect();
    for x in [&near.1, &far.1] {
        post(x, std::slice::from_ref(&first));
    }
    post(&far.1, &ours);
    post(&near.1, &ours[..2]);
    w.tick();
    for n in 1..=sends {
        ok(w.call("wallet.send", &json!({"to": payee(n).address(), "amount": "0.1"})));
    }
    // what a node passes on to its peers
    for raw in waiting(&near.0) {
        ok(Value::Object(far.1.post_tx(&raw).unwrap()));
    }
    w.tick();
    // the wallet's node moves to the other branch before the income is in it, and the minute's offer comes just then
    post(&near.1, &theirs[..3]);
    let s = Stage { p, tmp, w, near, far };
    let expected = &["refused (E_TX_FUNDS)", "refused (E_TX_NONCE)"][..sends.into()];
    wait("wallet to record the refusals before the income returns", || {
        s.w.offer_sends_again_now();
        s.w.tick();
        s.statuses() == expected
    });
    post(&s.near.1, &theirs[3..]);
    s.w.offer_sends_again_now();
    s.w.tick();
    assert_eq!(s.statuses(), expected);
    // the peer moves later, when the income is there: it drops nothing
    post(&s.far.1, &theirs);
    assert_eq!((waiting(&s.near.0).len(), waiting(&s.far.0).len()), (0, sends.into()));
    s
}

impl Stage {
    /// The state of each send, oldest first.
    fn statuses(&self) -> Vec<String> {
        let a = ok(self.w.call("wallet.activity", &json!({})));
        let sent = a["items"]
            .as_array()
            .unwrap()
            .iter()
            .rev()
            .filter(|x| x["kind"] == "sent");
        sent.map(|x| x["status"].as_str().unwrap().to_string()).collect()
    }

    fn pay(&self, to: u8, again_ok: bool) -> bool {
        let a = json!({"to": payee(to).address(), "amount": "0.1", "again_ok": again_ok});
        self.w.call("wallet.send", &a)["ok"] == true
    }

    /// A node between the two passes on what each of them holds, as any peer does, and `miner` finds the blocks.
    /// How often 1 and 2 were paid.
    fn paid(&self, miner: &Arc<Node>) -> [u64; 2] {
        let (between, _) = node(
            &self.p,
            &self.tmp.join("between"),
            vec![url(&self.near.0), url(&self.far.0)],
        );
        wait("the miner has both numbers", || waiting(miner).len() == 2);
        miner.set_mining(true, 1, Some(payee(9).addr)).unwrap();
        wait("they are in blocks", || waiting(miner).is_empty());
        between.stop();
        miner
            .run(Class::Reads, |c| {
                Ok([1, 2].map(|n| c.tip.state.get(&payee(n).addr).balance / (c.params.coin / 10)))
            })
            .unwrap()
    }
}

impl Drop for Stage {
    fn drop(&mut self) {
        self.w.close();
        self.near.0.stop();
        self.far.0.stop();
        let _ = std::fs::remove_dir_all(&self.tmp);
    }
}

#[test]
fn two_refused_sends_and_the_second_is_made_again_first() {
    let s = stage("second-first", 2);
    assert!(
        !s.pay(2, false),
        "it takes number 0, and the old one with number 1 can land behind it: asked first"
    );
    // what the question is for
    assert!(s.pay(2, true));
    assert_eq!(s.paid(&s.near.0), [0, 2]);
}

#[test]
fn a_refused_send_whose_number_another_send_took_is_made_again() {
    let s = stage("number-taken", 1);
    assert!(
        s.pay(3, false),
        "it takes the refused send's number: only one of them can land, nothing is asked"
    );
    assert!(
        !s.pay(1, false),
        "the refused one can land in place of that send, beside this one: asked first"
    );
    // what the question is for
    assert!(s.pay(1, true));
    assert_eq!(s.paid(&s.far.0), [2, 0]);
}

#[test]
fn the_question_comes_when_the_refused_payee_is_paid_again() {
    let s = stage("spent", 1);
    assert!(s.pay(3, false), "it takes the refused send's number: nothing is asked");
    assert!(s.pay(4, false), "somebody else is paid: nothing is asked");
    assert!(!s.pay(1, false), "the question was not used up on them");
}
