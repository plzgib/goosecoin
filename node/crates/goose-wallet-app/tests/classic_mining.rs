//! Classic mining (issue 121). In a file of its own: the switch is one setting for the whole process
//! (goose_node::mine::rx), so tests that open other wallets beside it would flip it under each other.

use serde_json::{json, Value};

use goose_wallet_app::backend::{Backend, Config, Edition};

fn mini(dir: &std::path::Path) -> std::sync::Arc<Backend> {
    let b = Backend::open(Config {
        edition: Some(Edition::Mini),
        data: dir.to_path_buf(),
        net: "goosecoin-3-test".into(),
        test_params: vec![],
        genesis_time: None,
        peers: vec![],
        pool_url: Some("http://127.0.0.1:9".into()), // nothing answers there
        allow_private_peers: false,
    })
    .unwrap();
    // never the GPU mode of a real BOINC on this PC: the science look goes to a port nothing answers on
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    b.set_science_port(l.local_addr().unwrap().port());
    drop(l);
    b
}

/// Classic mining (mine as 1.0.0 did) is off by default, is the person's switch (a wrong value changes nothing),
/// and is saved.
#[test]
fn classic_mining_is_off_by_default_and_is_saved() {
    let dir = std::env::temp_dir().join(format!("goose-app-classic-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let b = mini(&dir);
    let s = b.call("settings.get", &json!({}));
    assert_eq!(s["classic_mining"], Value::Bool(false), "{s}");
    assert_eq!(b.call("settings.set", &json!({"classic_mining": "yes"}))["ok"], Value::Bool(false));
    let s = b.call("settings.set", &json!({"classic_mining": true}));
    assert_eq!(s["classic_mining"], Value::Bool(true), "{s}");
    b.close();
    drop(b);
    let saved: Value = serde_json::from_str(&std::fs::read_to_string(dir.join("settings.json")).unwrap()).unwrap();
    assert_eq!(saved["classic_mining"], Value::Bool(true), "{saved}");
    let b = mini(&dir);
    assert_eq!(b.call("settings.get", &json!({}))["classic_mining"], Value::Bool(true), "kept after a restart");
    let s = b.call("settings.set", &json!({"classic_mining": false}));
    assert_eq!(s["classic_mining"], Value::Bool(false), "{s}");
    let m = b.call("mining.status", &json!({}));
    assert_eq!(m["huge_pages"], "unknown", "{m}");
    assert!(m["huge_pages_advice"].as_str().unwrap_or("").contains("does not change"), "{m}");
    b.close();
    let _ = std::fs::remove_dir_all(&dir);
}
