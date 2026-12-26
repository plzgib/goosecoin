//! A settings.json that is there but cannot be read: the wallet must not go on as if the person had chosen nothing.
//! The file stays as it is, nothing goes out (a proxy may be missing), nothing mines, and only the person's own look
//! at Settings ends that. The proxy is one setting for the whole program: the tests here take turns.

use serde_json::{json, Value};
use std::io::Read;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use goose_node::net::client;
use goose_wallet_app::backend::{Backend, Config, Edition, MAIN_POOL};

static ONE: Mutex<()> = Mutex::new(());

fn turn() -> MutexGuard<'static, ()> {
    ONE.lock().unwrap_or_else(|e| e.into_inner())
}

/// A pool address that is not this machine and that no network routes (RFC 5737): only a proxy could reach it.
const POOL: &str = "http://192.0.2.1:9";

fn cfg(dir: &Path, net: &str, pool: Option<&str>) -> Config {
    Config {
        edition: None,
        data: dir.to_path_buf(),
        net: net.into(),
        test_params: vec![],
        genesis_time: None,
        peers: vec![],
        pool_url: pool.map(str::to_string),
        allow_private_peers: true,
    }
}

fn quiet(b: Arc<Backend>) -> Arc<Backend> {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    b.set_science_port(l.local_addr().unwrap().port());
    b
}

fn open(dir: &Path) -> Arc<Backend> {
    quiet(Backend::open(cfg(dir, "goosecoin-3-test", Some(POOL))).unwrap())
}

