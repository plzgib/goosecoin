//! The wallet's own node that cannot start or does not go on: the wallet opens and works all the same, says what is
//! wrong, and changes the node's folder only when the person asks for it.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use goose_wallet_app::backend::{Backend, Config, Edition};
use serde_json::{json, Value};

const DB: &str = "goosenode.sqlite3";
const POOL: &str = "http://127.0.0.1:9";

fn dir(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("goose-own-node-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    d
}

fn cfg(dir: &Path, edition: Option<Edition>, pool: Option<&str>) -> Config {
    Config {
        edition,
        data: dir.to_path_buf(),
        net: "goosecoin-3-test".into(),
        test_params: vec![],
        genesis_time: None,
        peers: vec!["http://127.0.0.1:9".into()],
        pool_url: pool.map(Into::into),
        allow_private_peers: true,
    }
}

/// A start as a double click makes it: no flags, what was saved decides.
fn open(dir: &Path) -> Arc<Backend> {
    let b = Backend::open(cfg(dir, None, None)).expect("the wallet opens");
    b.set_science_port(9); // never a real BOINC
    b
}

/// A wallet with its own node and a key without a password, closed again.
fn own_node_wallet(dir: &Path, pool: &str) {
    let b = Backend::open(cfg(dir, Some(Edition::Full), Some(pool))).unwrap();
    b.set_science_port(9);
    let made = b.call("wallet.create", &json!({"password": null, "passphrase": null}));
    assert_eq!(made["ok"], true, "{made}");
    b.stop_engines();
}

/// The node's database is no database any more.
fn damage(dir: &Path) {
    for f in ["-wal", "-shm"] {
        let _ = std::fs::remove_file(dir.join("node").join(format!("{DB}{f}")));
    }
    std::fs::write(dir.join("node").join(DB), garbage()).unwrap();
}

fn garbage() -> Vec<u8> {
    b"this is not a database ".repeat(400)
}

fn call(b: &Backend, name: &str, args: Value) -> Value {
    b.call(name, &args)
}

fn ok(b: &Backend, name: &str, args: Value) -> Value {
    let v = b.call(name, &args);
    assert_eq!(v["ok"], true, "{name}: {v}");
    v
}

fn done(b: &Backend, dir: &Path) {
    b.stop_engines();
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_damaged_node_folder_does_not_keep_the_wallet_from_opening() {
    let d = dir("damaged");
    own_node_wallet(&d, POOL);
    damage(&d);
    let b = open(&d);
    let i = ok(&b, "app.info", json!({}));
    assert_eq!((i["edition"].as_str(), i["wallet"].as_str()), (Some("full"), Some("locked")), "{i}");
    ok(&b, "wallet.unlock", json!({}));

    // it says what is wrong, and that a new folder would help
    let c = ok(&b, "chain.status", json!({}));
    assert!(c["trouble"]["text"].as_str().unwrap().contains("not a database"), "{c}");
    assert_eq!((c["trouble"]["renew"].as_bool(), c["synced"].as_bool()), (Some(true), Some(false)), "{c}");
    assert_eq!(ok(&b, "settings.get", json!({}))["node_trouble"], c["trouble"]);

    // nobody else is asked in its place: the pool would learn the address
    for (name, args) in [("wallet.balance", json!({})), ("chain.blocks", json!({}))] {
        let v = call(&b, name, args);
        assert!(v["error"].as_str().unwrap_or("").contains("your own node is not running"), "{name}: {v}");
    }
    // mining waits for the node, and can be stopped
    let m = ok(&b, "mining.set", json!({"on": true, "threads": 1}));
    assert_eq!((m["on"].as_bool(), m["state"].as_str()), (Some(true), Some("waiting for the chain")), "{m}");
    assert_eq!(ok(&b, "mining.set", json!({"on": false}))["state"], "stopped");
    b.tick();

    // the folder and the person's choice are as they were
    assert_eq!(std::fs::read(d.join("node").join(DB)).unwrap(), garbage());
    assert_eq!(ok(&b, "settings.get", json!({}))["own_node"], true);

    // the way out that was there before: light mode
    let s = ok(&b, "settings.set", json!({"own_node": false}));
    assert_eq!((s["own_node"].as_bool(), &s["node_trouble"]), (Some(false), &Value::Null), "{s}");
    assert_eq!(ok(&b, "app.info", json!({}))["edition"], "mini");
    assert_eq!(std::fs::read(d.join("node").join(DB)).unwrap(), garbage(), "light mode leaves the folder alone");
    done(&b, &d);
}

#[test]
fn a_new_node_folder_is_made_on_the_persons_word_and_the_old_one_is_kept() {
    let d = dir("renew");
    own_node_wallet(&d, "");
    damage(&d);
    let b = open(&d);
    ok(&b, "wallet.unlock", json!({}));
    ok(&b, "mining.set", json!({"on": true, "threads": 1}));
    let r = ok(&b, "node.renew", json!({}));
    let kept = PathBuf::from(r["kept"].as_str().unwrap());
    assert_eq!(kept.parent(), Some(d.as_path()));
    assert_eq!(std::fs::read(kept.join(DB)).unwrap(), garbage());
    let c = ok(&b, "chain.status", json!({}));
    assert_eq!((c["trouble"].clone(), c["height"].as_u64()), (Value::Null, Some(0)), "{c}");
    ok(&b, "wallet.balance", json!({}));
    assert_eq!(ok(&b, "mining.status", json!({}))["on"], true, "mining goes on with the new node");

    // a node that works is never put aside
    let v = call(&b, "node.renew", json!({}));
    assert_eq!(v["ok"], false, "{v}");
    assert_eq!(std::fs::read_dir(&d).unwrap().filter(|e| e.as_ref().unwrap().path().is_dir()).count(), 2);

    // damaged again: the folder kept before is not written over
    b.stop_engines();
    drop(b);
    damage(&d);
    let b = open(&d);
    let again = PathBuf::from(ok(&b, "node.renew", json!({}))["kept"].as_str().unwrap());
    assert_ne!(again, kept);
    assert!(kept.join(DB).exists() && again.join(DB).exists());
    done(&b, &d);
}

#[test]
fn a_node_folder_in_use_is_never_offered_for_a_new_one() {
    let d = dir("held");
    own_node_wallet(&d, POOL);
    let held = std::fs::OpenOptions::new().read(true).append(true).open(d.join("node").join("node.lock")).unwrap();
    held.try_lock().unwrap();
    let b = open(&d);
    let c = ok(&b, "chain.status", json!({}));
    assert!(c["trouble"]["text"].as_str().unwrap().contains("another wallet or node"), "{c}");
    assert_eq!(c["trouble"]["renew"], false, "{c}");
    assert_eq!(call(&b, "node.renew", json!({}))["ok"], false);
    assert!(d.join("node").join(DB).exists(), "the folder stays where it is");
    // free again: the same switch starts it
    drop(held);
    ok(&b, "settings.set", json!({"own_node": true}));
    assert_eq!(ok(&b, "chain.status", json!({}))["trouble"], Value::Null);
    done(&b, &d);
}

#[test]
fn a_switch_to_a_damaged_node_stays_in_light_mode_and_offers_a_new_folder() {
    let d = dir("switch");
    own_node_wallet(&d, POOL);
    damage(&d);
    let b = Backend::open(cfg(&d, Some(Edition::Mini), None)).unwrap();
    b.set_science_port(9);
    let v = call(&b, "settings.set", json!({"own_node": true}));
    assert!(v["error"].as_str().unwrap_or("").contains("not a database"), "{v}");
    let s = ok(&b, "settings.get", json!({}));
    assert_eq!((s["own_node"].as_bool(), s["node_trouble"]["renew"].as_bool()), (Some(false), Some(true)), "{s}");
    ok(&b, "node.renew", json!({}));
    let s = ok(&b, "settings.get", json!({}));
    assert_eq!((s["own_node"].as_bool(), &s["node_trouble"]), (Some(true), &Value::Null), "{s}");
    done(&b, &d);
}

/// From here on settings.json reads, but no new one can take its place, until the guard goes.
#[cfg(windows)]
fn no_new_settings(d: &Path) -> std::fs::File {
    use std::os::windows::fs::OpenOptionsExt;
    std::fs::OpenOptions::new().read(true).share_mode(1).open(d.join("settings.json")).unwrap() // others may only read
}

#[cfg(unix)]
struct Shut(PathBuf);

#[cfg(unix)]
impl Drop for Shut {
    fn drop(&mut self) {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&self.0, std::fs::Permissions::from_mode(0o700));
    }
}

#[cfg(unix)]
fn no_new_settings(d: &Path) -> Shut {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(d, std::fs::Permissions::from_mode(0o500)).unwrap();
    assert!(std::fs::write(d.join("probe"), "").is_err(), "run as root this test shows nothing");
    Shut(d.to_path_buf())
}

/// A full disk, say: what was chosen counts for this run, and the wallet opens.
#[test]
fn settings_that_cannot_be_saved_do_not_keep_the_wallet_from_opening() {
    let d = dir("no-save");
    own_node_wallet(&d, POOL);
    let held = no_new_settings(&d);
    let b = Backend::open(cfg(&d, Some(Edition::Mini), Some(POOL))).expect("the wallet opens");
    b.set_science_port(9);
    ok(&b, "wallet.unlock", json!({}));
    let note = ok(&b, "wallet.activity", json!({}))["notice"].clone();
    assert!(note.as_str().unwrap_or("").contains("could not save its settings"), "{note}");
    drop(held);
    done(&b, &d);
}

/// A wallet that opens by itself keeps a mark first, so that a crash soon after is noticed. When the mark cannot be saved
/// it opens and does not mine: mining that crashes the wallet would do so again at every start.
#[test]
fn a_wallet_that_cannot_save_its_mark_opens_by_itself_but_does_not_mine() {
    let d = dir("no-mark");
    own_node_wallet(&d, POOL);
    let light = || {
        let b = Backend::open(cfg(&d, Some(Edition::Mini), Some(POOL))).expect("the wallet opens");
        b.set_science_port(9);
        b
    };
    let seen = |b: &Backend| (ok(b, "app.info", json!({}))["wallet"].clone(), ok(b, "mining.status", json!({}))["on"].clone());
    let b = light();
    ok(&b, "settings.set", json!({"open_alone": true}));
    b.stop_engines(); // no quit: a crash
    drop(b);
    let held = no_new_settings(&d);
    let b = light();
    assert_eq!(seen(&b), (json!("open"), json!(false)), "nothing would tell the next start of a crash");
    b.stop_engines();
    drop((b, held));
    let b = light();
    assert_eq!(seen(&b), (json!("open"), json!(true)), "the settings can be saved again");
    done(&b, &d);
}

/// `--check` is there to find out: it fails with the reason.
#[test]
fn a_look_with_check_still_reports_a_node_that_cannot_start() {
    let d = dir("look");
    own_node_wallet(&d, POOL);
    damage(&d);
    let e = Backend::open_to_look(cfg(&d, None, None)).err().expect("--check fails");
    assert!(e.contains("not a database"), "{e}");
    assert_eq!(std::fs::read(d.join("node").join(DB)).unwrap(), garbage());
    let _ = std::fs::remove_dir_all(&d);
}
