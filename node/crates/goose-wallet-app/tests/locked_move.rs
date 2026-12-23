//! A move of this wallet's science pay while the wallet runs but is locked: it has no keys, so it cannot send the keep
//! record that cancels the move (08 §10.4). It sees the move by its address, says so once, and its words are true.

use goose_wallet_app::backend::{Backend, Config, Edition, MOVE_WHILE_LOCKED};
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const NET: &str = "goosecoin-3-test";
const PASSWORD: &str = "a made-up password";

/// What the stand-in was asked: the path and the body.
type Asked = Arc<Mutex<Vec<(String, Value)>>>;

/// A node and a fetcher in one. `tip_time` is the time of its newest block, `science` is what the account's answer says about the Kessler link.
fn server(chain_id: String, science: Arc<Mutex<Value>>, tip_time: Arc<Mutex<u64>>) -> (String, Asked) {
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://127.0.0.1:{}", l.local_addr().unwrap().port());
    let asked = Asked::default();
    let log = asked.clone();
    std::thread::spawn(move || {
        for mut s in l.incoming().flatten() {
            let mut r = BufReader::new(s.try_clone().unwrap());
            let mut line = String::new();
            let _ = r.read_line(&mut line);
            let path = line.split(' ').nth(1).unwrap_or("").to_string();
            let mut len = 0;
            loop {
                let mut h = String::new();
                if r.read_line(&mut h).unwrap_or(0) == 0 || h.trim().is_empty() {
                    break;
                }
                if let Some(v) = h.to_ascii_lowercase().strip_prefix("content-length:") {
                    len = v.trim().parse().unwrap();
                }
            }
            let mut body = vec![0; len];
            let _ = r.read_exact(&mut body);
            let a = if path.starts_with("/api/status") {
                json!({"ok": true, "chain_id": chain_id, "height": "5000", "tip": "11".repeat(32), "time": tip_time.lock().unwrap().to_string()})
            } else if path.starts_with("/api/account") {
                json!({"ok": true, "balance": "0", "nonce": "0", "has_key": false, "vesting": [], "held": [], "science": *science.lock().unwrap()})
            } else {
                json!({"result": "taken", "reason": ""})
            }
            .to_string();
            log.lock().unwrap().push((path, serde_json::from_slice(&body).unwrap_or(Value::Null)));
            let _ = write!(
                s,
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{a}",
                a.len()
            );
        }
    });
    (url, asked)
}

fn open(dir: &Path, url: &str) -> Arc<Backend> {
    let b = Backend::open(Config {
        edition: Some(Edition::Mini),
        data: dir.to_path_buf(),
        net: NET.into(),
        test_params: vec![],
        genesis_time: None,
        peers: vec![],
        pool_url: Some(url.into()),
        allow_private_peers: true,
    })
    .unwrap();
    b.set_science_port(9); // nothing answers there: a test never drives a real BOINC
    b
}

/// The science_move events since the last call.
fn moves(b: &Backend) -> Vec<Value> {
    b.take_events().into_iter().filter(|(n, _)| n == "science_move").map(|(_, v)| v).collect()
}

fn user(move_to: Value) -> Value {
    json!({"user_id": "4242", "since": "1", "milli": "0", "team": "79", "move_to": move_to, "move_at": "25000"})
}

