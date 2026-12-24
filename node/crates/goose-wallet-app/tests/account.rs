//! Signing in to Kessler@Home on the wallet's own BOINC, with stand-ins for the client (`common`) and the site (Unix):
//! the jobs behind `science.sign_in`, `science.create_account`, `science.sign_out` and `science.join_team`, and what they must never leave
//! behind: the password, its hash and the account key are in no file the wallet writes, no log and no answer.
#![cfg(unix)]

mod common;

use common::{Fake, Kind};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use goose_wallet_app::backend::{Backend, Config, Edition};
use goose_wallet_app::kessler::{passwd_hash, Page, Web};

const EMAIL: &str = "Pilot.Goose@Example.org";
const PASSWORD: &str = "canary-pw-7Qz!x";
const KEY: &str = "00112233445566778899aabbccddeeff";

/// The site: one account, a team that is joined by the form's POST, and a log of every request it saw.
struct Site {
    log: Mutex<Vec<String>>,
    joined: Mutex<bool>,
    /// Whether the team page has a join link (a site that changed its pages has none).
    has_link: bool,
    /// The account's user name, for a test that looks at linking (None: the site says nothing about the account).
    name: Mutex<Option<String>>,
}

impl Web for Site {
    fn get(&self, target: &str, cookie: Option<&str>) -> Result<Page, String> {
        self.log
            .lock()
            .unwrap()
            .push(format!("GET {target} cookie={}", cookie.unwrap_or("-")));
        let page = |body: &str| {
            Ok(Page {
                status: 200,
                body: body.to_string(),
                location: None,
            })
        };
        if let Some(q) = target.strip_prefix("/create_account.php?") {
            // BOINC's create_account.php: the invite code first, then the email; the same email and hash get the same key
            let error = |n: i32, m: &str| page(&format!("<error><error_num>{n}</error_num><error_msg>{m}</error_msg></error>"));
            let arg = |k: &str| q.split('&').find_map(|p| p.strip_prefix(k)).unwrap_or("").to_string();
            if arg("invite_code=") == "off" {
                return error(-1, "Please visit the project web site to create an account, then try again.");
            }
            if arg("invite_code=") != goose_wallet_app::kessler::INVITE {
                return error(-1, "Invalid invitation code");
            }
            assert_eq!(arg("user_name="), "Pilot%20Goose");
            assert_eq!(arg("email_addr="), goose_wallet_app::kessler::urlencode(EMAIL));
            return if arg("passwd_hash=") == passwd_hash(PASSWORD, EMAIL) {
                page(&format!(" <account_out>\n   <authenticator>{KEY}</authenticator>\n</account_out>\n"))
            } else {
                error(-137, "")
            };
        }
        if target.starts_with("/lookup_account.php") {
            let want = format!(
                "email_addr={}&passwd_hash={}",
                goose_wallet_app::kessler::urlencode(EMAIL),
                passwd_hash(PASSWORD, EMAIL)
            );
            return if target.ends_with(&want) {
                page(&format!(
                    "<account_out><authenticator>{KEY}</authenticator></account_out>"
                ))
            } else {
                page("<error><error_num>-206</error_num><error_msg>Bad password</error_msg></error>")
            };
        }
        if let Some(name) = self.name.lock().unwrap().as_deref() {
            if target.starts_with("/am_get_info.php") {
                let n = goose_wallet_app::kessler::urlencode(name);
                return page(&format!("<am_get_info_reply><success/><id>570</id><name>{n}</name></am_get_info_reply>"));
            }
            if target.starts_with("/edit_user_info_form.php") {
                return page("<form method=\"post\" action=\"edit_user_info_action.php\"><input name=\"user_name\" value=\"\"></form>");
            }
        }
        match target {
            "/home.php" if *self.joined.lock().unwrap() => page("<a href=\"team_display.php?teamid=79\">GOOSECOIN</a>"),
            "/home.php" => page("<p>no team</p>"),
            t if t.starts_with("/team_display.php") && self.has_link => page("<a href=\"team_join.php?teamid=79\">Join this team</a>"),
            t if t.starts_with("/team_join.php") => {
                page("<form method=\"post\" action=\"team_join_action.php\"><input type=\"hidden\" name=\"teamid\" value=\"79\"><input type=\"submit\" name=\"submit\" value=\"Yes\"></form>")
            }
            _ => page("<p>nothing</p>"),
        }
    }
    fn post(&self, target: &str, cookie: &str, form: &str) -> Result<Page, String> {
        self.log
            .lock()
            .unwrap()
            .push(format!("POST {target} {form} cookie={cookie}"));
        if let Some(n) = form.strip_prefix("user_name=") {
            let n = n.replace("%20", " ").replace("%5B", "[").replace("%3A", ":").replace("%5D", "]");
            *self.name.lock().unwrap() = Some(n);
        } else {
            *self.joined.lock().unwrap() = true;
        }
        Ok(Page {
            status: 302,
            body: String::new(),
            location: Some("home.php".into()),
        })
    }
}

