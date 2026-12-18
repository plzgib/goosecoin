//! Regression tests for mining/lock serialization and read-only `--check` settings loading.

use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

use goose_wallet_app::backend::{Backend, Config, Edition};
use serde_json::json;

/// Isolate tests from any real BOINC installation on the host (same pattern as tests/settings.rs).
fn quiet(b: Arc<Backend>) -> Arc<Backend> {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    b.set_science_port(l.local_addr().unwrap().port());
    drop(l);
    b
}

fn make_cfg(dir: &std::path::Path, pool: &str) -> Config {
    Config {
        net: "goosecoin-3-test".into(),
        data: dir.to_path_buf(),
        edition: Some(Edition::Mini),
        peers: vec![],
        pool_url: Some(pool.into()),
        allow_private_peers: true,
        test_params: vec![],
        genesis_time: Some(1_700_000_000),
    }
}

#[test]
fn open_to_look_never_rewrites_settings_with_legacy_tune_keys() {
    let dir = std::env::temp_dir().join(format!("goose-check-ro-legacy-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let raw = r#"{"threads": 2, "tuned": {"threads": 4}, "tune_tries": 2, "custom_keep": 1}"#;
    std::fs::write(dir.join("settings.json"), raw).unwrap();

    let b = quiet(Backend::open_to_look(make_cfg(&dir, "http://127.0.0.1:19999")).unwrap());
    assert_eq!(
        std::fs::read_to_string(dir.join("settings.json")).unwrap(),
        raw,
        "Backend::open_to_look (--check) must leave settings.json untouched even with legacy keys"
    );
    // Stop engines without calling close() (which saves settings), and verify settings.json stays untouched.
    b.stop_engines();
    drop(b);
    assert_eq!(
        std::fs::read_to_string(dir.join("settings.json")).unwrap(),
        raw,
        "settings.json must remain unmodified before normal Backend::open runs"
    );

    // Normal Backend::open strips the legacy keys on save.
    let b2 = quiet(Backend::open(make_cfg(&dir, "http://127.0.0.1:19999")).unwrap());
    let after: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(dir.join("settings.json")).unwrap()).unwrap();
    assert!(after.get("tuned").is_none() && after.get("tune_tries").is_none(), "{after}");
    b2.close();
    drop(b2);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn slow_mining_start_cannot_restart_mining_after_wallet_lock() {
    let dir = std::env::temp_dir().join(format!("goose-lock-mining-race-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    // Fake slow pool answering /pool/info after signaling arrival so wallet.lock runs while start is in flight.
    // Bounded nonblocking accept + channel timeout ensures the test never hangs on failure.
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let port = listener.local_addr().unwrap().port();
    let (in_pool_tx, in_pool_rx) = mpsc::channel();
    let (release_pool_tx, release_pool_rx) = mpsc::channel();
    let srv_released = Arc::new(AtomicBool::new(false));
    let srv_released_bg = srv_released.clone();
    let srv = std::thread::spawn(move || {
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut stream = loop {
            match listener.accept() {
                Ok((s, _)) => break Some(s),
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    if Instant::now() >= deadline {
                        break None;
                    }
                    std::thread::sleep(Duration::from_millis(10));
                }
                Err(_) => break None,
            }
        };
        if let Some(mut s) = stream.take() {
            let _ = s.set_nonblocking(false);
            let _ = s.set_read_timeout(Some(Duration::from_secs(5)));
            let mut buf = [0u8; 1024];
            let _ = s.read(&mut buf);
            let _ = in_pool_tx.send(());
            // Hold /pool/info open until the test explicitly confirms wallet.lock is blocked on mining_gate.
            if release_pool_rx.recv_timeout(Duration::from_secs(10)).is_ok() {
                srv_released_bg.store(true, Ordering::SeqCst);
            }
            let body = r#"{"name":"slow-pool"}"#;
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            let _ = s.write_all(resp.as_bytes());
        }
    });

    let b = quiet(Backend::open(make_cfg(&dir, &format!("http://127.0.0.1:{port}"))).unwrap());
    assert_eq!(
        b.call("wallet.create", &json!({"password": "test-password-1234", "passphrase": null}))["ok"],
        true
    );

    let b_start = b.clone();
    let t_start = std::thread::spawn(move || b_start.call("mining.set", &json!({"on": true})));

    // Wait (bounded) until mining.set is blocked inside /pool/info, then launch wallet.lock while /pool/info
    // remains held open.
    in_pool_rx
        .recv_timeout(Duration::from_secs(10))
        .expect("mining.set should reach the fake pool /pool/info");
    let (lock_done_tx, lock_done_rx) = mpsc::channel();
    let b_lock = b.clone();
    let t_lock = std::thread::spawn(move || {
        let res = b_lock.call("wallet.lock", &json!({}));
        let _ = lock_done_tx.send(res);
    });
    // Wait until Backend::lock() has actually entered and queued on `mining_gate` while /pool/info is held.
    let wait_deadline = Instant::now() + Duration::from_secs(10);
    while b.lock_waiting_for_test() == 0 {
        if let Ok(early) = lock_done_rx.try_recv() {
            panic!("wallet.lock bypassed mining_gate while mining.set was in /pool/info: {early}");
        }
        assert!(
            Instant::now() < wait_deadline,
            "wallet.lock did not reach mining_gate within 10s"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(b.lock_waiting_for_test(), 1, "wallet.lock must be actively queued on mining_gate");
    assert!(
        lock_done_rx.try_recv().is_err(),
        "wallet.lock must not complete while /pool/info is still held"
    );
    release_pool_tx
        .send(())
        .expect("fake pool server should still be waiting for release");
    let lock_res = lock_done_rx
        .recv_timeout(Duration::from_secs(10))
        .expect("wallet.lock should complete once mining.set finishes");
    t_lock.join().unwrap();
    assert_eq!(b.lock_waiting_for_test(), 0, "no waiter should remain after wallet.lock completes");
    assert_eq!(lock_res["ok"], true, "{lock_res}");

    let start_res = t_start.join().unwrap();
    assert_eq!(start_res["ok"], true, "first mining.set should finish before lock takes over: {start_res}");
    srv.join().unwrap();
    assert!(
        srv_released.load(Ordering::SeqCst),
        "fake pool server must have received explicit release signal without timing out"
    );

    // Once wallet.lock has returned, the wallet MUST be locked and mining MUST be off.
    let info = b.call("app.info", &json!({}));
    assert_eq!(info["wallet"], "locked", "wallet must remain locked: {info}");
    let ms = b.call("mining.status", &json!({}));
    assert_eq!(ms["on"], false, "mining must not restart after wallet.lock: {ms}");
    assert_eq!(ms["state"], "stopped", "miner state must be stopped after wallet.lock: {ms}");

    b.close();
    drop(b);
    let _ = std::fs::remove_dir_all(&dir);
}