fn tmp(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("goose-settings-unread-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// A proxy on this machine that counts who calls it and hangs up.
fn proxy() -> (String, Arc<AtomicU64>) {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let text = format!("socks5://127.0.0.1:{}", l.local_addr().unwrap().port());
    let calls = Arc::new(AtomicU64::new(0));
    let n = calls.clone();
    std::thread::spawn(move || {
        for mut c in l.incoming().flatten() {
            n.fetch_add(1, Ordering::SeqCst);
            let _ = c.read(&mut [0u8; 64]);
        }
    });
    (text, calls)
}

fn get(b: &Backend) -> Value {
    b.call("settings.get", &json!({}))
}

fn err(r: &Value) -> String {
    assert_eq!(r["ok"], false, "{r}");
    r["error"].as_str().unwrap().to_string()
}

fn kept(dir: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(dir)
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.file_name().unwrap().to_string_lossy().starts_with("settings.json.damaged-"))
        .collect();
    v.sort();
    v
}

/// The person's settings: a proxy, the idle lock on, mining at the start as told. With a wallet, closed again.
fn person(dir: &Path, px: &str, start_mining: bool) -> Vec<u8> {
    let b = open(dir);
    let r = b.call("settings.set", &json!({"proxy": px, "idle_lock": true, "start_mining": start_mining}));
    assert_eq!(r["ok"], true, "{r}");
    assert_eq!(b.call("wallet.create", &json!({"password": "a long password"}))["ok"], true);
    b.close();
    std::fs::read(dir.join("settings.json")).unwrap()
}

/// The three things a damaged file must never lead to, together: what was in it is lost, the wallet mines at the
/// start though the person had turned that off, and it goes on without the proxy.
#[test]
fn a_damaged_file_is_not_written_over_and_starts_no_mining() {
    let _turn = turn();
    let (px, _) = proxy();
    let dir = tmp("three");
    let good = person(&dir, &px, false);
    let bad = &good[..good.len() / 2];
    std::fs::write(dir.join("settings.json"), bad).unwrap();
    client::set_proxy(None);
    let b = open(&dir);
    assert_eq!(b.call("wallet.unlock", &json!({"password": "a long password"}))["ok"], true);
    let mining = get(&b)["start_mining"].clone();
    let e = err(&b.call("chain.status", &json!({})));
    b.close();
    let same = std::fs::read(dir.join("settings.json")).unwrap() == bad;
    let _ = std::fs::remove_dir_all(&dir);
    client::set_proxy(None);
    assert_eq!((same, mining, e.contains("offline")), (true, json!(false), true), "{e}");
}

/// Nobody knows what the person had chosen: a wallet without a password does not open by itself either, not by the switch
/// that was on and not after an update.
#[test]
fn a_damaged_file_opens_no_wallet_by_itself() {
    let _turn = turn();
    let dir = tmp("alone");
    let b = open(&dir);
    assert_eq!(b.call("wallet.create", &json!({"password": null}))["ok"], true);
    assert_eq!(b.call("settings.set", &json!({"open_alone": true}))["open_alone"], true);
    b.close();
    let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs();
    std::fs::write(dir.join("restart.json"), json!({"time": t, "mining": true, "science": false}).to_string()).unwrap();
    std::fs::write(dir.join("settings.json"), "{").unwrap();
    let b = open(&dir);
    let (wallet, on) = (b.call("app.info", &json!({}))["wallet"].clone(), b.call("mining.status", &json!({}))["on"].clone());
    b.close();
    client::set_proxy(None);
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!((wallet, on), (json!("locked"), json!(false)));
}

#[test]
fn a_damaged_file_stays_and_the_wallet_waits_offline_for_the_person() {
    let _turn = turn();
    let (px, calls) = proxy();
    let cut = |good: &[u8]| good[..good.len() / 2].to_vec();
    let zeros = |good: &[u8]| vec![0u8; good.len()];
    let empty = |_: &[u8]| Vec::new();
    let big = |good: &[u8]| [good, &vec![b' '; 1 << 20][..]].concat();
    let not_text = |_: &[u8]| br#"{"proxy": ["socks5://127.0.0.1:9050"], "start_mining": true}"#.to_vec();
    type Damage<'a> = &'a dyn Fn(&[u8]) -> Vec<u8>;
    let ways: [(&str, Damage); 5] =
        [("cut", &cut), ("zeros", &zeros), ("empty", &empty), ("big", &big), ("proxy", &not_text)];
    for (way, damage) in ways {
        let dir = tmp(way);
        let bad = damage(&person(&dir, &px, true));
        let file = dir.join("settings.json");
        std::fs::write(&file, &bad).unwrap();
        // a restart into an update asks for mining too: not with settings nobody knows
        let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs();
        std::fs::write(dir.join("restart.json"), json!({"time": t, "mining": true, "science": true}).to_string()).unwrap();

        let b = open(&dir);
        assert!(client::closed(), "{way}: the way out is open");
        assert_eq!(b.call("app.info", &json!({}))["settings_unread"], true);
        let s = get(&b);
        assert!(s["unread"].as_str().unwrap().contains("settings.json"), "{way}: {s}");
        assert_eq!((&s["proxy"], &s["start_mining"]), (&json!(""), &json!(false)), "{way}");
        // opening the wallet starts nothing, and nothing goes out, by a proxy or without one
        calls.store(0, Ordering::SeqCst);
        assert_eq!(b.call("wallet.unlock", &json!({"password": "a long password"}))["ok"], true);
        assert_eq!(b.call("mining.status", &json!({}))["on"], false, "{way}");
        assert!(err(&b.call("chain.status", &json!({}))).contains("offline"), "{way}");
        assert!(err(&b.call("mining.set", &json!({"on": true}))).contains("look at Settings"), "{way}");
        assert!(err(&b.call("science.set", &json!({"gpu": "on"}))).contains("look at Settings"), "{way}");
        // the wallet's own saves, a changed setting and the quit write nothing
        assert_eq!(b.call("settings.set", &json!({"language": "fr", "proxy": px}))["ok"], true);
        assert!(client::closed() && b.tray_hint_due(), "{way}: a proxy typed is not yet the go-ahead");
        assert_eq!(calls.load(Ordering::SeqCst), 0, "{way}");
        b.close();
        assert_eq!(std::fs::read(&file).unwrap(), bad, "{way}: written over");
        // the next start is the same, until the person has looked
        let b = open(&dir);
        assert!(get(&b)["unread"].is_string(), "{way}");
        assert!(err(&b.call("settings.set", &json!({"proxy": "nope", "checked": true}))).contains("proxy"));
        assert!(client::closed() && get(&b)["unread"].is_string(), "{way}: a refused call changes nothing");
        let s = b.call("settings.set", &json!({"proxy": px, "checked": true}));
        assert_eq!((&s["ok"], &s["unread"], &s["proxy"]), (&json!(true), &Value::Null, &json!(px)), "{way}: {s}");
        assert_eq!(b.call("app.info", &json!({}))["settings_unread"], false);
        assert!(!client::closed(), "{way}");
        assert_eq!(client::proxy(), client::Proxy::parse(&px).ok(), "{way}");
        assert!(!err(&b.call("chain.status", &json!({}))).contains("offline"), "{way}");
        assert!(calls.load(Ordering::SeqCst) > 0, "{way}: online again, through the proxy");
        // the damaged file is kept aside as it was, once, and the new one is whole
        let k = kept(&dir);
        assert_eq!(k.len(), 1, "{way}: {k:?}");
        assert_eq!(std::fs::read(&k[0]).unwrap(), bad, "{way}");
        b.close();
        let b = open(&dir);
        let s = get(&b);
        assert_eq!((&s["unread"], &s["proxy"], &s["start_mining"]), (&Value::Null, &json!(px), &json!(false)), "{way}");
        b.close();
        let _ = std::fs::remove_dir_all(&dir);
    }
    client::set_proxy(None);
}

#[test]
fn a_mark_in_front_of_good_settings_is_no_damage() {
    let _turn = turn();
    let (px, _) = proxy();
    let dir = tmp("bom");
    let good = person(&dir, &px, false);
    std::fs::write(dir.join("settings.json"), [&b"\xEF\xBB\xBF"[..], &good].concat()).unwrap();
    let b = open(&dir);
    let s = get(&b);
    assert_eq!((&s["unread"], &s["proxy"], &s["idle_lock"], &s["start_mining"]), (&Value::Null, &json!(px), &json!(true), &json!(false)));
    assert!(!client::closed());
    b.close();
    client::set_proxy(None);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_file_held_by_another_program_is_not_lost() {
    let _turn = turn();
    let (px, _) = proxy();
    let dir = tmp("held");
    let good = person(&dir, &px, false);
    let file = dir.join("settings.json");
    // a folder in the file's place reads as an error on every system, and can be renamed, not written over
    std::fs::remove_file(&file).unwrap();
    std::fs::create_dir(&file).unwrap();
    std::fs::write(file.join("inside"), &good).unwrap();
    let b = open(&dir);
    assert!(client::closed() && get(&b)["unread"].is_string());
    let r = b.call("settings.set", &json!({"proxy": px, "checked": true}));
    assert_eq!(r["unread"], Value::Null, "{r}");
    assert_eq!(std::fs::read(kept(&dir)[0].join("inside")).unwrap(), good, "it has the other name");
    b.close();
    let _ = std::fs::remove_dir_all(&dir);

    // Windows: held with no sharing for a moment, the start waits for it; held for longer, nothing is lost
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        let hold = |f: &Path| std::fs::OpenOptions::new().read(true).share_mode(0).open(f).unwrap();
        let dir = tmp("held-win");
        let good = person(&dir, &px, false);
        let file = dir.join("settings.json");
        let h = hold(&file);
        let t = std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(400));
            drop(h);
        });
        let b = open(&dir);
        t.join().unwrap();
        assert_eq!((&get(&b)["unread"], &get(&b)["proxy"]), (&Value::Null, &json!(px)));
        b.close();
        let h = hold(&file);
        let b = open(&dir);
        assert!(client::closed() && get(&b)["unread"].is_string());
        // still held: it can be neither copied nor renamed, so the wallet goes on waiting
        assert!(err(&b.call("settings.set", &json!({"proxy": "", "checked": true}))).contains("holding settings.json"));
        assert!(client::closed() && get(&b)["unread"].is_string());
        drop(h);
        b.close();
        assert_eq!(std::fs::read(&file).unwrap(), good);
        let b = open(&dir);
        assert_eq!((&get(&b)["unread"], &get(&b)["proxy"]), (&Value::Null, &json!(px)), "the person's own settings are back");
        b.close();
        let _ = std::fs::remove_dir_all(&dir);
    }
    client::set_proxy(None);
}