fn wallet(dir: &Path, f: &Fake, site: Arc<Site>, port: u16) -> Arc<Backend> {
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
    b.set_science_web(site);
    b
}

fn site(has_link: bool) -> Arc<Site> {
    Arc::new(Site {
        log: Mutex::new(vec![]),
        joined: Mutex::new(false),
        has_link,
        name: Mutex::new(None),
    })
}

/// Reads `science.status` until `account` is not "working" (the job's end), as the screens do.
fn finish(b: &Backend) -> Value {
    let end = Instant::now() + Duration::from_secs(20);
    loop {
        let s = b.call("science.status", &json!({}));
        if s["account"] != "working" {
            return s;
        }
        assert!(Instant::now() < end, "the job did not end: {s}");
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// Waits for `f`, up to 15 s. A wait on the client leaving drives the science look itself (the app's science thread
/// does that every second): the look that ends the client can come before the job lets go of it, and then no
/// later look would come in the test, which made it time out now and then.
fn until(what: &str, mut f: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(15);
    while !f() {
        assert!(Instant::now() < end, "timed out: {what}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn files_under(d: &Path, out: &mut Vec<PathBuf>) {
    if let Ok(rd) = std::fs::read_dir(d) {
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                files_under(&p, out);
            } else {
                out.push(p);
            }
        }
    }
}

#[test]
fn signing_in_signs_out_and_leaves_no_secret_behind() {
    let dir = std::env::temp_dir().join(format!("goose-account-wallet-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let f = Fake::new("flow", Kind::Good, 31990);
    let site = site(true);
    let b = wallet(&dir, &f, site.clone(), 31990);
    let s = b.call("science.status", &json!({}));
    assert_eq!(
        (s["client"].as_str(), s["account"].as_str(), s["team_state"].as_str()),
        (Some("bundled"), Some("none"), Some("unknown")),
        "{s}"
    );

    // refused at once: an empty field
    assert_eq!(
        b.call("science.sign_in", &json!({"email": "", "password": "x"}))["ok"],
        false
    );
    assert_eq!(
        b.call("science.sign_in", &json!({"email": EMAIL, "password": ""}))["ok"],
        false
    );

    // a wrong password ends as "failed", in words that do not repeat what was typed
    let r = b.call(
        "science.sign_in",
        &json!({"email": EMAIL, "password": "not the password"}),
    );
    assert_eq!(r["ok"], true, "{r}");
    let s = finish(&b);
    assert_eq!(s["account"], "failed", "{s}");
    assert_eq!(s["setup_note"], "Kessler@Home says the password is wrong.");
    assert!(
        !f.read("cmd.log").contains("project_attach"),
        "nothing is handed to BOINC for a wrong password"
    );

    // the right one: the client starts, the key is handed over, the team is joined, the client leaves (science is off)
    f.slow_attach();
    let r = b.call("science.sign_in", &json!({"email": EMAIL, "password": PASSWORD}));
    assert_eq!(r["ok"], true, "{r}");
    assert_eq!(r["account"], "working", "answers at once with the job running: {r}");
    // a second one while it runs is refused
    let again = b.call("science.sign_in", &json!({"email": EMAIL, "password": PASSWORD}));
    assert_eq!(again["ok"], false, "{again}");
    let s = finish(&b);
    assert_eq!(
        (s["account"].as_str(), s["team_state"].as_str()),
        (Some("signed in"), Some("joined")),
        "{s}"
    );
    assert_eq!(s["setup_note"], "");
    assert_eq!(s["gpu"], "off", "signing in does not turn science on");
    until("the client has left", || {
        b.science_tick();
        !f.up()
    });
    assert_eq!(f.read("state/gpu"), "never");
    let s = b.call("science.status", &json!({}));
    assert_eq!(
        s["account"], "signed in",
        "still signed in with the client stopped: {s}"
    );

    // the site saw the hash (BOINC's own login) and the key as the cookie, and the form was posted once
    let log = site.log.lock().unwrap().join("\n");
    assert!(
        log.contains(&format!("passwd_hash={}", passwd_hash(PASSWORD, EMAIL))),
        "{log}"
    );
    assert_eq!(log.matches("POST ").count(), 1, "{log}");
    assert!(log.contains(&format!("cookie={KEY}")));

    // nothing the wallet wrote, logged or answered holds the password or its hash; the key is only where BOINC keeps it
    let hash = passwd_hash(PASSWORD, EMAIL);
    let mut files = vec![];
    files_under(&dir, &mut files);
    for p in &files {
        let text = String::from_utf8_lossy(&std::fs::read(p).unwrap()).to_string();
        for secret in [PASSWORD, hash.as_str(), KEY] {
            assert!(!text.contains(secret), "{} holds a secret", p.display());
        }
    }
    for secret in [PASSWORD, hash.as_str()] {
        assert!(!f.read("cmd.log").contains(secret) && !f.read("client.log").contains(secret));
        assert!(!log.contains(&format!("cookie={secret}")) && !log.replace(&hash, "").contains(secret));
    }
    assert!(!f.read("client.log").contains(KEY));
    for s in [&s, &r, &b.call("settings.get", &json!({}))] {
        let t = s.to_string();
        assert!(!t.contains(PASSWORD) && !t.contains(KEY) && !t.contains(&hash), "{t}");
    }

    // the person turns science on: the client comes back, still signed in
    let s = b.call("science.set", &json!({"gpu": "on"}));
    assert_eq!(s["gpu"], "on");
    until("up again", || f.up());
    until("it names the account", || {
        b.call("science.status", &json!({}))["account_name"] == "Pilot Goose"
    });

    // signing out: science off, the account is let go of, the client leaves
    let r = b.call("science.sign_out", &json!({}));
    assert_eq!(r["ok"], true, "{r}");
    let s = finish(&b);
    assert_eq!(
        (s["account"].as_str(), s["gpu"].as_str(), s["account_name"].is_null()),
        (Some("none"), Some("off"), true),
        "{s}\n{}",
        f.read("cmd.log")
    );
    until("the client has left", || {
        b.science_tick();
        !f.up()
    });
    assert!(
        !f.bundle.data.join("account_kesslerathome.org.xml").exists(),
        "the key is gone from the client's folder"
    );
    b.close();
    let _ = std::fs::remove_dir_all(&dir);
}

/// Issue 104: a new account from the wallet. What will not do is refused before anything is sent; a no from the
/// project ends in words, with nothing handed to BOINC and nothing else tried; a yes goes on as a sign-in does.
#[test]
fn a_new_account_is_made_signed_in_to_and_leaves_no_secret_behind() {
    let dir = std::env::temp_dir().join(format!("goose-account-new-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let f = Fake::new("new", Kind::Good, 31987);
    let site = site(true);
    let b = wallet(&dir, &f, site.clone(), 31987);
    let invite = b.call("app.info", &json!({}))["kessler_invite"].as_str().unwrap().to_string();
    let ask = |name: &str, email: &str, pw: &str, invite: &str| {
        b.call("science.create_account", &json!({"name": name, "email": email, "password": pw, "invite": invite}))
    };

    for (n, e, p, i) in [
        ("", EMAIL, PASSWORD, invite.as_str()),
        ("Pilot Goose", "no at sign", PASSWORD, invite.as_str()),
        ("Pilot Goose", EMAIL, "short", invite.as_str()),
        ("Pilot Goose", EMAIL, PASSWORD, ""),
    ] {
        let r = ask(n, e, p, i);
        assert_eq!(r["ok"], false, "{r}");
        assert!(!r.to_string().contains(p), "{r}");
    }
    assert!(site.log.lock().unwrap().is_empty(), "nothing was sent");

    // the project says no: a wrong invite code, an email that is taken, the call switched off
    for (pw, i, words) in [
        (PASSWORD, "old-code", "invite code"),
        ("another password", invite.as_str(), "sign in instead"),
        (PASSWORD, "off", "sign up on its web site"),
    ] {
        let before = site.log.lock().unwrap().len();
        let r = ask("Pilot Goose", EMAIL, pw, i);
        assert_eq!(r["ok"], true, "{r}");
        let s = finish(&b);
        assert_eq!(s["account"], "failed", "{s}");
        assert!(s["setup_note"].as_str().unwrap().contains(words), "{s}");
        assert_eq!(site.log.lock().unwrap().len(), before + 1, "a no is final: one request, nothing else tried");
    }
    assert!(!f.read("cmd.log").contains("project_attach"), "nothing is handed to BOINC");

    // a yes: signed in, on the team, science still off
    f.slow_attach();
    let r = ask(" Pilot Goose ", EMAIL, PASSWORD, &invite);
    assert_eq!(r["account"], "working", "answers at once with the job running: {r}");
    let s = finish(&b);
    assert_eq!((s["account"].as_str(), s["team_state"].as_str()), (Some("signed in"), Some("joined")), "{s}");
    assert_eq!((s["setup_note"].as_str(), s["gpu"].as_str()), (Some(""), Some("off")), "{s}");
    // a second one while signed in is refused
    let again = ask("Pilot Goose", EMAIL, PASSWORD, &invite);
    assert!(again["ok"] == false && again["error"].as_str().unwrap().contains("signed in"), "{again}");

    // the password went out only as BOINC's hash, and neither it nor the key stayed anywhere
    let hash = passwd_hash(PASSWORD, EMAIL);
    let log = site.log.lock().unwrap().join("\n");
    assert!(log.contains(&hash) && !log.contains(PASSWORD), "{log}");
    until("the client has left", || {
        b.science_tick();
        !f.up()
    });
    let mut files = vec![];
    files_under(&dir, &mut files);
    for p in &files {
        let text = String::from_utf8_lossy(&std::fs::read(p).unwrap()).to_string();
        for secret in [PASSWORD, hash.as_str(), KEY, EMAIL] {
            assert!(!text.contains(secret), "{} holds a secret", p.display());
        }
    }
    for secret in [PASSWORD, hash.as_str(), EMAIL] {
        assert!(!f.read("cmd.log").contains(secret) && !f.read("client.log").contains(secret));
    }
    for a in [&r, &s, &again] {
        let t = a.to_string();
        assert!(!t.contains(PASSWORD) && !t.contains(KEY) && !t.contains(&hash), "{t}");
    }
    b.close();
    let _ = std::fs::remove_dir_all(&dir);
}

/// The science client cannot start: the wallet could not sign in to a new account, so it makes none.
#[test]
fn no_account_is_made_when_the_client_cannot_start() {
    let dir = std::env::temp_dir().join(format!("goose-account-made-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let f = Fake::new("made", Kind::Good, 31986);
    let site = site(true);
    let b = wallet(&dir, &f, site.clone(), 31986);
    std::fs::create_dir_all(f.bundle.data.join("gui_rpc_auth.cfg/x")).unwrap(); // its password file cannot be written
    let r = b.call(
        "science.create_account",
        &json!({"name": "Pilot Goose", "email": EMAIL, "password": PASSWORD, "invite": goose_wallet_app::kessler::INVITE}),
    );
    assert_eq!(r["ok"], true, "{r}");
    let s = finish(&b);
    assert_eq!(s["account"], "failed", "{s}");
    assert!(s["setup_note"].as_str().unwrap().contains("science client's password"), "says why: {s}");
    assert!(site.log.lock().unwrap().is_empty(), "nothing was asked of Kessler@Home");
    b.close();
    let _ = std::fs::remove_dir_all(&dir);
}

/// A wallet is paid by one Kessler user at most: with one linked or asked for, a second account is refused with
/// nothing sent. With none, the new account is linked by itself: this wallet's code is in its name.
#[cfg_attr(target_os = "macos", ignore = "macOS: the stand-in client is flaky there (issue 157)")]
#[test]
fn a_new_account_is_linked_and_never_made_for_a_wallet_that_has_one() {
    let dir = std::env::temp_dir().join(format!("goose-account-newlink-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let f = Fake::new("newlink", Kind::Good, 31985);
    let site = site(true);
    *site.name.lock().unwrap() = Some("Pilot Goose".into());
    let b = wallet(&dir, &f, site.clone(), 31985);
    assert_eq!(b.call("wallet.create", &json!({"password": null}))["ok"], true);
    let ask = || {
        b.call(
            "science.create_account",
            &json!({"name": "Pilot Goose", "email": EMAIL, "password": PASSWORD, "invite": goose_wallet_app::kessler::INVITE}),
        )
    };

    assert_eq!(b.call("science.link", &json!({"user_id": 4242}))["link"], "waiting for the code");
    assert!(ask()["error"].as_str().unwrap().contains("waiting to be linked"));
    assert_eq!(b.call("science.link", &json!({"user_id": null}))["link"], "none");
    b.set_science_seen(json!({"user_id": "4242", "move_to": null}));
    assert!(ask()["error"].as_str().unwrap().contains("linked"));
    assert!(site.log.lock().unwrap().is_empty(), "nothing was sent");

    b.set_science_seen(Value::Null);
    let r = ask();
    assert_eq!(r["ok"], true, "{r}");
    let s = finish(&b);
    assert_eq!(s["account"], "signed in", "{s}");
    let code = s["code"].as_str().unwrap();
    assert_eq!(site.name.lock().unwrap().as_deref(), Some(format!("Pilot Goose {code}").as_str()));
    b.close();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_team_join_that_fails_does_not_undo_the_sign_in_and_can_be_tried_again() {
    let dir = std::env::temp_dir().join(format!("goose-account-team-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let f = Fake::new("team", Kind::Good, 31989);
    let b = wallet(&dir, &f, site(false), 31989);
    b.call("science.sign_in", &json!({"email": EMAIL, "password": PASSWORD}));
    let s = finish(&b);
    assert_eq!(
        (s["account"].as_str(), s["team_state"].as_str()),
        (Some("signed in"), Some("not joined")),
        "{s}"
    );
    assert!(
        s["setup_note"].as_str().unwrap().contains("join it on the web site"),
        "{s}"
    );
    until("the client has left", || {
        b.science_tick();
        !f.up()
    });
    // trying again reads the key from the client's own folder and asks the site again
    let r = b.call("science.join_team", &json!({}));
    assert_eq!(r["ok"], true, "{r}");
    let s = finish(&b);
    assert_eq!(s["team_state"], "not joined", "{s}");
    b.close();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn without_a_bundled_client_the_commands_are_refused_in_words() {
    let dir = std::env::temp_dir().join(format!("goose-account-none-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let b = Backend::open(Config {
        edition: Some(Edition::Mini),
        data: dir.clone(),
        net: "goosecoin-3-test".into(),
        test_params: vec![],
        genesis_time: None,
        peers: vec![],
        pool_url: Some("http://127.0.0.1:9".into()),
        allow_private_peers: false,
    })
    .unwrap();
    b.set_science_port(31988);
    for (n, a) in [
        ("science.sign_in", json!({"email": "a@b.c", "password": "x"})),
        ("science.create_account", json!({"name": "G", "email": "a@b.c", "password": "sixsix", "invite": "i"})),
        ("science.join_team", json!({})),
        ("science.sign_out", json!({})),
    ] {
        let r = b.call(n, &a);
        assert_eq!(r["ok"], false, "{n}: {r}");
        assert!(
            r["error"].as_str().is_some_and(|e| e.contains("no BOINC of its own")),
            "{n}: {r}"
        );
    }
    let s = b.call("science.status", &json!({}));
    assert_eq!(s["account"], "none");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A client that cannot start (wallet 1.4.0 on Windows: its password file could not be written): signing out
/// answers at once, turns science off whatever happens and ends with words, never a job that hangs. A second
/// sign-out while one runs is refused in words and still leaves science off.
#[test]
fn signing_out_when_the_client_cannot_start_ends_in_words_with_science_off() {
    let dir = std::env::temp_dir().join(format!("goose-account-noclient-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let f = Fake::new("noclient", Kind::Good, 31993);
    let b = wallet(&dir, &f, site(true), 31993);
    // a folder where the password file goes: nothing can be written there, on any system
    std::fs::create_dir_all(f.bundle.data.join("gui_rpc_auth.cfg/x")).unwrap();
    std::fs::write(f.bundle.data.join("account_kesslerathome.org.xml"), "<account/>").unwrap();
    let s = b.call("science.set", &json!({"gpu": "on"}));
    assert!(
        s["boinc"].as_str().unwrap().contains("not a plain file"),
        "the real reason, not just that a file exists: {s}"
    );

    let t = Instant::now();
    let r = b.call("science.sign_out", &json!({}));
    assert!(t.elapsed() < Duration::from_secs(2), "answers at once");
    assert_eq!((r["ok"].as_bool(), r["gpu"].as_str()), (Some(true), Some("off")), "{r}");
    let s = finish(&b);
    assert_eq!(s["gpu"], "off", "{s}");
    assert!(
        s["setup_note"].as_str().unwrap().contains("science client's password"),
        "says why: {s}"
    );
    assert!(!f.up(), "no client was started");

    // science back on, then two sign-outs at once: the second is refused in words, science is off all the same
    b.call("science.set", &json!({"gpu": "on"}));
    b.account_hold_for_test(true);
    let r = b.call("science.sign_out", &json!({}));
    assert_eq!(r["ok"], false, "{r}");
    assert!(r["error"].as_str().unwrap().contains("sign-out is running"), "{r}");
    assert_eq!(b.call("science.status", &json!({}))["gpu"], "off");
    b.account_hold_for_test(false);
    b.close();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn an_installed_boincs_account_is_used_only_when_asked_and_leaves_no_secret_behind() {
    let dir = std::env::temp_dir().join(format!("goose-account-installed-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let f = Fake::new("installed", Kind::Good, 31991);
    let site = site(true);
    let b = wallet(&dir, &f, site.clone(), 31991);

    // no installed BOINC with the account: nothing is offered, and asking changes nothing
    let theirs = dir.join("installed-boinc");
    b.set_installed_dirs(vec![theirs.clone()]);
    let s = b.call("science.status", &json!({}));
    assert_eq!(s["installed_account"], false, "{s}");
    let r = b.call("science.use_installed_account", &json!({}));
    assert_eq!(r["ok"], false, "{r}");

    // a link or a pipe in that place is not an account file: nothing is offered
    std::fs::create_dir_all(&theirs).unwrap();
    let file = theirs.join("account_kesslerathome.org.xml");
    std::os::unix::fs::symlink("/dev/null", &file).unwrap();
    assert_eq!(b.call("science.status", &json!({}))["installed_account"], false);
    std::fs::remove_file(&file).unwrap();

    // a file that is not an account file is offered (it opens) but refused in words when used
    std::fs::write(&file, "<account>nothing here</account>").unwrap();
    assert_eq!(b.call("science.status", &json!({}))["installed_account"], true);
    let r = b.call("science.use_installed_account", &json!({}));
    assert_eq!(r["ok"], true, "{r}");
    let s = finish(&b);
    assert_eq!(s["account"], "failed", "{s}");
    assert_eq!(s["setup_note"], "the Kessler@Home account in your BOINC could not be read");
    assert!(!f.read("cmd.log").contains("project_attach"));

    // a real one: the wallet's own client is given the key, the team is joined; nothing else of BOINC's is touched
    std::fs::write(&file, format!("<account>\n<master_url>https://kesslerathome.org/</master_url>\n<authenticator>{KEY}</authenticator>\n</account>\n")).unwrap();
    let before = std::fs::read(&file).unwrap();
    let r = b.call("science.use_installed_account", &json!({}));
    assert_eq!(r["ok"], true, "{r}");
    let s = finish(&b);
    assert_eq!((s["account"].as_str(), s["team_state"].as_str()), (Some("signed in"), Some("joined")), "{s}");
    assert_eq!(s["gpu"], "off", "using the account does not turn science on");
    assert_eq!(s["installed_account"], false, "signed in: no more asking: {s}");
    assert_eq!(std::fs::read(&file).unwrap(), before, "their BOINC's file is only read");
    assert!(f.read("cmd.log").contains("project_attach"));

    // signed in already: a second account is refused until the person signs out
    let r = b.call("science.use_installed_account", &json!({}));
    assert_eq!(r["ok"], false, "{r}");

    // the key is where BOINC keeps it, in no answer and in no file the wallet wrote
    let mut files = vec![];
    files_under(&dir, &mut files);
    for p in files.iter().filter(|p| !p.starts_with(&theirs) && p.file_name().is_none_or(|n| n != "account_kesslerathome.org.xml")) {
        let text = String::from_utf8_lossy(&std::fs::read(p).unwrap()).to_string();
        assert!(!text.contains(KEY), "{} holds the key", p.display());
    }
    for v in [&s, &r, &b.call("settings.get", &json!({}))] {
        assert!(!v.to_string().contains(KEY));
    }
    assert!(!f.read("client.log").contains(KEY));
    let _ = std::fs::remove_dir_all(&dir);
}

/// A pasted account key signs in like the one read from a BOINC account file: format checked at once, the key is
/// in no error, answer or file the wallet writes.
#[test]
fn a_pasted_account_key_signs_in_and_is_kept_nowhere() {
    let dir = std::env::temp_dir().join(format!("goose-app-pastekey-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let f = Fake::new("pastekey", Kind::Good, 31992);
    let site = site(true);
    let b = wallet(&dir, &f, site.clone(), 31992);

    // refused at once, and the refusal does not repeat what was typed
    for bad in ["", "   ", "not a key", "570_xyz", "570_00112233445566778899aabbccddee"] {
        let r = b.call("science.sign_in_key", &json!({"key": bad}));
        assert_eq!(r["ok"], false, "{r}");
        if !bad.trim().is_empty() {
            assert!(!r.to_string().contains(bad), "{r}");
        }
    }
    assert!(!f.read("cmd.log").contains("project_attach"));

    // the form the Kessler site shows: user id, underscore, 32 hex digits (whitespace around it is dropped)
    let pasted = format!("  570_{KEY}\n");
    f.slow_attach();
    let r = b.call("science.sign_in_key", &json!({"key": pasted}));
    assert_eq!(r["ok"], true, "{r}");
    assert_eq!(r["account"], "working", "{r}");
    let again = b.call("science.sign_in_key", &json!({"key": KEY}));
    assert_eq!(again["ok"], false, "one at a time: {again}");
    let s = finish(&b);
    assert_eq!((s["account"].as_str(), s["team_state"].as_str()), (Some("signed in"), Some("joined")), "{s}");
    assert_eq!(s["gpu"], "off", "signing in does not turn science on");
    assert!(f.read("cmd.log").contains("project_attach"));
    assert!(!s.to_string().contains(KEY), "{s}");
    assert!(!f.read("client.log").contains(KEY));

    let mut files = vec![];
    files_under(&dir, &mut files);
    for p in files.iter() {
        let text = String::from_utf8_lossy(&std::fs::read(p).unwrap()).to_string();
        assert!(!text.contains(KEY), "{} holds the key", p.display());
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// With science off the client is asked to leave as soon as a sign-in or sign-out is over, and it takes a moment to
/// go. A job that starts in that moment waits for it to be gone and starts a new one: it never talks to the client
/// that is leaving, which could be gone before the job is done (the job then failed, or waited for a minute).
#[test]
fn a_job_that_starts_while_the_client_is_leaving_gets_a_new_client() {
    let dir = std::env::temp_dir().join(format!("goose-account-leaving-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let f = Fake::new("leaving", Kind::Good, 31977);
    f.slow_leave();
    let b = wallet(&dir, &f, site(true), 31977);
    let sign_in = || b.call("science.sign_in", &json!({"email": EMAIL, "password": PASSWORD}));
    let sign_out = || b.call("science.sign_out", &json!({}));
    let jobs: [(&dyn Fn() -> Value, &str); 4] = [(&sign_in, "signed in"), (&sign_out, "none"), (&sign_in, "signed in"), (&sign_out, "none")];
    for (n, (job, want)) in jobs.into_iter().enumerate() {
        assert_eq!(f.up(), n > 0, "job {n} starts while the client of the one before is still there");
        let r = job();
        assert_eq!(r["ok"], true, "{r}");
        let s = finish(&b);
        assert_eq!((s["account"].as_str(), s["setup_note"].as_str()), (Some(want), Some("")), "job {n}: {s}\n{}", f.read("cmd.log"));
        assert_eq!(f.read("client.log").lines().count(), n + 1, "job {n} was done on the client that was leaving:\n{}", f.read("cmd.log"));
        until("the client is asked to leave", || {
            b.science_tick();
            f.calls("quit").len() == n + 1
        });
    }
    // each client was asked nothing more once it was asked to leave: what comes next is a new one's first setting
    let log = f.read("cmd.log");
    for after in log.split("quit\n").skip(1).filter(|a| !a.is_empty()) {
        assert!(after.starts_with("set_run_mode never"), "{log}");
    }
    b.close();
    let _ = std::fs::remove_dir_all(&dir);
}

/// #106: a link still waiting for the code stops with the sign-out, so the wallet does not keep asking for an account it
/// is no longer signed in to (a sign-in with the wrong account is undone by signing out). A link the chain shows stays.
// the maintainer chose (12-17) to leave this one out on macOS until science comes to the Mac (issue 157, v1.1.0): there it
// sticks at "Signing out" now and then (a timing race with the stand-in client). It runs on Linux and Windows.
#[cfg_attr(target_os = "macos", ignore = "macOS: flaky until science comes to the Mac (issue 157, v1.1.0)")]
#[test]
fn signing_out_stops_a_waiting_link_and_leaves_a_shown_one() {
    let dir = std::env::temp_dir().join(format!("goose-account-unlink-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let f = Fake::new("unlink", Kind::Good, 31978);
    let b = wallet(&dir, &f, site(true), 31978);
    assert_eq!(b.call("wallet.create", &json!({"password": null}))["ok"], true);
    // the chain is not read yet (the node not reached): the sign-out still stops the waiting link
    b.call("science.sign_in", &json!({"email": EMAIL, "password": PASSWORD}));
    assert_eq!(finish(&b)["account"], "signed in");
    let s = b.call("science.link", &json!({"user_id": 4242}));
    assert_eq!((s["link"].as_str(), s["user"].as_str()), (Some("waiting for the code"), Some("4242")), "{s}");

    let r = b.call("science.sign_out", &json!({}));
    assert_eq!(r["ok"], true, "{r}");
    let s = finish(&b);
    assert_eq!((s["account"].as_str(), s["link"].as_str(), s["user"].is_null()), (Some("none"), Some("none"), true), "{s}");
    let v: Value = serde_json::from_slice(&std::fs::read(dir.join("settings.json")).unwrap()).unwrap();
    assert_eq!(v["sci_user"], 0, "nothing is asked for after the sign-out: {v}");
    // the tick does not bring it back while the wallet is signed out
    b.set_science_seen(Value::Null);
    assert_eq!(b.call("science.status", &json!({}))["link"], "none");

    // a link the chain shows is not touched by a sign-out
    b.call("science.sign_in", &json!({"email": EMAIL, "password": PASSWORD}));
    assert_eq!(finish(&b)["account"], "signed in");
    b.set_science_seen(json!({"user_id": "4242", "move_to": null}));
    assert_eq!(b.call("science.link", &json!({"user_id": 4242}))["link"], "linked");
    assert_eq!(b.call("science.sign_out", &json!({}))["ok"], true);
    let s = finish(&b);
    assert_eq!((s["account"].as_str(), s["link"].as_str(), s["user"].as_str()), (Some("none"), Some("linked"), Some("4242")), "{s}");
    let v: Value = serde_json::from_slice(&std::fs::read(dir.join("settings.json")).unwrap()).unwrap();
    assert_eq!(v["sci_user"], 4242, "{v}");
    b.close();
    let _ = std::fs::remove_dir_all(&dir);
}

/// BOINC can take minutes to answer for the first time (#85). Meanwhile the job that waits for it must not keep the
/// science lock: the screens go on, a sign-out is answered at once, and a wallet that is quit in the middle of it
/// closes at once and opens again as if nothing happened.
#[test]
fn the_wallet_goes_on_while_a_job_waits_for_a_slow_client() {
    let dir = std::env::temp_dir().join(format!("goose-account-slow-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let f = Fake::new("slowjob", Kind::Late, 31980);
    // in a thread of its own, so that a call that hangs fails the test in words
    let quick = |what: &str, b: &Arc<Backend>, method: &'static str, args: Value| {
        let (b, (tx, rx)) = (b.clone(), std::sync::mpsc::channel());
        std::thread::spawn(move || tx.send(b.call(method, &args)));
        rx.recv_timeout(Duration::from_secs(3)).unwrap_or_else(|_| panic!("{what}: no answer for 3 seconds"))
    };
    let quit = |b: Arc<Backend>| {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            b.close();
            drop(b);
            tx.send(())
        });
        rx.recv_timeout(Duration::from_secs(5)).expect("the wallet does not close");
    };
    let new = json!({"name": "Pilot Goose", "email": EMAIL, "password": PASSWORD, "invite": goose_wallet_app::kessler::INVITE});

    // a new account: the screens are answered all the way, and say what is going on
    let b = wallet(&dir, &f, site(true), 31980);
    let r = quick("create", &b, "science.create_account", new);
    assert_eq!((r["ok"].as_bool(), r["account"].as_str()), (Some(true), Some("working")), "{r}");
    until("the client is up", || f.up());
    for _ in 0..5 {
        let s = quick("status during a new account", &b, "science.status", json!({}));
        assert_eq!((s["account"].as_str(), s["setup_note"].as_str()), (Some("working"), Some("Starting the science client...")), "{s}");
        std::thread::sleep(Duration::from_millis(200));
    }
    f.answers(true);
    assert_eq!(finish(&b)["account"], "signed in");
    until("the client has left", || {
        b.science_tick();
        !f.up()
    });

    // signing out needs the client again, and it is slow again
    f.answers(false);
    let r = quick("sign-out", &b, "science.sign_out", json!({}));
    assert_eq!((r["ok"].as_bool(), r["account"].as_str()), (Some(true), Some("working")), "{r}");
    until("the client is up again", || f.up());
    let s = quick("status during a sign-out", &b, "science.status", json!({}));
    assert_eq!(s["account"], "working", "{s}");

    // the person closes the wallet there
    quit(b);
    until("nothing is left running", || !f.up());

    // it opens again: not out yet, so still signed in, and signing out works
    f.answers(true);
    let b = wallet(&dir, &f, site(true), 31980);
    let s = quick("status after the restart", &b, "science.status", json!({}));
    assert_eq!((s["account"].as_str(), s["gpu"].as_str()), (Some("signed in"), Some("off")), "{s}");
    let r = quick("the second sign-out", &b, "science.sign_out", json!({}));
    assert_eq!(r["ok"], true, "{r}");
    assert_eq!(finish(&b)["account"], "none");
    quit(b);
    let _ = std::fs::remove_dir_all(&dir);
}
