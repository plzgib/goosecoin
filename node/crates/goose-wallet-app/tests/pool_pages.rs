//! The wallet's reading of the goose pool's read-only pages against a small fake pool on this computer: an older
//! pool (no history, luck or payout numbers; no `/pool/science` at all) and a pool that sends a hostile GPU list.
//! Fast: no node and no mining.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};

use goose_wallet_app::backend::{Backend, Config, Edition, POOL_SCIENCE_MAX};
use serde_json::{json, Value};

type Pages = Arc<Mutex<HashMap<String, (u16, String)>>>;

/// A fake pool: path -> (status, body); any other path is a 404.
fn fake_pool() -> (String, Pages) {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://127.0.0.1:{}", l.local_addr().unwrap().port());
    let pages: Pages = Arc::new(Mutex::new(HashMap::new()));
    let p = pages.clone();
    std::thread::spawn(move || {
        for s in l.incoming() {
            let Ok(mut s) = s else { continue };
            let mut buf = vec![0u8; 8192];
            let mut got = 0;
            while !buf[..got].windows(4).any(|w| w == b"\r\n\r\n") {
                match s.read(&mut buf[got..]) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => got += n,
                }
            }
            let req = String::from_utf8_lossy(&buf[..got]).to_string();
            let path = req.split_whitespace().nth(1).unwrap_or("/").to_string();
            let (st, body) = p.lock().unwrap().get(&path).cloned().unwrap_or((404, "no".into()));
            let _ = write!(s, "HTTP/1.1 {st} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
        }
    });
    (url, pages)
}

fn wallet(dir: &std::path::Path, pool: &str) -> Arc<Backend> {
    std::fs::create_dir_all(dir).unwrap();
    // the science look goes to a port nothing answers on: a test never touches a real BOINC
    let b = Backend::open(Config {
        edition: Some(Edition::Mini),
        data: dir.to_path_buf(),
        net: "goosecoin-3-test".into(),
        test_params: vec![],
        genesis_time: Some(1_800_000_000),
        peers: vec![],
        pool_url: Some(pool.to_string()),
        allow_private_peers: true,
    })
    .unwrap();
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    b.set_science_port(l.local_addr().unwrap().port());
    drop(l);
    b
}

fn ok(v: Value) -> Value {
    assert_eq!(v["ok"], Value::Bool(true), "{v}");
    v
}

