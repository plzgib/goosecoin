//! A private RandomX pool (the node's pool mode): someone other than the project runs `goosenode --pool-name NAME --pool-operator ADDRESS`
//! as its own program, and wallets are pointed at it. Nothing here is allowed the test-only shortcuts
//! (`allow_private_peers` stays off), so the wallet checks the pool's name against its address exactly as it
//! does for a pool on the internet. The pool runs on this computer (http://localhost is allowed like https).
//! Slow (real RandomX, light mode) and needs the node program: build it, then
//! `GOOSENODE=target/release/goosenode cargo test -p goose-wallet-app --release --test private_pool -- --ignored`.

use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use goose_wallet_app::backend::{Backend, Config, Edition};

const NET: &str = "goosecoin-3-test";
// blocks of about 128 hashes, shares of about 16 (as flows.rs)
const START_TARGET: &str = "904625697166532776746648320380374280103671755200316906558262375061821325311";
const POW_LIMIT: &str = "7237005577332262213973186563042994240829374041602535252466099000494570602495";
const OPERATOR: &str = "0909090909090909090909090909090909090909090909090909090909090909";

fn test_params() -> Vec<String> {
    vec![format!("START_TARGET={START_TARGET}"), format!("POW_LIMIT={POW_LIMIT}")]
}

