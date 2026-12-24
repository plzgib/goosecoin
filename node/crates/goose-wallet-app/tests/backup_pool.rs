//! On the backup goose pool, what the wallet asks of its pool goes to the backup too: the pool's numbers and a bug
//! report. Neither pool is ever reached: the wallet's proxy setting points at a stand-in on this computer that notes
//! where each connection was meant to go and hangs up. One test: the proxy is one setting for the whole process.

use std::io::{BufRead, BufReader};
use std::sync::{Arc, Mutex};

use goose_wallet_app::backend::{Backend, Config, Edition, MAIN_POOL};
use goose_wallet_app::pool_switch::MAIN_BACKUP_POOL;
use serde_json::json;

#[test]
fn on_the_backup_pool_the_numbers_and_a_report_go_to_the_backup() {
    let asked = Arc::new(Mutex::new(Vec::new()));
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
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
    b.stop_engines();
    let _ = std::fs::remove_dir_all(&dir);
}
