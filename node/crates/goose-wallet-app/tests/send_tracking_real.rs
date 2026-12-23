//! The send tracker against real nodes in this process: where a send is found does not depend on how long the
//! wallet was away or on how many blocks it would have to ask for, and "not found" is never "refused". A lone node
//! mines fast blocks (about one a second); the person's time away is modelled by moving the send's `time` in
//! activity.json back, nothing else. Slow (real blocks): ignored by default.
//!
//! cargo test -p goose-wallet-app --no-default-features --test send_tracking_real -- --ignored --nocapture --test-threads 1

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use goose_node::core::Core;
use goose_node::limits::Limits;
use goose_node::net::limits::NetLimits;
use goose_node::net::node::{Node, Options};
use goose_rules::bigint::U512;
use goose_rules::params::Params;
use goose_wallet::keys::Keys;
use goose_wallet::node::NodeClient;
use goose_wallet_app::backend::{Backend, Config, Edition};
use serde_json::{json, Value};

const NET: &str = "goosecoin-3-test";
const START_TARGET: &str = "904625697166532776746648320380374280103671755200316906558262375061821325311";
const POW_LIMIT: &str = "7237005577332262213973186563042994240829374041602535252466099000494570602495";

fn tp() -> Vec<String> {
    vec![format!("START_TARGET={START_TARGET}"), format!("POW_LIMIT={POW_LIMIT}")]
}

fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs()
}

/// A lone node that mines; `scale` multiplies its request rates (1.0: the node's own defaults).
fn miner_node(dir: &Path, p: Arc<Params>, scale: f64) -> Arc<Node> {
    let core = Core::open(p, dir, None, &[], U512::ZERO, Limits::default()).unwrap();
    let d = NetLimits::default();
    let mut lim = d.clone();
    lim.rate_read = d.rate_read * scale;
    lim.rate_post = d.rate_post * scale;
    lim.conn_per_addr = lim.conn_max;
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
    let node = Node::new(core, lim, opts, Some(dir)).unwrap();
    node.start();
    node
}

fn open(ed: Edition, dir: &Path, genesis: i128, pool: Option<String>, peers: Vec<String>) -> Arc<Backend> {
    std::fs::create_dir_all(dir).unwrap();
    if !dir.join("settings.json").exists() {
        std::fs::write(dir.join("settings.json"), json!({"start_mining": false}).to_string()).unwrap();
    }
    let b = Backend::open(Config {
        edition: Some(ed),
        data: dir.to_path_buf(),
        net: NET.into(),
        test_params: tp(),
        genesis_time: Some(genesis),
        peers,
        pool_url: pool,
        allow_private_peers: true,
    })
    .unwrap();
    // never the real BOINC of the PC that runs this
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    b.set_science_port(l.local_addr().unwrap().port());
    b
}

fn wait(what: &str, secs: u64, mut f: impl FnMut() -> bool) {
    let t0 = Instant::now();
    while t0.elapsed() < Duration::from_secs(secs) {
        if f() {
            return;
        }
        std::thread::sleep(Duration::from_millis(300));
    }
    panic!("timed out: {what}");
}

fn ok(v: Value) -> Value {
    assert_eq!(v["ok"], Value::Bool(true), "{v}");
    v
}

fn base(w: &Backend) -> u64 {
    w.call("wallet.balance", &json!({}))["balance_base"]
        .as_str()
        .and_then(|s| s.parse().ok())
        .unwrap_or(0)
}

/// The height of the block on the node's best chain that holds `id`.
fn block_of(c: &NodeClient, p: &Params, id: &str, tip: u64) -> Option<u64> {
    for h in (1..=tip).rev() {
        let Ok(Some(raw)) = c.block_at(h) else { continue };
        let (_, body) = goose_rules::block::decode_block(p, &raw).unwrap();
        if body.txs.iter().any(|t| goose_rules::codec::to_hex(&t.txid(p)) == id) {
            return Some(h);
        }
    }
    None
}