#[test]
fn a_locked_wallet_says_that_a_move_is_waiting_and_that_it_cannot_cancel_it() {
    let dir = std::env::temp_dir().join(format!("goose-locked-move-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let p = goose_wallet::params_for(NET, &[], None).unwrap();
    let science = Arc::new(Mutex::new(user(Value::Null)));
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs();
    let tip_time = Arc::new(Mutex::new(now));
    let (url, asked) = server(goose_rules::codec::to_hex(&p.chain_id()), science.clone(), tip_time.clone());
    std::fs::write(dir.join("settings.json"), json!({"fetchers": [url], "start_mining": false}).to_string()).unwrap();
    let asks = |what: &str| asked.lock().unwrap().iter().filter(|(p, _)| p.starts_with(what)).count();
    let keeps = || asked.lock().unwrap().iter().filter(|(p, b)| p == "/submit" && b["type"] == "keep").count();
    let info = |b: &Backend| b.call("app.info", &json!({}));

    // no wallet on this PC yet: nothing to ask for
    let b = open(&dir, &url);
    b.tick();
    assert_eq!(asked.lock().unwrap().len(), 0);
    assert_eq!(b.call("wallet.create", &json!({"password": PASSWORD}))["ok"], true);
    b.close();
    drop(b);

    // it starts again and nobody has opened it: linked, and no move
    let b = open(&dir, &url);
    asked.lock().unwrap().clear();
    b.tick();
    assert_eq!((info(&b)["wallet"].as_str(), info(&b)["science_move"].clone()), (Some("locked"), Value::Null));
    assert_eq!((moves(&b).len(), asks("/api/account")), (0, 1), "it looked, and there is no move");
    b.tick();
    assert_eq!(asked.lock().unwrap().len(), 2, "the status and the account, and not at every tick");
    b.close();
    drop(b);

    // a node that is still catching up shows an old state: a move seen there may have ended long ago
    *science.lock().unwrap() = user(json!("aa".repeat(32)));
    *tip_time.lock().unwrap() = now - 3 * 86_400;
    let b = open(&dir, &url);
    b.tick();
    assert_eq!((moves(&b).len(), info(&b)["science_move"].clone()), (0, Value::Null));
    b.close();
    drop(b);
    *tip_time.lock().unwrap() = now;

    // someone asks for a move: the locked wallet says so once, and says that it cannot cancel it
    let b = open(&dir, &url);
    asked.lock().unwrap().clear();
    b.tick();
    b.tick();
    assert_eq!(moves(&b), [json!({"user": "4242", "locked": true})]);
    assert_eq!(info(&b)["science_move"], "4242");
    let s = b.call("science.status", &json!({}));
    assert_eq!((s["link"].as_str(), s["link_note"].as_str()), (Some("move waiting"), Some(MOVE_WHILE_LOCKED)), "{s}");
    assert_eq!((keeps(), asked.lock().unwrap().len()), (0, 2), "the status and the account, and nothing else");

    // opened: it cancels the move, and the words say so
    assert_eq!(b.call("wallet.unlock", &json!({"password": PASSWORD}))["ok"], true);
    let end = Instant::now() + Duration::from_secs(20);
    while keeps() == 0 {
        assert!(Instant::now() < end, "no keep record from the open wallet");
        b.tick();
        std::thread::sleep(Duration::from_millis(100));
    }
    assert_eq!(moves(&b), [json!({"user": "4242"})]);
    assert_eq!(info(&b)["science_move"], Value::Null, "only a locked wallet says it on the unlock screen");
    let s = b.call("science.status", &json!({}));
    assert!(s["link_note"].as_str().unwrap().contains("This wallet cancels it."), "{s}");

    // the Lock button: it stops cancelling, so it says so at once
    assert_eq!(b.call("wallet.lock", &json!({}))["ok"], true);
    b.tick();
    assert_eq!(moves(&b), [json!({"user": "4242", "locked": true})]);
    b.close();
    drop(b);

    // a move to the person's own other wallet, allowed before: no warning
    let mut s: Value = serde_json::from_str(&std::fs::read_to_string(dir.join("settings.json")).unwrap()).unwrap();
    s["allow_move_to"] = json!("aa".repeat(32));
    std::fs::write(dir.join("settings.json"), s.to_string()).unwrap();
    let b = open(&dir, &url);
    b.tick();
    assert_eq!((moves(&b).len(), info(&b)["science_move"].clone()), (0, Value::Null));
    b.close();
    let _ = std::fs::remove_dir_all(&dir);
}
