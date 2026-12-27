//! Pool reads and health use local stand-ins. The proxy is one setting for the whole process.

use std::io::{BufRead, BufReader, ErrorKind, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use goose_wallet_app::backend::{Backend, Config, Edition, MAIN_EXPLORER, MAIN_POOL};
use goose_wallet_app::pool_switch::MAIN_BACKUP_POOL;
use serde_json::json;

static PROXY: Mutex<()> = Mutex::new(());

#[test]
fn on_the_backup_pool_the_numbers_and_a_report_go_to_the_backup() {
    let _proxy = PROXY.lock().unwrap();
    let asked = Arc::new(Mutex::new(Vec::new()));
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let proxy = format!("http://{}", l.local_addr().unwrap());
    let noted = asked.clone();
    std::thread::spawn(move || {
        for s in l.incoming().flatten() {
            let mut line = String::new(); // "CONNECT pool.plzgib.info:443 HTTP/1.1"
            let _ = BufReader::new(&s).read_line(&mut line);
            noted.lock().unwrap().extend(line.split(' ').nth(1).map(String::from));
        }
    });
    let dir = std::env::temp_dir().join(format!("goose-backup-pool-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("settings.json"), json!({"proxy": proxy}).to_string()).unwrap();
    let b = Backend::open(Config {
        edition: Some(Edition::Mini),
        data: dir.clone(),
        net: "goosecoin-main".into(),
        test_params: vec![],
        genesis_time: None,
        peers: vec![],
        pool_url: Some(MAIN_POOL.into()),
        allow_private_peers: false,
    })
    .unwrap();
    b.set_science_port(1); // never a real BOINC
    assert_eq!(b.call("wallet.create", &json!({"password": null}))["ok"], true);
    let backup = format!("{}:443", MAIN_BACKUP_POOL.trim_start_matches("https://"));
    let to_backup = || asked.lock().unwrap().iter().filter(|a| **a == backup).count();

    b.call("pool.stats", &json!({}));
    assert_eq!(to_backup(), 0, "the main pool is in use");
    b.set_on_backup_pool();
    b.call("pool.stats", &json!({}));
    assert_eq!(to_backup(), 1, "the numbers");
    b.call("report.send", &json!({"text": "something broke"}));
    assert_eq!(to_backup(), 2, "the report");
    assert_eq!(b.call("pool.health", &json!({})), json!({"ok": true, "warning": null}));
    wait_for(|| (to_backup() == 3).then_some(()));

    // the Explorer's server: only explorer.read asks it, and when it can't be reached only that call says so
    let explorer = format!("{}:443", MAIN_EXPLORER.trim_start_matches("https://"));
    let to_explorer = || asked.lock().unwrap().iter().filter(|a| **a == explorer).count();
    let others = ["wallet.balance", "chain.status", "mining.status", "chain.stats"];
    let before = others.map(|name| b.call(name, &json!({}))["ok"].clone());
    assert_eq!(to_explorer(), 0, "nothing else asks it");
    let top = b.call("explorer.read", &json!({"what": "top"}));
    assert!(top["error"].as_str().is_some_and(|e| e.contains("the explorer server did not answer")), "{top}");
    assert_eq!(to_explorer(), 1);
    assert_eq!(others.map(|name| b.call(name, &json!({}))["ok"].clone()), before, "the rest works as before");
    assert_eq!(to_explorer(), 1);
    b.stop_engines();
    let _ = std::fs::remove_dir_all(&dir);
}

#[track_caller]
fn wait_for<T>(mut look: impl FnMut() -> Option<T>) -> T {
    let by = Instant::now() + Duration::from_secs(3);
    loop {
        let result = look();
        assert!(Instant::now() < by, "timed out waiting for the pool health probe");
        if let Some(result) = result {
            return result;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn health_probe(listener: &TcpListener, b: &Backend, warning: Option<&str>) -> TcpStream {
    let stream = wait_for(|| {
        assert_eq!(
            b.call("pool.health", &json!({})),
            json!({"ok": true, "warning": warning})
        );
        match listener.accept() {
            Ok((stream, _)) => Some(stream),
            Err(e) if e.kind() == ErrorKind::WouldBlock => None,
            Err(e) => panic!("{e}"),
        }
    });
    stream.set_nonblocking(false).unwrap();
    stream.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
    let mut read = BufReader::new(&stream);
    let mut line = String::new();
    read.read_line(&mut line).unwrap();
    assert!(line.starts_with("GET /pool/info HTTP/"), "{line}");
    loop {
        line.clear();
        assert_ne!(read.read_line(&mut line).unwrap(), 0);
        if line == "\r\n" {
            break;
        }
    }
    stream
}

fn reply(mut stream: TcpStream, status: &str, body: &str) {
    write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
    .unwrap();
}

fn health_wallet(edition: Edition, pool: &TcpListener) -> Arc<Backend> {
    pool.set_nonblocking(true).unwrap();
    let url = format!("http://{}", pool.local_addr().unwrap());
    let dir = std::env::temp_dir().join(format!("goose-pool-health-{}-{edition:?}", std::process::id()));
    let b = Backend::open_with_run_pool(
        Config {
            edition: Some(edition),
            data: dir,
            net: "goosecoin-3-test".into(),
            test_params: vec![],
            genesis_time: None,
            peers: vec!["http://127.0.0.1:9".into()],
            pool_url: None,
            allow_private_peers: false,
        },
        true,
        None,
        Some(url),
    )
    .unwrap();
    b.set_science_port(1);
    b
}

#[test]
fn pool_health_warns_and_recovers_in_a_light_wallet_with_mining_off() {
    let _proxy = PROXY.lock().unwrap();
    let pool = TcpListener::bind("127.0.0.1:0").unwrap();
    let b = health_wallet(Edition::Mini, &pool);
    let time = |s: u64| b.set_pool_health_time(1000 + s);
    let health = || b.call("pool.health", &json!({}));
    let clear = json!({"ok": true, "warning": null});
    let warned = || wait_for(|| (health()["warning"] == "light").then_some(()));
    let cleared = || wait_for(|| (health() == clear).then_some(()));
    assert_eq!(health(), clear, "a closed wallet does not probe");
    assert_eq!(b.call("wallet.create", &json!({"password": null}))["ok"], true);
    assert_eq!(b.call("mining.status", &json!({}))["on"], false);

    time(0);
    reply(health_probe(&pool, &b, None), "200 OK", r#"{"ok":true,"name":"test"}"#);
    time(14);
    drop(health_probe(&pool, &b, None)); // a cut connection
    time(73);
    reply(health_probe(&pool, &b, None), "503 Service Unavailable", "");
    time(74);
    assert_eq!(health(), clear, "the misses span only 59 seconds");
    time(87);
    let held = health_probe(&pool, &b, None);
    time(101);
    for _ in 0..20 {
        assert_eq!(health(), clear);
    }
    assert_eq!(b.call("settings.get", &json!({}))["ok"], true);
    assert_eq!(pool.accept().unwrap_err().kind(), ErrorKind::WouldBlock);
    drop(held);
    warned();
    reply(
        health_probe(&pool, &b, Some("light")),
        "503 Service Unavailable",
        r#"{"ok":false,"error":"busy"}"#,
    );
    cleared();

    time(115);
    drop(health_probe(&pool, &b, None));
    time(175);
    drop(health_probe(&pool, &b, None));
    time(189);
    warned();
    let mut slow = health_probe(&pool, &b, Some("light"));
    write!(slow, "HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\n").unwrap();
    std::thread::sleep(Duration::from_millis(5500));
    slow.write_all(b"{}").unwrap(); // the miner accepts a 200 object without an explicit ok
    cleared();

    time(203);
    drop(health_probe(&pool, &b, None));
    time(263);
    drop(health_probe(&pool, &b, None));
    time(277);
    warned();
    reply(
        health_probe(&pool, &b, Some("light")),
        "404 Not Found",
        r#"{"ok":false,"error":"not_found"}"#,
    );
    cleared();
    assert_eq!(b.call("wallet.lock", &json!({}))["ok"], true);
    time(400);
    assert_eq!(health(), clear);
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(pool.accept().unwrap_err().kind(), ErrorKind::WouldBlock);
    b.stop_engines();
}

#[test]
fn an_own_node_with_mining_off_never_asks_the_pool() {
    let _proxy = PROXY.lock().unwrap();
    let pool = TcpListener::bind("127.0.0.1:0").unwrap();
    let b = health_wallet(Edition::Full, &pool);
    assert_eq!(b.call("wallet.create", &json!({"password": null}))["ok"], true);
    assert_eq!(b.call("mining.status", &json!({}))["on"], false);
    for look in 0..10 {
        b.set_pool_health_time(1000 + 15 * look);
        assert_eq!(b.call("pool.health", &json!({})), json!({"ok": true, "warning": null}));
    }
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(pool.accept().unwrap_err().kind(), ErrorKind::WouldBlock);
    b.stop_engines();
}
