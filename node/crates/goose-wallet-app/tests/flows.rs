//! The wallet app's backend end to end, with real nodes in this process on the loopback address: a
//! goose pool's node, a Mini wallet mining for it, a Full wallet with its own node, and a send from
//! one to the other. Slow (real RandomX, light mode): `cargo test -p goose-wallet-app --release --
//! --ignored`; CI runs it on Linux.

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use goose_node::core::Core;
use goose_node::limits::Limits;
use goose_node::net::limits::NetLimits;
use goose_node::net::node::{Node, Options};
use goose_rules::bigint::U512;
use goose_wallet_app::backend::{Backend, Config, Edition};

/// A test never touches the GPU mode of a real BOINC on the PC that runs it: the science look goes to a
/// port nothing answers on.
fn quiet(b: std::sync::Arc<Backend>) -> std::sync::Arc<Backend> {
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    b.set_science_port(l.local_addr().unwrap().port());
    drop(l);
    b
}

const NET: &str = "goosecoin-3-test";
// blocks of about 128 hashes, shares of about 16 (as the pool's process tests)
const START_TARGET: &str = "904625697166532776746648320380374280103671755200316906558262375061821325311";
const POW_LIMIT: &str = "7237005577332262213973186563042994240829374041602535252466099000494570602495";

fn test_params() -> Vec<String> {
    vec![format!("START_TARGET={START_TARGET}"), format!("POW_LIMIT={POW_LIMIT}")]
}

