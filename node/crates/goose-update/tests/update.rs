//! The update rules, against a log written by node/tools/release_log.py with TEST keys (tests/vectors,
//! rewritten by `python3 -I node/tools/test_release_log.py --write-vectors <dir>`), so the Python signer
//! and the Rust check agree byte for byte; then every way a log or a download can be wrong.

use goose_ffi::mldsa44;
use goose_update::*;
use serde_json::{json, Value};

const DIR: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/vectors");
const PKG: &str = "goosecoin-wallet-linux-x86_64";

fn file(n: &str) -> Vec<u8> {
    std::fs::read(format!("{DIR}/{n}")).unwrap()
}

fn keys() -> (Key, Key) {
    let v: Value = serde_json::from_slice(&file("keys.json")).unwrap();
    (
        unhex(v["root"].as_str().unwrap()).unwrap(),
        unhex(v["second"].as_str().unwrap()).unwrap(),
    )
}

fn good() -> Log {
    Log::parse(&file("good.log"), &keys().0, None, "goosecoin-wallet").unwrap()
}

fn v(s: &str) -> Version {
    Version::parse(s).unwrap()
}

/// A test signer, for logs this test writes itself: an ML-DSA-44 key from a fixed seed, signing with zero
/// hedging randomness (the same signature every run).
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
    fn line(&self, e: &Value) -> String {
        let body = serde_json::to_string(e).unwrap();
        format!("{} {body}", hex(&self.sign(&signed_bytes(&body))))
    }
}

/// A log of releases, every line signed by `s`, `edit` applied to each entry before signing.
fn log_of(s: &Signer, versions: &[&str], edit: impl Fn(usize, &mut Value)) -> String {
    let mut out = String::new();
    let mut prev = [0u8; 32];
    for (i, ver) in versions.iter().enumerate() {
        let mut e = json!({"log": "goosecoin-wallet", "n": i, "prev": hex(&prev), "time": 1_800_000_000u64 + i as u64,
            "kind": "release", "version": ver, "tag": format!("goosecoin-wallet-{ver}"),
            "manifest_sha256": hex(&[1; 32]), "sums_sha256": hex(&[2; 32])});
        edit(i, &mut e);
        let line = s.line(&e);
        prev = sha256(line.as_bytes());
        out.push_str(&line);
        out.push('\n');
    }
    out
}

#[test]
fn the_python_log_checks_out() {
    let (root, second) = keys();
    let log = good();
    assert_eq!(log.entries.len(), 5);
    assert_eq!(*log.key, second, "the key entry moved the log to the second key");
    assert_eq!(*log.entries[4].key, second);
    assert_eq!(*log.entries[0].key, root);
    assert_eq!(log.withdrawn(v("1.0.1")), Some("found a bug during the wait"));
    // the newest above 1.0.0 is 1.0.2 (1.0.1 was withdrawn); nothing above 1.0.2
    assert!(
        matches!(&log.newest_above(v("1.0.0")).unwrap().kind, Kind::Release { version, .. } if *version == v("1.0.2"))
    );
    assert!(log.newest_above(v("1.0.2")).is_none());
    // the same log is refused by any other root key, and under another log's name
    assert!(Log::parse(&file("good.log"), &second, None, "goosecoin-wallet").is_err());
    assert!(Log::parse(&file("good.log"), &root, None, "goosecoin-miner")
        .unwrap_err()
        .contains("another log"));
}

#[test]
fn every_change_to_the_log_is_refused() {
    let (root, _) = keys();
    let text = String::from_utf8(file("good.log")).unwrap();
    let lines: Vec<&str> = text.lines().collect();
    let join = |ls: Vec<&str>| ls.join("\n") + "\n";
    let bad = |t: String, why: &str| {
        let e = Log::parse(t.as_bytes(), &root, None, "goosecoin-wallet").unwrap_err();
        assert!(e.contains(why), "{e}");
    };
    bad(join(vec![lines[0], lines[2], lines[3], lines[4]]), "numbered");
    bad(join(vec![lines[1], lines[0]]), "numbered");
    let flipped = lines[1].replacen("\"1.0.1\"", "\"1.0.9\"", 1);
    bad(join(vec![lines[0], &flipped]), "signature");
    bad(text.trim_end().to_string(), "new line");
    bad(text.replace('\n', "\r\n"), "");
    bad(join(vec![lines[0], lines[0]]), "numbered");
    // the old key cannot sign after the key moved: line 5 with line 1's signature
    let swapped = format!("{}{}", &lines[0][..128], &lines[4][128..]);
    bad(
        join(vec![lines[0], lines[1], lines[2], lines[3], &swapped]),
        "signature",
    );
    // too big
    assert!(Log::parse(&vec![b'a'; MAX_LOG_BYTES + 1], &root, None, "goosecoin-wallet").is_err());
    // an empty log is a log with no releases
    assert!(Log::parse(b"", &root, None, "goosecoin-wallet")
        .unwrap()
        .entries
        .is_empty());
}

