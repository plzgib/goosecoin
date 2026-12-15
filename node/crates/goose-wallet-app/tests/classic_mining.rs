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
/// is saved, and while it is on the presets top out at every thread but one again.
#[test]
fn classic_mining_is_off_by_default_is_saved_and_gives_the_old_presets() {
    let dir = std::env::temp_dir().join(format!("goose-app-classic-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let b = mini(&dir);
    let s = b.call("settings.get", &json!({}));
    assert_eq!(s["classic_mining"], Value::Bool(false), "{s}");
    assert!(s["best_threads"].as_u64().unwrap() <= s["max_threads"].as_u64().unwrap(), "{s}");
    assert_eq!(b.call("settings.set", &json!({"classic_mining": "yes"}))["ok"], Value::Bool(false));
    let s = b.call("settings.set", &json!({"classic_mining": true}));
    assert_eq!(s["classic_mining"], Value::Bool(true), "{s}");
    assert_eq!(s["best_threads"], s["max_threads"], "1.0.0's presets: every thread but one");
    b.close();
    drop(b);
    let saved: Value = serde_json::from_str(&std::fs::read_to_string(dir.join("settings.json")).unwrap()).unwrap();
    assert_eq!(saved["classic_mining"], Value::Bool(true), "{saved}");
    let b = mini(&dir);
    assert_eq!(b.call("settings.get", &json!({}))["classic_mining"], Value::Bool(true), "kept after a restart");
    let s = b.call("settings.set", &json!({"classic_mining": false}));
    assert_eq!(s["classic_mining"], Value::Bool(false), "{s}");
    b.close();
    let _ = std::fs::remove_dir_all(&dir);
}
