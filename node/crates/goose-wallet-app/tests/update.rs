//! The wallet's update flow end to end against a small web server on this computer: the release log,
//! the day's wait, "Update now", the manifest and the program behind a redirect (as GitHub does), the
//! swap of the program file, and the refusals (a rewritten log, a changed download).

use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::{Arc, Mutex};

use goose_ffi::mldsa44;
use goose_update::{hex, sha256, signed_bytes, Hash, Key, CONTEXT};
use goose_wallet_app::update::{Sources, Updater};
use serde_json::{json, Value};

type Files = Arc<Mutex<HashMap<String, (u16, Vec<u8>, Option<String>)>>>;

/// A web server: path -> (status, body, Location).
fn serve() -> (String, Files) {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://127.0.0.1:{}", l.local_addr().unwrap().port());
    let files: Files = Arc::new(Mutex::new(HashMap::new()));
    let f = files.clone();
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
            let (st, body, loc) = f
                .lock()
                .unwrap()
                .get(&path)
                .cloned()
                .unwrap_or((404, b"no".to_vec(), None));
            let mut head = format!(
                "HTTP/1.1 {st} X\r\nContent-Length: {}\r\nConnection: close\r\n",
                body.len()
            );
            if let Some(l) = loc {
                head.push_str(&format!("Location: {l}\r\n"));
            }
            head.push_str("\r\n");
            let _ = s.write_all(head.as_bytes());
            let _ = s.write_all(&body);
        }
    });
    (base, files)
}

struct Signer(mldsa44::PublicKey, mldsa44::SecretKey);

impl Signer {
    fn new(tag: &[u8]) -> Signer {
        let (pk, sk) = mldsa44::keypair_from_seed(&sha256(tag));
        Signer(pk, sk)
    }
    fn key(&self) -> Key {
        self.0 .0
    }
    fn sign(&self, msg: &[u8]) -> Vec<u8> {
        mldsa44::sign(&self.1, msg, CONTEXT, &[0; 32]).0.to_vec()
    }
}

fn release_line(s: &Signer, n: usize, prev: &Hash, ver: &str, manifest: &[u8]) -> String {
    let e = json!({"kind": "release", "log": "goosecoin-wallet", "manifest_sha256": hex(&sha256(manifest)), "n": n,
        "prev": hex(prev), "sums_sha256": hex(&[2; 32]), "tag": format!("goosecoin-wallet-{ver}"), "time": 1_800_000_000u64, "version": ver});
    let body = serde_json::to_string(&e).unwrap();
    format!("{} {body}", hex(&s.sign(&signed_bytes(&body))))
}

fn manifest(base: &str, ver: &str, prog: &[u8]) -> Vec<u8> {
    let tag = format!("goosecoin-wallet-{ver}");
    serde_json::to_vec_pretty(&json!({"version": ver, "tag": tag, "chains": {}, "published": "x",
        "packages": {"goosecoin-wallet-test": {"file": "goosecoin-wallet-test", "size": prog.len(), "sha256": hex(&sha256(prog)),
        "url": format!("{base}/dl/{tag}/goosecoin-wallet-test")}}}))
    .unwrap()
}