#[test]
fn entries_are_strict() {
    let s = Signer::new(b"strict");
    let k = s.key();
    let parse = |t: String| Log::parse(t.as_bytes(), &k, None, "goosecoin-wallet");
    assert!(parse(log_of(&s, &["1.0.0", "1.0.1"], |_, _| {})).is_ok());
    // versions only go up
    assert!(parse(log_of(&s, &["1.0.1", "1.0.1"], |_, _| {}))
        .unwrap_err()
        .contains("not above"));
    assert!(parse(log_of(&s, &["1.0.1", "1.0.0"], |_, _| {}))
        .unwrap_err()
        .contains("not above"));
    // an unknown field, upper-case hex, a bad version, a strange tag, a wrong prev
    assert!(parse(log_of(&s, &["1.0.0"], |_, e| e["extra"] = json!(1)))
        .unwrap_err()
        .contains("unknown field"));
    assert!(parse(log_of(&s, &["1.0.0"], |_, e| e["sums_sha256"] = json!("AB".repeat(32)))).is_err());
    assert!(parse(log_of(&s, &["1.0"], |_, _| {})).is_err());
    assert!(parse(log_of(&s, &["1.0.0"], |_, e| e["tag"] = json!("a/b"))).is_err());
    assert!(parse(log_of(&s, &["1.0.0"], |_, e| e["prev"] = json!(hex(&[9; 32]))))
        .unwrap_err()
        .contains("prev"));
    assert!(parse(log_of(&s, &["1.0.0"], |_, e| e["n"] = json!(1.0))).is_err());
    // a kind this wallet does not know is checked and kept, not acted on
    let l = parse(log_of(&s, &["1.0.0", "1.0.1"], |i, e| {
        if i == 1 {
            *e = json!({"log": "goosecoin-wallet", "n": 1, "prev": e["prev"], "time": 1, "kind": "note", "text": "hi"});
        }
    }))
    .unwrap();
    assert_eq!(l.entries[1].kind, Kind::Other("note".into()));
}

fn first_lines(k: usize) -> Log {
    let text = String::from_utf8(file("good.log")).unwrap();
    let t: String = text.lines().take(k).map(|l| format!("{l}\n")).collect();
    Log::parse(t.as_bytes(), &keys().0, None, "goosecoin-wallet").unwrap()
}

#[test]
fn the_wait_is_one_day_from_when_this_wallet_first_saw_it() {
    let log = first_lines(2); // 1.0.0 and 1.0.1, both by the first key
    let mut seen = Seen::default();
    let t0 = 2_000_000_000u64;
    seen.record(&log, t0);
    // backdating the entry's own time changes nothing: the clock is this wallet's
    match decide(&log, &seen, v("1.0.0"), t0 + 10, false) {
        Decision::Waiting {
            release,
            ready_at,
            hand_ok,
        } => {
            assert!(hand_ok);
            assert_eq!(release.version, v("1.0.1"));
            assert_eq!(ready_at, t0 + DELAY_SECONDS);
        }
        d => panic!("{d:?}"),
    }
    // the person clicks "Update now": no wait, the same release
    assert!(matches!(
        decide(&log, &seen, v("1.0.0"), t0 + 10, true),
        Decision::Install { by_hand: true, .. }
    ));
    // a day later it installs by itself
    assert!(matches!(
        decide(&log, &seen, v("1.0.0"), t0 + DELAY_SECONDS, false),
        Decision::Install { by_hand: false, .. }
    ));
    // a later look never moves the first sighting
    let mut later = seen.clone();
    later.record(&log, t0 + 5000);
    assert_eq!(later.first_seen, seen.first_seen);
    // up to date, and never an older version
    assert_eq!(decide(&log, &seen, v("1.0.1"), t0, true), Decision::UpToDate);
    assert_eq!(decide(&log, &seen, v("9.0.0"), t0, true), Decision::UpToDate);
    // the record survives a round trip through update.json
    assert_eq!(Seen::from_json(&seen.to_json()), seen);
    assert_eq!(Seen::from_bytes(seen.to_json().to_string().as_bytes()).unwrap(), seen);
}

#[test]
fn a_clock_behind_the_log_counts_from_the_line_s_time() {
    // a computer whose clock says 1970 (a dead clock battery) must not start the wait in the past
    let log = first_lines(2);
    let mut seen = Seen::default();
    seen.record(&log, 5);
    let line_time = log.entries[1].time;
    assert_eq!(seen.first_seen["1.0.1"], line_time);
    match decide(&log, &seen, v("1.0.0"), line_time + DELAY_SECONDS / 2, false) {
        Decision::Waiting { ready_at, .. } => assert_eq!(ready_at, line_time + DELAY_SECONDS),
        d => panic!("{d:?}"),
    }
}

#[test]
fn a_key_move_waits_a_week_even_by_hand() {
    let log = good(); // 1.0.2 is signed by the second key, after the key line
    let mut seen = Seen::default();
    let t0 = 2_000_000_000u64;
    seen.record(&log, t0);
    match decide(&log, &seen, v("1.0.0"), t0 + 2 * DELAY_SECONDS, true) {
        Decision::Waiting {
            release,
            ready_at,
            hand_ok,
        } => {
            assert!(!hand_ok, "no Update now while the move is less than a week old");
            assert_eq!(release.version, v("1.0.2"));
            assert_eq!(ready_at, t0 + KEY_DELAY_SECONDS);
        }
        d => panic!("{d:?}"),
    }
    assert!(matches!(
        decide(&log, &seen, v("1.0.0"), t0 + KEY_DELAY_SECONDS, false),
        Decision::Install { .. }
    ));
}

