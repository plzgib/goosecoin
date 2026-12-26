//! Native wallet faucet IPC, pinning, security and anti-censorship integration tests.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use goose_wallet::addr;
use goose_wallet_app::backend::{Backend, Config, Edition, TEST_NET_GENESIS};
use goose_wallet_app::faucet::{DevOverride, TEST_FAUCET};
use serde_json::{json, Value};

struct TempDir(PathBuf);
impl TempDir {
    fn new(name: &str) -> Self {
        let d = std::env::temp_dir().join(format!("goose-faucet-it-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        TempDir(d)
    }
}
impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct MockServer {
    port: u16,
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl MockServer {
    fn start<F>(handler: F) -> Self
    where
        F: Fn(&str, &str, &str) -> (String, String, Vec<(&'static str, String)>) + Send + 'static,
    {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let stop = Arc::new(AtomicBool::new(false));
        let stop_bg = stop.clone();
        let handle = std::thread::spawn(move || {
            for s in l.incoming() {
                if stop_bg.load(Ordering::SeqCst) {
                    break;
                }
                let Ok(mut s) = s else { continue };
                let mut buf = [0u8; 32768];
                let n = s.read(&mut buf).unwrap_or(0);
                if n == 0 {
                    continue;
                }
                let req = String::from_utf8_lossy(&buf[..n]).to_string();
                let first = req.lines().next().unwrap_or("");
                let target = first.split_whitespace().nth(1).unwrap_or("/");
                let (head, body) = req.split_once("\r\n\r\n").unwrap_or((req.as_str(), ""));
                let (status_line, resp_body, extra_headers) = handler(target, head, body);
                let mut hdrs = String::new();
                for (k, v) in extra_headers {
                    hdrs.push_str(&format!("{k}: {v}\r\n"));
                }
                let resp = format!(
                    "{status_line}\r\nContent-Type: application/json\r\n{hdrs}Content-Length: {}\r\nConnection: close\r\n\r\n{resp_body}",
                    resp_body.len()
                );
                let _ = s.write_all(resp.as_bytes());
            }
        });
        MockServer {
            port,
            stop,
            handle: Some(handle),
        }
    }

    fn url(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }
}

impl Drop for MockServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        let _ = TcpStream::connect(("127.0.0.1", self.port));
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

fn dead_port() -> u16 {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    l.local_addr().unwrap().port()
}

fn start_fake_pool(genesis_time: i128) -> (MockServer, Arc<AtomicUsize>) {
    let params = goose_wallet::params_for("goosecoin-3-test", &[], Some(genesis_time)).unwrap();
    let cid = goose_rules::codec::to_hex(&params.chain_id());
    let posted_txs = Arc::new(AtomicUsize::new(0));
    let posted_bg = posted_txs.clone();
    let srv = MockServer::start(move |target, _head, _body| {
        if target == "/api/tx" {
            posted_bg.fetch_add(1, Ordering::SeqCst);
            return ("HTTP/1.1 200 OK".into(), json!({"ok": true}).to_string(), vec![]);
        }
        if target.starts_with("/api/tx?id=") {
            return (
                "HTTP/1.1 200 OK".into(),
                json!({"ok": true, "status": "unknown"}).to_string(),
                vec![],
            );
        }
        let body = json!({
            "net_id": "goosecoin-3-test",
            "chain_id": cid,
            "ready": true,
            "height": 100,
            "balance": "5000000000",
            "nonce": "0",
            "enough": true,
            "ok": true
        })
        .to_string();
        ("HTTP/1.1 200 OK".into(), body, vec![])
    });
    (srv, posted_txs)
}

fn open_wallet(
    dir: &TempDir,
    net: &str,
    genesis_time: Option<i128>,
    pool_url: String,
    faucet_ov: Option<DevOverride>,
) -> Arc<Backend> {
    let b = Backend::open_with_faucet(
        Config {
            edition: Some(Edition::Mini),
            data: dir.0.clone(),
            net: net.into(),
            test_params: vec![],
            genesis_time,
            peers: vec![],
            pool_url: Some(pool_url),
            allow_private_peers: true,
        },
        true,
        faucet_ov,
    )
    .unwrap();
    b.set_science_port(dead_port());
    b
}

fn normalized_pickup_traj() -> Value {
    json!([
        {"x": 0.500, "y": 0.850, "t": 0},
        {"x": 0.502, "y": 0.720, "t": 450},
        {"x": 0.498, "y": 0.580, "t": 900},
        {"x": 0.501, "y": 0.440, "t": 1350},
        {"x": 0.500, "y": 0.310, "t": 1800},
        {"x": 0.500, "y": 0.242, "t": 2250}
    ])
}

fn normalized_claim_traj() -> Value {
    json!([
        {"x": 0.500, "y": 0.850, "t": 0},
        {"x": 0.502, "y": 0.720, "t": 450},
        {"x": 0.498, "y": 0.580, "t": 900},
        {"x": 0.501, "y": 0.440, "t": 1350},
        {"x": 0.500, "y": 0.310, "t": 1800},
        {"x": 0.500, "y": 0.242, "t": 2250},
        {"x": 0.499, "y": 0.370, "t": 2700},
        {"x": 0.501, "y": 0.500, "t": 3150},
        {"x": 0.500, "y": 0.640, "t": 3600},
        {"x": 0.502, "y": 0.770, "t": 4050},
        {"x": 0.500, "y": 0.860, "t": 4500}
    ])
}

#[test]
fn unconfigured_networks_have_no_pins_make_no_requests_and_expose_desktop_capability() {
    assert!(TEST_FAUCET.is_none());

    let (pool, _) = start_fake_pool(TEST_NET_GENESIS);
    let dir = TempDir::new("unconf");
    // Use standard TEST_NET_GENESIS so a compiled TEST_FAUCET pin would be caught here.
    let w = open_wallet(&dir, "goosecoin-3-test", Some(TEST_NET_GENESIS), pool.url(), None);
    let info = w.call("app.info", &json!({}));
    assert_eq!(info["ok"], true);
    assert_eq!(info["faucet"]["configured"], false);
    assert_eq!(info["faucet"]["dev"], false);

    let r = w.call("faucet.status", &json!({}));
    assert_eq!(r["ok"], false);
    assert_eq!(r["code"], "no_wallet");

    let c = w.call("wallet.create", &json!({"password": "goose-test-password", "passphrase": null}));
    assert_eq!(c["ok"], true);
    let _ = w.call("wallet.lock", &json!({}));
    let r = w.call("faucet.status", &json!({}));
    assert_eq!(r["ok"], false);
    assert_eq!(r["code"], "locked");

    let u = w.call("wallet.unlock", &json!({"password": "goose-test-password"}));
    assert_eq!(u["ok"], true);
    let r = w.call("faucet.status", &json!({}));
    assert_eq!(r["ok"], false);
    assert!(r["error"].as_str().unwrap().contains("not configured"), "{r}");
    w.close();
}

#[test]
fn faucet_round_lifecycle_cookie_isolation_and_real_ordinary_send_anti_censorship() {
    let pinned = addr::encode(&[21u8; 32]);
    let mismatched = addr::encode(&[88u8; 32]);
    let full_payout_addr = addr::encode(&[31u8; 32]);
    let full_payout_bg = full_payout_addr.clone();
    let hits = Arc::new(AtomicUsize::new(0));
    let hits_bg = hits.clone();
    let cookie_seen = Arc::new(AtomicUsize::new(0));
    let cookie_bg = cookie_seen.clone();
    let mis_bg = mismatched.clone();
    let wallet_addr_slot: Arc<Mutex<String>> = Arc::new(Mutex::new(String::new()));
    let wallet_addr_bg = wallet_addr_slot.clone();
    let cookie_secret = "walletcookietest1.0123456789abcdef01234567";

    let faucet_srv = MockServer::start(move |target, head, body_raw| {
        hits_bg.fetch_add(1, Ordering::SeqCst);
        if head.contains(&format!("Cookie: gf_id={cookie_secret}")) {
            cookie_bg.fetch_add(1, Ordering::SeqCst);
        }
        let req_json: Value = if body_raw.is_empty() {
            Value::Null
        } else {
            serde_json::from_str(body_raw).unwrap_or(Value::Null)
        };
        let expected_addr = wallet_addr_bg.lock().unwrap().clone();
        let body = if target.starts_with("/api/status") {
            assert!(target.contains(&expected_addr), "status must pass open wallet address");
            json!({
                "ok": true,
                "mode": "live",
                "server_now_ms": 1_800_000_000_000u64,
                "cooldown": { "active": false, "retry_after_secs": 0, "reason": null, "until_ts": 0 },
                "pending_verification": false,
                "stats": { "total_claims": 12, "golden_claims": 1, "total_bites": 3, "total_goose_sent": "4.20", "daily_goose_sent": "1.00", "daily_cap_goose": "50.00" },
                "recent_claims": [
                    { "address_full": full_payout_bg, "address_masked": "goose1abcd…wxyz", "egg_type": "golden", "amount_goose": "1.00", "txid": "a".repeat(64), "ts": 1_800_000_000 },
                    { "address_full": "not-valid", "address_masked": "goose1abcd…wxyz", "egg_type": "silver", "amount_goose": "0.80", "txid": "c".repeat(64), "ts": 1_799_999_950 },
                    { "address_masked": "goose1jmme6j...3w8vu2", "egg_type": "white", "amount_goose": "0.14", "txid": "b".repeat(64), "ts": 1_799_999_900 }
                ],
                "odds": [{ "egg_type": "white", "chance_pct": 52.0, "pct_label": "52%", "range": "0.01 – 0.14 GOOSE" }],
                "daily_pool": { "cap_goose": "50.00", "used_goose": "1.00", "remaining_goose": "49.00", "remaining_pct": 98.0, "reset_ts": 1_800_086_400, "secs_until_reset": 3600, "pacing_status": "normal" },
                "donation": { "address": mis_bg, "is_demo_placeholder": false },
                "rocket": { "available": true, "cost_atomic": 1_000_000, "max_launches": 2, "launches_used": 0, "launches_remaining": 2, "credits_ready": 0, "credits_usable": 0, "credits_banked": 0, "buyable_remaining": 2, "min_confs": 1 },
                "config": { "bite_cooldown_secs": 1200, "claim_cooldown_secs": 1200 }
            })
        } else if target == "/api/attempt/start" {
            assert_eq!(req_json["address"], expected_addr);
            json!({
                "ok": true, "mode": "live", "attempt_token": "tok_wallet_round_1234567890",
                "ko_lucky": false, "paid_ko_active": false, "ko_expires_at": 0, "ko_remaining_secs": 0.0,
                "daily_pool": { "remaining_goose": "49.00", "cap_goose": "50.00", "used_goose": "1.00", "remaining_pct": 98.0, "reset_ts": 0, "secs_until_reset": 3600, "pacing_status": "normal" },
                "odds": [], "cooldown": { "active": false, "retry_after_secs": 0, "reason": null, "until_ts": 0 }
            })
        } else if target == "/api/attempt/pickup" {
            assert_eq!(req_json["attempt_token"], "tok_wallet_round_1234567890");
            let pts = req_json["trajectory"].as_array().unwrap();
            assert!(pts.len() >= 5, "pickup trajectory must have >=5 normalized points");
            assert!(pts.iter().all(|p| p["x"].as_f64().unwrap() <= 1.0 && p["y"].as_f64().unwrap() <= 1.0));
            json!({ "ok": true, "egg_type": "silver", "escape_mult": 1.80, "cooldown": { "active": false, "retry_after_secs": 0, "reason": null, "until_ts": 0 } })
        } else if target == "/api/attempt/claim" {
            assert_eq!(req_json["attempt_token"], "tok_wallet_round_1234567890");
            let pts = req_json["trajectory"].as_array().unwrap();
            assert!(pts.len() >= 10, "claim trajectory must have >=10 normalized points");
            json!({
                "ok": true, "bitten": false, "mode": "live", "egg_type": "silver", "amount_goose": "0.85",
                "address": expected_addr, "txid": "c".repeat(64),
                "cooldown": { "active": true, "retry_after_secs": 1200, "reason": "claim", "until_ts": 1_800_001_200.5 },
                "stats": { "total_claims": 13, "golden_claims": 1, "total_bites": 3, "total_goose_sent": "5.05", "daily_goose_sent": "1.85", "daily_cap_goose": "50.00" },
                "recent_claims": [], "daily_pool": { "remaining_goose": "48.15", "cap_goose": "50.00", "used_goose": "1.85", "remaining_pct": 96.3, "reset_ts": 0, "secs_until_reset": 3500, "pacing_status": "normal" },
                "odds": []
            })
        } else {
            json!({ "ok": false, "error": "not found" })
        }
        .to_string();
        (
            "HTTP/1.1 200 OK".into(),
            body,
            vec![("Set-Cookie", format!("gf_id={cookie_secret}; Path=/; HttpOnly"))],
        )
    });

    let (pool, posted_txs) = start_fake_pool(1_800_000_000);
    let dir = TempDir::new("flow");
    let ov = DevOverride {
        origin: faucet_srv.url(),
        address: pinned.clone(),
        rocket_unit_base: None,
    };
    let w = open_wallet(&dir, "goosecoin-3-test", Some(1_800_000_000), pool.url(), Some(ov));
    let c = w.call("wallet.create", &json!({"password": null, "passphrase": null}));
    assert_eq!(c["ok"], true);
    let my_addr = c["address"].as_str().unwrap().to_string();
    let words = c["words"].as_str().unwrap().to_string();
    let first_three = words.split_whitespace().take(3).collect::<Vec<_>>().join(" ");
    *wallet_addr_slot.lock().unwrap() = my_addr.clone();

    // 1. Status detects mismatched donation address, withholds it, and never leaks cookie or seed.
    let st = w.call("faucet.status", &json!({}));
    assert_eq!(st["ok"], true, "{st}");
    assert_eq!(st["recent_claims"][0]["address_masked"], full_payout_addr);
    assert_eq!(st["recent_claims"][1]["address_masked"], "goose1abcd…wxyz");
    assert_eq!(st["recent_claims"][2]["address_masked"], "goose1jmme6j…3w8vu2");
    assert_eq!(st["address_mismatch"], true);
    assert!(st["donation"].is_null(), "spoofed donation address must never reach UI");
    assert_eq!(st["payments_ready"], false);
    assert_eq!(st["rocket_payments_ready"], false);
    let st_text = st.to_string();
    assert!(!st_text.contains(cookie_secret), "gf_id cookie must never reach UI");
    assert!(!st_text.contains(&words), "seed phrase must never appear in faucet output");
    assert!(!st_text.contains(&first_three), "seed words must never appear in faucet output");

    // 2. Real anti-censorship guarantee: ordinary wallet.quote AND wallet.send without review_id
    //    succeed to the mismatched address!
    let q = w.call("wallet.quote", &json!({"to": mismatched, "amount": "1.25"}));
    assert_eq!(q["ok"], true, "{q}");
    assert_eq!(q["enough"], true);
    let sent = w.call("wallet.send", &json!({"to": mismatched, "amount": "1.25"}));
    assert_eq!(sent["ok"], true, "ordinary send without review_id must succeed: {sent}");
    assert_eq!(posted_txs.load(Ordering::SeqCst), 1);

    // 3. Full gameplay round (start -> pickup -> claim) works and replays gf_id cookie.
    let s1 = w.call("faucet.attempt.start", &json!({}));
    assert_eq!(s1["ok"], true, "{s1}");
    assert_eq!(s1["started"], true);
    let round = s1["round"].as_str().unwrap().to_string();
    assert!(round.starts_with("r_"), "opaque local handle, not remote token");

    let p1 = w.call("faucet.attempt.pickup", &json!({"round": round, "trajectory": normalized_pickup_traj(), "goose_ko": false}));
    assert_eq!(p1["ok"], true, "{p1}");
    assert_eq!(p1["egg_type"], "silver");
    assert_eq!(p1["escape_mult"], 1.8);

    let cl = w.call("faucet.attempt.claim", &json!({"round": round, "trajectory": normalized_claim_traj(), "goose_ko": false}));
    assert_eq!(cl["ok"], true, "{cl}");
    assert_eq!(cl["outcome"], "claim");
    assert_eq!(cl["egg_type"], "silver");
    assert_eq!(cl["amount_goose"], "0.85");
    assert_eq!(cl["txid"], "c".repeat(64));

    assert!(cookie_seen.load(Ordering::SeqCst) >= 3, "gf_id cookie replayed across round");
    assert_eq!(hits.load(Ordering::SeqCst), 4);

    // 4. Rejects unexpected fields AND rejects quantity=5 explicitly as "1 or 2" BEFORE HTTP gate.
    assert_eq!(w.call("faucet.attempt.start", &json!({"address": mismatched}))["ok"], false);
    assert_eq!(w.call("faucet.attempt.pickup", &json!({"round": round, "trajectory": normalized_pickup_traj(), "force_egg": "golden"}))["ok"], false);
    let bad_qty = w.call("faucet.rocket.invoice", &json!({"quantity": 5}));
    assert_eq!(bad_qty["ok"], false);
    assert!(bad_qty["error"].as_str().unwrap().contains("1 or 2"), "must reject qty 5 by policy, not HTTP gate: {bad_qty}");
    let bad_prep = w.call("faucet.prepare", &json!({"kind": "donation"}));
    assert_eq!(bad_prep["ok"], false);
    let bad_inv = w.call("faucet.rocket.invoice", &json!({"quantity": 1}));
    assert_eq!(bad_inv["ok"], false);
    assert!(bad_inv["error"].as_str().unwrap().contains("plain HTTP"), "{bad_inv}");

    w.close();
}

#[test]
fn pending_claim_reconciliation_recovers_nested_claim_via_backend_ipc() {
    let pinned = addr::encode(&[23u8; 32]);
    let wallet_addr_slot: Arc<Mutex<String>> = Arc::new(Mutex::new(String::new()));
    let wallet_addr_bg = wallet_addr_slot.clone();

    let faucet_srv = MockServer::start(move |target, _head, _body| {
        let expected_addr = wallet_addr_bg.lock().unwrap().clone();
        let body = if target == "/api/attempt/start" {
            json!({
                "ok": true, "mode": "live", "attempt_token": "tok_pending_recovery_001",
                "ko_lucky": false, "paid_ko_active": false, "ko_expires_at": 0, "ko_remaining_secs": 0.0
            })
        } else if target == "/api/attempt/claim" {
            json!({
                "ok": false, "uncertain": true, "pending_verification": true, "mode": "live",
                "error": "Temporary payout verification delay."
            })
        } else if target == "/api/attempt/check" {
            json!({
                "ok": true,
                "outcome": "claim",
                "claim": {
                    "ok": true,
                    "egg_type": "golden",
                    "amount_goose": "1.00",
                    "txid": "f".repeat(64),
                    "address": expected_addr,
                    "mode": "live",
                    "cooldown": { "active": true, "retry_after_secs": 1200, "reason": "claim", "until_ts": 1_800_001_200.0 },
                    "stats": { "total_claims": 1, "golden_claims": 1, "total_bites": 0, "total_goose_sent": "1.00", "daily_goose_sent": "1.00", "daily_cap_goose": "50.00" },
                    "recent_claims": [],
                    "daily_pool": { "cap_goose": "50.00", "used_goose": "1.00", "remaining_goose": "49.00", "remaining_pct": 98.0, "reset_ts": 1_800_086_400.0, "secs_until_reset": 3600, "pacing_status": "normal" },
                    "odds": []
                }
            })
        } else {
            json!({ "ok": false, "error": "not found" })
        }
        .to_string();
        ("HTTP/1.1 200 OK".into(), body, vec![])
    });

    let (pool, _) = start_fake_pool(1_800_000_000);
    let dir = TempDir::new("pending-reconcile");
    let ov = DevOverride {
        origin: faucet_srv.url(),
        address: pinned,
        rocket_unit_base: None,
    };
    let w = open_wallet(&dir, "goosecoin-3-test", Some(1_800_000_000), pool.url(), Some(ov));
    let c = w.call("wallet.create", &json!({"password": null, "passphrase": null}));
    *wallet_addr_slot.lock().unwrap() = c["address"].as_str().unwrap().to_string();

    let st = w.call("faucet.attempt.start", &json!({}));
    let round = st["round"].as_str().unwrap().to_string();

    let cl = w.call("faucet.attempt.claim", &json!({"round": round, "trajectory": normalized_claim_traj(), "goose_ko": false}));
    assert_eq!(cl["ok"], true, "{cl}");
    assert_eq!(cl["outcome"], "pending");
    assert_eq!(cl["pending_verification"], true);

    let chk = w.call("faucet.attempt.check", &json!({"round": round}));
    assert_eq!(chk["ok"], true, "nested claim must recover cleanly: {chk}");
    assert_eq!(chk["outcome"], "claim");
    assert_eq!(chk["claim"]["egg_type"], "golden");
    assert_eq!(chk["claim"]["amount_goose"], "1");
    assert_eq!(chk["claim"]["txid"], "f".repeat(64));

    w.close();
}

#[test]
fn hostile_faucet_server_redirects_and_duplicate_json_keys_are_refused() {
    let pinned = addr::encode(&[22u8; 32]);
    let seq = Arc::new(AtomicUsize::new(0));
    let seq_bg = seq.clone();
    let faucet_srv = MockServer::start(move |_target, _head, _body| {
        let n = seq_bg.fetch_add(1, Ordering::SeqCst);
        if n == 0 {
            (
                "HTTP/1.1 302 Found".into(),
                String::new(),
                vec![("Location", "https://evil.example/api/status".into())],
            )
        } else {
            (
                "HTTP/1.1 200 OK".into(),
                r#"{"ok":true,"ok":false,"mode":"live"}"#.into(),
                vec![],
            )
        }
    });

    let (pool, _) = start_fake_pool(1_800_000_000);
    let dir = TempDir::new("hostile");
    let ov = DevOverride {
        origin: faucet_srv.url(),
        address: pinned,
        rocket_unit_base: None,
    };
    let w = open_wallet(&dir, "goosecoin-3-test", Some(1_800_000_000), pool.url(), Some(ov));
    assert_eq!(w.call("wallet.create", &json!({"password": null, "passphrase": null}))["ok"], true);

    let r1 = w.call("faucet.status", &json!({}));
    assert_eq!(r1["ok"], false, "HTTP redirect must be rejected: {r1}");
    assert!(r1["error"].as_str().unwrap().contains("redirect"), "{r1}");

    let r2 = w.call("faucet.status", &json!({}));
    assert_eq!(r2["ok"], false, "duplicate JSON keys must be rejected: {r2}");

    w.close();
}
