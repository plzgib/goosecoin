//! The key file (`wallet.key`) goes missing while the wallet runs: a clean-up program, a sync folder, an antivirus or
//! the person took it away. The wallet still holds the key, so it must never make or take in another wallet in its
//! place, it must still show the words, and it must be able to write the file again.

use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use goose_wallet_app::backend::{Backend, Config, Edition};

const PW: &str = "long password 1";
const PW2: &str = "long password 2";

/// A wallet with no node: its pool hangs up on every call, and its science look goes to a port nothing answers on.
fn mini(dir: &Path) -> Arc<Backend> {
    let pool = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let pool_url = format!("http://127.0.0.1:{}", pool.local_addr().unwrap().port());
    std::thread::spawn(move || pool.incoming().for_each(drop));
    let b = Backend::open(Config {
        edition: Some(Edition::Mini),
        data: dir.to_path_buf(),
        net: "goosecoin-3-test".into(),
        test_params: vec![],
        genesis_time: None,
        peers: vec![],
        pool_url: Some(pool_url),
        allow_private_peers: false,
    })
    .unwrap();
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    b.set_science_port(l.local_addr().unwrap().port());
    b
}

fn tmp(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("goose-key-gone-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    d
}

/// An open wallet whose key file was just taken away, what `wallet.create` answered, and the file's text.
fn gone(tag: &str, password: Option<&str>) -> (PathBuf, Arc<Backend>, Value, String) {
    let dir = tmp(tag);
    let b = mini(&dir);
    let made = b.call("wallet.create", &json!({"password": password}));
    assert_eq!(made["ok"], true, "{made}");
    assert_ne!(info(&b)["key_file_gone"], true);
    let text = std::fs::read_to_string(dir.join("wallet.key")).unwrap();
    std::fs::remove_file(dir.join("wallet.key")).unwrap();
    (dir, b, made, text)
}

fn info(b: &Backend) -> Value {
    b.call("app.info", &json!({}))
}

fn err(r: &Value) -> String {
    assert_eq!(r["ok"], false, "{r}");
    r["error"].as_str().unwrap().to_string()
}

/// The address the open wallet signs with: which key it holds.
fn signs_as(b: &Backend) -> Value {
    b.call("message.sign", &json!({"text": "x"}))["address"].clone()
}

fn end(b: Arc<Backend>, dir: &Path) {
    b.close();
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn no_other_wallet_takes_the_place_of_the_open_one() {
    // a copy of another wallet's key file, and its words
    let other_dir = tmp("other");
    let o = mini(&other_dir);
    let other = o.call("wallet.create", &json!({"password": PW2}));
    let copy = std::fs::read_to_string(other_dir.join("wallet.key")).unwrap();
    end(o, &other_dir);

    let (dir, b, made, _) = gone("other-wallet", Some(PW));
    for locked in [false, true] {
        if locked {
            b.call("wallet.lock", &json!({}));
        }
        let i = info(&b);
        assert_eq!(i["wallet"], if locked { "locked" } else { "open" }, "never \"none\": {i}");
        assert_eq!((&i["address"], &i["protected"], &i["key_file_gone"]), (&made["address"], &json!(true), &json!(true)));
        for r in [
            b.call("wallet.create", &json!({"password": PW2})),
            b.call("wallet.restore", &json!({"words": other["words"], "password": PW2})),
            b.call("wallet.import", &json!({"text": copy, "password": PW2})),
        ] {
            assert!(err(&r).contains("key file is gone"), "{r}");
        }
        assert!(!dir.join("wallet.key").exists());
    }
    assert_eq!(b.call("wallet.unlock", &json!({"password": PW}))["address"], made["address"]);
    assert_eq!(signs_as(&b), made["address"]);
    end(b, &dir);
}

#[test]
fn the_words_a_copy_and_a_new_password_need_no_file() {
    let (dir, b, made, text) = gone("words", Some(PW));
    let docs = dir.join("docs");
    std::fs::create_dir_all(&docs).unwrap();
    b.set_copy_dirs(vec![docs]);
    // the password is asked for as ever: taking the file away shows nobody the words
    assert!(err(&b.call("wallet.words", &json!({}))).contains("password"));
    assert!(err(&b.call("wallet.words", &json!({"password": PW2}))).contains("wrong password"));
    assert_eq!(b.call("wallet.words", &json!({"password": PW}))["words"], made["words"]);
    let c = b.call("wallet.backup", &json!({}));
    assert_eq!(std::fs::read_to_string(c["path"].as_str().unwrap()).unwrap(), text, "{c}");
    // a new password needs the current one, and writes the file again
    assert!(err(&b.call("wallet.password", &json!({"password": PW2, "new_password": PW2}))).contains("wrong password"));
    assert!(!dir.join("wallet.key").exists());
    assert_eq!(b.call("wallet.password", &json!({"password": PW, "new_password": PW2}))["protected"], true);
    assert_eq!(info(&b)["key_file_gone"], false);
    b.close();
    let b = mini(&dir);
    assert_eq!(b.call("wallet.unlock", &json!({"password": PW2}))["address"], made["address"]);
    end(b, &dir);
}

#[test]
fn a_file_put_there_by_someone_else_does_not_open_the_words() {
    // neither another wallet's file nor one that only claims to be this wallet's, without a password
    let (dir, b, made, text) = gone("swapped", Some(PW));
    let mut claims: Value = serde_json::from_str(&text).unwrap();
    claims["protected"] = json!(false);
    claims["secret"] = json!("00".repeat(32));
    let other = goose_wallet::keys::Keys::from_secret(&[9u8; 32]);
    let other = goose_wallet::keyfile::seal(&other, "goosecoin-3-test", None).unwrap();
    for file in [claims.to_string(), other, "not a key file".into()] {
        std::fs::write(dir.join("wallet.key"), &file).unwrap();
        assert!(err(&b.call("wallet.words", &json!({}))).contains("password"));
        assert_eq!(info(&b)["address"], made["address"], "the open wallet's own address");
        assert_eq!(b.call("wallet.words", &json!({"password": PW}))["words"], made["words"]);
        // and it is not written over
        assert!(err(&b.call("wallet.put_back", &json!({}))).contains("another file"));
        assert_eq!(std::fs::read_to_string(dir.join("wallet.key")).unwrap(), file);
    }
    end(b, &dir);
}

#[test]
fn the_key_file_is_written_again_as_it_was() {
    for (tag, pw) in [("back", Some(PW)), ("back-open", None)] {
        let (dir, b, made, text) = gone(tag, pw);
        assert_eq!(b.call("wallet.words", &json!({"password": pw}))["words"], made["words"]);
        // the whole folder can be gone, and the wallet can be locked
        b.call("wallet.lock", &json!({}));
        let _ = std::fs::remove_dir_all(&dir);
        let r = b.call("wallet.put_back", &json!({}));
        assert_eq!(r["ok"], true, "{r}");
        assert_eq!(std::fs::read_to_string(dir.join("wallet.key")).unwrap(), text);
        assert_eq!(info(&b)["key_file_gone"], false);
        // asked twice: it is there already
        assert_eq!(b.call("wallet.put_back", &json!({}))["ok"], true);
        b.close();
        let b = mini(&dir);
        assert_eq!(b.call("wallet.unlock", &json!({"password": pw}))["address"], made["address"]);
        end(b, &dir);
    }
    // with no wallet there is nothing to write
    let dir = tmp("back-none");
    let b = mini(&dir);
    assert_eq!(b.call("wallet.put_back", &json!({}))["code"], "no_wallet");
    end(b, &dir);
}

#[test]
fn the_wallets_own_words_bring_the_file_back_with_a_new_password() {
    // a forgotten password and a file that is gone: the 24 words of this same wallet, open or locked
    for (tag, locked) in [("own-open", false), ("own-locked", true)] {
        let (dir, b, made, _) = gone(tag, Some(PW));
        let cmd = if locked { "wallet.recover" } else { "wallet.restore" };
        if locked {
            b.call("wallet.lock", &json!({}));
        }
        let r = b.call(cmd, &json!({"words": made["words"], "password": PW2}));
        assert_eq!(r["address"], made["address"], "{r}");
        assert_eq!(info(&b)["key_file_gone"], false);
        b.call("wallet.lock", &json!({}));
        assert!(err(&b.call("wallet.unlock", &json!({"password": PW}))).contains("wrong password"));
        assert_eq!(b.call("wallet.unlock", &json!({"password": PW2}))["address"], made["address"]);
        end(b, &dir);
    }
}

#[test]
fn locking_never_drops_the_last_copy_of_the_key() {
    // the Lock button
    let (dir, b, made, _) = gone("lock", Some(PW));
    b.call("wallet.lock", &json!({}));
    assert_eq!(info(&b)["wallet"], "locked");
    assert_eq!(b.call("wallet.balance", &json!({}))["code"], "locked");
    assert!(err(&b.call("wallet.unlock", &json!({"password": PW2}))).contains("wrong password"));
    assert_eq!(b.call("wallet.unlock", &json!({"password": PW}))["address"], made["address"]);
    // the idle lock: with a password it locks as ever, and the password opens the wallet again
    b.call("settings.set", &json!({"idle_lock": true}));
    b.set_idle_for(3600);
    b.tick();
    assert_eq!(info(&b)["wallet"], "locked");
    assert_eq!(b.call("wallet.unlock", &json!({"password": PW}))["address"], made["address"]);
    end(b, &dir);
    // a wallet without a password has nothing to lock with: it stays open, file or no file
    let (dir, b, made, _) = gone("idle", None);
    b.call("settings.set", &json!({"idle_lock": true}));
    b.set_idle_for(3600);
    b.tick();
    assert_eq!(info(&b)["wallet"], "open");
    assert_eq!(signs_as(&b), made["address"]);
    end(b, &dir);
}

#[test]
fn the_screens_hear_that_the_file_went_and_came_back() {
    let (dir, b, _, _) = gone("event", Some(PW));
    let heard = |b: &Backend| -> Vec<Value> {
        b.tick();
        b.take_events().into_iter().filter(|(n, _)| n == "key_file").map(|(_, v)| v["gone"].clone()).collect()
    };
    assert_eq!(heard(&b), [json!(true)]);
    assert!(heard(&b).is_empty(), "said once");
    assert!(b.key_at_risk(), "the window asks before it quits");
    b.call("wallet.lock", &json!({}));
    b.call("wallet.put_back", &json!({}));
    assert_eq!(heard(&b), [json!(false)], "also while the wallet is locked");
    assert!(!b.key_at_risk());
    end(b, &dir);
}

/// The file is there, but it is not this wallet's key file any more: emptied, full of zeros, cut, with its key changed
/// under the same head, another wallet's, or a folder of that name. This run then holds the last copy of the key, as
/// when the file is gone.
#[test]
fn a_damaged_or_swapped_file_counts_as_lost_too() {
    let other = goose_wallet::keys::Keys::from_secret(&[9u8; 32]);
    let other = goose_wallet::keyfile::seal(&other, "goosecoin-3-test", None).unwrap();
    let mut wrong = vec![];
    for pw in [None, Some(PW)] {
        for locked in [false, true] {
            let dir = tmp(&format!("lost-{}-{locked}", pw.is_some()));
            let b = mini(&dir);
            let made = b.call("wallet.create", &json!({"password": pw}));
            assert_eq!(made["ok"], true, "{made}");
            if locked {
                b.call("wallet.lock", &json!({}));
            }
            let file = dir.join("wallet.key");
            let text = std::fs::read_to_string(&file).unwrap();
            // an update may restart a wallet that is whole, but never lock an open one that has a password
            let whole = locked || pw.is_none();
            assert_eq!(b.restart_safe(), whole);
            b.tick();
            b.take_events();
            let mut head: Value = serde_json::from_str(&text).unwrap();
            head[if pw.is_some() { "sealed" } else { "secret" }] = json!("00");
            let ways = [
                ("empty", Some(String::new())),
                ("zeros", Some("\0".repeat(400))),
                ("cut", Some(text[..text.len() / 2].into())),
                ("same head", Some(head.to_string())),
                ("other wallet", Some(other.clone())),
                ("folder", None),
            ];
            for (way, bytes) in ways {
                std::fs::remove_file(&file).unwrap();
                match &bytes {
                    Some(t) => std::fs::write(&file, t).unwrap(),
                    None => std::fs::create_dir(&file).unwrap(),
                }
                let mut bad = |what: &str| wrong.push(format!("password {}, locked {locked}, {way}: {what}", pw.is_some()));
                if b.restart_safe() {
                    bad("restarts into an update");
                }
                let i = info(&b);
                if i["key_file_wrong"] != true || i["key_file_gone"] != false {
                    bad("app.info does not say it");
                }
                if (&i["wallet"], &i["address"]) != (&json!(if locked { "locked" } else { "open" }), &made["address"]) {
                    bad("another wallet, or none");
                }
                b.tick();
                let heard: Vec<_> = b.take_events().into_iter().filter(|(n, _)| n == "key_file").map(|(_, v)| v).collect();
                if heard != [json!({"gone": false, "wrong": true})] {
                    bad("the screens do not hear it");
                }
                // (checking a password is slow on purpose: once is enough)
                if !locked && (pw.is_none() || way == "same head") && b.call("wallet.words", &json!({"password": pw}))["words"] != made["words"] {
                    bad("no words");
                }
                // it is never written over: the answer names the folder, and once the file is moved away it works
                if !err(&b.call("wallet.put_back", &json!({}))).contains(&*dir.to_string_lossy()) {
                    bad("the answer does not name the folder");
                }
                match &bytes {
                    Some(t) => {
                        assert_eq!(&std::fs::read_to_string(&file).unwrap(), t);
                        std::fs::remove_file(&file).unwrap();
                    }
                    None => std::fs::remove_dir(&file).unwrap(),
                }
                assert_eq!(b.call("wallet.put_back", &json!({}))["ok"], true);
                assert_eq!(std::fs::read_to_string(&file).unwrap(), text);
                b.tick();
                b.take_events();
                assert_eq!((info(&b)["key_file_wrong"] == true, b.restart_safe()), (false, whole), "{way}");
            }
            // other line ends are the same key file
            std::fs::write(&file, text.replace('\n', "\r\n")).unwrap();
            assert_eq!((info(&b)["key_file_wrong"] == true, b.restart_safe()), (false, whole));
            end(b, &dir);
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// A `wallet.key` that was damaged before the wallet started is no wallet to open, and it is not "no wallet" either:
/// the wallet says what is there and where, offers no setup, and leaves the file as it is.
#[test]
fn a_file_damaged_before_the_start_is_not_taken_for_no_wallet() {
    for (way, bytes) in [("empty", Some("")), ("cut", Some("{\"file\": \"goose")), ("folder", None)] {
        let dir = tmp(&format!("before-{way}"));
        let file = dir.join("wallet.key");
        std::fs::create_dir_all(&dir).unwrap();
        match bytes {
            Some(t) => std::fs::write(&file, t).unwrap(),
            None => std::fs::create_dir(&file).unwrap(),
        }
        let b = mini(&dir);
        let said = err(&info(&b));
        assert!(said.contains("is damaged") && said.contains(&*dir.to_string_lossy()), "{way}: {said}");
        // every language pack has its words, with the folder as `{*}`
        let key = format!("    \"{}\": \"", said.replace(&*dir.to_string_lossy(), "{*}"));
        for f in std::fs::read_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/ui/lang")).unwrap() {
            let f = f.unwrap().path();
            let pack = !matches!(f.file_name().and_then(|n| n.to_str()), Some("i18n.js" | "index.js"));
            assert!(!pack || std::fs::read_to_string(&f).unwrap().contains(&key), "{}: no words for it", f.display());
        }
        err(&b.call("wallet.create", &json!({"password": null})));
        assert_eq!(bytes.map(String::from), std::fs::read_to_string(&file).ok(), "{way}");
        // moved away, there is no wallet: setup is offered as ever
        let _ = std::fs::remove_file(&file).or_else(|_| std::fs::remove_dir(&file));
        assert_eq!(info(&b)["wallet"], "none", "{way}");
        end(b, &dir);
    }
}

/// A key file that cannot be read (here a folder stands in its place) is not "no wallet": the unlock screen stays. One
/// that another program holds for a moment is read a moment later.
#[test]
fn a_file_that_cannot_be_read_does_not_lead_to_the_set_up() {
    let dir = tmp("unreadable");
    let b = mini(&dir);
    let made = b.call("wallet.create", &json!({"password": PW}));
    b.close();
    let b = mini(&dir);
    let (file, away) = (dir.join("wallet.key"), dir.join("away.key"));
    std::fs::rename(&file, &away).unwrap();
    std::fs::create_dir(&file).unwrap();
    let r = b.call("wallet.unlock", &json!({"password": PW}));
    assert!(r["code"].is_null() && err(&r).starts_with("cannot read the key file: "), "{r}");
    assert!(err(&info(&b)).contains("cannot be read"));
    let back = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(300));
        std::fs::remove_dir(&file).and_then(|_| std::fs::rename(&away, &file)).unwrap();
    });
    // (between the two steps there is no file for a moment: asked again then)
    let r = loop {
        let r = b.call("wallet.unlock", &json!({"password": PW}));
        if r["code"] != "no_wallet" {
            break r;
        }
    };
    assert_eq!(r["address"], made["address"], "{r}");
    back.join().unwrap();
    end(b, &dir);
}

/// While the wallet restarts into an update no send begins (`Backend::restart_hold`).
#[test]
fn no_send_begins_while_the_wallet_restarts() {
    let dir = tmp("restart-hold");
    let b = mini(&dir);
    assert_eq!(b.call("wallet.create", &json!({"password": null}))["ok"], true);
    let hold = b.restart_hold().expect("nothing is in the way of a restart");
    let (b2, done) = (b.clone(), std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)));
    let d = done.clone();
    let send = std::thread::spawn(move || {
        b2.call("wallet.send", &json!({}));
        d.store(true, std::sync::atomic::Ordering::SeqCst);
    });
    std::thread::sleep(std::time::Duration::from_millis(500));
    assert!(!done.load(std::sync::atomic::Ordering::SeqCst), "the send waits");
    drop(hold);
    send.join().unwrap();
    assert!(b.restart_safe());
    end(b, &dir);
}

/// The screens (UI-CONTRACT.md): the notice, its two ways out, and the question before a quit.
#[test]
fn the_screens_say_it_and_offer_both_ways_out() {
    const APP: &str = include_str!("../ui/app.js");
    assert!(APP.contains("Your key file is gone from this PC."));
    assert!(APP.contains("call('wallet.put_back')"));
    assert!(APP.contains(r#"data-act="words">See my 24 words"#));
    assert!(APP.contains("Quit without the key file"));
    assert!(APP.contains("The key file on this PC is not the one this wallet opened."));
}
