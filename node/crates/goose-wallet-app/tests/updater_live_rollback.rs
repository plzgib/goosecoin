//! Live real-executable updater drill: upgrade from 1.0.1 to a crashing 1.0.2 binary,
//! verify MAX_START_TRIES crash auto-rollback back to executable 1.0.1 and permanent refusal of 1.0.2,
//! verify a second deferred update (1.0.4) never overwrites `.prev` while 1.0.3 awaits restart,
//! and confirm clean boot + `quit_ok()` updates `launch.json` to `version == 1.0.3, healthy == true`.
#![cfg(unix)]

use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use goose_ffi::mldsa44;
use goose_update::{hex, sha256, signed_bytes, Hash, Key, Launch, Version, CONTEXT};
use goose_wallet_app::update::{Sources, Updater};
use serde_json::json;

type Files = Arc<Mutex<HashMap<String, (u16, Vec<u8>, Option<String>)>>>;

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("goose-updater-live-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct Server {
    base: String,
    addr: std::net::SocketAddr,
    files: Files,
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl Server {
    fn start() -> Self {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = l.local_addr().unwrap();
        let base = format!("http://{addr}");
        let files: Files = Arc::new(Mutex::new(HashMap::new()));
        let f = files.clone();
        let stop = Arc::new(AtomicBool::new(false));
        let st_bg = stop.clone();
        let handle = std::thread::spawn(move || {
            for s in l.incoming() {
                if st_bg.load(Ordering::SeqCst) {
                    break;
                }
                let Ok(mut s) = s else { continue };
                let _ = s.set_read_timeout(Some(Duration::from_secs(5)));
                let mut buf = vec![0u8; 8192];
                let mut got = 0;
                while got < buf.len() && !buf[..got].windows(4).any(|w| w == b"\r\n\r\n") {
                    match s.read(&mut buf[got..]) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => got += n,
                    }
                }
                if got == 0 {
                    continue;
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
        Self {
            base,
            addr,
            files,
            stop,
            handle: Some(handle),
        }
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        let _ = TcpStream::connect(self.addr);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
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
    let e = json!({
        "kind": "release", "log": "goosecoin-wallet",
        "manifest_sha256": hex(&sha256(manifest)), "n": n,
        "prev": hex(prev), "sums_sha256": hex(&[2; 32]),
        "tag": format!("goosecoin-wallet-{ver}"), "time": 1_800_000_000u64, "version": ver
    });
    let body = serde_json::to_string(&e).unwrap();
    format!("{} {body}", hex(&s.sign(&signed_bytes(&body))))
}

fn manifest(base: &str, ver: &str, prog: &[u8]) -> Vec<u8> {
    let tag = format!("goosecoin-wallet-{ver}");
    serde_json::to_vec_pretty(&json!({
        "version": ver, "tag": tag, "chains": {}, "published": "x",
        "packages": {
            "goosecoin-wallet-test": {
                "file": "goosecoin-wallet-test",
                "size": prog.len(),
                "sha256": hex(&sha256(prog)),
                "url": format!("{base}/dl/{tag}/goosecoin-wallet-test")
            }
        }
    }))
    .unwrap()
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

fn write_exec(path: &Path, script: &[u8]) {
    std::fs::write(path, script).unwrap();
    let mut perm = std::fs::metadata(path).unwrap().permissions();
    perm.set_mode(0o755);
    std::fs::set_permissions(path, perm).unwrap();
}

fn publish(files: &Files, signer: &Signer, base: &str, ver: &str, prog: &[u8], log_lines: &mut Vec<String>) {
    let prev = log_lines
        .last()
        .map(|l| sha256(l.as_bytes()))
        .unwrap_or([0; 32]);
    let man = manifest(base, ver, prog);
    let line = release_line(signer, log_lines.len(), &prev, ver, &man);
    log_lines.push(line);
    let tag = format!("goosecoin-wallet-{ver}");
    let mut f = files.lock().unwrap();
    f.insert("/log".into(), (200, (log_lines.join("\n") + "\n").into_bytes(), None));
    f.insert(
        format!("/dl/{tag}/goosecoin-wallet-manifest.json"),
        (200, man.clone(), None),
    );
    f.insert(
        format!("/dl/{tag}/goosecoin-wallet-manifest.json.sig"),
        (200, hex(&signer.sign(&man)).into_bytes(), None),
    );
    f.insert(
        format!("/dl/{tag}/goosecoin-wallet-test"),
        (302, vec![], Some(format!("{base}/files/{ver}"))),
    );
    f.insert(format!("/files/{ver}"), (200, prog.to_vec(), None));
}

#[test]
fn live_executable_upgrade_crash_rollback_and_backup_guard() {
    let signer = Signer::new(b"live updater rollback test key");
    let srv = Server::start();
    let tmp = TempDir::new("rb");
    let dir = tmp.path().to_path_buf();

    let exe = dir.join("goosecoin-wallet");
    let v101 = b"#!/bin/sh\necho ALIVE-1.0.1\n";
    let v102_crash = b"#!/bin/sh\necho CRASH-1.0.2 >&2\nexit 1\n";
    let v103_good = b"#!/bin/sh\necho ALIVE-1.0.3\n";
    let v104_good = b"#!/bin/sh\necho ALIVE-1.0.4\n";
    write_exec(&exe, v101);
    let src = test_sources(&srv.base, &signer);
    let mut log_lines = Vec::new();

    // 0. Verify initial executable runs cleanly.
    let out0 = Command::new(&exe).output().unwrap();
    assert!(out0.status.success() && String::from_utf8_lossy(&out0.stdout).trim() == "ALIVE-1.0.1");

    // 1. Publish signed 1.0.2 (crashing binary): first look sees 1.0.2, then at ready_at it installs.
    publish(&srv.files, &signer, &srv.base, "1.0.2", v102_crash, &mut log_lines);
    let u = Updater::new(dir.clone(), src.clone(), Some(exe.clone()), "1.0.1", true);
    u.run(false, 1_800_000_100).unwrap();
    let ready102 = u.status()["ready_at"].as_u64().unwrap();
    u.run(false, ready102).unwrap();
    let st = u.status();
    assert_eq!(st["state"], "installed", "1.0.2 should install at ready_at: {st}");

    // Ensure swapped binary is actually executable and fails with exit 1.
    let crash_out = Command::new(&exe).output().unwrap();
    assert_eq!(crash_out.status.code(), Some(1), "swapped 1.0.2 must fail with exit code 1");

    // 2. Simulate MAX_START_TRIES crashed starts (never calling quit_ok()) -> next start rolls back to 1.0.1.
    for _ in 0..goose_update::MAX_START_TRIES {
        let u_bad = Updater::new(dir.clone(), src.clone(), Some(exe.clone()), "1.0.2", true);
        assert!(!u_bad.restart_wanted());
        assert_eq!(Command::new(&exe).output().unwrap().status.code(), Some(1));
    }
    let u_rb = Updater::new(dir.clone(), src.clone(), Some(exe.clone()), "1.0.2", true);
    assert!(u_rb.restart_wanted(), "rollback must request restart into restored 1.0.1");
    let restored = Command::new(&exe).output().unwrap();
    assert!(
        restored.status.success() && String::from_utf8_lossy(&restored.stdout).trim() == "ALIVE-1.0.1",
        "rolled-back executable must run ALIVE-1.0.1, got {:?} {:?}",
        restored.status,
        String::from_utf8_lossy(&restored.stdout)
    );
    let launch = Launch::try_from_bytes(&std::fs::read(dir.join("launch.json")).unwrap()).unwrap();
    assert_eq!(launch.refused, [Version(1, 0, 2)], "crashing 1.0.2 must be permanently refused");

    // 3. Publish signed 1.0.3 (healthy binary) and install over restored 1.0.1.
    publish(&srv.files, &signer, &srv.base, "1.0.3", v103_good, &mut log_lines);
    let u2 = Updater::new(dir.clone(), src.clone(), Some(exe.clone()), "1.0.1", true);
    u2.run(false, ready102 + 100).unwrap();
    let ready103 = u2.status()["ready_at"].as_u64().unwrap();
    u2.run(false, ready103).unwrap();
    let st2 = u2.status();
    assert_eq!(st2["state"], "installed", "1.0.3 should install cleanly: {st2}");

    // 4. Before restarting into 1.0.3, publish 1.0.4 and run both discovery and post-delay update checks:
    //    checks MUST succeed cleanly while deferring 1.0.4 and keeping `.prev` at known-good 1.0.1.
    publish(&srv.files, &signer, &srv.base, "1.0.4", v104_good, &mut log_lines);
    u2.run(false, ready103 + 100).unwrap();
    u2.run(false, ready103 + goose_update::DELAY_SECONDS + 200).unwrap();
    let st_def = u2.status();
    assert_eq!(st_def["state"], "installed", "pending 1.0.3 must stay installed: {st_def}");
    assert_eq!(st_def["latest"], "1.0.3", "must report pending 1.0.3, not deferred 1.0.4: {st_def}");
    assert_eq!(st_def["update_now"], false, "must not offer Update now while 1.0.3 awaits restart: {st_def}");
    assert!(
        st_def["note"].as_str().unwrap_or("").contains("1.0.4"),
        "deferred status note should mention waiting 1.0.4: {st_def}"
    );
    assert_eq!(std::fs::read(&exe).unwrap(), v103_good, "1.0.4 must not replace pending 1.0.3 before restart");
    assert_eq!(
        std::fs::read(dir.join("goosecoin-wallet.prev")).unwrap(),
        v101,
        "second deferred update must never overwrite prev backup (1.0.1)"
    );

    // 5. Boot into 1.0.3, verify real execution prints ALIVE-1.0.3, confirm healthy quit updates launch.json.
    let u3 = Updater::new(dir.clone(), src.clone(), Some(exe.clone()), "1.0.3", true);
    assert!(!u3.restart_wanted());
    let good_out = Command::new(&exe).output().unwrap();
    assert!(
        good_out.status.success() && String::from_utf8_lossy(&good_out.stdout).trim() == "ALIVE-1.0.3",
        "upgraded executable must run ALIVE-1.0.3"
    );
    u3.quit_ok();
    let confirmed = Launch::try_from_bytes(&std::fs::read(dir.join("launch.json")).unwrap()).unwrap();
    assert_eq!(confirmed.version, Some(Version(1, 0, 3)), "launch.json must record confirmed 1.0.3");
    assert!(confirmed.healthy, "quit_ok() must mark 1.0.3 healthy in launch.json");
    let u4 = Updater::new(dir.clone(), src, Some(exe.clone()), "1.0.3", true);
    assert!(!u4.restart_wanted());
    assert_eq!(std::fs::read(&exe).unwrap(), v103_good);
}