#[test]
fn with_a_recovery_key_only_it_can_move_the_release_key() {
    let (root, second) = keys();
    // the vectors' key line is signed by the release key: refused once a recovery key exists
    let rec = Signer::new(b"recovery");
    let e = Log::parse(&file("good.log"), &root, Some(&rec.key()), "goosecoin-wallet").unwrap_err();
    assert!(e.contains("recovery key"), "{e}");
    // a key line signed by the recovery key is taken; the lines after it use the new key
    let rel = Signer::new(b"release");
    let new = Signer::new(b"new release key");
    let l0 = rel.line(
        &json!({"log": "goosecoin-wallet", "n": 0, "prev": hex(&[0; 32]), "time": 1, "kind": "release",
        "version": "1.0.0", "tag": "t1", "manifest_sha256": hex(&[1; 32]), "sums_sha256": hex(&[2; 32])}),
    );
    let l1 = rec.line(
        &json!({"log": "goosecoin-wallet", "n": 1, "prev": hex(&sha256(l0.as_bytes())), "time": 2,
        "kind": "key", "new_key": hex(&new.key()), "why": "moved to a hardware key"}),
    );
    let l2 = new.line(
        &json!({"log": "goosecoin-wallet", "n": 2, "prev": hex(&sha256(l1.as_bytes())), "time": 3,
        "kind": "withdraw", "version": "1.0.0", "why": "test"}),
    );
    let text = format!("{l0}\n{l1}\n{l2}\n");
    let log = Log::parse(text.as_bytes(), &rel.key(), Some(&rec.key()), "goosecoin-wallet").unwrap();
    assert_eq!(*log.key, new.key());
    // the same move signed by the release key itself is refused
    let bad = rel.line(
        &json!({"log": "goosecoin-wallet", "n": 1, "prev": hex(&sha256(l0.as_bytes())), "time": 2,
        "kind": "key", "new_key": hex(&second), "why": "a thief"}),
    );
    let text = format!("{l0}\n{bad}\n");
    assert!(Log::parse(text.as_bytes(), &rel.key(), Some(&rec.key()), "goosecoin-wallet").is_err());
}

