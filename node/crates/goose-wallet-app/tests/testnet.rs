//! The wallet against the public Rust test network on the internet (its goose pool on Railway), with
//! the defaults a plain start uses. Manual: `GOOSE_TESTNET=1 cargo test -p goose-wallet-app --release
//! --test testnet -- --ignored --nocapture`. It mines with 2 threads on this machine until the pool
//! pays, then sends a little back to a second wallet of its own.

use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use goose_wallet_app::backend::{Backend, Config, Edition, TEST_NET_GENESIS, TEST_NET_POOL};

/// A test never touches the GPU mode of a real BOINC on the PC that runs it: the science look goes to a
/// port nothing answers on.
fn quiet(b: std::sync::Arc<Backend>) -> std::sync::Arc<Backend> {
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    b.set_science_port(l.local_addr().unwrap().port());
    drop(l);
    b
}

fn wallet(dir: &std::path::Path, ed: Edition) -> Arc<Backend> {
    quiet(Backend::open(Config {
        edition: Some(ed),
        data: dir.to_path_buf(),
        net: "goosecoin-3-test".into(),
        test_params: vec![],
        genesis_time: Some(TEST_NET_GENESIS),
        peers: vec![],
        pool_url: Some(TEST_NET_POOL.into()),
        allow_private_peers: false,
    })
    .unwrap())
}

fn ok(v: Value) -> Value {
    assert_eq!(v["ok"], Value::Bool(true), "{v}");
    v
}

fn until(what: &str, secs: u64, w: &[&Arc<Backend>], mut f: impl FnMut() -> bool) {
    let t0 = Instant::now();
    while t0.elapsed() < Duration::from_secs(secs) {
        for x in w {
            x.tick();
        }
        if f() {
            eprintln!("{what}: {:.0} s", t0.elapsed().as_secs_f64());
            return;
        }
        std::thread::sleep(Duration::from_secs(2));
    }
    panic!("timed out: {what}");
}

fn base(w: &Backend) -> u64 {
    w.call("wallet.balance", &json!({}))["balance_base"]
        .as_str()
        .and_then(|s| s.parse().ok())
        .unwrap_or(0)
}

#[test]
#[ignore]
fn light_wallet_mines_and_sends_on_the_test_network() {
    if std::env::var("GOOSE_TESTNET").is_err() {
        eprintln!("set GOOSE_TESTNET=1 to run against the internet");
        return;
    }
    let tmp = std::env::temp_dir().join(format!("goose-testnet-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    let a = wallet(&tmp.join("a"), Edition::Mini);
    ok(a.call("wallet.create", &json!({"password": "hunter-pass-22"})));
    let c = ok(a.call("chain.status", &json!({})));
    eprintln!("chain: {c}");
    ok(a.call("mining.set", &json!({"on": true, "threads": 2})));
    until("paid by the pool", 900, &[&a], || base(&a) > 100_000);
    eprintln!("mining: {}", a.call("mining.status", &json!({})));

    let b = wallet(&tmp.join("b"), Edition::Mini);
    let to = ok(b.call("wallet.create", &json!({"password": "hunter-pass-22"})))["address"]
        .as_str()
        .unwrap()
        .to_string();
    // what the pool reports can be ahead of what the chain lets this wallet spend: wait for the quote
    until("spendable on the chain", 900, &[&a, &b], || {
        a.call("wallet.quote", &json!({"to": to, "amount": "0.0001"}))["enough"] == Value::Bool(true)
    });
    ok(a.call("wallet.send", &json!({"to": to, "amount": "0.0001"})));
    until("the send lands", 600, &[&a, &b], || {
        a.call("wallet.activity", &json!({}))["items"]
            .as_array()
            .unwrap()
            .iter()
            .any(|x| x["kind"] == "sent" && x["status"].as_str().unwrap_or("").starts_with("in block"))
    });
    until("the other wallet sees it", 300, &[&b], || base(&b) >= 10_000);

    // the Kessler link request reaches the test network's fetchers, which answer (user 1 has no
    // code for this new wallet in its name, so the answer is a refusal with its reason)
    ok(b.call("science.link", &json!({"user_id": 1})));
    until("a fetcher answers the link request", 120, &[&b], || {
        let n = b.call("science.status", &json!({}))["link_note"].as_str().unwrap_or("").to_string();
        n.contains("Last answer:")
    });
    eprintln!("link: {}", b.call("science.status", &json!({}))["link_note"]);
    a.close();
    b.close();
    let _ = std::fs::remove_dir_all(&tmp);
}