fn status_of(w: &Backend, id: &str) -> String {
    let a = w.call("wallet.activity", &json!({}));
    a["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["id"] == id)
        .map(|x| x["status"].as_str().unwrap().to_string())
        .unwrap_or_default()
}

/// The person was away: the send's own time moves back by `secs` (what the clock would have done).
fn age_the_send(dir: &Path, secs: u64) {
    let f = dir.join("activity.json");
    let mut v: Value = serde_json::from_slice(&std::fs::read(&f).unwrap()).unwrap();
    for x in v["items"].as_array_mut().unwrap() {
        let t: u64 = x["time"].as_str().unwrap().parse().unwrap();
        x["time"] = json!((t - secs).to_string());
    }
    std::fs::write(&f, serde_json::to_string_pretty(&v).unwrap()).unwrap();
}

struct Sent {
    id: String,
    landed_at: u64,
}

/// Wallet `w` gets GOOSE by the node mining to it, sends 0.5 GOOSE, and the send lands on the node.
fn fund_and_send(node: &Arc<Node>, c: &NodeClient, p: &Params, w: &Backend) -> Sent {
    let made = ok(w.call("wallet.create", &json!({"password": null, "passphrase": null})));
    let me = goose_wallet::addr::decode(made["address"].as_str().unwrap()).unwrap();
    node.set_mining(true, 3, Some(me)).unwrap();
    wait("the wallet has GOOSE", 300, || base(w) >= p.coin);
    let to = Keys::from_secret(&[1u8; 32]).address();
    let s = ok(w.call("wallet.send", &json!({"to": to, "amount": "0.5"})));
    assert_eq!(s["status"], "on its way");
    let id = s["id"].as_str().unwrap().to_string();
    wait("the send is in a block on the node", 300, || {
        c.account(&me).map(|a| a.nonce >= 1).unwrap_or(false)
    });
    let landed_at = block_of(c, p, &id, node.tip().height).expect("the send's id is in a block");
    println!("tracker: send {id} is in block {landed_at} on the node's best chain");
    Sent { id, landed_at }
}

/// One HTTP request off a connection: (target, all the bytes).
fn read_request(s: &TcpStream) -> Option<(String, Vec<u8>)> {
    let mut r = BufReader::new(s.try_clone().ok()?);
    let mut line = String::new();
    r.read_line(&mut line).ok()?;
    let t = line.split(' ').nth(1)?.to_string();
    let mut len = 0usize;
    let mut head = line.clone();
    loop {
        let mut h = String::new();
        r.read_line(&mut h).ok()?;
        head.push_str(&h);
        if h.trim().is_empty() {
            break;
        }
        if let Some(v) = h.to_ascii_lowercase().strip_prefix("content-length:") {
            len = v.trim().parse().ok()?;
        }
    }
    let mut body = vec![0; len];
    r.read_exact(&mut body).ok()?;
    let mut all = head.into_bytes();
    all.extend_from_slice(&body);
    Some((t, all))
}

/// A link to `port` that loses the next `fail` lookups of a send by id (the answer is a 503).
fn flaky_link(port: u16, fail: Arc<AtomicU64>) -> String {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://127.0.0.1:{}", l.local_addr().unwrap().port());
    std::thread::spawn(move || {
        for s in l.incoming().flatten() {
            let fail = fail.clone();
            std::thread::spawn(move || {
                let Some((t, raw)) = read_request(&s) else { return };
                let mut s = s;
                if t.starts_with("/api/tx?") && fail.load(Ordering::SeqCst) > 0 {
                    fail.fetch_sub(1, Ordering::SeqCst);
                    let b = r#"{"ok":false,"error":"busy","detail":"try again"}"#;
                    let _ = write!(s, "HTTP/1.1 503 X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{b}", b.len());
                    return;
                }
                let Ok(mut up) = TcpStream::connect(("127.0.0.1", port)) else {
                    return;
                };
                let _ = up.write_all(&raw);
                let mut back = Vec::new();
                let _ = up.read_to_end(&mut back);
                let _ = s.write_all(&back);
            });
        }
    });
    url
}

/// Light mode: a send that landed is found, however many blocks the wallet was away (a block-by-block
/// look-back reached 400 at most), and it is never shown as refused.
#[test]
#[ignore]
fn a_send_that_landed_long_ago_is_found_not_refused() {
    let tmp = std::env::temp_dir().join(format!("goose-track-long-ago-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    let genesis = now() as i128 - 120;
    let p = Arc::new(goose_wallet::params_for(NET, &tp(), Some(genesis)).unwrap());
    let node = miner_node(&tmp.join("node"), p.clone(), 1.0);
    let url = format!("http://127.0.0.1:{}", node.port());
    let c = NodeClient::new(&url, &p).unwrap();

    let w = open(Edition::Mini, &tmp.join("w"), genesis, Some(url.clone()), vec![]);
    let sent = fund_and_send(&node, &c, &p, &w);
    assert_eq!(status_of(&w, &sent.id), "on its way");
    // the person quits the wallet and stays away for 4 hours
    w.close();
    drop(w);
    age_the_send(&tmp.join("w"), 4 * 3600);
    wait("401 blocks pass", 1200, || node.tip().height > sent.landed_at + 405);
    println!(
        "tracker: tip is {} now, {} blocks after the send's block",
        node.tip().height,
        node.tip().height - sent.landed_at
    );

    let w = open(Edition::Mini, &tmp.join("w"), genesis, Some(url.clone()), vec![]);
    ok(w.call("wallet.unlock", &json!({"password": null})));
    for _ in 0..3 {
        w.tick();
        std::thread::sleep(Duration::from_millis(500));
    }
    let st = status_of(&w, &sent.id);
    let ev: Vec<String> = w.take_events().into_iter().map(|(n, v)| format!("{n} {v}")).collect();
    println!("tracker: the wallet now shows this send as: {st:?}");
    assert_eq!(st, format!("in block {}", sent.landed_at));
    assert!(ev.iter().any(|e| e.starts_with("landed ")), "{ev:?}");
    assert!(!ev.iter().any(|e| e.starts_with("refused ")), "{ev:?}");
    w.close();
    node.request_stop("the test ends");
    node.stop();
    let _ = std::fs::remove_dir_all(&tmp);
}

/// Own node: a send that landed far behind the tip is found at once (the wallet asks its own node in this
/// process), and the wallet's other calls are never refused meanwhile.
#[test]
#[ignore]
fn own_node_wallet_finds_a_send_that_landed_while_it_was_away() {
    let tmp = std::env::temp_dir().join(format!("goose-track-own-node-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    let genesis = now() as i128 - 120;
    let p = Arc::new(goose_wallet::params_for(NET, &tp(), Some(genesis)).unwrap());
    let node = miner_node(&tmp.join("node"), p.clone(), 1000.0);
    let url = format!("http://127.0.0.1:{}", node.port());
    let c = NodeClient::new(&url, &p).unwrap();

    // the wallet with its own node (FullNode::start: NetLimits::default(), as shipped)
    let w = open(Edition::Full, &tmp.join("w"), genesis, None, vec![url.clone()]);
    let sent = fund_and_send(&node, &c, &p, &w);
    w.close();
    drop(w);
    age_the_send(&tmp.join("w"), 45 * 60);
    wait("90 blocks pass", 600, || node.tip().height > sent.landed_at + 90);

    let w = open(Edition::Full, &tmp.join("w"), genesis, None, vec![url.clone()]);
    ok(w.call("wallet.unlock", &json!({"password": null})));
    wait("the wallet's own node has caught up", 300, || {
        let s = w.call("chain.status", &json!({}));
        s["height"].as_u64().unwrap_or(0) > sent.landed_at + 90
    });
    let mut refusals = 0;
    for _ in 0..10 {
        w.tick();
        if w.call("wallet.balance", &json!({}))["ok"] != Value::Bool(true) {
            refusals += 1;
        }
        std::thread::sleep(Duration::from_secs(3));
    }
    let st = status_of(&w, &sent.id);
    println!("tracker: after 10 ticks the wallet shows the landed send as {st:?}; wallet.balance was refused {refusals} times of 10");
    assert_eq!(st, format!("in block {}", sent.landed_at));
    assert_eq!(refusals, 0);
    w.close();
    node.request_stop("the test ends");
    node.stop();
    let _ = std::fs::remove_dir_all(&tmp);
}

/// A light wallet against a pool with the node's own default request limits (30 reads a second): finding a
/// send that landed hundreds of blocks back is one request, so the wallet's other calls are never refused.
#[test]
#[ignore]
fn the_look_for_a_send_does_not_use_up_the_nodes_request_budget() {
    let tmp = std::env::temp_dir().join(format!("goose-track-budget-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    let genesis = now() as i128 - 120;
    let p = Arc::new(goose_wallet::params_for(NET, &tp(), Some(genesis)).unwrap());
    let node = miner_node(&tmp.join("node"), p.clone(), 1.0);
    let url = format!("http://127.0.0.1:{}", node.port());
    let c = NodeClient::new(&url, &p).unwrap();
    let w = open(Edition::Mini, &tmp.join("w"), genesis, Some(url.clone()), vec![]);
    let sent = fund_and_send(&node, &c, &p, &w);
    w.close();
    drop(w);
    age_the_send(&tmp.join("w"), 4 * 3600);
    wait("120 blocks pass", 600, || node.tip().height > sent.landed_at + 120);
    let w = open(Edition::Mini, &tmp.join("w"), genesis, Some(url.clone()), vec![]);
    ok(w.call("wallet.unlock", &json!({"password": null})));
    let t = Instant::now();
    let mut refused = 0;
    for _ in 0..10 {
        w.tick();
        if w.call("wallet.balance", &json!({}))["ok"] != Value::Bool(true) {
            refused += 1;
        }
    }
    println!(
        "tracker: 10 ticks and 10 balance calls took {:?}; {refused} balance calls were refused",
        t.elapsed()
    );
    assert_eq!(status_of(&w, &sent.id), format!("in block {}", sent.landed_at));
    assert_eq!(refused, 0);
    w.close();
    node.request_stop("the test ends");
    node.stop();
    let _ = std::fs::remove_dir_all(&tmp);
}

/// One lost request in the look that first sees a send's number used must not make a "received" line of
/// amount + fee that never came in.
#[test]
#[ignore]
fn one_lost_request_makes_no_received_line() {
    let tmp = std::env::temp_dir().join(format!("goose-track-lost-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    let genesis = now() as i128 - 120;
    let p = Arc::new(goose_wallet::params_for(NET, &tp(), Some(genesis)).unwrap());
    let node = miner_node(&tmp.join("node"), p.clone(), 1000.0);
    let fail = Arc::new(AtomicU64::new(0));
    let url = flaky_link(node.port(), fail.clone());
    let c = NodeClient::new(&format!("http://127.0.0.1:{}", node.port()), &p).unwrap();

    let w = open(Edition::Mini, &tmp.join("w"), genesis, Some(url), vec![]);
    let made = ok(w.call("wallet.create", &json!({"password": null, "passphrase": null})));
    let me = goose_wallet::addr::decode(made["address"].as_str().unwrap()).unwrap();
    node.set_mining(true, 3, Some(me)).unwrap();
    wait("the wallet has GOOSE", 300, || base(&w) >= 5 * p.coin);
    // from here the node mines to someone else: nothing more comes in for this wallet
    node.set_mining(true, 3, Some(Keys::from_secret(&[2u8; 32]).addr))
        .unwrap();
    let mut last = 0;
    let mut same = 0;
    while same < 8 {
        std::thread::sleep(Duration::from_secs(1));
        let b = c.account(&me).unwrap().balance;
        same = if b == last { same + 1 } else { 0 };
        last = b;
    }
    w.tick();
    w.tick();
    let lines = |w: &Backend| -> Vec<Value> {
        w.call("wallet.activity", &json!({}))["items"]
            .as_array()
            .unwrap()
            .clone()
    };
    let before = lines(&w).len();

    fail.store(1, Ordering::SeqCst); // the next lookup of a send is lost
    let to = Keys::from_secret(&[1u8; 32]).address();
    let s = ok(w.call("wallet.send", &json!({"to": to, "amount": "0.5"})));
    let id = s["id"].as_str().unwrap().to_string();
    let t0 = Instant::now();
    loop {
        assert!(t0.elapsed() < Duration::from_secs(300));
        w.tick();
        if lines(&w)
            .iter()
            .any(|x| x["id"] == id.as_str() && x["status"].as_str().unwrap().starts_with("in block"))
        {
            break;
        }
        std::thread::sleep(Duration::from_millis(700));
    }
    w.tick();
    let after = lines(&w);
    assert_eq!(
        c.account(&me).unwrap().balance,
        last - p.coin / 2 - p.min_fee,
        "nothing came in on the chain"
    );
    let new: Vec<&Value> = after.iter().take(after.len() - before).collect();
    assert!(
        new.iter().all(|x| x["kind"] != "received"),
        "a received line that never came in: {new:?}"
    );
    w.close();
    node.request_stop("the test ends");
    node.stop();
    let _ = std::fs::remove_dir_all(&tmp);
}

/// Light mode, then "Run my own node" with an empty folder: while that node syncs past the block rewards the
/// wallet has listed already, none of them is listed a second time.
#[test]
#[ignore]
fn income_is_not_listed_again_by_an_own_node_that_starts_empty() {
    let tmp = std::env::temp_dir().join(format!("goose-track-own-empty-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    let genesis = now() as i128 - 120;
    let p = Arc::new(goose_wallet::params_for(NET, &tp(), Some(genesis)).unwrap());
    let node = miner_node(&tmp.join("node"), p.clone(), 1000.0);
    let url = format!("http://127.0.0.1:{}", node.port());
    let w = open(Edition::Mini, &tmp.join("w"), genesis, Some(url.clone()), vec![url.clone()]);
    let made = ok(w.call("wallet.create", &json!({"password": null, "passphrase": null})));
    let me = goose_wallet::addr::decode(made["address"].as_str().unwrap()).unwrap();
    w.tick();
    node.set_mining(true, 3, Some(me)).unwrap();
    wait("some rewards are listed", 300, || {
        w.tick();
        node.tip().height >= 25
    });
    node.set_mining(false, 1, None).unwrap();
    std::thread::sleep(Duration::from_secs(2));
    w.tick();
    w.tick();
    let lines = || w.call("wallet.activity", &json!({}))["items"].as_array().unwrap().clone();
    let (before, had) = (lines(), base(&w));
    assert!(!before.is_empty() && had > 0);

    ok(w.call("settings.set", &json!({"own_node": true})));
    let (mut looks, mut low) = (0, 0);
    wait("the wallet's own node has caught up", 300, || {
        w.tick();
        looks += 1;
        let c = w.call("chain.status", &json!({}));
        assert_eq!(c["source"], "your node");
        let h = c["height"].as_u64().unwrap_or(0);
        low += u64::from(h < node.tip().height);
        h >= node.tip().height
    });
    for _ in 0..3 {
        w.tick();
    }
    let after = lines();
    println!("tracker: {} lines before, {} after; {looks} looks, {low} while the node was behind", before.len(), after.len());
    assert!(low > 0, "no look came while the node was behind: this run shows nothing");
    assert_eq!(base(&w), had);
    assert_eq!(after, before, "a line was written for income that was listed already");
    w.close();
    node.request_stop("the test ends");
    node.stop();
    let _ = std::fs::remove_dir_all(&tmp);
}