#[test]
fn a_damaged_memory_stops_updates() {
    assert!(Seen::from_bytes(b"not json").is_err());
    assert!(Seen::from_bytes(br#"{"log_len": 3, "log_head": "zz"}"#).is_err());
    assert!(Seen::from_bytes(&vec![b' '; (1 << 20) + 1]).is_err());
    assert_eq!(Seen::from_bytes(b"{}").unwrap(), Seen::default());
}

#[test]
fn a_withdrawn_release_is_never_installed() {
    let text = String::from_utf8(file("good.log")).unwrap();
    let first3: String = text.lines().take(3).map(|l| format!("{l}\n")).collect();
    let log = Log::parse(first3.as_bytes(), &keys().0, None, "goosecoin-wallet").unwrap();
    let mut seen = Seen::default();
    seen.record(&log, 0);
    // 1.0.1 is withdrawn: from 1.0.0 there is nothing to install, even by hand
    assert_eq!(
        decide(&log, &seen, v("1.0.0"), DELAY_SECONDS * 9, true),
        Decision::UpToDate
    );
}

#[test]
fn a_rewritten_log_stops_updates() {
    let s = Signer::new(b"rewrite");
    let k = s.key();
    let a = Log::parse(
        log_of(&s, &["1.0.0", "1.0.1"], |_, _| {}).as_bytes(),
        &k,
        None,
        "goosecoin-wallet",
    )
    .unwrap();
    let mut seen = Seen::default();
    seen.check_extends(&a).unwrap();
    seen.record(&a, 100);
    // more lines at the end: fine
    let b = Log::parse(
        log_of(&s, &["1.0.0", "1.0.1", "1.0.2"], |_, _| {}).as_bytes(),
        &k,
        None,
        "goosecoin-wallet",
    )
    .unwrap();
    seen.check_extends(&b).unwrap();
    // shorter: refused
    let c = Log::parse(
        log_of(&s, &["1.0.0"], |_, _| {}).as_bytes(),
        &k,
        None,
        "goosecoin-wallet",
    )
    .unwrap();
    assert!(seen.check_extends(&c).unwrap_err().contains("shorter"));
    // same length, a line changed (even validly signed by the key): refused
    let d = Log::parse(
        log_of(&s, &["1.0.0", "1.0.1"], |i, e| {
            if i == 1 {
                e["manifest_sha256"] = json!(hex(&[7; 32]))
            }
        })
        .as_bytes(),
        &k,
        None,
        "goosecoin-wallet",
    )
    .unwrap();
    assert!(seen.check_extends(&d).unwrap_err().contains("changed"));
}

#[test]
fn the_manifest_and_the_download_must_be_the_signed_ones() {
    let log = good();
    let mut seen = Seen::default();
    seen.record(&log, 0);
    let Decision::Install { release, .. } = decide(&log, &seen, v("1.0.0"), 2_000_000_000, true) else {
        panic!()
    };
    let man = file("manifest.json");
    let sig = file("manifest.json.sig");
    // the signed fixture names the test network's release page, whatever this build's own is
    let url = "https://github.com/4gary/goose3/releases/download/";
    let p = check_manifest(&man, &sig, &release, PKG, url).unwrap();
    assert_eq!(p.url, format!("{url}goosecoin-wallet-1.0.2/{PKG}"));
    let prog = file(PKG);
    check_package(&prog, &p).unwrap();
    // one byte off, one byte short
    let mut bad = prog.clone();
    bad[0] ^= 1;
    assert!(check_package(&bad, &p).is_err());
    assert!(check_package(&prog[1..], &p).is_err());
    // a manifest that is not the logged one, even if signed
    let mut m2 = man.clone();
    m2.push(b' ');
    assert!(check_manifest(&m2, &sig, &release, PKG, url)
        .unwrap_err()
        .contains("release log"));
    // the logged manifest with a bad signature, or signed by the old key
    let mut s2 = sig.clone();
    s2[0] = if s2[0] == b'0' { b'1' } else { b'0' };
    assert!(check_manifest(&man, &s2, &release, PKG, url)
        .unwrap_err()
        .contains("not signed"));
    let mut r_old = release.clone();
    *r_old.key = keys().0;
    assert!(check_manifest(&man, &sig, &r_old, PKG, url).is_err());
    // another platform, another release page
    assert!(check_manifest(&man, &sig, &release, "goosecoin-wallet-plan9", url)
        .unwrap_err()
        .contains("no "));
    assert!(check_manifest(&man, &sig, &release, PKG, "https://evil.example/")
        .unwrap_err()
        .contains("release page"));
}

#[test]
fn install_swaps_the_program_whole() {
    let dir = std::env::temp_dir().join(format!("goose-update-test-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let exe = dir.join("goosecoin-wallet");
    std::fs::write(&exe, b"old program").unwrap();
    install(&exe, b"new program").unwrap();
    assert_eq!(std::fs::read(&exe).unwrap(), b"new program");
    // nothing but the program it replaced, kept beside it as the way back
    let left: Vec<String> = beside(&exe)
        .into_iter()
        .filter(|n| n != "goosecoin-wallet.prev")
        .collect();
    assert!(left.is_empty(), "{left:?}");
    assert_eq!(
        std::fs::read(exe.with_file_name("goosecoin-wallet.prev")).unwrap(),
        b"old program"
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert!(std::fs::metadata(&exe).unwrap().permissions().mode() & 0o100 != 0);
    }
    // the next start keeps the way back; put_back uses it, once
    clean_old(&exe);
    assert_eq!(beside(&exe), ["goosecoin-wallet.prev"]);
    put_back(&exe).unwrap();
    assert_eq!(std::fs::read(&exe).unwrap(), b"old program");
    clean_old(&exe);
    assert!(beside(&exe).is_empty(), "{:?}", beside(&exe));
    assert!(put_back(&exe).is_err());
    let _ = std::fs::remove_dir_all(&dir);
}

/// An antivirus can remove the fresh program before it ever starts: the way back must not need it. Before the fix
/// this failed on Windows with "cannot move the new program aside", and no program was left to open.
#[test]
fn the_old_program_comes_back_when_the_new_one_is_gone() {
    let dir = scratch("gone");
    let exe = dir.join("goosecoin-wallet");
    std::fs::write(&exe, b"old program").unwrap();
    install(&exe, b"new program").unwrap();
    std::fs::remove_file(&exe).unwrap();
    put_back(&exe).unwrap();
    assert_eq!(std::fs::read(&exe).unwrap(), b"old program");
    assert!(beside(&exe).is_empty(), "{:?}", beside(&exe));
    let _ = std::fs::remove_dir_all(&dir);
}

/// A second update before the restart: the program that ran stays the way back, not the first update, which never
/// did. With no `.prev` there it is a plain install.
#[test]
fn a_second_update_keeps_the_program_that_ran() {
    let dir = scratch("again");
    let exe = dir.join("goosecoin-wallet");
    let prev = dir.join("goosecoin-wallet.prev");
    std::fs::write(&exe, b"1.0.0").unwrap();
    install_with(&exe, b"1.0.1", true, || Ok(())).unwrap();
    assert_eq!(std::fs::read(&prev).unwrap(), b"1.0.0");
    install_with(&exe, b"1.0.2", true, || Ok(())).unwrap();
    assert_eq!(std::fs::read(&exe).unwrap(), b"1.0.2");
    assert_eq!(std::fs::read(&prev).unwrap(), b"1.0.0");
    assert_eq!(beside(&exe), ["goosecoin-wallet.prev"]);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert!(std::fs::metadata(&exe).unwrap().permissions().mode() & 0o100 != 0);
    }
    put_back(&exe).unwrap();
    assert_eq!(std::fs::read(&exe).unwrap(), b"1.0.0");
    let _ = std::fs::remove_dir_all(&dir);
}

/// `before_swap` runs when the new program is whole on disk and nothing has moved yet, so what the wallet saves there
/// is wrong only for the moment of a rename. Its error stops the update and leaves nothing behind.
#[test]
fn before_swap_runs_between_the_write_and_the_swap() {
    let dir = scratch("before-swap");
    let exe = dir.join("goosecoin-wallet");
    let prev = dir.join("goosecoin-wallet.prev");
    for again in [false, true] {
        std::fs::write(&exe, b"1.0.1").unwrap();
        std::fs::write(&prev, b"1.0.0").unwrap();
        let in_place = || {
            assert_eq!(std::fs::read(&exe).unwrap(), b"1.0.1");
            assert_eq!(std::fs::read(&prev).unwrap(), b"1.0.0");
        };
        let mut ran = false;
        let e = install_with(&exe, b"1.0.2", again, || {
            ran = true;
            in_place();
            let new = beside(&exe).into_iter().find(|n| n.contains(".new-")).unwrap();
            assert_eq!(std::fs::read(dir.join(new)).unwrap(), b"1.0.2");
            Err("not saved".into())
        });
        assert!(ran);
        assert_eq!(e.unwrap_err(), "not saved");
        in_place();
        assert_eq!(beside(&exe), ["goosecoin-wallet.prev"]);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// #215 on real Windows: the first update put the running program aside as `.prev`, the wallet did not restart
/// (an open password wallet waits), and the next update came. Windows will not remove a running program; here a
/// handle without delete sharing holds `.prev` the same way. Before the fix this failed with "cannot move the
/// running program aside" (os error 5).
#[cfg(windows)]
#[test]
fn a_second_update_before_the_restart_installs_on_windows() {
    use std::os::windows::fs::OpenOptionsExt;
    let dir = std::env::temp_dir().join(format!("goose-update-215-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let exe = dir.join("goosecoin-wallet.exe");
    let prev = exe.with_file_name("goosecoin-wallet.exe.prev");
    std::fs::write(&exe, b"1.0.0").unwrap();
    install(&exe, b"1.0.1").unwrap();
    assert_eq!(std::fs::read(&prev).unwrap(), b"1.0.0");
    {
        const FILE_SHARE_READ: u32 = 1;
        let _running = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ)
            .open(&prev)
            .unwrap();
        assert!(
            std::fs::remove_file(&prev).is_err(),
            "the stand-in must hold .prev as a running program does"
        );
        install(&exe, b"1.0.2").unwrap();
        assert_eq!(std::fs::read(&exe).unwrap(), b"1.0.2");
    }
    assert_eq!(
        std::fs::read(&prev).unwrap(),
        b"1.0.0",
        "the program that ran stays the way back"
    );
    assert_eq!(beside(&exe), ["goosecoin-wallet.exe.prev"]);
    // undoing it brings back the program that actually ran, not the one that never did
    put_back(&exe).unwrap();
    assert_eq!(std::fs::read(&exe).unwrap(), b"1.0.0");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_new_program_that_never_runs_well_is_put_back_after_its_tries() {
    let v = |p| Version(1, 0, p);
    let mut l = Launch::default();
    l.installed(v(1));
    // the old program's own starts, and a newer version's, never count
    assert!(!l.start(v(0)) && !l.start(v(2)));
    for _ in 0..MAX_START_TRIES {
        assert!(!l.start(v(1)));
    }
    assert!(l.start(v(1)), "the next start puts the old program back");
    l.refuse(v(1));
    assert!(l.refused.contains(&v(1)) && !l.start(v(1)));
    // a minute of good running ends the count for good
    let mut l = Launch::default();
    l.installed(v(1));
    assert!(!l.start(v(1)) && l.mark_healthy(v(1)) && !l.mark_healthy(v(1)));
    for _ in 0..10 {
        assert!(!l.start(v(1)));
    }
    // the file round-trips, and nonsense in it is a fresh start, never a refusal
    let mut l = Launch::default();
    l.installed(v(3));
    l.refuse(v(2));
    assert_eq!(Launch::from_bytes(&l.to_bytes()), l);
    assert_eq!(Launch::from_bytes(b"{nonsense"), Launch::default());
}

#[test]
fn a_new_program_that_will_not_start_at_the_restart_is_tried_again_before_it_is_refused() {
    let v = |p| Version(1, 0, p);
    let mut l = Launch::default();
    l.installed(v(1));
    // one failed start (an antivirus holding the file, say): the old program goes back, 1.0.1 is not refused
    assert!(!l.failed_start(v(1)));
    assert!(l.refused.is_empty() && l.version == Some(v(1)) && l.failed == 1 && l.put_back == Some(v(1)));
    // put in place again at a later look: it keeps its failed count, so this cannot repeat for ever
    l.installed(v(1));
    assert_eq!((l.failed, l.starts), (1, 0));
    assert!(!l.failed_start(v(1)));
    l.installed(v(1));
    assert!(l.failed_start(v(1)), "the third failed start refuses it");
    assert!(l.refused.contains(&v(1)) && l.version.is_none());
    // a start that does happen after failed ones still gets all its tries
    let mut l = Launch::default();
    l.installed(v(2));
    assert!(!l.failed_start(v(2)));
    assert!(!l.failed_start(v(2)));
    l.installed(v(2));
    for _ in 0..MAX_START_TRIES {
        assert!(!l.start(v(2)));
    }
    assert!(l.start(v(2)));
    // another version put in place starts a fresh failed count
    let mut l = Launch::default();
    l.installed(v(3));
    assert!(!l.failed_start(v(3)));
    l.installed(v(4));
    assert_eq!(l.failed, 0);
    // the record round-trips with the new fields
    assert!(!l.failed_start(v(4)));
    assert_eq!(Launch::from_bytes(&l.to_bytes()), l);
}

/// Appends signed lines, filling in log, n, prev and (when missing) time.
#[derive(Default)]
struct Chain {
    text: String,
    n: u64,
    prev: Hash,
}

impl Chain {
    fn push(&mut self, s: &Signer, mut e: Value) {
        e["log"] = json!("goosecoin-wallet");
        e["n"] = json!(self.n);
        e["prev"] = json!(hex(&self.prev));
        if e.get("time").is_none() {
            e["time"] = json!(1_800_000_000u64 + self.n);
        }
        let line = s.line(&e);
        self.prev = sha256(line.as_bytes());
        self.n += 1;
        self.text.push_str(&line);
        self.text.push('\n');
    }
    fn release(&mut self, s: &Signer, ver: &str) {
        self.push(
            s,
            json!({"kind": "release", "version": ver, "tag": format!("goosecoin-wallet-{ver}"),
                   "manifest_sha256": hex(&[1; 32]), "sums_sha256": hex(&[2; 32])}),
        );
    }
    fn log(&self, root: &Signer) -> Log {
        Log::parse(self.text.as_bytes(), &root.key(), None, "goosecoin-wallet").unwrap()
    }
}

fn scratch(tag: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("goose-update-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Everything beside `path` whose name starts with its name and a dot (what an install or a save leaves).
fn beside(path: &std::path::Path) -> Vec<String> {
    let name = format!("{}.", path.file_name().unwrap().to_string_lossy());
    let mut v: Vec<String> = std::fs::read_dir(path.parent().unwrap())
        .unwrap()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().to_string())
        .filter(|n| n.starts_with(&name))
        .collect();
    v.sort();
    v
}

#[test]
fn after_a_thousand_releases_the_newest_still_installs_after_its_day() {
    let s = Signer::new(b"many releases");
    let mut c = Chain::default();
    for p in 0..=1000 {
        c.release(&s, &format!("3.0.{p}"));
    }
    c.release(&s, "3.1.0"); // sorts after every 3.0.x as text
    let log = c.log(&s);
    // every first sighting survives the trip through update.json, however many there are
    let mut all = Seen::default();
    all.record(&log, 7);
    assert_eq!(all.first_seen.len(), 1002);
    assert_eq!(Seen::from_bytes(all.to_json().to_string().as_bytes()).unwrap(), all);
    // looks ten minutes apart, update.json read back between them as the app does: the wait counts down
    let t0 = 2_000_000_000u64;
    let mut seen = Seen::default();
    let mut t = t0;
    while t < t0 + DELAY_SECONDS {
        seen.take_in(&log, t, None).unwrap();
        assert_eq!(seen.first_seen.len(), 1002);
        match decide(&log, &seen, v("3.0.1000"), t, false) {
            Decision::Waiting { ready_at, .. } => assert_eq!(ready_at, t0 + DELAY_SECONDS),
            d => panic!("{d:?}"),
        }
        seen = Seen::from_bytes(serde_json::to_string_pretty(&seen.to_json()).unwrap().as_bytes()).unwrap();
        t += 10 * 60;
    }
    seen.take_in(&log, t, None).unwrap();
    assert!(matches!(
        decide(&log, &seen, v("3.0.1000"), t, false),
        Decision::Install { by_hand: false, .. }
    ));
}

#[test]
fn a_key_move_before_the_build_s_checkpoint_does_not_freeze_a_fresh_install() {
    let root = Signer::new(b"checkpoint root");
    let second = Signer::new(b"checkpoint second");
    let mut c = Chain::default();
    c.release(&root, "3.0.0");
    c.push(
        &root,
        json!({"kind": "key", "new_key": hex(&second.key()), "why": "moved to a hardware key"}),
    );
    c.release(&second, "3.0.1");
    // 3.0.1 was made with the log as it stood before its own line
    let at_build = c.log(&root);
    let cp = Checkpoint {
        len: at_build.entries.len() as u64,
        head: at_build.head(),
    };
    let mut after_build = Chain {
        text: c.text.clone(),
        n: c.n,
        prev: c.prev,
    };
    after_build.release(&second, "3.0.2"); // an urgent fix
    let log = after_build.log(&root);
    // years later someone installs 3.0.1 and clicks "Update now": it installs, no week's wait
    let now = 1_900_000_000u64;
    let mut seen = Seen::default();
    seen.take_in(&log, now, Some(&cp)).unwrap();
    assert!(matches!(
        decide(&log, &seen, v("3.0.1"), now + 60, true),
        Decision::Install { by_hand: true, .. }
    ));
    // and by itself after the day
    assert!(matches!(
        decide(&log, &seen, v("3.0.1"), now + DELAY_SECONDS, false),
        Decision::Install { by_hand: false, .. }
    ));
    // a build without a checkpoint still waits the week (the move is new to it)
    let mut plain = Seen::default();
    plain.take_in(&log, now, None).unwrap();
    assert!(matches!(
        decide(&log, &plain, v("3.0.1"), now + 60, true),
        Decision::Waiting { hand_ok: false, .. }
    ));
    // a move after the checkpoint waits its week as before
    let third = Signer::new(b"checkpoint third");
    let mut moved = Chain {
        text: after_build.text.clone(),
        n: after_build.n,
        prev: after_build.prev,
    };
    moved.push(
        &second,
        json!({"kind": "key", "new_key": hex(&third.key()), "why": "a move nobody announced"}),
    );
    moved.release(&third, "3.0.3");
    let log2 = moved.log(&root);
    seen.take_in(&log2, now + 100, Some(&cp)).unwrap();
    match decide(&log2, &seen, v("3.0.1"), now + 200, true) {
        Decision::Waiting { hand_ok, ready_at, .. } => {
            assert!(!hand_ok);
            assert_eq!(ready_at, now + 100 + KEY_DELAY_SECONDS);
        }
        d => panic!("{d:?}"),
    }
    // a log that does not hold the checkpoint's lines (an older copy, or rewritten) is refused
    let mut older = Chain::default();
    older.release(&root, "3.0.0");
    let e = Seen::default().take_in(&older.log(&root), now, Some(&cp)).unwrap_err();
    assert!(e.contains("was made after"), "{e}");
    let mut other = Chain::default();
    other.release(&root, "3.0.0");
    other.release(&root, "3.0.5");
    other.release(&root, "3.0.6");
    let e = Seen::default().take_in(&other.log(&root), now, Some(&cp)).unwrap_err();
    assert!(e.contains("was made after"), "{e}");
}

#[cfg(unix)]
#[test]
fn a_link_left_beside_the_program_is_never_followed() {
    let dir = scratch("link");
    std::fs::create_dir_all(dir.join("bin")).unwrap();
    let exe = dir.join("bin/goosecoin-wallet");
    std::fs::write(&exe, b"old program").unwrap();
    let victim = dir.join("wallet.key");
    std::fs::write(&victim, b"something precious").unwrap();
    std::os::unix::fs::symlink(&victim, dir.join("bin/goosecoin-wallet.new")).unwrap();
    can_install(&exe).unwrap();
    install(&exe, b"new program").unwrap();
    assert_eq!(std::fs::read(&victim).unwrap(), b"something precious");
    assert_eq!(std::fs::read(&exe).unwrap(), b"new program");
    assert!(!std::fs::symlink_metadata(&exe).unwrap().file_type().is_symlink());
    // the start after it takes the link away (the link only, never what it points at)
    clean_old(&exe);
    assert_eq!(beside(&exe), ["goosecoin-wallet.prev"], "only the way back is left");
    assert_eq!(std::fs::read(&victim).unwrap(), b"something precious");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_second_wallet_never_touches_the_first_one_s_download() {
    let dir = scratch("two");
    let exe = dir.join("goosecoin-wallet");
    std::fs::write(&exe, b"old program").unwrap();
    // a file of the name earlier versions used, and one in the new form, both still being written
    let legacy = dir.join("goosecoin-wallet.new");
    std::fs::write(&legacy, b"another wallet's download").unwrap();
    let young = dir.join("goosecoin-wallet.new-0123456789abcdef");
    std::fs::write(&young, b"another wallet's download").unwrap();
    can_install(&exe).unwrap();
    install(&exe, b"new program").unwrap();
    assert_eq!(std::fs::read(&legacy).unwrap(), b"another wallet's download");
    assert_eq!(std::fs::read(&young).unwrap(), b"another wallet's download");
    assert_eq!(std::fs::read(&exe).unwrap(), b"new program");
    // a start leaves a young file alone (another wallet may be writing it); only the old name goes
    clean_old(&exe);
    assert!(young.exists());
    assert!(!legacy.exists());
    // nothing of its own is left behind by a probe or an install
    assert_eq!(
        beside(&exe),
        ["goosecoin-wallet.new-0123456789abcdef", "goosecoin-wallet.prev"]
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn update_json_is_saved_whole_and_damage_is_never_a_fresh_start() {
    let dir = scratch("save");
    let file = dir.join("update.json");
    save(&file, b"{\"log_len\": 0}\n").unwrap();
    save(&file, b"{\"log_len\": 1}\n").unwrap();
    assert_eq!(std::fs::read(&file).unwrap(), b"{\"log_len\": 1}\n");
    assert!(
        beside(&file).is_empty(),
        "no temporary file is left: {:?}",
        beside(&file)
    );
    // a link at a temporary name is never written through: names are new each time
    #[cfg(unix)]
    {
        let victim = dir.join("victim");
        std::fs::write(&victim, b"keep").unwrap();
        std::os::unix::fs::symlink(&victim, dir.join("update.json.tmp")).unwrap();
        save(&file, b"{}").unwrap();
        assert_eq!(std::fs::read(&victim).unwrap(), b"keep");
    }
    let _ = std::fs::remove_dir_all(&dir);
    // what a cut file or a hand edit leaves stops updates: never taken as a fresh start
    for bad in [
        &b""[..],
        b"{\"log_len\": 3, \"log_he",
        br#"{"log_len": "3", "log_head": "00"}"#,
        br#"{"log_len": 3.0, "log_head": "00"}"#,
        br#"{"log_len": -1}"#,
        br#"{"log_len": 0, "first_seen": []}"#,
        br#"{"log_len": 0, "key_seen": "x"}"#,
        br#"{"log_len": 0, "log_head": 5}"#,
        br#"[1, 2, 3]"#,
        b"null",
        b"3",
    ] {
        assert!(Seen::from_bytes(bad).is_err(), "{}", String::from_utf8_lossy(bad));
    }
}

#[test]
fn a_release_whose_program_is_older_than_its_number_is_found_at_the_next_start() {
    let p = "/home/a/.local/bin/goosecoin-wallet";
    let fresh = || Seen {
        installed: Some(Installed {
            version: v("3.0.9"),
            program: p.into(),
            sha256: sha256(b"what was written"),
            at_ms: 1_000,
        }),
        ..Seen::default()
    };
    let written = || Some(sha256(b"what was written"));
    // it survives update.json, and a damaged record is damage, not a fresh start
    let seen = fresh();
    assert_eq!(Seen::from_bytes(seen.to_json().to_string().as_bytes()).unwrap(), seen);
    let mut j = seen.to_json();
    j["installed"]["sha256"] = json!("zz");
    assert!(Seen::from_bytes(j.to_string().as_bytes()).is_err());
    // the program that was written, started after the install, says it is 3.0.5: found, every look
    let mut s = fresh();
    assert_eq!(s.installed_mismatch(v("3.0.5"), p, 2_000, written), Some(v("3.0.9")));
    assert_eq!(s.installed_mismatch(v("3.0.5"), p, 3_000, written), Some(v("3.0.9")));
    // a run that started before the install (a second copy sharing the data folder) still runs the old
    // program: nothing to say, and the record stays for the next start
    let mut s = fresh();
    assert_eq!(s.installed_mismatch(v("3.0.5"), p, 1_000, || panic!("not read")), None);
    assert!(s.installed.is_some());
    // another program file (a copy elsewhere) is not the one that was written
    assert_eq!(
        s.installed_mismatch(v("3.0.5"), "/opt/goosecoin-wallet", 2_000, written),
        None
    );
    assert!(s.installed.is_some());
    // the old program put back by hand (or a cut Windows swap renamed back): not the release's fault
    assert_eq!(
        s.installed_mismatch(v("3.0.5"), p, 2_000, || Some(sha256(b"old program"))),
        None
    );
    assert_eq!(s.installed, None);
    // the right program clears it
    let mut s = fresh();
    assert_eq!(s.installed_mismatch(v("3.0.9"), p, 2_000, || panic!("not read")), None);
    assert_eq!(s.installed, None);
    assert!(!s.to_json().as_object().unwrap().contains_key("installed"));
}

#[test]
fn a_move_back_to_an_earlier_key_waits_its_own_week() {
    let a = Signer::new(b"back a");
    let b = Signer::new(b"back b");
    let c = Signer::new(b"back c");
    let mut ch = Chain::default();
    ch.release(&a, "3.0.0");
    ch.push(&a, json!({"kind": "key", "new_key": hex(&b.key()), "why": "to b"}));
    ch.release(&b, "3.0.1");
    let at_build = ch.log(&a);
    let cp = Checkpoint {
        len: at_build.entries.len() as u64,
        head: at_build.head(),
    };
    // later: b is moved away from, then moved back to
    ch.push(&b, json!({"kind": "key", "new_key": hex(&c.key()), "why": "to c"}));
    ch.push(&c, json!({"kind": "key", "new_key": hex(&b.key()), "why": "back to b"}));
    ch.release(&b, "3.0.2");
    let log = ch.log(&a);
    let now = 1_900_000_000u64;
    let mut seen = Seen::default();
    seen.take_in(&log, now, Some(&cp)).unwrap();
    match decide(&log, &seen, v("3.0.1"), now + 60, true) {
        Decision::Waiting { hand_ok, ready_at, .. } => {
            assert!(!hand_ok, "the move back is new: its week, even by hand");
            assert_eq!(ready_at, now + KEY_DELAY_SECONDS);
        }
        d => panic!("{d:?}"),
    }
}

#[test]
fn the_test_network_waits_20_minutes_and_looks_every_10() {
    // goose3's own settings are the test network's (maintainer, 12-04); in a mainnet build this checks nothing
    if official::LOG_URL.contains("/4gary/goose3/") {
        assert!(official::is_test_network());
        assert_eq!(official::auto_install_seconds(), 20 * 60);
        assert_eq!(official::check_seconds(), 10 * 60);
    }
    assert_eq!(
        official::auto_install_seconds(),
        DELAY_SECONDS.max(if official::is_test_network() { 0 } else { 86_400 })
    );
}

#[test]
#[allow(clippy::assertions_on_constants)] // the settings are constants: this checks what a fork set them to
fn mainnet_waits_a_day() {
    // issue 193: a build with any other release key or log is a mainnet one. Its settings must say a day and
    // an hourly look (so the screen and the docs say what it does), and the wallet never waits less anyway.
    if !official::is_test_network() {
        assert!(
            official::AUTO_INSTALL_SECONDS >= MAINNET_MIN_AUTO_INSTALL_SECONDS,
            "mainnet waits at least a day (issue 193)"
        );
        assert!(
            official::CHECK_SECONDS <= MAINNET_MAX_CHECK_SECONDS,
            "mainnet looks at the log at least every hour"
        );
    }
    assert!(official::auto_install_seconds() >= official::AUTO_INSTALL_SECONDS);
    assert!(official::check_seconds() <= official::CHECK_SECONDS);
    assert_eq!(MAINNET_MIN_AUTO_INSTALL_SECONDS, 86_400);
    assert_eq!(MAINNET_MAX_CHECK_SECONDS, 3_600);
}

#[test]
fn a_day_s_wait_holds_until_the_day_is_over_and_a_withdraw_in_it_wins() {
    const DAY: u64 = 86_400;
    let log = first_lines(2); // 1.0.0 and 1.0.1
    let mut seen = Seen::default();
    let t0 = 2_000_000_000u64;
    seen.record(&log, t0);
    // 20 minutes, an hour, a second short of the day: still waiting, ready a day after the first sighting
    for t in [t0 + 20 * 60, t0 + 3_600, t0 + DAY - 1] {
        match decide_after(&log, &seen, v("1.0.0"), t, false, DAY) {
            Decision::Waiting { ready_at, hand_ok, .. } => {
                assert_eq!(ready_at, t0 + DAY);
                assert!(hand_ok, "Update now still works during the day");
            }
            d => panic!("{d:?}"),
        }
    }
    assert!(matches!(
        decide_after(&log, &seen, v("1.0.0"), t0 + 20 * 60, true, DAY),
        Decision::Install { by_hand: true, .. }
    ));
    assert!(matches!(
        decide_after(&log, &seen, v("1.0.0"), t0 + DAY, false, DAY),
        Decision::Install { by_hand: false, .. }
    ));
    // a withdraw line written hours into the day: nothing installs, by itself or by hand
    let three = {
        let text = String::from_utf8(file("good.log")).unwrap();
        let t: String = text.lines().take(3).map(|l| format!("{l}\n")).collect();
        Log::parse(t.as_bytes(), &keys().0, None, "goosecoin-wallet").unwrap()
    };
    seen.record(&three, t0 + 6 * 3_600);
    assert_eq!(
        decide_after(&three, &seen, v("1.0.0"), t0 + DAY, false, DAY),
        Decision::UpToDate
    );
    assert_eq!(
        decide_after(&three, &seen, v("1.0.0"), t0 + DAY, true, DAY),
        Decision::UpToDate
    );
}

#[test]
fn waits_in_plain_words() {
    assert_eq!(wait_words(20 * 60), "20 minutes");
    assert_eq!(wait_words(60), "a minute");
    assert_eq!(wait_words(90), "2 minutes");
    assert_eq!(wait_words(0), "a minute");
    assert_eq!(wait_words(3_600), "an hour");
    assert_eq!(wait_words(2 * 3_600), "2 hours");
    assert_eq!(wait_words(86_400), "a day");
    assert_eq!(wait_words(2 * 86_400), "2 days");
    assert_eq!(wait_words(86_400 + 3_600), "25 hours");
}
