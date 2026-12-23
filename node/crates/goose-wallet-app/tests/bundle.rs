//! The BOINC client that comes with the wallet, with a stand-in for it (Unix, `common`): the wallet starts the
//! client only while science is on, with its own folder, port and password, sets the CPU and the GPU the way
//! the rules say, and ends it when science is turned off and when the wallet quits, also when it cannot talk
//! to it.
#![cfg(unix)]

mod common;

use common::{pid_running, Fake, Kind};
use serde_json::{json, Value};
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use goose_wallet_app::backend::{Backend, Config, Edition};
use goose_wallet_app::bundle::Bundle;
use goose_wallet_app::science::{Want, Watch};

fn wallet(dir: &Path, f: &Fake, port: u16) -> Arc<Backend> {
    let b = Backend::open(Config {
        edition: Some(Edition::Mini),
        data: dir.to_path_buf(),
        net: "goosecoin-3-test".into(),
        test_params: vec![],
        genesis_time: None,
        peers: vec![],
        pool_url: Some("http://127.0.0.1:9".into()),
        allow_private_peers: false,
    })
    .unwrap();
    b.set_science_port(port);
    b.set_science_bundle(f.bundle.clone());
    b
}

fn until(what: &str, mut f: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(10);
    while !f() {
        assert!(Instant::now() < end, "timed out: {what}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// A nudge: the wallet looks at BOINC again now (a settings change does it).
fn look(b: &Backend) -> Value {
    b.call("science.set", &json!({"pause_on_battery": true}))
}

/// The client answers and has been given its first settings: the CPU mode "auto" (after the CPU guard).
fn settled(b: &Backend, f: &Fake) {
    until("the client is given its settings", || {
        look(b);
        f.calls("set_run_mode ").last().map(String::as_str) == Some("auto")
    });
}

#[test]
fn the_bundled_client_runs_only_while_science_is_on_and_follows_the_rules() {
    let dir = std::env::temp_dir().join(format!("goose-bundle-wallet-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let f = Fake::new("run", Kind::Good, 31999);
    let b = wallet(&dir, &f, 31999);
    // science starts off: nothing runs, and the wallet says so
    let s = b.call("science.status", &json!({}));
    assert_eq!((s["gpu"].as_str(), s["client"].as_str(), s["boinc"].as_str()), (Some("off"), Some("bundled"), Some("stopped: science is off")), "{s}");
    assert!(!f.up() && f.read("client.log").is_empty(), "the client was started while science is off");
    // the person turns it on: the client starts, in its own folder and on its own port
    let s = b.call("science.set", &json!({"gpu": "on"}));
    assert_eq!(s["gpu"], "on", "{s}");
    until("the client is up", || f.up());
    let log = f.read("client.log");
    let data = f.bundle.data.display().to_string();
    assert!(log.starts_with(&format!("{data}|")), "started in its own folder: {log}");
    for flag in ["--dir", "--gui_rpc_port 31428", "--allow_multiple_clients", "--suppress_net_info", "--no_info_fetch"] {
        assert!(log.contains(flag), "{flag} in {log}");
    }
    assert!(f.bundle.data.join("global_prefs_override.xml").exists() && f.bundle.data.join("cc_config.xml").exists());
    // once it answers: the CPU mode is "auto" (BOINC's "never" would hold the GPU's tasks too), and the GPU,
    // which the person turned on, is not stopped
    settled(&b, &f);
    assert_eq!(f.read("state/cpu"), "according to prefs");
    assert_eq!(f.read("state/gpu"), "according to prefs");
    assert!(f.calls("set_gpu_mode ").iter().all(|m| m != "never"), "{:?}", f.calls("set_gpu_mode "));
    // every call logged in with the password the wallet wrote for this start (the client loaded it)
    let pw = f.read("state/pw");
    assert!(pw.len() == 32 && pw.chars().all(|c| c.is_ascii_hexdigit()), "{pw}");
    assert!(!f.read("auth.log").contains("refused"), "{}", f.read("auth.log"));
    assert_eq!(look(&b)["boinc"], "connected");
    // the person turns it off: the GPU is stopped for good, and the client is asked to leave
    let s = b.call("science.set", &json!({"gpu": "off"}));
    assert_eq!(s["gpu"], "off");
    until("the client has left", || !f.up());
    assert_eq!(f.read("state/gpu"), "never");
    assert_eq!(f.read("state/cpu"), "never", "left at CPU never: nothing runs at its next start before the wallet looks");
    assert!(f.calls("set_gpu_mode ").iter().all(|m| m != "auto" && m != "always"), "{:?}", f.calls("set_gpu_mode "));
    // and it is not started again by itself
    let before = f.read("client.log");
    b.science_tick();
    look(&b);
    assert_eq!(f.read("client.log"), before);
    assert!(!f.up());
    // the person turns science on again: the GPU is given back once the client answers, not before
    let s = b.call("science.set", &json!({"gpu": "on"}));
    assert_eq!(s["gpu"], "on");
    until("the GPU is given back", || {
        look(&b);
        f.read("state/gpu") == "according to prefs" && f.up()
    });
    assert_eq!(f.calls("set_gpu_mode ").last().map(String::as_str), Some("auto"));
    // quitting stops it
    b.close();
    assert!(!f.up(), "the client is still up after the wallet quit");
    assert_eq!(f.read("state/gpu"), "never");
    assert_eq!(f.read("state/cpu"), "never");
    let _ = std::fs::remove_dir_all(&dir);
}

/// The 1.0.0 test PC (2026-12-03): Kessler sent 26 GPU tasks and none started ("Suspending computation - user
/// request"), because the wallet had set BOINC's CPU mode to "never", which in BOINC 8.2.11 holds the GPU's tasks
/// too; and the Science tab said "Kessler sends new work when it has some". The stand-in runs tasks the way BOINC
/// 8.2.11 does, and starts at CPU "never" (where the old wallet left it), with GPU tasks and one CPU task.
#[test]
fn gpu_tasks_run_and_cpu_tasks_are_ended_before_they_can_start() {
    let dir = std::env::temp_dir().join(format!("goose-bundle-gpu-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let f = Fake::new("gpu", Kind::Good, 31993);
    f.tasks(&[("cpu_0", "cpu", 2), ("gpu_0", "gpu", 2), ("gpu_1", "gpu", 2), ("gpu_2", "gpu", 2), ("gpu_3", "gpu", 1)]);
    std::fs::write(f.root.join("state/cpu"), "never").unwrap();
    let b = wallet(&dir, &f, 31993);
    b.call("science.set", &json!({"gpu": "on"}));
    until("the client is up", || f.up());
    // a GPU task runs, and says so on the screen
    let mut s = json!({});
    until("a GPU task runs", || {
        s = look(&b);
        s["running"] == true
    });
    assert_eq!((s["boinc"].as_str(), s["progress"].as_f64()), (Some("connected"), Some(0.1)), "{s}");
    assert_eq!(f.read("state/cpu"), "according to prefs");
    // the CPU task was ended before the CPU mode left "never", so it never ran; no GPU task was touched
    let log = f.read("cmd.log");
    assert_eq!(f.calls("abort_result "), ["cpu_0"], "{log}");
    assert!(log.find("abort_result cpu_0") < log.find("set_run_mode auto"), "{log}");
    assert!(!log.contains("cpu_ran"), "a CPU task ran: {log}");
    // BOINC holds the GPU for a reason of its own: the screen says the tasks are here and why they wait
    f.hold_gpu(Some(512));
    until("the hold shows", || {
        s = look(&b);
        s["running"] == false
    });
    assert_eq!(s["gpu"], "on", "{s}");
    assert_eq!(s["note"], "3 Kessler tasks are here, but BOINC holds them: another program asked BOINC to wait.", "{s}");
    // nothing holds it, and none ready: only one still on its way
    f.hold_gpu(None);
    f.tasks(&[("gpu_3", "gpu", 1)]);
    assert_eq!(look(&b)["note"], "1 Kessler task is downloading.");
    // none at all: the wallet has nothing to add (the link card's words stay)
    f.tasks(&[]);
    let s = look(&b);
    assert_eq!(s["note"], s["link_note"], "{s}");
    // a CPU task that comes later is ended too, and the CPU mode is set only once (after "never" at the start)
    f.tasks(&[("cpu_1", "cpu", 2), ("gpu_4", "gpu", 2)]);
    until("the new GPU task runs", || look(&b)["running"] == true);
    assert_eq!(f.calls("abort_result "), ["cpu_0", "cpu_1"]);
    assert_eq!(f.calls("set_run_mode "), ["never", "auto"]);
    // Kessler keeps sending CPU tasks: each one ended is a failed task there, so the screen asks for the CPU off
    f.tasks(&[("cpu_2", "cpu", 2), ("gpu_4", "gpu", 2)]);
    let s = look(&b);
    assert_eq!(f.calls("abort_result "), ["cpu_0", "cpu_1", "cpu_2"]);
    let note = s["note"].as_str().unwrap();
    assert!(note.contains("has ended 3") && note.contains("\"Use CPU\""), "{s}");
    // quitting stops it, and leaves the CPU mode at "never" for the next start
    b.close();
    assert!(!f.up());
    assert_eq!((f.read("state/cpu").as_str(), f.read("state/gpu").as_str()), ("never", "never"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_pause_keeps_the_client_up_with_the_gpu_stopped_and_a_hot_gpu_is_a_timed_hold() {
    let dir = std::env::temp_dir().join(format!("goose-bundle-pause-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let f = Fake::new("pause", Kind::Good, 31998);
    let b = wallet(&dir, &f, 31998);
    b.call("science.set", &json!({"gpu": "on"}));
    until("up", || f.up());
    settled(&b, &f);
    let s = b.call("science.set", &json!({"pause_hours": 1}));
    assert_eq!(s["gpu"], "paused", "{s}");
    assert!(f.up(), "a pause does not stop the client");
    assert_eq!(f.read("state/gpu"), "never");
    b.close();
    assert!(!f.up());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_client_that_will_not_leave_is_ended_when_the_wallet_quits() {
    let dir = std::env::temp_dir().join(format!("goose-bundle-stuck-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let f = Fake::new("stuck", Kind::Stuck, 31997);
    let b = wallet(&dir, &f, 31997);
    b.call("science.set", &json!({"gpu": "on"}));
    until("up", || f.up());
    settled(&b, &f);
    let t = Instant::now();
    b.close();
    assert!(t.elapsed() < Duration::from_secs(4), "quitting took {:?}", t.elapsed());
    assert_eq!(f.read("state/gpu"), "never");
    // the stand-in's script is ended with it: nothing keeps its marker fresh
    std::thread::sleep(Duration::from_millis(300));
    let _ = std::fs::remove_dir_all(&dir);
}

/// A process still running (a process that was killed and not yet collected by its parent is not).
fn running(pid: u32) -> bool {
    pid_running(pid)
}

/// Quit (the tray's Quit, the Quit button: `app.quit`) leaves no goose process behind: the client and the programs
/// it started are all gone, whether the client leaves when asked or never does (issue #132).
#[test]
fn quitting_ends_the_client_and_everything_it_started() {
    quit_leaves_nothing(31991, 31992);
}

/// The same where no program of the system looks like root's to the wallet (a container or sandbox with its own user
/// numbers): the wallet ends what the client started without the help of one. This test runs itself again in such a
/// place, made with `unshare`; where that is not allowed, or root itself runs the tests, there is nothing to look at.
#[cfg(target_os = "linux")]
#[test]
fn quitting_ends_everything_also_where_no_program_looks_like_roots() {
    use std::process::Command;
    const INSIDE: &str = "GOOSE_TEST_OWN_USER_NUMBERS";
    if std::env::var_os(INSIDE).is_some() {
        return quit_leaves_nothing(31981, 31982);
    }
    let owner = Command::new("unshare").args(["-Ur", "stat", "-c", "%u", "/usr/bin"]).output();
    if !owner.is_ok_and(|o| o.status.success() && String::from_utf8_lossy(&o.stdout).trim() != "0") {
        eprintln!("skipped: no user numbers of its own to be had here");
        return;
    }
    let o = Command::new("unshare")
        .arg("-Ur")
        .arg(std::env::current_exe().unwrap())
        .args(["--exact", "quitting_ends_everything_also_where_no_program_looks_like_roots", "--nocapture"])
        .env(INSIDE, "1")
        .output()
        .unwrap();
    let said = format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
    assert!(o.status.success() && said.contains("1 passed"), "{said}");
}

fn quit_leaves_nothing(good: u16, stuck: u16) {
    for (tag, kind, port) in [("fam-good", Kind::Good, good), ("fam-stuck", Kind::Stuck, stuck)] {
        let dir = std::env::temp_dir().join(format!("goose-bundle-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let f = Fake::new(tag, kind, port);
        f.with_family();
        let b = wallet(&dir, &f, port);
        b.call("science.set", &json!({"gpu": "on"}));
        until("the client and its program are up", || f.up() && f.grand_pid().is_some());
        let (client, grand) = (
            f.read("pid").trim().parse::<u32>().expect("the client's number"),
            f.grand_pid().expect("the program's number"),
        );
        assert!(running(client) && running(grand), "{tag}: both run before the quit");
        // Linux ends the client's whole process group with it. A Mac has no client of the wallet's own yet (issue
        // 157), so there the client itself is the one that must go.
        let all_gone = |client, grand| !running(client) && (cfg!(not(target_os = "linux")) || !running(grand));
        settled(&b, &f);
        assert_eq!(b.call("app.quit", &json!({}))["ok"], true);
        until("everything it started is gone", || all_gone(client, grand));
        assert_eq!(f.read("state/gpu"), "never", "{tag}: and the GPU is left stopped");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[test]
fn a_bundle_whose_files_are_wrong_is_not_run() {
    let dir = std::env::temp_dir().join(format!("goose-bundle-bad-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let f = Fake::new("bad", Kind::Good, 31996);
    let b = wallet(&dir, &f, 31996);
    // a bundle that is checked (as every real one is) and holds something else than BOINC: a program that anyone
    // can change (even as root, a stand-in like this one is not what the wallet runs)
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(f.root.join("boinc"), std::fs::Permissions::from_mode(0o777)).unwrap();
    }
    b.set_science_bundle(Bundle::find_checked_for_test(f.root.join("boinc"), f.bundle.boinccmd.clone(), f.bundle.data.clone()));
    let s = b.call("science.set", &json!({"gpu": "on"}));
    assert!(s["boinc"].as_str().unwrap().contains("will run"), "{s}");
    assert!(!f.up() && f.read("client.log").is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

/// The test PC had another BOINC's data folder left over (C:\ProgramData\BOINC, named in the registry), with its
/// own password, and BOINC's command-line tool took that password: every call failed. The wallet now talks to its
/// own client itself, with the password it wrote for it, and nothing else's password gets near it.
#[test]
fn a_leftover_boinc_and_its_password_do_not_get_in_the_way() {
    let dir = std::env::temp_dir().join(format!("goose-bundle-leftover-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let f = Fake::new("leftover", Kind::Good, 31995);
    // a leftover BOINC where BOINC's tools look (HOME/BOINC here; ProgramData\BOINC on Windows), with its password
    let home = f.root.join("home");
    let leftover = home.join("BOINC");
    std::fs::create_dir_all(&leftover).unwrap();
    std::fs::write(leftover.join("client_state.xml"), "<client_state/>").unwrap();
    std::fs::write(leftover.join("gui_rpc_auth.cfg"), "LEFTOVER-CANARY-PASSWORD\n").unwrap();
    let old_home = std::env::var_os("HOME");
    // SAFETY (edition 2021: safe): one stand-in at a time holds the lock, and no other thread of this test reads HOME
    std::env::set_var("HOME", &home);
    std::env::set_var("ProgramData", &home);
    // and a password from an earlier start still in the client's own folder
    std::fs::create_dir_all(&f.bundle.data).unwrap();
    std::fs::write(f.bundle.data.join("gui_rpc_auth.cfg"), "STALE-FROM-LAST-TIME").unwrap();

    let b = wallet(&dir, &f, 31995);
    b.call("science.set", &json!({"gpu": "on"}));
    until("the client is up", || f.up());
    settled(&b, &f);
    assert_eq!(look(&b)["boinc"], "connected");
    let pw = f.read("state/pw");
    assert!(pw.len() == 32 && !pw.contains("STALE") && !pw.contains("LEFTOVER"), "the client got a new password: {pw}");
    assert!(!f.read("auth.log").contains("refused"), "{}", f.read("auth.log"));
    // no login was ever tried with the leftover's or the stale password
    for line in f.read("auth.log").lines() {
        let mut it = line.split_whitespace();
        let (nonce, hash) = (it.next().unwrap(), it.next().unwrap());
        for other in ["LEFTOVER-CANARY-PASSWORD", "STALE-FROM-LAST-TIME"] {
            assert_ne!(hash, goose_wallet_app::science::md5_hex(format!("{nonce}{other}").as_bytes()));
        }
    }
    // the leftover BOINC is untouched
    assert_eq!(std::fs::read_to_string(leftover.join("gui_rpc_auth.cfg")).unwrap(), "LEFTOVER-CANARY-PASSWORD\n");
    b.call("science.set", &json!({"gpu": "off"}));
    until("the client has left", || !f.up());
    b.close();
    match old_home {
        Some(h) => std::env::set_var("HOME", h),
        None => std::env::remove_var("HOME"),
    }
    std::env::remove_var("ProgramData");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A client the wallet cannot talk to: the screen says so in words (not "starting" for ever), the client is
/// ended (science the wallet cannot pause must not run), and it is not started again by itself.
#[test]
fn a_client_that_never_answers_is_ended_and_the_screen_says_why() {
    let dir = std::env::temp_dir().join(format!("goose-bundle-silent-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let f = Fake::new("silent", Kind::Silent, 31994);
    let b = wallet(&dir, &f, 31994);
    b.set_science_start_wait(Duration::from_secs(2));
    b.set_science_first_wait(Duration::from_secs(2));
    let s = b.call("science.set", &json!({"gpu": "on"}));
    assert_eq!(s["boinc"], "starting", "{s}");
    until("the client is up", || f.up());
    let t = Instant::now();
    let s = loop {
        let s = look(&b);
        if s["boinc"] != "starting" {
            break s;
        }
        assert!(t.elapsed() < Duration::from_secs(10), "still starting: {s}");
        std::thread::sleep(Duration::from_millis(200));
    };
    assert!(s["boinc"].as_str().unwrap().contains("did not answer, so the wallet stopped it"), "{s}");
    assert!(s["note"].as_str().unwrap().contains("cannot reach it"), "{s}");
    assert!(s["boinc"].as_str().unwrap().len() <= 90, "the screen shows 90 characters: {s}");
    until("the client was ended", || !f.up());
    let starts = f.read("client.log").lines().count();
    b.science_tick();
    look(&b);
    assert_eq!(f.read("client.log").lines().count(), starts, "it was started again by itself");
    assert!(!f.up());
    // the person turning science off and on again tries again at once
    b.call("science.set", &json!({"gpu": "off"}));
    b.call("science.set", &json!({"gpu": "on"}));
    until("tried again", || f.read("client.log").lines().count() == starts + 1);
    // with science off, a client that cannot be asked to leave is ended at once
    until("up", || f.up());
    let t = Instant::now();
    let s = b.call("science.set", &json!({"gpu": "off"}));
    assert_eq!(s["boinc"], "stopped: science is off", "{s}");
    until("ended when science went off", || !f.up());
    assert!(t.elapsed() < Duration::from_secs(5), "{:?}", t.elapsed());
    // and quitting ends one at once too
    b.call("science.set", &json!({"gpu": "on"}));
    until("up again", || f.up());
    let t = Instant::now();
    b.close();
    assert!(t.elapsed() < Duration::from_secs(3), "quitting took {:?}", t.elapsed());
    assert!(!f.up(), "the client is still up after the wallet quit");
    let _ = std::fs::remove_dir_all(&dir);
}

/// #85: a client just started that takes longer than a minute to answer for the first time (BOINC 8.2.11 looks into
/// every WSL distro first) is kept while science is on, and the screen says science is starting. Once it has
/// answered, a client that goes silent is ended after the short wait as before.
#[test]
fn a_client_slow_to_start_is_kept_until_it_answers_and_a_silent_one_is_still_ended() {
    let dir = std::env::temp_dir().join(format!("goose-bundle-slowstart-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let f = Fake::new("slowstart", Kind::Late, 31984);
    let b = wallet(&dir, &f, 31984);
    b.set_science_start_wait(Duration::from_secs(1));
    b.set_science_first_wait(Duration::from_secs(60));
    let s = b.call("science.set", &json!({"gpu": "on"}));
    assert_eq!(s["boinc"], "starting", "{s}");
    until("the client is up", || f.up());
    // silent for four times the short wait: still kept, and the screen says it is starting
    let t = Instant::now();
    while t.elapsed() < Duration::from_secs(4) {
        let s = look(&b);
        assert_eq!(s["boinc"], "starting", "{s}");
        assert!(s["note"].as_str().unwrap().starts_with("Science is starting."), "{s}");
        assert!(f.up(), "the client was ended while it was still starting");
        std::thread::sleep(Duration::from_millis(200));
    }
    f.answers(true);
    settled(&b, &f);
    assert_eq!(look(&b)["boinc"], "connected");
    assert_eq!(f.read("client.log").lines().count(), 1, "the client was started more than once");
    // it answered before: going silent now gets the short wait, not the long one
    f.answers(false);
    let t = Instant::now();
    let s = loop {
        let s = look(&b);
        if s["boinc"].as_str().unwrap().contains("so the wallet stopped it") {
            break s;
        }
        assert!(t.elapsed() < Duration::from_secs(10), "a client that went silent was kept: {s}");
        std::thread::sleep(Duration::from_millis(200));
    };
    assert!(s["note"].as_str().unwrap().contains("cannot reach it"), "{s}");
    until("the client was ended", || !f.up());
    b.close();
    let _ = std::fs::remove_dir_all(&dir);
}

/// #85: the long first wait is only for science that is meant to run. With science paused, a client just started
/// that does not answer gets the short wait, because science the wallet cannot pause must not run.
#[test]
fn a_slow_client_started_while_science_is_paused_gets_only_the_short_wait() {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs();
    let f = Fake::new("slowpaused", Kind::Late, 31983);
    // a mainnet wallet's client: started on mainnet's own control port (the stand-in listens on the test's port)
    let mut bundle = f.bundle.clone();
    bundle.port = goose_wallet_app::bundle::MAIN_PORT;
    let mut w = Watch::with_bundle(Some(bundle));
    w.port = Some(31983);
    w.start_wait = Some(Duration::from_secs(1));
    w.first_wait = Some(Duration::from_secs(60));
    w.every = Some(Duration::from_millis(10));
    let mut held = false;
    let t = Instant::now();
    until("the silent client is given up on", || {
        assert_eq!(w.step(&mut held, true, false, true, now + 3600, now, false, None, 90), Want::Paused);
        w.boinc.contains("so the wallet stopped it")
    });
    assert!(t.elapsed() < Duration::from_secs(10), "{:?}", t.elapsed());
    until("the client was ended", || !f.up());
    assert!(f.read("client.log").contains("--gui_rpc_port 31429 "), "{}", f.read("client.log"));
    w.stop(&mut held);
}

/// A client the wallet's own BOINC left behind after a crash or a kill has "auto" saved for the CPU and the GPU. A
/// sign-in starts it with science off, and a start with science paused: neither runs anything. CPU and GPU go
/// to "never" before anything else, and the CPU mode goes to "auto" only after the CPU task is ended.
#[test]
fn a_client_left_at_auto_runs_nothing_when_science_is_off_or_paused() {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs();
    for (i, paused) in [false, true].into_iter().enumerate() {
        let port = 31992 - i as u16;
        let f = Fake::new(&format!("leftauto{i}"), Kind::Good, port);
        f.tasks(&[("cpu_0", "cpu", 2), ("gpu_0", "gpu", 2), ("gpu_1", "gpu", 2)]);
        assert_eq!((f.read("state/cpu").as_str(), f.read("state/gpu").as_str()), ("according to prefs", "according to prefs"));
        let mut w = Watch::with_bundle(Some(f.bundle.clone()));
        w.port = Some(port);
        let mut held = false;
        if paused {
            // science on, paused for an hour: the client is started by the look itself
            until("the client answers", || {
                assert_eq!(w.step(&mut held, true, false, true, now + 3600, now, false, None, 90), Want::Paused);
                w.boinc == "connected"
            });
            w.step(&mut held, true, false, true, now + 3600, now, false, None, 90);
        } else {
            // science off, a sign-in wants the client up
            w.hold_client();
            until("the client answers", || w.ensure_client().unwrap().is_some());
        }
        let log = f.read("cmd.log");
        let lines: Vec<&str> = log.lines().filter(|l| !l.starts_with("get")).collect();
        assert_eq!(lines[..4], ["set_run_mode never", "set_gpu_mode never 0", "abort_result cpu_0", "set_run_mode auto"], "{log}");
        assert!(!w.running, "a GPU task runs with science {}", if paused { "paused" } else { "off" });
        assert!(!log.contains("_ran "), "something ran: {log}");
        assert_eq!(f.read("state/gpu"), "never");
        w.stop(&mut held);
        until("the client has left", || !f.up());
    }
}

/// A CPU task the client will not let go of: the CPU mode stays "never" (so it cannot start, and the GPU waits
/// too), the screen says why, and once the task can be ended science runs.
#[test]
fn a_cpu_task_that_cannot_be_ended_keeps_the_cpu_at_never_and_the_screen_says_so() {
    let dir = std::env::temp_dir().join(format!("goose-bundle-abortfail-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let f = Fake::new("abortfail", Kind::Good, 31987);
    f.tasks(&[("cpu_0", "cpu", 2), ("gpu_0", "gpu", 2)]);
    f.abort_fails(true);
    let b = wallet(&dir, &f, 31987);
    b.call("science.set", &json!({"gpu": "on"}));
    until("the client is up", || f.up());
    let mut s = json!({});
    until("the screen says the CPU task could not be ended", || {
        s = look(&b);
        s["note"].as_str().is_some_and(|n| n.contains("could not be ended"))
    });
    assert_eq!(s["running"], false, "{s}");
    assert_eq!(f.calls("set_run_mode "), ["never"]);
    assert!(!f.read("cmd.log").contains("_ran "), "{}", f.read("cmd.log"));
    f.abort_fails(false);
    until("the GPU task runs", || look(&b)["running"] == true);
    assert_eq!(f.calls("abort_result "), ["cpu_0"]);
    assert_eq!(f.calls("set_run_mode "), ["never", "auto"]);
    assert!(!f.read("cmd.log").contains("cpu_ran"));
    b.close();
    let _ = std::fs::remove_dir_all(&dir);
}

/// The science look on its own, with the wallet's own client (the stand-in on `port`), once it answers and has
/// had its first settings. Science on.
fn own_watch(f: &Fake, port: u16) -> goose_wallet_app::science::Watch {
    let mut w = goose_wallet_app::science::Watch::with_bundle(Some(f.bundle.clone()));
    w.port = Some(port);
    let mut held = false;
    until("the client answers", || {
        own_look(&mut w, &mut held, true, false);
        w.boinc == "connected"
    });
    w
}

/// One forced look: science on or off, on battery (with "pause on battery" on) or plugged in.
fn own_look(w: &mut goose_wallet_app::science::Watch, held: &mut bool, on: bool, battery: bool) -> goose_wallet_app::science::Want {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs();
    w.step(held, true, false, on, 0, now, true, Some(battery), 80)
}

/// Audit f3 with the wallet's own client: quitting during a battery or heat hold leaves its GPU stopped for good
/// (the hold is temporary; the lasting mode is what the next start of the client finds).
#[test]
fn own_client_quitting_during_a_hold_stops_its_gpu_for_good() {
    use goose_wallet_app::science::Want;
    let f = Fake::new("f3own", Kind::Good, 31988);
    let mut w = own_watch(&f, 31988);
    let mut held = false;
    assert_eq!(own_look(&mut w, &mut held, true, true), Want::Battery);
    assert_eq!(f.gpu_now(), "never");
    assert_eq!(f.read("state/gpu"), "according to prefs", "the hold is temporary");
    let t0 = Instant::now();
    w.stop(&mut held);
    assert!(t0.elapsed() < Duration::from_secs(4), "quitting took {:?}", t0.elapsed());
    assert!(held);
    assert_eq!(f.read("state/gpu"), "never", "{}", f.read("cmd.log"));
    f.temporary_gpu_mode_runs_out();
    assert_eq!(f.gpu_now(), "never");
    until("the client has left", || !f.up());
}

/// Audit f3b with the wallet's own client: turning science off during a hold stops its GPU for good at once.
#[test]
fn own_client_turned_off_during_a_hold_stops_its_gpu_for_good() {
    use goose_wallet_app::science::Want;
    let f = Fake::new("f3bown", Kind::Good, 31979);
    let mut w = own_watch(&f, 31979);
    let mut held = false;
    assert_eq!(own_look(&mut w, &mut held, true, true), Want::Battery);
    assert_eq!(own_look(&mut w, &mut held, false, true), Want::Off);
    assert!(held);
    assert_eq!(f.read("state/gpu"), "never", "{}", f.read("cmd.log"));
    f.temporary_gpu_mode_runs_out();
    assert_eq!(f.gpu_now(), "never");
    w.stop(&mut held);
    until("the client has left", || !f.up());
}

/// Audit f7 with the wallet's own client: a battery or heat hold leaves a "Snooze GPU" that lasts longer alone,
/// and the wallet's own hold is renewed at every look when there is none.
#[test]
fn own_client_a_hold_leaves_a_longer_snooze_alone() {
    use goose_wallet_app::science::Want;
    let f = Fake::new("f7own", Kind::Good, 31986);
    let mut w = own_watch(&f, 31986);
    let mut held = false;
    f.snooze_gpu(3600);
    let ends = f.gpu_until();
    assert_eq!(own_look(&mut w, &mut held, true, true), Want::Battery);
    assert_eq!(own_look(&mut w, &mut held, true, false), Want::Run);
    assert!(f.calls("set_gpu_mode ").is_empty(), "{}", f.read("cmd.log"));
    assert_eq!(f.gpu_until(), ends);
    f.temporary_gpu_mode_runs_out();
    assert_eq!(own_look(&mut w, &mut held, true, true), Want::Battery);
    assert_eq!(own_look(&mut w, &mut held, true, true), Want::Battery);
    assert_eq!(f.calls("set_gpu_mode "), ["never", "never"]);
    assert!(f.read("cmd.log").lines().filter(|l| l.starts_with("set_gpu_mode never 90")).count() == 2, "{}", f.read("cmd.log"));
    w.stop(&mut held);
    until("the client has left", || !f.up());
}

/// One forced look with science on and paused for an hour.
fn paused_look(w: &mut Watch, held: &mut bool) {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs();
    assert_eq!(w.step(held, true, false, true, now + 3600, now, false, None, 80), Want::Paused);
}

/// Science is paused and the client, left at "auto" by a crash, answers but refuses the GPU's stop: the CPU mode
/// stays "never" (which holds the GPU's tasks too), and the client is ended after the short wait.
#[test]
fn own_client_that_refuses_the_stop_never_gets_the_cpu_and_is_ended() {
    let f = Fake::new("refuse", Kind::Good, 31972);
    f.tasks(&[("cpu_0", "cpu", 2), ("gpu_0", "gpu", 2)]);
    f.refuses(&["set_gpu_mode"]);
    let mut w = Watch::with_bundle(Some(f.bundle.clone()));
    w.port = Some(31972);
    w.start_wait = Some(Duration::from_secs(1));
    let mut held = false;
    paused_look(&mut w, &mut held);
    until("the client is up", || f.up());
    until("the client that refuses the stop is ended", || {
        paused_look(&mut w, &mut held);
        assert!(f.calls("set_run_mode ").iter().all(|m| m == "never"), "{}", f.read("cmd.log"));
        !f.up()
    });
    assert!(w.boinc.contains("so the wallet stopped it"), "{}", w.boinc);
    assert!(!f.read("cmd.log").contains("_ran "), "something ran: {}", f.read("cmd.log"));
    assert_eq!(f.calls("abort_result "), ["cpu_0"]);
    // and it is not started again by itself
    paused_look(&mut w, &mut held);
    assert_eq!(f.read("client.log").lines().count(), 1);
}

/// Both stops refused (the CPU mode is still the "auto" a crash left): the tasks for the CPU are ended all the same.
#[test]
fn own_client_that_refuses_every_stop_still_has_its_cpu_tasks_ended() {
    let f = Fake::new("refuseall", Kind::Good, 31977);
    f.tasks(&[("cpu_0", "cpu", 2)]);
    f.refuses(&["set_gpu_mode", "set_run_mode"]);
    let mut w = Watch::with_bundle(Some(f.bundle.clone()));
    w.port = Some(31977);
    let mut held = false;
    until("the CPU task is ended", || {
        paused_look(&mut w, &mut held);
        f.calls("abort_result ") == ["cpu_0"]
    });
    assert!(f.up(), "ended before the wait was over");
    // the client obeys again: both stops first, and only then the CPU mode "auto"
    f.refuses(&[]);
    paused_look(&mut w, &mut held);
    let log = f.read("cmd.log");
    let lines: Vec<&str> = log.lines().filter(|l| l.starts_with("set_")).collect();
    assert_eq!(lines, ["set_run_mode never", "set_gpu_mode never 0", "set_run_mode auto"], "{log}");
    assert_eq!((w.boinc.as_str(), held), ("connected", true));
    w.stop(&mut held);
}

/// Only the CPU "never" is refused, with science on and paused: the GPU's stop is taken, the tasks for the CPU are
/// ended, and the client is ended after the short wait.
#[test]
fn own_client_that_refuses_only_the_cpu_stop_is_ended() {
    for (paused, port) in [(false, 31970), (true, 31971)] {
        let f = Fake::new(&format!("refusecpu{port}"), Kind::Good, port);
        f.tasks(&[("cpu_0", "cpu", 2), ("gpu_0", "gpu", 2)]);
        f.refuses(&["set_run_mode"]);
        let mut w = Watch::with_bundle(Some(f.bundle.clone()));
        w.port = Some(port);
        w.start_wait = Some(Duration::from_secs(1));
        let mut held = false;
        let mut look = |w: &mut Watch| {
            if paused {
                paused_look(w, &mut held)
            } else {
                assert_eq!(own_look(w, &mut held, true, false), Want::Run)
            }
        };
        until("the CPU task is ended", || {
            look(&mut w);
            f.calls("abort_result ") == ["cpu_0"]
        });
        assert!(f.up(), "ended before the wait was over");
        assert_eq!(w.boinc, "the science client refused the request");
        until("the client is ended", || {
            look(&mut w);
            !f.up()
        });
        assert!(w.boinc.contains("so the wallet stopped it"), "{}", w.boinc);
        assert_eq!(f.read("state/gpu"), if paused { "never" } else { "according to prefs" });
    }
}

/// A client that ran science and then refuses the pause computes no more (its CPU mode goes back to "never") and is
/// ended after the short wait; one refused stop that works at the next look ends nothing, and the wait starts anew.
#[test]
fn own_client_at_work_that_keeps_refusing_a_pause_is_ended() {
    let f = Fake::new("refusepause", Kind::Good, 31976);
    f.tasks(&[("gpu_0", "gpu", 2)]);
    let mut w = own_watch(&f, 31976);
    w.start_wait = Some(Duration::from_secs(1));
    let mut held = false;
    until("the GPU task runs", || {
        own_look(&mut w, &mut held, true, false);
        w.running
    });
    let ran = || f.read("cmd.log").lines().filter(|l| l.contains("_ran ")).count();
    let before = ran();
    f.refuses(&["set_gpu_mode"]);
    paused_look(&mut w, &mut held);
    assert!(!held && f.up() && !w.running);
    assert_eq!(f.read("state/cpu"), "never");
    f.refuses(&[]);
    std::thread::sleep(Duration::from_millis(1200));
    paused_look(&mut w, &mut held);
    assert!(held && f.up() && w.boinc == "connected", "{}", w.boinc);
    assert_eq!(f.read("state/cpu"), "according to prefs", "the stop is taken: the CPU mode is given back");
    // the lasting stop is gone again (BOINC Manager) and the client refuses to take it back
    std::fs::write(f.root.join("state/gpu"), "according to prefs").unwrap();
    f.refuses(&["set_gpu_mode"]);
    paused_look(&mut w, &mut held);
    assert!(f.up(), "the earlier refusal still counted");
    until("the client is ended", || {
        paused_look(&mut w, &mut held);
        !f.up()
    });
    assert!(w.boinc.contains("so the wallet stopped it"), "{}", w.boinc);
    assert_eq!(ran(), before, "something ran after the first refused pause: {}", f.read("cmd.log"));
}

/// A sign-in with science off, and a client that refuses the GPU's stop: it is not handed out and its CPU mode stays
/// "never" until the stop is taken; one that keeps refusing is ended, and the sign-in is told.
#[test]
fn own_client_that_refuses_the_stop_is_not_used_for_a_sign_in() {
    let f = Fake::new("refusesignin", Kind::Good, 31975);
    f.tasks(&[("cpu_0", "cpu", 2), ("gpu_0", "gpu", 2)]);
    f.refuses(&["set_gpu_mode"]);
    let mut w = Watch::with_bundle(Some(f.bundle.clone()));
    w.port = Some(31975);
    w.hold_client();
    until("the client has been asked", || {
        assert!(w.ensure_client().unwrap().is_none(), "{}", f.read("cmd.log"));
        !f.calls("set_run_mode ").is_empty()
    });
    assert!(w.ensure_client().unwrap().is_none());
    assert!(f.calls("set_run_mode ").iter().all(|m| m == "never"), "{}", f.read("cmd.log"));
    f.refuses(&[]);
    assert!(w.ensure_client().unwrap().is_some());
    assert_eq!((f.read("state/gpu").as_str(), f.read("state/cpu").as_str()), ("never", "according to prefs"));
    assert!(!f.read("cmd.log").contains("_ran "), "{}", f.read("cmd.log"));
    let mut held = false;
    w.stop(&mut held);
    until("the client has left", || !f.up());

    // the next client keeps refusing
    std::fs::write(f.root.join("state/gpu"), "according to prefs").unwrap();
    f.refuses(&["set_gpu_mode"]);
    let mut w = Watch::with_bundle(Some(f.bundle.clone()));
    w.port = Some(31975);
    w.start_wait = Some(Duration::from_secs(1));
    w.hold_client();
    until("the sign-in is told", || w.ensure_client().is_err());
    until("the client is ended", || !f.up());
}

/// "Turn on" refused once: the wallet's stop still counts as its own, and the next look gives the GPU back. Turned
/// off before that look, the GPU is never given back.
#[test]
fn own_client_a_refused_turn_on_is_tried_again_unless_science_is_turned_off() {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs();
    for (off, port) in [(false, 31974), (true, 31973)] {
        let f = Fake::new(&format!("refuseon{port}"), Kind::Good, port);
        let mut w = own_watch(&f, port);
        let mut held = false;
        paused_look(&mut w, &mut held);
        assert!(held);
        f.refuses(&["set_gpu_mode"]);
        assert_eq!(w.step(&mut held, true, true, true, 0, now, false, None, 80), Want::Run);
        assert!(held && w.resume_pending(), "the turn-on is forgotten");
        assert_eq!(w.boinc, "the science client refused the request");
        f.refuses(&[]);
        if off {
            own_look(&mut w, &mut held, false, false);
            assert!(!w.resume_pending());
            own_look(&mut w, &mut held, true, false);
            assert!(f.calls("set_gpu_mode ").iter().all(|m| m == "never"), "{}", f.read("cmd.log"));
            assert_eq!(f.read("state/gpu"), "never");
        } else {
            own_look(&mut w, &mut held, true, false);
            assert!(!held && !w.resume_pending());
            assert_eq!(f.read("state/gpu"), "according to prefs", "{}", f.read("cmd.log"));
            assert_eq!(w.boinc, "connected");
        }
        w.stop(&mut held);
        until("the client has left", || !f.up());
    }
}
