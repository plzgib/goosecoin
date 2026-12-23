//! The look of a locked wallet at its science pay (`locked_move.rs`) while its key file is gone or another file is in
//! its place.

use goose_wallet_app::backend::{Backend, Config, Edition};
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

const NET: &str = "goosecoin-3-test";
const PASSWORD: &str = "a made-up password";

type Asked = Arc<Mutex<Vec<String>>>;

/// A node that says a move of the science pay is waiting, for whatever address is asked.
fn server() -> (String, Asked) {
    let p = goose_wallet::params_for(NET, &[], None).unwrap();
    let chain_id = goose_rules::codec::to_hex(&p.chain_id());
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
            loop {
                let mut h = String::new();
                if r.read_line(&mut h).unwrap_or(0) == 0 || h.trim().is_empty() {
                    break;
                }
            }
            let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs();
            let a = if path.starts_with("/api/status") {
                json!({"ok": true, "chain_id": chain_id, "height": "5000", "tip": "11".repeat(32), "time": now.to_string()})
            } else {
                json!({"ok": true, "balance": "0", "nonce": "0", "has_key": false, "vesting": [], "held": [],
                    "science": {"user_id": "4242", "since": "1", "milli": "0", "team": "79", "move_to": "aa".repeat(32), "move_at": "25000"}})
            }
            .to_string();
            log.lock().unwrap().push(path);
            let _ = write!(s, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{a}", a.len());
        }
    });
    (url, asked)
}

fn dir(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("goose-join-locked-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// A wallet with a password, made in this run and locked again; no tick has run.
fn locked(d: &Path, url: &str) -> Arc<Backend> {
    std::fs::write(d.join("settings.json"), json!({"start_mining": false}).to_string()).unwrap();
    let b = Backend::open(Config {
        edition: Some(Edition::Mini),
        data: d.to_path_buf(),
        net: NET.into(),
        test_params: vec![],
        genesis_time: None,
        peers: vec![],
        pool_url: Some(url.into()),
        allow_private_peers: true,
    })
    .unwrap();
    b.set_science_port(9);
    assert_eq!(b.call("wallet.create", &json!({"password": PASSWORD}))["ok"], true);
    assert_eq!(b.call("wallet.lock", &json!({}))["ok"], true);
    b
}

fn moves(b: &Backend) -> Vec<Value> {
    b.take_events().into_iter().filter(|(n, _)| n == "science_move").map(|(_, v)| v).collect()
}

fn accounts(a: &Asked) -> Vec<String> {
    a.lock().unwrap().iter().filter(|p| p.starts_with("/api/account")).cloned().collect()
}

/// The control: the file is in place, the locked wallet warns.
#[test]
fn control_a_locked_wallet_with_its_key_file_warns() {
    let (url, asked) = server();
    let d = dir("control");
    let b = locked(&d, &url);
    b.tick();
    let (m, i, n) = (moves(&b), b.call("app.info", &json!({})), accounts(&asked).len());
    b.close();
    let _ = std::fs::remove_dir_all(&d);
    assert_eq!(m, [json!({"user": "4242", "locked": true})]);
    assert_eq!((i["wallet"].as_str(), i["science_move"].as_str()), (Some("locked"), Some("4242")), "{i}");
    assert_eq!(n, 1);
}

/// The key file went while the wallet runs: it is still "locked" (it keeps the key file's text), so it still warns.
#[test]
fn a_locked_wallet_whose_key_file_is_gone_still_warns() {
    let (url, asked) = server();
    let d = dir("gone");
    let b = locked(&d, &url);
    std::fs::remove_file(d.join("wallet.key")).unwrap();
    b.tick();
    let (m, i, n) = (moves(&b), b.call("app.info", &json!({})), accounts(&asked).len());
    b.close();
    let _ = std::fs::remove_dir_all(&d);
    assert_eq!((i["wallet"].as_str(), i["key_file_gone"].as_bool()), (Some("locked"), Some(true)), "{i}");
    assert_eq!(n, 1, "the locked wallet did not look at its account");
    assert_eq!(m, [json!({"user": "4242", "locked": true})]);
    assert_eq!(i["science_move"].as_str(), Some("4242"), "{i}");
}

/// Another wallet's key file took the place: the wallet of this run is the one that is looked at, never the other.
#[test]
fn a_locked_wallet_never_asks_for_the_address_of_a_file_put_in_its_place() {
    let (url, asked) = server();
    let (d1, d2) = (dir("own"), dir("other"));
    let other = locked(&d2, &url);
    other.tick();
    other.close();
    let theirs = accounts(&asked);
    assert_eq!(theirs.len(), 1);
    asked.lock().unwrap().clear();

    let b = locked(&d1, &url);
    let own = b.call("app.info", &json!({}))["address"].clone();
    std::fs::copy(d2.join("wallet.key"), d1.join("wallet.key")).unwrap();
    b.tick();
    let (i, ours) = (b.call("app.info", &json!({})), accounts(&asked));
    b.close();
    let _ = std::fs::remove_dir_all(&d1);
    let _ = std::fs::remove_dir_all(&d2);
    assert_eq!((i["wallet"].as_str(), i["key_file_wrong"].as_bool(), &i["address"]), (Some("locked"), Some(true), &own), "{i}");
    assert_eq!(ours.len(), 1, "it did not look");
    assert_ne!(ours, theirs, "the locked wallet asked the pool for the account of the other file's address");
}