#[test]
fn the_window_opens_on_the_networks_own_pool_and_with_no_settings_at_all_as_ever() {
    let _turn = turn();
    // no pool is known: the window must open all the same, or the person could never look
    let dir = tmp("pool");
    std::fs::write(dir.join("settings.json"), "{").unwrap();
    let b = quiet(Backend::open(cfg(&dir, "goosecoin-main", None)).unwrap());
    assert_eq!((b.edition(), &get(&b)["pool_url"]), (Edition::Mini, &json!(MAIN_POOL)));
    assert!(client::closed());
    b.close();
    let _ = std::fs::remove_dir_all(&dir);
    // a first start has nothing to wait for
    let dir = tmp("first");
    let b = open(&dir);
    assert!(!client::closed() && get(&b)["unread"].is_null());
    assert!(dir.join("settings.json").is_file());
    b.close();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_run_pool_is_used_while_unread_and_the_fallback_is_saved_after_the_look() {
    let _turn = turn();
    let dir = tmp("run-pool");
    let file = dir.join("settings.json");
    std::fs::write(&file, "{").unwrap();
    let run = "http://127.0.0.1:9";
    let c = Config {
        edition: Some(Edition::Full),
        peers: vec![run.into()],
        ..cfg(&dir, "goosecoin-main", None)
    };
    let b = quiet(Backend::open_with_run_pool(c, true, None, Some(run.into())).unwrap());
    assert!(client::closed() && get(&b)["unread"].is_string());
    assert_eq!(get(&b)["pool_url"], run);
    assert_eq!(std::fs::read(&file).unwrap(), b"{");
    let r = b.call("settings.set", &json!({"checked": true}));
    assert_eq!(r["ok"], true, "{r}");
    assert!(r["unread"].is_null());
    assert_eq!(r["pool_url"], run);
    assert_eq!(goose_wallet_app::store::Settings::load(&dir).pool_url, MAIN_POOL);
    b.close();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn while_closed_only_this_machine_is_reached() {
    let _turn = turn();
    let (px, calls) = proxy();
    let port: u16 = px.rsplit(':').next().unwrap().parse().unwrap();
    let lim = goose_node::net::limits::NetLimits::default();
    client::set_closed(true);
    let here = client::fetch_bytes("http", "127.0.0.1", port, "/", 1 << 10, &lim).unwrap_err();
    let out = [None, client::Proxy::parse(&px).ok()].map(|p| {
        client::set_proxy(p);
        client::fetch_bytes("http", "192.0.2.1", 80, "/", 1 << 10, &lim).unwrap_err()
    });
    client::set_closed(false);
    client::set_proxy(None);
    assert!(!here.detail.contains("offline") && calls.load(Ordering::SeqCst) == 1, "{}", here.detail);
    assert!(out.iter().all(|e| e.detail.contains("offline")), "neither directly nor through the proxy");
}

/// The program that held the file let go while the wallet was open: the file holds the person's own settings again, so
/// the button does not write over them, and does not go online without their proxy.
#[test]
fn a_file_that_reads_well_again_is_not_replaced() {
    let _turn = turn();
    let (px, _) = proxy();
    let dir = tmp("again");
    let good = person(&dir, &px, false);
    let file = dir.join("settings.json");
    std::fs::write(&file, "").unwrap();
    let b = open(&dir);
    assert!(client::closed());
    std::fs::write(&file, &good).unwrap();
    let r = b.call("settings.set", &json!({"proxy": "", "checked": true}));
    let (after, closed) = (std::fs::read(&file).unwrap(), client::closed());
    b.close();
    assert!(after == good && closed, "replaced: {r}");
    assert!(err(&r).contains("quit the wallet and open it again"), "{r}");
    assert!(kept(&dir).is_empty());
    let b = open(&dir);
    assert_eq!((&get(&b)["unread"], &get(&b)["proxy"]), (&Value::Null, &json!(px)));
    b.close();
    client::set_proxy(None);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A setting of the wrong kind is damage too: it would read as if the person had chosen nothing. Settings this wallet
/// does not know say nothing about the file, and a file with few settings in it is an old one.
#[test]
fn a_setting_of_the_wrong_kind_is_damage() {
    let _turn = turn();
    let dir = tmp("kinds");
    let good: Value = serde_json::from_slice(&person(&dir, "", false)).unwrap();
    let file = dir.join("settings.json");
    let unread = |v: &Value| {
        std::fs::write(&file, v.to_string()).unwrap();
        goose_wallet_app::store::Settings::load(&dir).unread.is_some()
    };
    assert!(!unread(&good) && !unread(&json!({})) && !unread(&json!({"threads": 1, "of a later wallet": [1]})));
    let mut missed = vec![];
    for (name, was) in good.as_object().unwrap() {
        for bad in [json!({"a": 1}), if was.is_string() { json!(1) } else { json!("yes") }] {
            let mut v = good.clone();
            v[name] = bad;
            if !unread(&v) {
                missed.push(name);
            }
        }
    }
    assert!(missed.is_empty(), "taken for a choice of nothing: {missed:?}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Every way mining starts, not only the switch: opening the wallet with start-up mining on, and the schedule. Mining
/// alone on the wallet's own node needs no pool, so nothing else would hold it back.
#[test]
fn start_up_mining_and_the_schedule_wait_too() {
    let _turn = turn();
    let dir = tmp("starts");
    std::fs::write(dir.join("settings.json"), "{").unwrap();
    let c = Config { edition: Some(Edition::Full), peers: vec!["http://127.0.0.1:9".into()], ..cfg(&dir, "goosecoin-3-test", Some("http://127.0.0.1:9")) };
    let b = quiet(Backend::open(c).unwrap());
    let all_week = json!([{"days": 127, "at": 0, "level": "quiet"}]);
    let s = b.call("settings.set", &json!({"pool_url": "", "start_mining": true, "threads": 1}));
    assert_eq!((&s["ok"], &s["pool_url"], &s["unread"].is_string()), (&json!(true), &json!(""), &true), "{s}");
    let on = |b: &Backend| b.call("mining.status", &json!({}))["on"] == true;
    assert_eq!(b.call("wallet.create", &json!({"password": null}))["ok"], true);
    let at_open = on(&b);
    b.call("settings.set", &json!({"schedule_on": true, "schedule": all_week}));
    b.tick();
    let by_schedule = on(&b);
    // once the person has looked, the same settings do start it
    b.call("settings.set", &json!({"schedule_on": false}));
    assert_eq!(b.call("settings.set", &json!({"checked": true}))["unread"], Value::Null);
    b.call("wallet.lock", &json!({}));
    b.call("wallet.unlock", &json!({}));
    let after = on(&b);
    b.close();
    client::set_proxy(None);
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!((at_open, by_schedule, after), (false, false, true));
}

/// The screens (UI-CONTRACT.md): the notice on every tab, and the card in Settings that ends it.
#[test]
fn the_screens_say_it_and_ask_for_the_proxy() {
    const APP: &str = include_str!("../ui/app.js");
    assert!(APP.contains("Your settings could not be read."));
    assert!(APP.contains("Use these settings</button>"));
    assert!(APP.contains("proxy: $('#su-proxy').value.trim(), checked: true"));
}
