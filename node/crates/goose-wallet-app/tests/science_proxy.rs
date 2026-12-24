//! The wallet's proxy and the BOINC client it runs (a stand-in, `common`): the client is told of the proxy before its
//! first contact, names looked up by the proxy too, and is started again when the proxy changes. One test: the proxy
//! is one setting for the whole process.
#![cfg(unix)]

mod common;

use common::{Fake, Kind};
use goose_wallet_app::backend::{Backend, Config, Edition};
use goose_wallet_app::science::{tag, Watch};
use serde_json::{json, Value};
use std::time::{Duration, Instant};

/// A nudge (the wallet looks at BOINC again now) until `f` holds.
fn until(b: &Backend, what: &str, mut f: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(15);
    while !f() {
        assert!(Instant::now() < end, "timed out: {what}");
        b.call("science.set", &json!({"pause_on_battery": true}));
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn open(dir: &std::path::Path) -> std::sync::Arc<Backend> {
    let b = Backend::open(Config {
        edition: Some(Edition::Mini),
        data: dir.to_path_buf(),
        net: "goosecoin-3-test".into(),
        test_params: vec![],
        genesis_time: None,
        peers: vec![],
        pool_url: Some("http://127.0.0.1:9".into()),
        allow_private_peers: false,
    })
    .unwrap();
    b.set_science_port(31971);
    b
}

#[test]
fn the_wallets_own_science_client_uses_the_wallets_proxy() {
    // variables a person's PC may have: libcurl (in BOINC) lets them take hosts out of the proxy it was given
    std::env::set_var("NO_PROXY", "kesslerathome.org");
    std::env::set_var("no_proxy", "*");
    let dir = std::env::temp_dir().join(format!("goose-science-proxy-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let f = Fake::new("proxy", Kind::Good, 31971);
    let b = open(&dir);
    b.set_science_bundle(f.bundle.clone());
    let proxy = |p: &str| {
        let a = b.call("settings.set", &json!({"proxy": p}));
        assert_eq!(a["ok"], Value::Bool(true), "{a}");
    };
    let starts = || f.read("client.log").lines().count();
    let cc = || std::fs::read_to_string(f.bundle.data.join("cc_config.xml")).unwrap();
    let at_work = |n: usize| {
        until(&b, "the client is at work", || starts() == n && f.up() && f.read("state/cpu") == "according to prefs");
        assert_eq!(f.read("state/gpu"), "according to prefs", "science the person turned on stays on");
    };

    // science is off: a proxy change starts nothing
    proxy("socks5://127.0.0.1:19050");
    b.science_tick();
    assert_eq!(starts(), 0);

    // the client starts with the proxy in the file it reads before any contact, and asks it for names too
    b.call("science.set", &json!({"gpu": "on"}));
    at_work(1);
    let c = cc();
    let px = tag(&c, "proxy_info").unwrap_or_else(|| panic!("the client is not told of the proxy: {c}"));
    assert_eq!((tag(px, "socks_server_name"), tag(px, "socks_server_port")), (Some("127.0.0.1"), Some("19050")), "{c}");
    assert_eq!((tag(px, "socks5_remote_dns"), tag(px, "no_autodetect")), (Some("1"), Some("1")), "{c}");
    assert_eq!(f.read("noproxy").trim(), "[][]", "no host is taken out of the proxy");

    // the same proxy again: the client is left alone
    proxy(" socks5://127.0.0.1:19050 ");
    b.science_tick();
    assert_eq!((starts(), f.up(), f.calls("quit").len()), (1, true, 0));

    // another proxy: the client that uses the old one is asked to leave with the change, and a new one gets the new one
    proxy("http://127.0.0.1:18080");
    assert_eq!(f.calls("quit").len(), 1, "asked to leave at once: {}", f.read("cmd.log"));
    at_work(2);
    let c = cc();
    let px = tag(&c, "proxy_info").unwrap();
    assert_eq!((tag(px, "http_server_name"), tag(px, "http_server_port")), (Some("127.0.0.1"), Some("18080")), "{c}");
    assert!(!c.contains("socks"), "{c}");

    // no proxy: BOINC goes on with its old one until it starts again, so it is started again
    proxy("");
    at_work(3);
    assert!(!cc().contains("proxy_info"), "{}", cc());
    assert_eq!(f.read("noproxy").trim(), "[kesslerathome.org][*]", "without a proxy of the wallet's nothing of the PC's is touched");
    assert!(!b.call("science.status", &json!({}))["note"].as_str().unwrap().contains("proxy"));
    b.close();
    let _ = std::fs::remove_dir_all(&dir);

    // a change while a sign-in or sign-out uses the client: it is left alone until that is over
    let mut w = Watch::with_bundle(Some(f.bundle.clone()));
    w.port = Some(31971);
    w.hold_client();
    let end = Instant::now() + Duration::from_secs(15);
    while w.ensure_client().unwrap().is_none() {
        assert!(Instant::now() < end, "the client did not start");
        std::thread::sleep(Duration::from_millis(50));
    }
    let quits = f.calls("quit").len();
    goose_wallet_app::proxy::set("http://127.0.0.1:18081").unwrap();
    assert!(w.ensure_client().unwrap().is_some() && f.calls("quit").len() == quits, "{}", f.read("cmd.log"));
    w.release_client();
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs();
    w.step(&mut false, true, false, true, 0, now, true, Some(false), 80);
    assert_eq!(f.calls("quit").len(), quits + 1, "asked to leave once the job is over");
    w.stop(&mut false);
    goose_wallet_app::proxy::set("").unwrap();

    // a BOINC the person installed (driven through its own tool) keeps its own proxy: the Science screen says so
    use std::os::unix::fs::PermissionsExt;
    let tool = f.root.join("boinccmd");
    let gpu = "GPU status\n    not suspended\n    current mode: according to prefs\n    perm mode: according to prefs\n    perm becomes current in 0 sec\n";
    std::fs::write(&tool, format!("#!/bin/sh\necho \"$*\" >> '{}'\nprintf '{gpu}'\n", f.root.join("tool.log").display())).unwrap();
    std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o755)).unwrap();
    let b = open(&dir);
    b.set_science_boinccmd(tool);
    let note = |b: &Backend| b.call("science.set", &json!({"gpu": "on"}))["note"].as_str().unwrap().to_string();
    assert!(!note(&b).contains("proxy"), "{}", note(&b));
    assert_eq!(b.call("settings.set", &json!({"proxy": "socks5://127.0.0.1:19050"}))["ok"], Value::Bool(true));
    assert_eq!(note(&b), "Science runs in the BOINC you installed, and that does not use the proxy in Settings.");
    assert!(!f.read("tool.log").contains("proxy"), "the person's BOINC is not changed: {}", f.read("tool.log"));
    b.close();
    let _ = std::fs::remove_dir_all(&dir);
}
