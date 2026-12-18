//! Regression test for `science.allow_move` lock enforcement.

use serde_json::{json, Value};

use goose_wallet_app::backend::{Backend, Config, Edition};

fn quiet(b: std::sync::Arc<Backend>) -> std::sync::Arc<Backend> {
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    b.set_science_port(l.local_addr().unwrap().port());
    drop(l);
    b
}

fn mini(dir: &std::path::Path) -> std::sync::Arc<Backend> {
    quiet(
        Backend::open(Config {
            edition: Some(Edition::Mini),
            data: dir.to_path_buf(),
            net: "goosecoin-3-test".into(),
            test_params: vec![],
            genesis_time: None,
            peers: vec![],
            pool_url: Some("http://127.0.0.1:9".into()),
            allow_private_peers: false,
        })
        .unwrap(),
    )
}

#[test]
fn science_allow_move_is_refused_while_wallet_is_locked() {
    let dir = std::env::temp_dir().join(format!("goose-app-allow-move-lock-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let b = mini(&dir);
    assert_eq!(
        b.call("wallet.create", &json!({"password": "test-password-123", "passphrase": null}))["ok"],
        Value::Bool(true)
    );
    b.close();
    drop(b);

    let b = mini(&dir);
    assert_eq!(b.call("app.info", &json!({}))["wallet"], "locked");
    let attacker = goose_wallet::keys::Keys::from_secret(&[0x44u8; 32]).address();
    let res = b.call("science.allow_move", &json!({"to": attacker}));
    assert_eq!(res["ok"], Value::Bool(false), "locked wallet must refuse science.allow_move: {res}");
    assert_eq!(
        b.call("science.status", &json!({}))["allow_move_to"],
        Value::Null,
        "allow_move_to must stay empty while locked"
    );

    assert_eq!(
        b.call("wallet.unlock", &json!({"password": "test-password-123"}))["ok"],
        Value::Bool(true)
    );
    let res = b.call("science.allow_move", &json!({"to": attacker}));
    assert_eq!(res["ok"], Value::Bool(true), "{res}");
    assert_eq!(res["allow_move_to"], attacker.as_str());
    b.close();
    let _ = std::fs::remove_dir_all(&dir);
}
