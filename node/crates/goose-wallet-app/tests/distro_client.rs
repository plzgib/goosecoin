//! The Linux distribution's own BOINC client, run as the wallet's own (no stand-in, no window): it exists only
//! while science is on, is gone within 10 seconds of turning science off or of the wallet closing, and is gone
//! too within 10 seconds of the wallet being killed (`kill -9`); the start after the kill leaves science off and
//! starts no client (#158). Needs the distribution's BOINC package
//! (`boinc-client`) and util-linux's `setpriv`, and port 31428 (31438 inside WSL, #107): run by hand with
//! `cargo test -p goose-wallet-app --test distro_client -- --ignored --nocapture`.
#![cfg(target_os = "linux")]

use goose_wallet_app::backend::{Backend, Config, Edition};
use goose_wallet_app::bundle::Bundle;
use serde_json::json;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// The live client processes started with `--dir <data>` (zombies are gone ones). BOINC 8.2 starts about two
/// dozen helper processes with the same command line for its first seconds, so a process whose parent is also
/// one of them is not counted: one client is one root process.
fn clients(data: &Path) -> Vec<u32> {
    roots(data).into_iter().map(|r| r.0).collect()
}

/// The root processes of the client(s) started with `--dir <data>`, each as `(pid, parent pid)`.
fn roots(data: &Path) -> Vec<(u32, u32)> {
    let want = data.to_str().unwrap();
    let mut found: Vec<(u32, u32)> = vec![];
    for e in std::fs::read_dir("/proc").unwrap().flatten() {
        let Some(pid) = e.file_name().to_str().and_then(|n| n.parse::<u32>().ok()) else { continue };
        let Ok(cmd) = std::fs::read(e.path().join("cmdline")) else { continue };
        let args: Vec<&[u8]> = cmd.split(|b| *b == 0).collect();
        let ours = args.windows(2).any(|w| w[0] == b"--dir" && w[1] == want.as_bytes());
        let stat = std::fs::read_to_string(e.path().join("stat")).unwrap_or_default();
        let mut rest = stat.rsplit(") ").next().unwrap_or("").split(' ');
        let zombie = rest.next().is_some_and(|r| r.starts_with('Z'));
        let ppid = rest.next().and_then(|p| p.parse::<u32>().ok()).unwrap_or(0);
        if ours && !zombie {
            found.push((pid, ppid));
        }
    }
    let all: Vec<u32> = found.iter().map(|f| f.0).collect();
    found.into_iter().filter(|f| !all.contains(&f.1)).collect()
}

