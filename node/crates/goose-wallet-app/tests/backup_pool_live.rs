//! The backup goose pool drill, against goosecoin-main's two real pools: a wallet mining for the built-in pool
//! moves to the backup when the main pool goes silent, and comes back when it answers again.
//!
//! The main pool is never touched: "silent" is made on this computer only, by commands that block and unblock
//! its name here (for example a line `127.0.0.1 pool.plzgib.info` added to and taken out of /etc/hosts, as root
//! on a test Linux box). The unblock command runs at the end even when the test fails.
//!
//! Slow (real RandomX on mainnet work, minutes of waiting) and online, so it is ignored by default:
//! `BLOCK_CMD='...' UNBLOCK_CMD='...' cargo test -p goose-wallet-app --release --test backup_pool_live -- --ignored --nocapture`
//! `DRILL_EDITION=full` runs it with the wallet's own node (which syncs goosecoin-main first) instead of light mode.

use std::path::Path;
use std::process::Command;
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use goose_wallet_app::backend::{Backend, Config, Edition, MAIN_POOL};

fn sh(cmd: &str) {
    let ok = Command::new("sh").args(["-c", cmd]).status().is_ok_and(|s| s.success());
    assert!(ok, "the command failed: {cmd}");
}

/// The main pool's name is unblocked again whatever happens.
struct Unblock(String);
impl Drop for Unblock {
    fn drop(&mut self) {
        let _ = Command::new("sh").args(["-c", &self.0]).status();
    }
}

fn wallet(ed: Edition, dir: &Path) -> Arc<Backend> {
    std::fs::create_dir_all(dir).unwrap();
    // no fetchers and mining off at the start: this test is about the pool only
    std::fs::write(dir.join("settings.json"), json!({"fetchers": []}).to_string()).unwrap();
    let b = Backend::open(Config {
        edition: Some(ed),
        data: dir.to_path_buf(),
        net: "goosecoin-main".into(),
        test_params: vec![],
        genesis_time: None,
        peers: vec![],
        pool_url: Some(MAIN_POOL.into()),
        allow_private_peers: false,
    })
    .unwrap();
    // the science client is never reached: a closed port of this computer
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    b.set_science_port(l.local_addr().unwrap().port());
    drop(l);
    b
}

fn ok(v: Value) -> Value {
    assert_eq!(v["ok"], Value::Bool(true), "{v}");
    v
}

fn status(w: &Backend) -> Value {
    ok(w.call("mining.status", &json!({})))
}

fn until(what: &str, secs: u64, w: &Backend, mut f: impl FnMut(&Value) -> bool) -> Value {
    let start = Instant::now();
    let mut last = String::new();
    while start.elapsed() < Duration::from_secs(secs) {
        w.tick();
        let m = status(w);
        let line = format!("{} {}", m["pool"], m["state"]);
        if line != last {
            println!("[{:>4} s] {line}", start.elapsed().as_secs());
            last = line;
        }
        if f(&m) {
            println!("[{:>4} s] {what}", start.elapsed().as_secs());
            return m;
        }
        std::thread::sleep(Duration::from_secs(3)); // the wallet's own tick
    }
    panic!("timed out ({secs} s): {what}");
}

fn on(m: &Value, pool: &str) -> bool {
    m["pool"] == json!(pool) && m["state"] == json!("mining")
}

#[test]
#[ignore]
fn mining_moves_to_the_backup_pool_and_back() {
    let block = std::env::var("BLOCK_CMD").expect("set BLOCK_CMD: blocks pool.plzgib.info on this computer");
    let unblock = std::env::var("UNBLOCK_CMD").expect("set UNBLOCK_CMD: unblocks it again");
    let full = std::env::var("DRILL_EDITION").is_ok_and(|e| e == "full");
    let tmp = std::env::temp_dir().join(format!("goose-backup-pool-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    sh(&unblock); // a clean start
    let _guard = Unblock(unblock.clone());

    let w = wallet(if full { Edition::Full } else { Edition::Mini }, &tmp);
    let made = ok(w.call(
        "wallet.create",
        &json!({"password": "drill-pass-2026", "passphrase": null}),
    ));
    println!("throwaway drill address: {}", made["address"]);
    ok(w.call("mining.set", &json!({"on": true, "threads": 1})));

    // 1: mining for the main pool
    until("mining for the main pool", if full { 3600 } else { 600 }, &w, |m| {
        on(m, "pool.plzgib.info")
    });

    // 2: the main pool goes silent (here only): mining moves to the backup after about a minute
    sh(&block);
    let t = Instant::now();
    until("mining on the backup pool", 300, &w, |m| on(m, "pool2.plzgib.info"));
    let moved = t.elapsed().as_secs();
    assert!(
        moved >= 55,
        "moved after {moved} s: a short silence must not move mining"
    );
    if !full {
        // light mode reads its balance from the pool it mines for: the backup's node answers it
        let b = w.call("wallet.balance", &json!({}));
        println!("balance on the backup: {b}");
        assert_eq!(b["ok"], json!(true), "{b}");
    }
    assert_eq!(status(&w)["on"], json!(true), "mining stays on");

    // 3: the main pool answers again: mining goes back after two answers in a row (2 to 4 minutes)
    sh(&unblock);
    until("mining back on the main pool", 480, &w, |m| on(m, "pool.plzgib.info"));

    // 4: mining off: it stays off, and the setting never changed
    ok(w.call("mining.set", &json!({"on": false})));
    for _ in 0..3 {
        w.tick();
        std::thread::sleep(Duration::from_secs(1));
    }
    let m = status(&w);
    assert_eq!(
        (m["on"].clone(), m["state"].clone()),
        (json!(false), json!("stopped")),
        "{m}"
    );
    let s = ok(w.call("settings.get", &json!({})));
    assert_eq!(s["pool_url"], json!(MAIN_POOL), "{s}");
    let _ = std::fs::remove_dir_all(&tmp);
}