fn pool_node(dir: &Path, genesis: i128) -> Arc<Node> {
    let p = Arc::new(goose_wallet::params_for(NET, &test_params(), Some(genesis)).unwrap());
    let core = Core::open(p, dir, None, &[], U512::ZERO, Limits::default()).unwrap();
    let d = NetLimits::default();
    let mut lim = d.clone();
    lim.rate_read = d.rate_read * 50.0;
    lim.rate_post = d.rate_post * 50.0;
    lim.rate_pool = d.rate_pool * 50.0;
    let opts = Options {
        host: "127.0.0.1".into(),
        port: 0,
        public: true, // it answers its peers (on 127.0.0.1 only: the test's machine)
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
    node.serve_pool([7u8; 32], &dir.join("pool"), "pool.test").unwrap();
    node.start();
    node
}

fn wallet(ed: Edition, dir: &Path, genesis: i128, pool: Option<String>, peers: Vec<String>) -> Arc<Backend> {
    quiet(Backend::open(Config {
        edition: Some(ed),
        data: dir.to_path_buf(),
        net: NET.into(),
        test_params: test_params(),
        genesis_time: Some(genesis),
        peers,
        pool_url: pool,
        allow_private_peers: true,
    })
    .unwrap())
}

/// A stand-in fetcher (08 §10.3): it takes every record and keeps the bodies it was sent.
type Got = Arc<std::sync::Mutex<Vec<(String, Value)>>>;

fn fetcher() -> (String, Got) {
    use std::io::{BufRead, BufReader, Read, Write};
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://127.0.0.1:{}", l.local_addr().unwrap().port());
    let got = Arc::new(std::sync::Mutex::new(vec![]));
    let g = got.clone();
    std::thread::spawn(move || {
        for s in l.incoming().flatten() {
            let mut r = BufReader::new(s.try_clone().unwrap());
            let mut line = String::new();
            r.read_line(&mut line).unwrap();
            let path = line.split(' ').nth(1).unwrap_or("").to_string();
            let mut len = 0;
            loop {
                let mut h = String::new();
                r.read_line(&mut h).unwrap();
                if h.trim().is_empty() {
                    break;
                }
                if let Some(v) = h.to_ascii_lowercase().strip_prefix("content-length:") {
                    len = v.trim().parse().unwrap();
                }
            }
            let mut b = vec![0; len];
            r.read_exact(&mut b).unwrap();
            g.lock().unwrap().push((path, serde_json::from_slice(&b).unwrap_or(Value::Null)));
            let a = br#"{"result":"refused","reason":"code not seen yet"}"#;
            let mut s = s;
            let _ = write!(s, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", a.len());
            let _ = s.write_all(a);
        }
    });
    (url, got)
}

fn ok(v: Value) -> Value {
    assert_eq!(v["ok"], Value::Bool(true), "{v}");
    v
}

fn until(what: &str, secs: u64, wallets: &[&Arc<Backend>], mut f: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(secs);
    while Instant::now() < end {
        for w in wallets {
            w.tick();
        }
        if f() {
            return;
        }
        std::thread::sleep(Duration::from_millis(700));
    }
    panic!("timed out: {what}");
}

fn base(w: &Backend) -> u64 {
    let b = w.call("wallet.balance", &json!({}));
    b["balance_base"].as_str().and_then(|s| s.parse().ok()).unwrap_or(0)
}

#[test]
#[ignore]
fn mini_and_full_wallets_mine_and_send() {
    let tmp = std::env::temp_dir().join(format!("goose-app-flows-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    let genesis = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i128
        - 120;
    let pool = pool_node(&tmp.join("pool"), genesis);
    let pool_url = format!("http://127.0.0.1:{}", pool.port());

    // a Mini wallet: no node; balances reported by the pool; mining for the pool; one fetcher
    let (fetch_url, fetched) = fetcher();
    std::fs::create_dir_all(tmp.join("mini")).unwrap();
    std::fs::write(tmp.join("mini").join("settings.json"), json!({"fetchers": [fetch_url]}).to_string()).unwrap();
    let mini = wallet(
        Edition::Mini,
        &tmp.join("mini"),
        genesis,
        Some(pool_url.clone()),
        vec![],
    );
    assert_eq!(ok(mini.call("app.info", &json!({})))["wallet"], "none");
    assert!(mini.call("wallet.create", &json!({"password": ""}))["error"]
        .as_str()
        .unwrap()
        .contains("empty"));
    let made = ok(mini.call("wallet.create", &json!({"password": "hunter-pass-22", "passphrase": null})));
    assert_eq!(made["words"].as_str().unwrap().split(' ').count(), 24);
    assert_eq!(ok(mini.call("app.info", &json!({})))["wallet"], "open");
    ok(mini.call("mining.set", &json!({"on": true, "threads": 2})));
    until("the Mini wallet is paid by the pool", 240, &[&mini], || base(&mini) > 0);
    let m = ok(mini.call("mining.status", &json!({})));
    assert_eq!(m["mode"], "pool");
    assert_eq!(m["pool"], "pool.test");
    assert!(m["shares"].as_u64().unwrap() > 0, "{m}");
    assert_eq!(
        ok(mini.call("wallet.balance", &json!({})))["source"],
        "reported by the pool"
    );
    // the Pool tab's numbers come from the pool: this wallet is in the list under its goose1 address
    let ps = ok(mini.call("pool.stats", &json!({})));
    assert!(ps["miners"].as_u64().unwrap() >= 1 && ps["shares"]["all"].as_u64().unwrap() >= 1, "{ps}");
    let me = ps["list"].as_array().unwrap().iter().find(|m| m["you"] == json!(true)).expect("this wallet is listed");
    assert_eq!(me["address"], made["address"], "{ps}");
    assert!(me["shares"]["day"].as_u64().unwrap() >= 1, "{ps}");
    // the pool now sends its history, luck and payout numbers (hours, recent blocks, this wallet's cut)
    assert!(ps["reward"].is_number() && ps["hours"].is_array() && ps["recent_blocks"].is_array() && me["cut"].is_number(), "{ps}");
    // a pool that has not read where team 79 stands (a test chain's pool never asks) says so
    assert_eq!(ok(mini.call("pool.team", &json!({}))), json!({"ok": true, "ready": false}));
    // and the same for the GPUs of team 79: a pool without the call (or one that has not read it) says not ready
    assert_eq!(ok(mini.call("pool.science", &json!({})))["ready"], json!(false));

    // the Kessler link: the signed request goes to the fetcher, which says the code is not seen yet
    let st = ok(mini.call("science.link", &json!({"user_id": 4242})));
    assert_eq!(st["link"], "waiting for the code");
    until("the fetcher gets the link request", 30, &[&mini], || !fetched.lock().unwrap().is_empty());
    {
        let (path, body) = fetched.lock().unwrap()[0].clone();
        assert_eq!((path.as_str(), body["type"].as_str()), ("/submit", Some("request")));
        let raw = goose_rules::codec::from_hex(body["hex"].as_str().unwrap()).unwrap();
        let r = goose_rules::records::decode_request(&raw).unwrap();
        let p = goose_wallet::params_for(NET, &test_params(), Some(genesis)).unwrap();
        assert_eq!(r.user_id, 4242);
        assert_eq!(goose_rules::records::verify_request(&p, &r), (true, false));
    }
    until("the fetcher's answer shows", 10, &[], || {
        let st = ok(mini.call("science.status", &json!({})));
        st["link_note"].as_str().unwrap().contains("code not seen yet")
    });

    // a Full wallet: its own node, synced from the pool's node
    let full = wallet(Edition::Full, &tmp.join("full"), genesis, None, vec![pool_url.clone()]);
    let f = ok(full.call(
        "wallet.create",
        &json!({"password": null, "passphrase": "long walk off a short pier"}),
    ));
    assert_eq!(f["warnings"].as_array().unwrap().len(), 2, "{f}");
    let to = f["address"].as_str().unwrap().to_string();
    ok(full.call("mining.set", &json!({"on": false})));
    let ph = || pool.port(); // keep the pool alive
    let _ = ph();
    until("the Full wallet's node follows the chain", 120, &[&full], || {
        let c = full.call("chain.status", &json!({}));
        c["ok"] == Value::Bool(true) && c["height"].as_u64().unwrap_or(0) >= 1 && c["source"] == "your node"
    });

    // the Explorer's reads work in both editions and agree with each other
    for w in [&mini, &full] {
        let l = ok(w.call("chain.blocks", &json!({"count": 3})));
        let first = &l["blocks"][0];
        let h = first["height"].as_u64().unwrap();
        let b = ok(w.call("chain.block", &json!({"height": h})));
        assert_eq!(b["id"], first["id"], "{b}");
        assert_eq!(ok(w.call("chain.block", &json!({"id": first["id"]})))["height"], b["height"]);
        let g = ok(w.call("chain.block", &json!({"height": 0})));
        assert_eq!((g["tx_count"].as_u64(), g["miner"].is_null()), (Some(0), true), "{g}");
        assert!(w.call("chain.block", &json!({"height": 99_999_999}))["error"].as_str().unwrap().contains("No such block"));
        assert_eq!(ok(w.call("chain.tx", &json!({"id": "0".repeat(64)})))["status"], "unknown");
        assert!(w.call("chain.tx", &json!({"id": "nope"}))["ok"] == Value::Bool(false));
        let s = ok(w.call("chain.stats", &json!({})));
        assert!(s["hashrate"].is_u64() && s["mined_goose"] != "0" && s["today"]["complete"] == json!(true) && s["burned_goose"].is_string(), "{s}");
    }

    // a send from the Mini wallet to the Full wallet; the typo check first
    let mut bad = to.clone();
    let last = bad.pop().unwrap();
    bad.push(if last == 'q' { 'p' } else { 'q' });
    assert!(mini.call("wallet.check_address", &json!({"to": bad}))["error"]
        .as_str()
        .unwrap()
        .contains("typo"));
    let q = ok(mini.call("wallet.quote", &json!({"to": to, "amount": "0.0001"})));
    assert_eq!(q["enough"], Value::Bool(true), "{q}");
    let s = ok(mini.call("wallet.send", &json!({"to": to, "amount": "0.0001"})));
    assert_eq!(s["status"], "on its way");
    until("the send lands", 240, &[&mini], || {
        let a = mini.call("wallet.activity", &json!({}));
        a["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|x| x["kind"] == "sent" && x["status"].as_str().unwrap().starts_with("in block"))
    });
    assert!(mini.take_events().iter().any(|(n, _)| n == "landed"));
    {
        // "in block N" names the block that holds the send's own id, not the tip when it was noticed
        let a = mini.call("wallet.activity", &json!({}));
        let x = a["items"].as_array().unwrap().iter().find(|x| x["kind"] == "sent").unwrap().clone();
        let n = x["status"].as_str().unwrap().trim_start_matches("in block ").parse::<u64>().unwrap();
        assert!(n >= 1 && x["height"].as_u64() == Some(n), "{x}");
    }
    until("the Full wallet sees the GOOSE", 120, &[&full], || {
        base(&full) >= 10_000
    });

    // a send whose record cannot be saved is an error, and it is not kept to be offered again later
    {
        let act = tmp.join("mini").join("activity.json");
        let keep = std::fs::read(&act).unwrap();
        std::fs::remove_file(&act).unwrap();
        std::fs::create_dir(&act).unwrap();
        let n_before = keep.len();
        let r = mini.call("wallet.send", &json!({"to": to, "amount": "0.0001"}));
        assert_eq!(r["ok"], Value::Bool(false), "{r}");
        std::fs::remove_dir(&act).unwrap();
        std::fs::write(&act, &keep).unwrap();
        assert_eq!(std::fs::read(&act).unwrap().len(), n_before);
        let a = mini.call("wallet.activity", &json!({}));
        let on_its_way = a["items"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|x| x["kind"] == "sent" && x["status"] == "on its way")
            .count();
        assert_eq!(on_its_way, 0, "a send that failed to save stayed on its way: {a}");
    }

    // the words come back only with the password; lock and unlock
    assert!(mini.call("wallet.words", &json!({}))["ok"] == Value::Bool(false));
    assert!(mini.call("wallet.words", &json!({"password": "nope"}))["ok"] == Value::Bool(false));
    assert_eq!(
        ok(mini.call("wallet.words", &json!({"password": "hunter-pass-22"})))["words"],
        made["words"]
    );
    ok(mini.call("wallet.lock", &json!({})));
    assert_eq!(ok(mini.call("app.info", &json!({})))["wallet"], "locked");
    assert!(mini.call("wallet.unlock", &json!({"password": "nope"}))["ok"] == Value::Bool(false));
    ok(mini.call("wallet.unlock", &json!({"password": "hunter-pass-22"})));
    assert_eq!(
        ok(full.call("wallet.words", &json!({})))["passphrase"],
        Value::Bool(true)
    );

    // settings: the proxy is checked, the threads are bounded
    assert!(full.call("settings.set", &json!({"proxy": "ftp://x"}))["ok"] == Value::Bool(false));
    ok(full.call("settings.set", &json!({"proxy": "", "threads": 1})));

    // one app: the light wallet switches to its own node (the pool's node is its first peer),
    // keeps its wallet open, catches up, and switches back
    let s = ok(mini.call("settings.set", &json!({"own_node": true})));
    assert_eq!(s["own_node"], Value::Bool(true));
    assert_eq!(ok(mini.call("app.info", &json!({})))["edition"], "full");
    assert_eq!(ok(mini.call("app.info", &json!({})))["wallet"], "open");
    until("the switched wallet's own node catches up", 120, &[&mini], || {
        let c = mini.call("chain.status", &json!({}));
        c["source"] == "your node" && c["synced"] == Value::Bool(true) && c["height"].as_u64() >= Some(3)
    });
    assert_eq!(ok(mini.call("wallet.balance", &json!({})))["source"], "your node");
    ok(mini.call("settings.set", &json!({"own_node": false})));
    assert_eq!(ok(mini.call("app.info", &json!({})))["edition"], "mini");
    assert_eq!(
        ok(mini.call("wallet.balance", &json!({})))["source"],
        "reported by the pool"
    );

    mini.close();
    full.close();
    pool.request_stop("the test ends");
    pool.stop();
    let _ = std::fs::remove_dir_all(&tmp);
}

/// A light wallet that really mines for a goose pool: what the pool's blocks pay it is listed as "payout".
#[test]
#[ignore]
fn what_a_mini_wallet_mines_for_a_pool_is_a_payout() {
    let tmp = std::env::temp_dir().join(format!("goose-app-payout-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    let genesis = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs() as i128 - 120;
    let pool = pool_node(&tmp.join("pool"), genesis);
    let mini = wallet(Edition::Mini, &tmp.join("mini"), genesis, Some(format!("http://127.0.0.1:{}", pool.port())), vec![]);
    let made = ok(mini.call("wallet.create", &json!({"password": null, "passphrase": null})));
    mini.tick(); // the balance it measures changes from
    assert_eq!(base(&mini), 0);
    ok(mini.call("mining.set", &json!({"on": true, "threads": 2})));
    let lines = || ok(mini.call("wallet.activity", &json!({})))["items"].as_array().unwrap().clone();
    until("the pool pays the wallet", 240, &[&mini], || !lines().is_empty());
    ok(mini.call("mining.set", &json!({"on": false})));
    let first = lines().last().unwrap().clone();
    // the chain says it: a block up to the line's own one has this wallet in its split
    let paid_by = (1..=first["height"].as_u64().unwrap()).any(|h| {
        let b = ok(mini.call("chain.block", &json!({"height": h})));
        b["split"].as_array().unwrap().iter().any(|m| m["address"] == made["address"])
    });
    mini.close();
    pool.request_stop("the test ends");
    pool.stop();
    let _ = std::fs::remove_dir_all(&tmp);
    assert!(paid_by, "no block names this wallet as a member: {first}");
    assert_eq!(first["kind"], "payout", "{first}");
}

/// Mining alone on the wallet's own node (no goose pool): "Blocks you found" counts the blocks it finds, and
/// what they pay is listed as "mined", not "received" (#35), also after more blocks than one look at a pool reads,
/// while a send among them is "received" with its sender (#237).
#[test]
#[ignore]
fn own_node_mining_counts_blocks_and_lists_them_as_mined() {
    let tmp = std::env::temp_dir().join(format!("goose-app-own-mined-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    let genesis = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i128
        - 120;
    // a node to sync from; it mines nothing itself
    let peer = pool_node(&tmp.join("peer"), genesis);
    let peer_url = format!("http://127.0.0.1:{}", peer.port());
    let full = wallet(Edition::Full, &tmp.join("full"), genesis, None, vec![peer_url.clone()]);
    let made = ok(full.call("wallet.create", &json!({"password": null, "passphrase": "long walk off a short pier"})));
    until("the node follows the chain", 120, &[&full], || {
        let c = full.call("chain.status", &json!({}));
        c["ok"] == Value::Bool(true) && c["source"] == "your node"
    });
    ok(full.call("mining.set", &json!({"on": true, "threads": 2})));
    until("a block found alone is counted and listed as mined", 360, &[&full], || {
        let a = full.call("wallet.activity", &json!({}));
        a["items"].as_array().is_some_and(|v| v.iter().any(|x| x["kind"] == "mined"))
    });
    let m = ok(full.call("mining.status", &json!({})));
    assert_eq!(m["mode"], "alone");
    assert!(m["blocks"].as_u64().unwrap() > 0, "{m}");
    let a = full.call("wallet.activity", &json!({}));
    assert!(
        !a["items"].as_array().unwrap().iter().any(|x| x["kind"] == "received"),
        "block rewards are not received coins: {a}"
    );

    // a second wallet gets some of it, to send back
    let mini = wallet(Edition::Mini, &tmp.join("mini"), genesis, Some(peer_url), vec![]);
    let other = ok(mini.call("wallet.create", &json!({"password": null, "passphrase": null})));
    ok(mini.call("mining.set", &json!({"on": false})));
    ok(full.call("wallet.send", &json!({"to": other["address"], "amount": "0.1"})));
    let landed = |w: &Backend| {
        let a = w.call("wallet.activity", &json!({}));
        a["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|x| x["kind"] == "sent" && x["status"].as_str().unwrap().starts_with("in block"))
    };
    until("the second wallet has GOOSE", 120, &[&full, &mini], || landed(&full) && base(&mini) > 0);
    // the first wallet does not look for 45 blocks and more: it mines them, and the send back is in one of them
    let height = || full.call("chain.status", &json!({}))["height"].as_u64().unwrap_or(0);
    let looked = height();
    ok(mini.call("wallet.send", &json!({"to": made["address"], "amount": "0.05"})));
    until("a long gap with a send in it", 360, &[&mini], || landed(&mini) && height() > looked + 45);
    ok(full.call("mining.set", &json!({"on": false})));
    let lines = |kind: &str| -> Vec<Value> {
        let a = full.call("wallet.activity", &json!({}));
        a["items"].as_array().unwrap().iter().filter(|x| x["kind"] == kind).cloned().collect()
    };
    let mined = lines("mined").len();
    until("the gap is listed", 60, &[&full], || !lines("received").is_empty());
    let got = lines("received");
    assert_eq!(got.len(), 1, "the send alone is received: {got:?}");
    assert_eq!((&got[0]["other"], &got[0]["amount_goose"]), (&other["address"], &json!("0.05")));
    assert!(lines("mined").len() > mined, "the rewards of the gap are mined");
    mini.close();
    full.close();
    peer.request_stop("the test ends");
    peer.stop();
    let _ = std::fs::remove_dir_all(&tmp);
}