/// The node program, run as a person would run their own pool: its own process, its own folder.
struct Pool(Child);
impl Drop for Pool {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn free_port() -> u16 {
    std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

fn start_pool(dir: &Path, genesis: i128, name: &str, port: u16) -> Pool {
    let bin = PathBuf::from(std::env::var("GOOSENODE").expect("set GOOSENODE to the goosenode program"));
    std::fs::create_dir_all(dir).unwrap();
    let mut c = Command::new(bin);
    c.args(["--net", NET, "--data"]).arg(dir.join("chain"));
    c.args(["--listen", &format!("127.0.0.1:{port}"), "--public", "--alone"]);
    c.args(["--pool-name", name, "--pool-operator", OPERATOR]);
    c.args(["--genesis-time", &genesis.to_string(), "--rate-scale", "50"]);
    for t in test_params() {
        c.args(["--test-param", &t]);
    }
    c.env_remove("GOOSE_REPORT_WEBHOOK");
    c.env_remove("GOOSE_REPORT_RELAY"); // the desk stays closed: the test never posts a real report
    c.stdout(Stdio::from(std::fs::File::create(dir.join("out.log")).unwrap()));
    c.stderr(Stdio::from(std::fs::File::create(dir.join("err.log")).unwrap()));
    let p = Pool(c.spawn().unwrap());
    let end = Instant::now() + Duration::from_secs(60);
    while std::net::TcpStream::connect(("127.0.0.1", port)).is_err() {
        assert!(
            Instant::now() < end,
            "the pool did not open: {}",
            std::fs::read_to_string(dir.join("err.log")).unwrap_or_default()
        );
        std::thread::sleep(Duration::from_millis(200));
    }
    p
}

fn quiet(b: Arc<Backend>) -> Arc<Backend> {
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    b.set_science_port(l.local_addr().unwrap().port());
    drop(l);
    b
}

fn wallet(ed: Edition, dir: &Path, genesis: i128, pool: Option<String>, peers: Vec<String>) -> Arc<Backend> {
    std::fs::create_dir_all(dir).unwrap();
    // no fetchers: this test is about the pool, and must not call the project's real fetchers
    std::fs::write(dir.join("settings.json"), json!({"fetchers": []}).to_string()).unwrap();
    quiet(
        Backend::open(Config {
            edition: Some(ed),
            data: dir.to_path_buf(),
            net: NET.into(),
            test_params: test_params(),
            genesis_time: Some(genesis),
            peers,
            pool_url: pool,
            allow_private_peers: false,
        })
        .unwrap(),
    )
}

fn ok(v: Value) -> Value {
    assert_eq!(v["ok"], Value::Bool(true), "{v}");
    v
}

fn err(v: Value) -> String {
    v["error"]
        .as_str()
        .unwrap_or_else(|| panic!("expected a refusal: {v}"))
        .to_string()
}

fn until(what: &str, secs: u64, w: &[&Arc<Backend>], mut f: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(secs);
    while Instant::now() < end {
        for w in w {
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
fn a_private_pool_signs_in_pays_and_reports() {
    let tmp = std::env::temp_dir().join(format!("goose-private-pool-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    let genesis = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i128
        - 120;

    // the private pool: named after the address its members type (here this computer, "localhost")
    let port = free_port();
    let _pool = start_pool(&tmp.join("pool"), genesis, "localhost", port);
    let url = format!("http://localhost:{port}");

    // a Mini wallet started with the private pool (the --pool flag): signs in, mines, is paid
    let mini = wallet(Edition::Mini, &tmp.join("mini"), genesis, Some(url.clone()), vec![]);
    let made = ok(mini.call(
        "wallet.create",
        &json!({"password": "hunter-pass-22", "passphrase": null}),
    ));
    ok(mini.call("mining.set", &json!({"on": true, "threads": 2})));
    until("the Mini wallet is paid by the private pool", 300, &[&mini], || {
        base(&mini) > 0
    });
    let m = ok(mini.call("mining.status", &json!({})));
    assert_eq!(
        (m["mode"].as_str(), m["pool"].as_str()),
        (Some("pool"), Some("localhost")),
        "{m}"
    );
    assert!(m["shares"].as_u64().unwrap() > 0, "{m}");
    assert_eq!(
        ok(mini.call("wallet.balance", &json!({})))["source"],
        "reported by the pool"
    );

    // the Pool tab reads the private pool: this wallet is listed; team pages say not ready (a test chain never asks Kessler)
    let ps = ok(mini.call("pool.stats", &json!({})));
    let me = ps["list"]
        .as_array()
        .unwrap()
        .iter()
        .find(|x| x["you"] == json!(true))
        .expect("listed");
    assert_eq!(me["address"], made["address"], "{ps}");
    assert_eq!(
        ok(mini.call("pool.team", &json!({}))),
        json!({"ok": true, "ready": false})
    );
    assert_eq!(ok(mini.call("pool.science", &json!({})))["ready"], json!(false));

    // the light wallet cannot move pools from Settings (it trusts its pool for its balance)
    let e = err(mini.call("settings.set", &json!({"pool_url": "https://pool.example.org"})));
    assert!(e.contains("light mode always uses a goose pool"), "{e}");

    // the report desk: a private pool without GOOSE_REPORT_WEBHOOK says it is closed, in words
    let r = mini.call(
        "report.send",
        &json!({"text": "a test report from the private pool test", "log": false}),
    );
    println!("report on a pool with no desk: {r}");
    assert!(r["ok"] != json!(true), "a closed desk took a report: {r}");

    // a pool whose name is not the address members type: the wallet refuses to sign in for it, in words
    let port2 = free_port();
    let _wrong = start_pool(&tmp.join("wrong"), genesis, "pool.someone-else.org", port2);
    let other = wallet(
        Edition::Mini,
        &tmp.join("other"),
        genesis,
        Some(format!("http://localhost:{port2}")),
        vec![],
    );
    ok(other.call(
        "wallet.create",
        &json!({"password": "hunter-pass-22", "passphrase": null}),
    ));
    let e = err(other.call("mining.set", &json!({"on": true, "threads": 1})));
    assert!(e.contains("calls itself pool.someone-else.org"), "{e}");
    let st = ok(other.call("mining.status", &json!({})));
    assert_eq!(
        (st["on"].as_bool(), st["shares"].as_u64()),
        (Some(false), Some(0)),
        "{st}"
    );

    // a Full wallet (its own node) moves to the private pool from the Mine tab's pool address box
    // its node follows the chain from the pool's node (on the real network: from the seeds, like the pool)
    let full = wallet(Edition::Full, &tmp.join("full"), genesis, None, vec![url.clone()]);
    ok(full.call("wallet.create", &json!({"password": null, "passphrase": null})));
    let e = err(full.call("settings.set", &json!({"pool_url": "http://203.0.113.9:8475"})));
    assert!(e.contains("https://"), "{e}");
    ok(full.call("settings.set", &json!({"pool_url": url.clone()})));
    ok(full.call("mining.set", &json!({"on": true, "threads": 1})));
    until(
        "the Full wallet mines for the private pool",
        300,
        &[&full, &mini],
        || {
            let m = full.call("mining.status", &json!({}));
            let mining = m["mode"] == "pool" && m["pool"] == "localhost" && m["shares"].as_u64().unwrap_or(0) > 0;
            if !mining {
                println!("full: {m} chain {}", full.call("chain.status", &json!({})));
            }
            mining
        },
    );
    let ps = ok(mini.call("pool.stats", &json!({})));
    assert!(ps["miners"].as_u64().unwrap() >= 2, "both wallets are members: {ps}");
    for w in [&mini, &full, &other] {
        let _ = w.call("mining.set", &json!({"on": false}));
    }
    let _ = std::fs::remove_dir_all(&tmp);
}
