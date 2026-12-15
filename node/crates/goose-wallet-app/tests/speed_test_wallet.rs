//! The speed test in the wallet (issue 139). In a file of its own: its result and pipelining are settings for
//! the whole process (goose_node::mine::rx), so tests that open other wallets beside it would see them.

use serde_json::{json, Value};

use goose_node::mine::rx;
use goose_wallet_app::backend::{Backend, Config, Edition};
use goose_wallet_app::tune;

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
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    b.set_science_port(l.local_addr().unwrap().port());
    drop(l);
    b
}

fn this_cpu() -> String {
    let c = rx::profile(1).cpu;
    tune::fingerprint(c.brand.as_deref(), c.threads, c.l3_bytes)
}

fn refused(v: &Value, words: &str) {
    assert_eq!(v["ok"], Value::Bool(false), "{v}");
    assert!(v.to_string().contains(words), "{v}");
}

/// No result at first; the test is refused in words while mining is off, in Classic mining, and for a
/// wrong `do`; a result stored for another CPU is not used; this CPU's result sets the presets' count and
/// pipelining, "use" moves the dial to it, and Classic mining turns both off again.
#[test]
fn the_speed_test_result_is_used_for_this_cpu_only_and_classic_wins() {
    let dir = std::env::temp_dir().join(format!("goose-app-tune-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let other = json!({"cpu": "1|another CPU|64|32", "threads": 1, "pipelining": false, "hs": 9, "pages": null, "at": 1, "tested_to": 64});
    std::fs::write(
        dir.join("settings.json"),
        json!({"threads": 1, "tuned": other}).to_string(),
    )
    .unwrap();
    let b = mini(&dir);
    let s = b.call("settings.get", &json!({}));
    assert_eq!(s["tune"]["state"], "idle", "{s}");
    assert_eq!(
        s["tune"]["result"],
        Value::Null,
        "another CPU's result is not shown: {s}"
    );
    assert!(rx::pipelining(), "another CPU's result does not turn pipelining off");
    refused(&b.call("mining.tune", &json!({"do": "start"})), "Start mining first");
    refused(&b.call("mining.tune", &json!({"do": "use"})), "no speed test result");
    refused(&b.call("mining.tune", &json!({"do": "go"})), "start or use");
    b.close();
    drop(b);

    // this CPU's result: 1 thread, pipelining off (a made-up result, to see it used)
    let max = 2;
    let mine = json!({"cpu": this_cpu(), "threads": 1, "pipelining": false, "hs": 321, "pages": "huge pages", "at": 1, "tested_to": max});
    std::fs::write(
        dir.join("settings.json"),
        json!({"threads": 1, "tuned": mine, "tune_tries": 1}).to_string(),
    )
    .unwrap();
    let b = mini(&dir);
    let s = b.call("settings.get", &json!({}));
    assert_eq!(s["tune"]["result"]["hs"], 321, "{s}");
    assert_eq!(s["best_threads"], 1, "the presets use the result: {s}");
    assert!(!rx::pipelining());
    let s = b.call("mining.tune", &json!({"do": "use"}));
    assert_eq!(s["threads"], 1, "{s}");
    let s = b.call("settings.set", &json!({"classic_mining": true}));
    assert_eq!(s["best_threads"], s["max_threads"], "Classic mining wins: {s}");
    assert!(!rx::pipelining(), "Classic mining never pipelines");
    refused(&b.call("mining.tune", &json!({"do": "start"})), "Classic mining is on");
    refused(&b.call("mining.tune", &json!({"do": "use"})), "Classic mining is on");
    assert_eq!(s["tune"]["result"], Value::Null, "Classic mining uses no result: {s}");
    let s = b.call("settings.set", &json!({"classic_mining": false}));
    assert_eq!(s["best_threads"], 1, "{s}");
    b.close();
    drop(b);
    let saved: Value = serde_json::from_str(&std::fs::read_to_string(dir.join("settings.json")).unwrap()).unwrap();
    assert_eq!(saved["tuned"]["hs"], 321, "{saved}");
    assert_eq!(saved["tune_tries"], 1, "{saved}");
    rx::set_pipelining(true);
    let _ = std::fs::remove_dir_all(&dir);
}