fn wait_done(u: &Arc<Updater>) -> Value {
    for _ in 0..400 {
        let s = u.status();
        if !["checking", "installing", "not checked yet"].contains(&s["state"].as_str().unwrap()) {
            return s;
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    panic!("the update check did not finish: {}", u.status());
}

#[test]
fn the_update_flow() {
    let signer = Signer::new(b"app update test key");
    let (base, files) = serve();
    let dir = std::env::temp_dir().join(format!("goose-app-update-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let exe = dir.join("goosecoin-wallet");
    std::fs::write(&exe, b"program 1.0.0").unwrap();
    let src = Sources {
        log_url: format!("{base}/log"),
        releases_url: format!("{base}/dl/"),
        root_key: Box::new(signer.key()),
        recovery_key: None,
        log_name: "goosecoin-wallet".into(),
        manifest: "goosecoin-wallet-manifest.json".into(),
        package: Some("goosecoin-wallet-test".into()),
        checkpoint: None,
        auto_install_seconds: goose_update::DELAY_SECONDS,
        check_seconds: 600,
        local_test: true,
    };
    // the log has 1.0.1; the program sits behind a redirect, like GitHub's downloads
    let prog = b"program 1.0.1".to_vec();
    let man = manifest(&base, "1.0.1", &prog);
    let line = release_line(&signer, 0, &[0; 32], "1.0.1", &man);
    {
        let mut f = files.lock().unwrap();
        f.insert("/log".into(), (200, format!("{line}\n").into_bytes(), None));
        f.insert(
            "/dl/goosecoin-wallet-1.0.1/goosecoin-wallet-manifest.json".into(),
            (200, man.clone(), None),
        );
        f.insert(
            "/dl/goosecoin-wallet-1.0.1/goosecoin-wallet-manifest.json.sig".into(),
            (200, hex(&signer.sign(&man)).into_bytes(), None),
        );
        f.insert(
            "/dl/goosecoin-wallet-1.0.1/goosecoin-wallet-test".into(),
            (302, vec![], Some(format!("{base}/files/p101"))),
        );
        f.insert("/files/p101".into(), (200, prog.clone(), None));
    }

    // a build that does not update itself makes no request and says so; nor does a 0.0.0 build
    let off = Updater::new(dir.clone(), src.clone(), Some(exe.clone()), "1.0.0", false);
    assert_eq!(off.check_now()["state"], "off");
    assert!(off.install_now().is_err());
    let dev = Updater::new(dir.clone(), src.clone(), Some(exe.clone()), "0.0.0", true);
    assert_eq!(dev.check_now()["state"], "off");
    // the official sources never use plain http, even to this computer
    let mut strict = src.clone();
    strict.local_test = false;
    let e = Updater::new(dir.join("strict"), strict, Some(exe.clone()), "1.0.0", true)
        .run(false, 0)
        .unwrap_err();
    assert_eq!(e.0, "offline", "{e:?}");

    let u = Updater::new(dir.clone(), src.clone(), Some(exe.clone()), "1.0.0", true);
    // a second copy of the same program and data folder, started now (before the install below)
    let early = Updater::new(dir.clone(), src.clone(), Some(exe.clone()), "1.0.0", true);
    // first look: 1.0.1 waits a day
    u.check_now();
    let s = wait_done(&u);
    assert_eq!(s["state"], "waiting", "{s}");
    assert_eq!(s["latest"], "1.0.1");
    assert_eq!(s["update_now"], true);
    let ready = s["ready_at"].as_u64().unwrap();
    let saved: Value = serde_json::from_slice(&std::fs::read(dir.join("update.json")).unwrap()).unwrap();
    assert_eq!(
        ready,
        saved["first_seen"]["1.0.1"].as_u64().unwrap() + goose_update::DELAY_SECONDS
    );
    assert_eq!(
        std::fs::read(&exe).unwrap(),
        b"program 1.0.0",
        "nothing installed during the wait"
    );
    let words = format!(
        "by itself {} after",
        goose_update::wait_words(goose_update::DELAY_SECONDS)
    );
    assert!(s["note"].as_str().unwrap().contains(&words), "{s}");

    // a mainnet build (issue 193): the same release waits a day, says so, and nothing installs inside the day
    let mut day = src.clone();
    day.auto_install_seconds = 86_400;
    std::fs::create_dir_all(dir.join("day")).unwrap();
    let d = Updater::new(dir.join("day"), day, Some(exe.clone()), "1.0.0", true);
    d.check_now();
    let s = wait_done(&d);
    assert_eq!(s["state"], "waiting", "{s}");
    assert_eq!(s["update_now"], true, "Update now still works during the day");
    assert!(s["note"].as_str().unwrap().contains("by itself a day after"), "{s}");
    let seen: Value = serde_json::from_slice(&std::fs::read(dir.join("day").join("update.json")).unwrap()).unwrap();
    let day_ready = s["ready_at"].as_u64().unwrap();
    assert_eq!(day_ready, seen["first_seen"]["1.0.1"].as_u64().unwrap() + 86_400);
    d.run(false, day_ready - 1).unwrap();
    assert_eq!(d.status()["state"], "waiting");
    assert_eq!(
        std::fs::read(&exe).unwrap(),
        b"program 1.0.0",
        "nothing installed inside the day"
    );

    // a day later (the clock passed in), it installs by itself, checked, through the redirect
    u.run(false, ready).unwrap();
    assert_eq!(u.status()["state"], "installed");
    assert_eq!(std::fs::read(&exe).unwrap(), prog);
    // the same run looks again: still the old program running, nothing to say and nothing downloaded twice
    u.run(false, ready + 60).unwrap();
    assert_eq!(u.status()["state"], "installed");

    // the next start: the program that was put in place says it is still 1.0.0 (a release holding an older
    // program): the wallet says so and never installs 1.0.1 again
    std::thread::sleep(std::time::Duration::from_millis(5));
    let again = Updater::new(dir.clone(), src.clone(), Some(exe.clone()), "1.0.0", true);
    let e = again.run(false, ready + 120).unwrap_err();
    assert_eq!(e.0, "refused", "{e:?}");
    assert!(e.1.contains("will not install 1.0.1 again"), "{}", e.1);
    assert_eq!(std::fs::read(&exe).unwrap(), prog);
    // the copy started before the install says nothing of the kind
    let e = early.run(false, ready + 130);
    assert!(e.as_ref().is_ok_and(|_| early.status()["state"] != "refused"), "{e:?}");
    // a start of the real 1.0.1 is up to date and forgets the record
    let good = Updater::new(dir.clone(), src.clone(), Some(exe.clone()), "1.0.1", true);
    good.run(false, ready + 180).unwrap();
    assert_eq!(good.status()["state"], "up to date");
    let saved: Value = serde_json::from_slice(&std::fs::read(dir.join("update.json")).unwrap()).unwrap();
    assert!(saved.get("installed").is_none(), "{saved}");

    // a second wallet: the person clicks "Update now", but the download was changed: refused, nothing swapped
    std::fs::write(&exe, b"program 1.0.0").unwrap();
    let dir2 = dir.join("w2");
    std::fs::create_dir_all(&dir2).unwrap();
    files
        .lock()
        .unwrap()
        .insert("/files/p101".into(), (200, b"program 1.0.1 changed".to_vec(), None));
    let u2 = Updater::new(dir2.clone(), src.clone(), Some(exe.clone()), "1.0.0", true);
    u2.check_now();
    assert_eq!(wait_done(&u2)["state"], "waiting");
    u2.install_now().unwrap();
    let s = wait_done(&u2);
    assert!(["refused", "failed"].contains(&s["state"].as_str().unwrap()), "{s}");
    assert_eq!(std::fs::read(&exe).unwrap(), b"program 1.0.0");

    // the log is rewritten (its only line replaced by another validly signed line): updates stop
    let man2 = manifest(&base, "1.0.2", b"other");
    let other = release_line(&signer, 0, &[0; 32], "1.0.2", &man2);
    files
        .lock()
        .unwrap()
        .insert("/log".into(), (200, format!("{other}\n").into_bytes(), None));
    let e = u2.run(true, ready).unwrap_err();
    assert_eq!(e.0, "refused");
    assert!(e.1.contains("rewritten"), "{}", e.1);
    // a damaged memory of the log stops updates instead of starting fresh
    std::fs::write(dir2.join("update.json"), b"{broken").unwrap();
    let e = u2.run(false, ready).unwrap_err();
    assert_eq!(e.0, "refused");
    assert!(e.1.contains("update.json"), "{}", e.1);

    // a log signed by another key: refused
    let stranger = Signer::new(b"someone else");
    let fake = release_line(&stranger, 0, &[0; 32], "9.0.0", &man);
    files
        .lock()
        .unwrap()
        .insert("/log".into(), (200, format!("{fake}\n").into_bytes(), None));
    let dir3 = dir.join("w3");
    std::fs::create_dir_all(&dir3).unwrap();
    let u3 = Updater::new(dir3, src, Some(exe.clone()), "1.0.0", true);
    let e = u3.run(false, ready).unwrap_err();
    assert_eq!(e.0, "refused");
    assert!(e.1.contains("signature"), "{}", e.1);
    let _ = std::fs::remove_dir_all(&dir);
}

fn test_sources(base: &str, signer: &Signer) -> Sources {
    Sources {
        log_url: format!("{base}/log"),
        releases_url: format!("{base}/dl/"),
        root_key: Box::new(signer.key()),
        recovery_key: None,
        log_name: "goosecoin-wallet".into(),
        manifest: "goosecoin-wallet-manifest.json".into(),
        package: Some("goosecoin-wallet-test".into()),
        checkpoint: None,
        auto_install_seconds: goose_update::DELAY_SECONDS,
        check_seconds: 600,
        local_test: true,
    }
}

fn fresh_dir(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("goose-app-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// An update whose program will not start: after its tries the next start puts the old program back,
/// restarts into it, and never installs that version again.
#[test]
fn a_new_program_that_will_not_start_is_put_back() {
    let signer = Signer::new(b"app rollback test key");
    let dir = fresh_dir("rollback");
    let exe = dir.join("goosecoin-wallet");
    std::fs::write(&exe, b"program 1.0.1 (broken)").unwrap();
    std::fs::write(dir.join("goosecoin-wallet.prev"), b"program 1.0.0").unwrap();
    let mut l = goose_update::Launch::default();
    l.installed(goose_update::Version(1, 0, 1));
    std::fs::write(dir.join("launch.json"), l.to_bytes()).unwrap();
    let src = test_sources("http://127.0.0.1:1", &signer);
    // the first starts of 1.0.1 (it crashed, so none got to its healthy minute): the program stays
    for _ in 0..goose_update::MAX_START_TRIES {
        let u = Updater::new(dir.clone(), src.clone(), Some(exe.clone()), "1.0.1", true);
        assert!(!u.restart_wanted());
        assert_eq!(std::fs::read(&exe).unwrap(), b"program 1.0.1 (broken)");
    }
    let u = Updater::new(dir.clone(), src.clone(), Some(exe.clone()), "1.0.1", true);
    assert_eq!(std::fs::read(&exe).unwrap(), b"program 1.0.0");
    assert!(u.restart_wanted(), "the wallet restarts into the old program");
    assert!(u.status()["note"]
        .as_str()
        .unwrap()
        .contains("put the previous version back"));
    let l = goose_update::Launch::from_bytes(&std::fs::read(dir.join("launch.json")).unwrap());
    assert_eq!(l.refused, [goose_update::Version(1, 0, 1)]);
    // the old program starts: nothing to undo, and the version stays refused
    let u = Updater::new(dir.clone(), src, Some(exe.clone()), "1.0.0", true);
    assert!(!u.restart_wanted());
    assert_eq!(std::fs::read(&exe).unwrap(), b"program 1.0.0");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A program that did run well is never put back, however many starts follow.
#[test]
fn a_new_program_that_ran_well_stays() {
    let signer = Signer::new(b"app rollback test key 2");
    let dir = fresh_dir("stays");
    let exe = dir.join("goosecoin-wallet");
    std::fs::write(&exe, b"program 1.0.1").unwrap();
    std::fs::write(dir.join("goosecoin-wallet.prev"), b"program 1.0.0").unwrap();
    let mut l = goose_update::Launch::default();
    l.installed(goose_update::Version(1, 0, 1));
    std::fs::write(dir.join("launch.json"), l.to_bytes()).unwrap();
    let src = test_sources("http://127.0.0.1:1", &signer);
    let u = Updater::new(dir.clone(), src.clone(), Some(exe.clone()), "1.0.1", true);
    u.quit_ok(); // a quit of its own accord
    for _ in 0..10 {
        let u = Updater::new(dir.clone(), src.clone(), Some(exe.clone()), "1.0.1", true);
        assert!(!u.restart_wanted());
    }
    assert_eq!(std::fs::read(&exe).unwrap(), b"program 1.0.1");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A release withdrawn after it was put in place but before the restart: the old program goes back and the
/// wallet does not restart into the withdrawn one.
#[test]
fn a_release_withdrawn_before_the_restart_is_put_back() {
    let signer = Signer::new(b"app withdraw test key");
    let (base, files) = serve();
    let dir = fresh_dir("withdraw");
    let exe = dir.join("goosecoin-wallet");
    std::fs::write(&exe, b"program 1.0.0").unwrap();
    let src = test_sources(&base, &signer);
    let prog = b"program 1.0.1".to_vec();
    let man = manifest(&base, "1.0.1", &prog);
    let line = release_line(&signer, 0, &[0; 32], "1.0.1", &man);
    {
        let mut f = files.lock().unwrap();
        f.insert("/log".into(), (200, format!("{line}\n").into_bytes(), None));
        f.insert(
            "/dl/goosecoin-wallet-1.0.1/goosecoin-wallet-manifest.json".into(),
            (200, man.clone(), None),
        );
        f.insert(
            "/dl/goosecoin-wallet-1.0.1/goosecoin-wallet-manifest.json.sig".into(),
            (200, hex(&signer.sign(&man)).into_bytes(), None),
        );
        f.insert(
            "/dl/goosecoin-wallet-1.0.1/goosecoin-wallet-test".into(),
            (200, prog.clone(), None),
        );
    }
    let u = Updater::new(dir.clone(), src, Some(exe.clone()), "1.0.0", true);
    u.check_now();
    assert_eq!(wait_done(&u)["state"], "waiting");
    u.install_now().unwrap();
    assert_eq!(wait_done(&u)["state"], "installed");
    assert_eq!(std::fs::read(&exe).unwrap(), b"program 1.0.1");
    assert!(u.restart_wanted());
    // the log withdraws 1.0.1 (a validly signed line that follows the release)
    let w = json!({"kind": "withdraw", "log": "goosecoin-wallet", "n": 1, "prev": hex(&sha256(line.as_bytes())),
        "time": 1_800_000_100u64, "version": "1.0.1", "why": "test"});
    let body = serde_json::to_string(&w).unwrap();
    let wline = format!("{} {body}", hex(&signer.sign(&signed_bytes(&body))));
    files
        .lock()
        .unwrap()
        .insert("/log".into(), (200, format!("{line}\n{wline}\n").into_bytes(), None));
    let _ = u.run(false, 1_800_000_200);
    assert_eq!(std::fs::read(&exe).unwrap(), b"program 1.0.0");
    assert!(!u.restart_wanted(), "no restart into a withdrawn release");
    let l = goose_update::Launch::from_bytes(&std::fs::read(dir.join("launch.json")).unwrap());
    assert_eq!(l.refused, [goose_update::Version(1, 0, 1)]);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A look (`--check`) is no start of the program: any number of them never put the old program back.
#[test]
fn a_look_counts_no_starts() {
    let signer = Signer::new(b"app rollback test key 3");
    let dir = fresh_dir("look");
    let exe = dir.join("goosecoin-wallet");
    std::fs::write(&exe, b"program 1.0.1").unwrap();
    std::fs::write(dir.join("goosecoin-wallet.prev"), b"program 1.0.0").unwrap();
    let mut l = goose_update::Launch::default();
    l.installed(goose_update::Version(1, 0, 1));
    std::fs::write(dir.join("launch.json"), l.to_bytes()).unwrap();
    let src = test_sources("http://127.0.0.1:1", &signer);
    for _ in 0..10 {
        let u = Updater::with_launch(dir.clone(), src.clone(), Some(exe.clone()), "1.0.1", true, false);
        assert!(!u.restart_wanted());
    }
    assert_eq!(std::fs::read(&exe).unwrap(), b"program 1.0.1");
    assert_eq!(
        goose_update::Launch::from_bytes(&std::fs::read(dir.join("launch.json")).unwrap()).starts,
        0
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// A version refused after it would not start: the next start says so, and the first look that finds that
/// version again does not say "will not install" a second time.
#[test]
fn a_refused_version_is_said_once_after_the_first_look() {
    let signer = Signer::new(b"app said once test key");
    let (base, files) = serve();
    let dir = fresh_dir("said-once");
    let exe = dir.join("goosecoin-wallet");
    std::fs::write(&exe, b"program 1.0.0").unwrap();
    let mut l = goose_update::Launch::default();
    l.refuse(goose_update::Version(1, 0, 1));
    l.put_back = Some(goose_update::Version(1, 0, 1));
    std::fs::write(dir.join("launch.json"), l.to_bytes()).unwrap();
    let man = manifest(&base, "1.0.1", b"program 1.0.1");
    let line = release_line(&signer, 0, &[0; 32], "1.0.1", &man);
    files
        .lock()
        .unwrap()
        .insert("/log".into(), (200, format!("{line}\n").into_bytes(), None));
    let u = Updater::new(dir.clone(), test_sources(&base, &signer), Some(exe.clone()), "1.0.0", true);
    let first = u.status()["note"].as_str().unwrap().to_string();
    assert!(first.contains("did not start") && first.contains("will not install 1.0.1 again"), "{first}");
    u.check_now();
    let s = wait_done(&u);
    assert_eq!(s["state"], "refused", "{s}");
    let n = s["note"].as_str().unwrap();
    assert!(n.starts_with(&first), "{n}");
    assert_eq!(n.matches("will not install").count(), 1, "{n}");
    assert!(n.ends_with("The wallet waits for a newer version."), "{n}");
    // a later run (no put back left to tell) still says the whole reason on its own
    let later = Updater::new(dir.clone(), test_sources(&base, &signer), Some(exe.clone()), "1.0.0", true);
    later.check_now();
    let n = wait_done(&later)["note"].as_str().unwrap().to_string();
    assert!(n.contains("would not run well") && n.contains("will not install 1.0.1 again"), "{n}");
    let _ = std::fs::remove_dir_all(&dir);
}


#[test]
fn a_second_deferred_update_never_overwrites_prev_backup() {
    let signer = Signer::new(b"app second deferred test key");
    let (base, files) = serve();
    let dir = fresh_dir("second-deferred");
    let exe = dir.join("goosecoin-wallet");
    std::fs::write(&exe, b"program 1.0.0").unwrap();
    let mut src = test_sources(&base, &signer);
    src.auto_install_seconds = 0;

    let p101 = b"program 1.0.1".to_vec();
    let m101 = manifest(&base, "1.0.1", &p101);
    let e0 = json!({"kind": "release", "log": "goosecoin-wallet", "manifest_sha256": hex(&sha256(&m101)), "n": 0,
        "prev": hex(&[0; 32]), "sums_sha256": hex(&[2; 32]), "tag": "goosecoin-wallet-1.0.1", "time": 1_700_000_000u64, "version": "1.0.1"});
    let b0 = serde_json::to_string(&e0).unwrap();
    let l0 = format!("{} {b0}", hex(&signer.sign(&signed_bytes(&b0))));
    let h0 = sha256(l0.as_bytes());
    {
        let mut f = files.lock().unwrap();
        f.insert("/log".into(), (200, format!("{l0}\n").into_bytes(), None));
        f.insert("/dl/goosecoin-wallet-1.0.1/goosecoin-wallet-manifest.json".into(), (200, m101.clone(), None));
        f.insert("/dl/goosecoin-wallet-1.0.1/goosecoin-wallet-manifest.json.sig".into(), (200, hex(&signer.sign(&m101)).into_bytes(), None));
        f.insert("/dl/goosecoin-wallet-1.0.1/goosecoin-wallet-test".into(), (200, p101.clone(), None));
    }

    let u = Updater::new(dir.clone(), src, Some(exe.clone()), "1.0.0", true);
    u.run(false, 1_797_400_000).unwrap();
    assert_eq!(std::fs::read(&exe).unwrap(), b"program 1.0.1");
    assert_eq!(std::fs::read(dir.join("goosecoin-wallet.prev")).unwrap(), b"program 1.0.0");

    // 1.0.2 arrives before the wallet restarts: `.prev` MUST keep known-good 1.0.0, not untested 1.0.1!
    let p102 = b"program 1.0.2".to_vec();
    let m102 = manifest(&base, "1.0.2", &p102);
    let e1 = json!({"kind": "release", "log": "goosecoin-wallet", "manifest_sha256": hex(&sha256(&m102)), "n": 1,
        "prev": hex(&h0), "sums_sha256": hex(&[2; 32]), "tag": "goosecoin-wallet-1.0.2", "time": 1_700_000_001u64, "version": "1.0.2"});
    let b1 = serde_json::to_string(&e1).unwrap();
    let l1 = format!("{} {b1}", hex(&signer.sign(&signed_bytes(&b1))));
    {
        let mut f = files.lock().unwrap();
        f.insert("/log".into(), (200, format!("{l0}\n{l1}\n").into_bytes(), None));
        f.insert("/dl/goosecoin-wallet-1.0.2/goosecoin-wallet-manifest.json".into(), (200, m102.clone(), None));
        f.insert("/dl/goosecoin-wallet-1.0.2/goosecoin-wallet-manifest.json.sig".into(), (200, hex(&signer.sign(&m102)).into_bytes(), None));
        f.insert("/dl/goosecoin-wallet-1.0.2/goosecoin-wallet-test".into(), (200, p102.clone(), None));
    }

    u.run(false, 1_797_400_010).unwrap();
    let st = u.status();
    assert_eq!(st["state"], "installed");
    assert_eq!(st["latest"], "1.0.1", "must report pending installed 1.0.1, not un-installed 1.0.2");
    assert_eq!(st["update_now"], false, "must not offer Update now while another release awaits restart");
    assert!(st["note"].as_str().unwrap_or("").contains("1.0.2"), "{}", st["note"]);
    assert_eq!(std::fs::read(&exe).unwrap(), b"program 1.0.1", "second update must wait until after restart");
    assert_eq!(std::fs::read(dir.join("goosecoin-wallet.prev")).unwrap(), b"program 1.0.0", ".prev must stay known-good 1.0.0");
    assert!(u.put_back_after_failed_start());
    assert_eq!(std::fs::read(&exe).unwrap(), b"program 1.0.0");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn unwritable_launch_json_blocks_reinstall_loop() {
    let signer = Signer::new(b"app launch blocked test key");
    let (base, files) = serve();
    let dir = fresh_dir("launch-blocked");
    let exe = dir.join("goosecoin-wallet");
    std::fs::write(&exe, b"program 1.0.0").unwrap();
    let mut src = test_sources(&base, &signer);
    src.auto_install_seconds = 0;

    let p101 = b"program 1.0.1".to_vec();
    let m101 = manifest(&base, "1.0.1", &p101);
    let e0 = json!({"kind": "release", "log": "goosecoin-wallet", "manifest_sha256": hex(&sha256(&m101)), "n": 0,
        "prev": hex(&[0; 32]), "sums_sha256": hex(&[2; 32]), "tag": "goosecoin-wallet-1.0.1", "time": 1_700_000_000u64, "version": "1.0.1"});
    let b0 = serde_json::to_string(&e0).unwrap();
    let l0 = format!("{} {b0}", hex(&signer.sign(&signed_bytes(&b0))));
    {
        let mut f = files.lock().unwrap();
        f.insert("/log".into(), (200, format!("{l0}\n").into_bytes(), None));
        f.insert("/dl/goosecoin-wallet-1.0.1/goosecoin-wallet-manifest.json".into(), (200, m101.clone(), None));
        f.insert("/dl/goosecoin-wallet-1.0.1/goosecoin-wallet-manifest.json.sig".into(), (200, hex(&signer.sign(&m101)).into_bytes(), None));
        f.insert("/dl/goosecoin-wallet-1.0.1/goosecoin-wallet-test".into(), (200, p101.clone(), None));
    }

    // Replace launch.json with a directory so reading/saving launch.json fails.
    std::fs::create_dir(dir.join("launch.json")).unwrap();
    let u = Updater::new(dir.clone(), src, Some(exe.clone()), "1.0.0", true);
    let err = u.run(false, 1_797_400_000).unwrap_err();
    assert_eq!(err.0, "failed");
    assert_eq!(std::fs::read(&exe).unwrap(), b"program 1.0.0", "must refuse to install when launch.json cannot be read/saved");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn corrupt_launch_json_blocks_install_without_overwriting() {
    let signer = Signer::new(b"app corrupt launch test key");
    let (base, files) = serve();
    let dir = fresh_dir("launch-corrupt");
    let exe = dir.join("goosecoin-wallet");
    std::fs::write(&exe, b"program 1.0.0").unwrap();
    std::fs::write(dir.join("launch.json"), b"{corrupt json").unwrap();
    let mut src = test_sources(&base, &signer);
    src.auto_install_seconds = 0;

    let p101 = b"program 1.0.1".to_vec();
    let m101 = manifest(&base, "1.0.1", &p101);
    let e0 = json!({"kind": "release", "log": "goosecoin-wallet", "manifest_sha256": hex(&sha256(&m101)), "n": 0,
        "prev": hex(&[0; 32]), "sums_sha256": hex(&[2; 32]), "tag": "goosecoin-wallet-1.0.1", "time": 1_700_000_000u64, "version": "1.0.1"});
    let b0 = serde_json::to_string(&e0).unwrap();
    let l0 = format!("{} {b0}", hex(&signer.sign(&signed_bytes(&b0))));
    {
        let mut f = files.lock().unwrap();
        f.insert("/log".into(), (200, format!("{l0}\n").into_bytes(), None));
        f.insert("/dl/goosecoin-wallet-1.0.1/goosecoin-wallet-manifest.json".into(), (200, m101.clone(), None));
        f.insert("/dl/goosecoin-wallet-1.0.1/goosecoin-wallet-manifest.json.sig".into(), (200, hex(&signer.sign(&m101)).into_bytes(), None));
        f.insert("/dl/goosecoin-wallet-1.0.1/goosecoin-wallet-test".into(), (200, p101.clone(), None));
    }

    let u = Updater::new(dir.clone(), src, Some(exe.clone()), "1.0.0", true);
    let err = u.run(false, 1_797_400_000).unwrap_err();
    assert_eq!(err.0, "failed");
    assert_eq!(std::fs::read(&exe).unwrap(), b"program 1.0.0", "corrupt launch.json must block install");
    assert_eq!(std::fs::read(dir.join("launch.json")).unwrap(), b"{corrupt json", "corrupt launch.json must not be overwritten");
    let _ = std::fs::remove_dir_all(&dir);
}