fn dir(name: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("goose-pool-pages-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    d
}

#[test]
fn a_pool_without_the_science_call_reads_not_ready_and_missing() {
    let (url, _pages) = fake_pool();   // every page is a 404
    let w = wallet(&dir("404"), &url);
    let s = ok(w.call("pool.science", &json!({})));
    assert_eq!((s["ready"].clone(), s["missing"].clone()), (json!(false), json!(true)), "{s}");
    // a pool that has the call but has not read the numbers is not "missing"
    _pages.lock().unwrap().insert("/pool/science".into(), (200, json!({"ready": false}).to_string()));
    let s = ok(w.call("pool.science", &json!({})));
    assert_eq!(s["ready"], json!(false), "{s}");
    assert!(s["missing"].is_null(), "{s}");
}

#[test]
fn a_ready_science_page_with_hostile_text_reaches_the_screen_as_numbers_and_safe_names() {
    let (url, pages) = fake_pool();
    let mut workers = vec![
        json!({"gpu": "NVIDIA GeForce RTX 4070", "credit": 5120, "credit_hour": 812.349, "last_seen": 1796000000, "id": 7, "cpid": "ab", "name": "Goose\u{202e}Fan\u{200b} <b>x</b>", "first_seen": 1795996800}),
        json!({"gpu": "<img src=x onerror=alert(1)>", "credit": 1, "credit_hour": 5, "last_seen": 0}),
        json!({"gpu": "RTX\u{202e}4070", "credit": "lots", "credit_hour": -1, "last_seen": null}),
        json!("not an object"),
    ];
    // more GPUs than the wallet hands on: the list is cut, `count` still says how many the pool counts
    workers.extend((0..POOL_SCIENCE_MAX + 20).map(|i| json!({"gpu": format!("GPU {i}"), "credit": i, "credit_hour": i as f64 / 10.0, "last_seen": 1796000000})));
    pages.lock().unwrap().insert(
        "/pool/science".into(),
        (200, json!({"ready": true, "team": 79, "time": 1796000100, "updated": 1796000090, "count": 5000, "workers": workers}).to_string()),
    );
    let w = wallet(&dir("hostile"), &url);
    let s = ok(w.call("pool.science", &json!({})));
    assert_eq!((s["ready"].clone(), s["team"].clone(), s["count"].clone()), (json!(true), json!(79), json!(5000)), "{s}");
    let ws = s["workers"].as_array().unwrap();
    assert_eq!(ws.len(), POOL_SCIENCE_MAX, "cut to the most the wallet hands on");
    assert_eq!(ws[0]["gpu"], "NVIDIA GeForce RTX 4070");
    assert_eq!(ws[0]["credit_hour"], json!(812.3));
    // the public name comes through as plain text with its invisible characters gone (the screens escape it)
    assert_eq!((ws[0]["name"].clone(), ws[0]["first_seen"].clone()), (json!("GooseFan <b>x</b>"), json!(1795996800u64)));
    // only these six keys ever reach a screen: no id, nothing else the pool said
    for x in ws {
        let mut keys: Vec<&str> = x.as_object().unwrap().keys().map(String::as_str).collect();
        keys.sort();
        assert_eq!(keys, ["credit", "credit_hour", "first_seen", "gpu", "last_seen", "name"], "{x}");
        let g = x["gpu"].as_str().unwrap_or("");
        assert!(g.chars().all(|c| c.is_ascii_alphanumeric() || " ._()+-/".contains(c)), "{x}");
    }
    // the same page with the hostile names alone: they read null, and a 0 last_seen reads null, not 1970
    pages.lock().unwrap().insert(
        "/pool/science".into(),
        (200, json!({"ready": true, "count": 2, "workers": [
            {"gpu": "<img src=x onerror=alert(1)>", "credit": 1, "credit_hour": 5, "last_seen": 0},
            {"gpu": "RTX\u{202e}4070", "credit": 1, "credit_hour": 4, "last_seen": null}]}).to_string()),
    );
    let s = ok(w.call("pool.science", &json!({})));
    let ws = s["workers"].as_array().unwrap();
    assert!(ws[0]["gpu"].is_null() && ws[0]["last_seen"].is_null() && ws[1]["gpu"].is_null(), "{s}");
}

#[test]
fn an_older_pool_without_history_luck_or_payout_numbers_comes_through_empty() {
    let (url, pages) = fake_pool();
    let addr = "ab".repeat(32);
    pages.lock().unwrap().insert(
        "/pool/stats".into(),
        (200, json!({"time": 1796000000, "pool": {"hashrate": 10, "miners": 1, "sessions": 1, "miners_all_time": 1,
            "window_shares": 3, "blocks_found": 0, "shares": {"day": 3, "week": 3, "all": 3}, "blocks": {"day": 0, "week": 0, "all": 0}},
            "miners": [{"addr": addr, "shares": {"day": 3, "week": 3, "all": 3}, "blocks": {"day": 0, "week": 0, "all": 0},
                "uptime": {"day": 0.5, "week": 0.5}, "last_share": 1796000000}]}).to_string()),
    );
    let w = wallet(&dir("older"), &url);
    let ps = ok(w.call("pool.stats", &json!({})));
    assert!(ps["dev_share"].is_null(), "an older pool does not say: the screen assumes the dev share");
    assert!(ps["reward"].is_null() && ps["miners_part"].is_null() && ps["luck_24h"].is_null() && ps["paid_today"].is_null(), "{ps}");
    let me = &ps["list"][0];
    assert_eq!((ps["hours"].clone(), ps["recent_blocks"].clone(), me["cut"].clone()), (json!([]), json!([]), json!(null)), "{ps}");
    // and the pages this pool does not have read as "not ready"
    assert_eq!(ok(w.call("pool.team", &json!({}))), json!({"ok": true, "ready": false}));
}

#[test]
fn the_pools_dev_share_flag_comes_through_so_goosecoin_main_draws_no_dev_part() {
    for flag in [true, false] {
        let (url, pages) = fake_pool();
        pages.lock().unwrap().insert(
            "/pool/stats".into(),
            (200, json!({"time": 1796000000, "pool": {"hashrate": 10, "miners": 0, "sessions": 0, "miners_all_time": 0,
                "window_shares": 0, "blocks_found": 0, "reward": 220000000, "miners_part": 44000000, "dev_share": flag,
                "shares": {"day": 0, "week": 0, "all": 0}, "blocks": {"day": 0, "week": 0, "all": 0}}, "miners": []}).to_string()),
        );
        let w = wallet(&dir(if flag { "dev-on" } else { "dev-off" }), &url);
        let ps = ok(w.call("pool.stats", &json!({})));
        assert_eq!(ps["dev_share"], json!(flag), "{ps}");
    }
}

#[test]
fn the_team_leaderboard_reaches_the_screen_as_numbers_and_safe_names() {
    // issue #124: the pool's ladder comes through bounded; an older pool's answer has an empty one
    let (url, pages) = fake_pool();
    let w = wallet(&dir("ladder"), &url);
    let base = json!({"ready": true, "team": 79, "rank": 11, "rank_recent": 1, "teams": 85, "credit": 11_504_327,
        "recent_credit": 910_075, "updated": 1_800_000_000u64, "history": [{"day": 20_800, "rank": 37, "teams": 85, "credit": 1}]});
    pages.lock().unwrap().insert("/pool/team".into(), (200, base.to_string()));
    let t = ok(w.call("pool.team", &json!({})));
    assert_eq!((t["rank"].clone(), t["ladder"].clone()), (json!(11), json!([])), "an older pool: no ladder");
    let mut v = base.clone();
    let hostile = format!("Night\u{202E}Sky\u{200B} Lab {}", "x".repeat(300));
    let mut ladder: Vec<Value> = (1..=40u64).map(|r| json!({"rank": r, "name": format!("Team {r}"), "credit": 1000 - r, "recent_credit": 5, "us": r == 11})).collect();
    ladder[3] = json!({"rank": 4, "name": hostile, "credit": "lots", "recent_credit": -3, "us": "yes"});
    ladder[4] = json!({"rank": 0, "name": "no place", "credit": 1, "recent_credit": 1, "us": false});
    ladder[5] = json!({"rank": 6, "name": 7, "credit": 1, "recent_credit": 1, "us": false});
    v["ladder"] = json!(ladder);
    pages.lock().unwrap().insert("/pool/team".into(), (200, v.to_string()));
    let t = ok(w.call("pool.team", &json!({})));
    let l = t["ladder"].as_array().unwrap();
    assert_eq!(l.len(), 29, "30 at most are read; the one with no place is left out");
    assert!(l[3]["name"].as_str().unwrap().chars().count() <= 40);
    assert!(l[3]["name"].as_str().unwrap().starts_with("NightSky Lab x"), "{}", l[3]["name"]);
    assert_eq!((l[3]["credit"].clone(), l[3]["recent_credit"].clone(), l[3]["us"].clone()), (json!(0), json!(0), json!(false)));
    assert_eq!((l[4]["rank"].clone(), l[4]["name"].clone()), (json!(6), Value::Null), "a name that is no text reads null");
    assert_eq!(l.iter().filter(|r| r["us"] == json!(true)).map(|r| r["rank"].clone()).collect::<Vec<_>>(), [json!(11)]);
}

#[test]
fn an_explorer_server_is_asked_only_when_there_is_one() {
    let (url, pages) = fake_pool();
    let w = wallet(&dir("explorer"), &url);
    let top = json!({"what": "top"});
    // no server is set: off, though the pool it knows would answer
    pages.lock().unwrap().insert("/api/explorer/top".into(), (200, json!({"ok": true, "height": "7", "top": []}).to_string()));
    assert_eq!(ok(w.call("explorer.read", &top))["off"], json!(true));
    assert_eq!(w.explorer_read(&url, &top), Ok(json!({"height": "7", "top": []})));
    for (what, list) in [("sends", "sends"), ("waiting", "sends"), ("top", "top"), ("days", "days")] {
        let mut reply = json!({"ok": true});
        reply[list] = json!([]);
        if what == "sends" {
            reply["next"] = Value::Null;
        }
        pages.lock().unwrap().insert(format!("/api/explorer/{what}"), (200, reply.to_string()));
        assert_eq!(w.explorer_read(&url, &json!({"what": what})), Err("the explorer server's answer does not read".into()), "{what}");
    }
    for success in [None, Some(json!(false)), Some(json!("true"))] {
        let mut reply = json!({"height": "7", "top": []});
        if let Some(value) = success {
            reply["ok"] = value;
        }
        pages.lock().unwrap().insert("/api/explorer/top".into(), (200, reply.to_string()));
        assert_eq!(w.explorer_read(&url, &top), Err("the explorer server's answer does not read".into()));
    }
    let addr = goose_wallet::addr::encode(&[1; 32]);
    let other = goose_wallet::addr::encode(&[2; 32]);
    let path = format!("/api/explorer/days?addr={addr}");
    let mut reply = json!({"ok": true, "height": "7", "days": []});
    pages.lock().unwrap().insert("/api/explorer/days".into(), (200, reply.to_string()));
    assert_eq!(w.explorer_read(&url, &json!({"what": "days"})), Ok(json!({"height": "7", "days": []})));
    for named in [None, Some(other)] {
        if let Some(named) = named {
            reply["addr"] = json!(named);
        }
        pages.lock().unwrap().insert(path.clone(), (200, reply.to_string()));
        assert_eq!(w.explorer_read(&url, &json!({"what": "days", "addr": addr})),
            Err("the explorer server's answer does not read".into()));
    }
    // a node without --explorer, one that is not ready, and one that is not there
    pages.lock().unwrap().remove("/api/explorer/top");
    assert_eq!(w.explorer_read(&url, &top), Ok(json!({"off": true})));
    pages.lock().unwrap().insert("/api/explorer/top".into(), (503, json!({"ok": false, "error": "not_ready"}).to_string()));
    assert_eq!(w.explorer_read(&url, &top), Err("the explorer server is still reading the chain".into()));
    let gone = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    assert!(w.explorer_read(&format!("http://127.0.0.1:{gone}"), &top).unwrap_err().contains("the explorer server did not answer"));
}