fn until(what: &str, secs: u64, mut f: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(secs);
    while !f() {
        assert!(Instant::now() < end, "timed out: {what}");
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn wallet(dir: &Path) -> Arc<Backend> {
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
    .unwrap()
}

/// A nudge: the wallet looks at BOINC again now (a settings change does it).
fn look(b: &Backend) -> serde_json::Value {
    b.call("science.set", &json!({"pause_on_battery": true}))
}

fn status(b: &Backend) -> serde_json::Value {
    b.call("science.status", &json!({}))
}

#[test]
#[ignore = "runs the distribution's real BOINC client on port 31428 (31438 inside WSL)"]
fn the_distro_client_runs_as_the_wallets_own_and_ends_with_it() {
    // the child half of the kill test: a wallet with science on, waiting to be killed
    if let Some(marker) = std::env::var_os("GOOSE_DISTRO_CLIENT_MARKER") {
        let dir = PathBuf::from(std::env::var_os("GOOSE_DISTRO_CLIENT_DIR").unwrap());
        let b = wallet(&dir.join("w2"));
        b.call("science.set", &json!({"gpu": "on"}));
        until("the client is up", 30, || {
            look(&b);
            status(&b)["boinc"] == "connected"
        });
        std::fs::write(marker, "up").unwrap();
        std::thread::sleep(Duration::from_secs(300));
        return;
    }

    let root = std::env::temp_dir().join(format!("goose-distro-client-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(&root).unwrap();
    std::env::set_var("XDG_DATA_HOME", root.join("xdg"));
    let data = root.join("xdg/GOOSECOIN-3/science");

    // the client is the distribution's, in its own folder (the one the person's BOINC service uses is never named)
    let found = Bundle::find("goosecoin-3").expect("a distribution client and setpriv");
    assert_eq!(found.data, data);
    assert!(found.boinc.starts_with("/usr/"), "{:?}", found.boinc);
    assert!(found.verify().is_ok());

    let b = wallet(&root.join("w"));
    assert!(clients(&data).is_empty(), "no client before science is on");
    assert_eq!(status(&b)["client"], "bundled");
    assert_eq!(status(&b)["boinc"], "stopped: science is off");

    // on: the client starts, answers on its own port with its own password
    b.call("science.set", &json!({"gpu": "on"}));
    until("the client answers", 30, || {
        look(&b);
        status(&b)["boinc"] == "connected"
    });
    // exactly one client root, and it is the wallet's own child (this test is the wallet's process): a client that
    // was started by something else, or a second root, cannot hide behind the helper rule
    let first = roots(&data);
    assert_eq!(first.len(), 1, "exactly one client: {first:?}");
    assert_eq!(first[0].1, std::process::id(), "the client is the wallet's own child: {first:?}");
    use std::os::unix::fs::PermissionsExt;
    let mode = |p: PathBuf| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(data.join("gui_rpc_auth.cfg")), 0o600);
    assert_eq!(mode(data.clone()), 0o700);
    assert!(std::net::TcpStream::connect(("127.0.0.1", found.port)).is_ok());
    if Path::new("/usr/lib/wsl/lib/libcuda.so").exists() {
        // WSL with an NVIDIA driver: the client finds the GPU (it needs the WSL library folder in its path)
        let log = std::fs::read_to_string(data.join("stdoutdae.txt")).unwrap_or_default();
        assert!(log.contains("CUDA: NVIDIA GPU"), "the client does not see the GPU:\n{log}");
    }

    // off: the client is gone within 10 seconds
    b.call("science.set", &json!({"gpu": "off"}));
    let t = Instant::now();
    until("the client ends when science is off", 10, || {
        look(&b);
        clients(&data).is_empty()
    });
    println!("gone {:?} after science was turned off", t.elapsed());
    // and a second start works (a new password, a new process)
    b.call("science.set", &json!({"gpu": "on"}));
    until("the client answers again", 30, || {
        look(&b);
        status(&b)["boinc"] == "connected"
    });
    let second = roots(&data);
    assert_eq!(second.len(), 1, "{second:?}");
    assert_eq!(second[0].1, std::process::id(), "{second:?}");
    assert_ne!(second[0].0, first[0].0, "a new start is a new process, the old one is gone");

    // quit: the client is gone within 10 seconds
    let t = Instant::now();
    b.close();
    until("the client ends when the wallet closes", 10, || clients(&data).is_empty());
    println!("gone {:?} after the wallet closed", t.elapsed());

    // killed: the wallet is another process of this same test, killed with SIGKILL
    let marker = root.join("up");
    // a child that is always ended, also when an assertion below fails
    struct Ender(std::process::Child);
    impl Drop for Ender {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
    let mut other = Ender(Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "the_distro_client_runs_as_the_wallets_own_and_ends_with_it", "--ignored", "--test-threads=1"])
        .env("GOOSE_DISTRO_CLIENT_MARKER", &marker)
        .env("GOOSE_DISTRO_CLIENT_DIR", &root)
        .env("XDG_DATA_HOME", root.join("xdg"))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap());
    until("the second wallet has its client up", 40, || marker.exists());
    assert_eq!(clients(&data).len(), 1);
    other.0.kill().unwrap();
    let _ = other.0.wait();
    let t = Instant::now();
    until("the client ends when the wallet is killed", 10, || clients(&data).is_empty());
    println!("gone {:?} after the wallet was killed", t.elapsed());

    // #158: the next start of the killed wallet turns nothing on by itself. Science was on when it was killed:
    // it reads "off" now, and no client is started
    let b = wallet(&root.join("w2"));
    assert_eq!(look(&b)["gpu"], "off", "science came back by itself after the kill");
    std::thread::sleep(Duration::from_secs(5));
    assert_eq!(look(&b)["boinc"], "stopped: science is off");
    assert!(clients(&data).is_empty(), "a client was started again after the kill");
    b.close();
    println!("after the kill the next start left science off and started no client");
    let _ = std::fs::remove_dir_all(&root);
}
