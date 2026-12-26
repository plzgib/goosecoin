//! The backend without any node: the wallet file, the settings and GPU science's switch (which
//! nothing overrides). Fast; runs in every CI job.

use serde_json::{json, Value};

use goose_wallet_app::backend::{Backend, Config, Edition};

/// A test never touches the GPU mode of a real BOINC on the PC that runs it: the science look goes to a
/// port nothing answers on.
fn quiet(b: std::sync::Arc<Backend>) -> std::sync::Arc<Backend> {
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    b.set_science_port(l.local_addr().unwrap().port());
    drop(l);
    b
}

fn mini(dir: &std::path::Path) -> std::sync::Arc<Backend> {
    quiet(Backend::open(Config {
        edition: Some(Edition::Mini),
        data: dir.to_path_buf(),
        net: "goosecoin-3-test".into(),
        test_params: vec![],
        genesis_time: None,
        peers: vec![],
        pool_url: Some("http://127.0.0.1:9".into()), // nothing answers there
        allow_private_peers: false,
    })
    .unwrap())
}

mod run_pool {
    use super::{json, quiet, Backend, Config, Edition, Value};
    use std::io::{BufRead, BufReader, ErrorKind, Write};
    use std::net::TcpListener;
    use std::path::{Path, PathBuf};
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    const A: &str = "http://127.0.0.1:9";
    const B: &str = "http://localhost:9";
    const C: &str = "http://127.0.0.2:9";

    fn folder(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("goose-run-pool-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn open(dir: &Path, edition: Option<Edition>, pool: Option<&str>) -> Arc<Backend> {
        let cfg = Config {
            edition,
            data: dir.to_path_buf(),
            net: "goosecoin-3-test".into(),
            test_params: vec![],
            genesis_time: None,
            peers: vec![A.into()],
            pool_url: None,
            allow_private_peers: false,
        };
        quiet(Backend::open_with_run_pool(cfg, true, None, pool.map(str::to_string)).unwrap())
    }

    fn get(b: &Backend) -> Value {
        b.call("settings.get", &json!({}))
    }

    fn set(b: &Backend, args: Value) -> Value {
        let r = b.call("settings.set", &args);
        assert_eq!(r["ok"], true, "{r}");
        r
    }

    fn saved(dir: &Path) -> Value {
        serde_json::from_slice(&std::fs::read(dir.join("settings.json")).unwrap()).unwrap()
    }

    fn listener() -> (TcpListener, String) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        (listener, url)
    }

    fn pool_request(
        listeners: [&TcpListener; 2],
        body: &str,
        call: impl FnOnce() -> Value,
    ) -> (Value, (usize, String)) {
        std::thread::scope(|scope| {
            let server = scope.spawn(|| {
                let end = Instant::now() + Duration::from_secs(5);
                while Instant::now() < end {
                    for (index, listener) in listeners.iter().enumerate() {
                        let mut stream = match listener.accept() {
                            Ok((stream, _)) => stream,
                            Err(e) if e.kind() == ErrorKind::WouldBlock => continue,
                            Err(e) => panic!("accepting pool request: {e}"),
                        };
                        stream.set_nonblocking(false).unwrap();
                        stream.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
                        let mut reader = BufReader::new(&stream);
                        let mut request = String::new();
                        reader.read_line(&mut request).unwrap();
                        let mut header = String::new();
                        while reader.read_line(&mut header).unwrap() != 0 && !header.trim().is_empty() {
                            header.clear();
                        }
                        write!(
                            stream,
                            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                            body.len()
                        )
                        .unwrap();
                        return (index, request.split_whitespace().nth(1).unwrap().to_string());
                    }
                    std::thread::sleep(Duration::from_millis(5));
                }
                panic!("neither pool received a request");
            });
            (call(), server.join().unwrap())
        })
    }

    #[test]
    fn light_chain_reads_go_to_the_run_pool() {
        let (a, saved_url) = listener();
        let (b, run_url) = listener();
        let dir = folder("chain-read");
        std::fs::write(dir.join("settings.json"), json!({"pool_url": saved_url}).to_string()).unwrap();
        let wallet = open(&dir, Some(Edition::Full), Some(&run_url));
        set(&wallet, json!({"own_node": false}));
        let params = goose_wallet::params("goosecoin-3-test").unwrap();
        let body = json!({"chain_id": goose_rules::codec::to_hex(&params.chain_id()), "height": "42"});
        let (status, request) = pool_request([&a, &b], &body.to_string(), || wallet.call("chain.status", &json!({})));
        let saved_choice = saved(&dir);
        wallet.close();
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(request, (1, "/api/status".to_string()));
        assert_eq!(a.accept().unwrap_err().kind(), ErrorKind::WouldBlock);
        assert_eq!(status["height"], 42, "{status}");
        assert_eq!(saved_choice["pool_url"], run_url);
    }

    #[test]
    fn mining_mode_uses_the_run_pool_in_both_directions() {
        let modes = [("pool", "", B), ("alone", A, "")].map(|(tag, saved_url, run_url)| {
            let dir = folder(&format!("mode-{tag}"));
            let settings = json!({"pool_url": saved_url, "solo": saved_url.is_empty()});
            std::fs::write(dir.join("settings.json"), settings.to_string()).unwrap();
            let wallet = open(&dir, Some(Edition::Full), Some(run_url));
            let status = wallet.call("mining.status", &json!({}));
            wallet.close();
            let _ = std::fs::remove_dir_all(&dir);
            status["mode"].clone()
        });
        assert_eq!(modes, [json!("pool"), json!("alone")]);
    }

    #[test]
    fn signin_asks_the_run_pool_for_its_name() {
        let (a, saved_url) = listener();
        let (b, run_url) = listener();
        let dir = folder("signin");
        let settings = json!({"pool_url": saved_url, "start_mining": false});
        std::fs::write(dir.join("settings.json"), settings.to_string()).unwrap();
        let wallet = open(&dir, Some(Edition::Full), Some(&run_url));
        assert_eq!(wallet.call("wallet.create", &json!({"password": null}))["ok"], true);
        // A mismatched name stops the request before signing or starting the miner.
        let (result, request) = pool_request([&a, &b], r#"{"name":"wrong.example"}"#, || {
            wallet.call("mining.set", &json!({"on": true, "threads": 1}))
        });
        wallet.close();
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(request, (1, "/pool/info".to_string()));
        assert!(result["error"].as_str().unwrap().contains("calls itself wrong.example"), "{result}");
    }

    #[test]
    fn own_node_run_pool_leaves_the_saved_choice_for_a_plain_restart() {
        for choice in [A, ""] {
            let dir = folder(if choice.is_empty() { "alone" } else { "saved" });
            let b = open(&dir, Some(Edition::Full), None);
            set(&b, json!({"pool_url": choice}));
            b.close();

            let b = open(&dir, None, Some(B));
            assert_eq!(get(&b)["pool_url"], B);
            assert_eq!(set(&b, json!({"idle_lock": true}))["pool_url"], B);
            let during = saved(&dir);
            b.close();
            let after = saved(&dir);

            let b = open(&dir, None, None);
            assert_eq!(get(&b)["pool_url"], choice, "a plain restart must use the saved choice");
            assert_eq!(get(&b)["idle_lock"], true);
            assert_eq!(
                b.call("mining.status", &json!({}))["mode"],
                if choice.is_empty() { "alone" } else { "pool" }
            );
            for file in [during, after] {
                assert_eq!(file["pool_url"], choice);
                assert_eq!(file["solo"], choice.is_empty());
            }
            b.close();

            let b = open(&dir, None, Some(B));
            b.close_for_restart();
            let note = dir.join(goose_wallet_app::backend::RESTART_FILE);
            assert!(note.is_file());
            let b = open(&dir, None, Some(B));
            assert!(!note.exists());
            assert_eq!(get(&b)["pool_url"], B);
            assert_eq!(saved(&dir)["pool_url"], choice);
            b.close();
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    #[test]
    fn a_pool_chosen_in_settings_replaces_the_run_pool_and_survives_restart() {
        let dir = folder("new-choice");
        let b = open(&dir, Some(Edition::Full), Some(B));
        assert_eq!(get(&b)["pool_url"], B);
        assert_eq!(set(&b, json!({"pool_url": C}))["pool_url"], C);
        assert_eq!(saved(&dir)["pool_url"], C);
        b.close();

        let b = open(&dir, None, None);
        assert_eq!(get(&b)["pool_url"], C);
        b.close();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_starting_edition_decides_whether_to_save_the_run_pool() {
        for (tag, old, flag, edition, persisted) in [
            ("light", Edition::Mini, None, Edition::Mini, B),
            ("force-own", Edition::Mini, Some(Edition::Full), Edition::Full, A),
            ("force-light", Edition::Full, Some(Edition::Mini), Edition::Mini, B),
        ] {
            let dir = folder(tag);
            let file = dir.join("settings.json");
            std::fs::write(
                file,
                json!({"own_node": old == Edition::Full, "pool_url": A}).to_string(),
            )
            .unwrap();
            let b = open(&dir, flag, Some(B));
            assert_eq!(b.edition(), edition);
            assert_eq!(get(&b)["pool_url"], B);
            assert_eq!(saved(&dir)["pool_url"], persisted);
            b.close();

            let b = open(&dir, None, None);
            assert_eq!(b.edition(), edition);
            assert_eq!(get(&b)["pool_url"], persisted);
            b.close();
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    #[test]
    fn switching_to_light_keeps_and_saves_the_run_pool() {
        for (tag, choice, run, persisted) in [("saved", A, B, B), ("no-pool", "", B, B), ("alone", A, "", C)] {
            let dir = folder(&format!("switch-{tag}"));
            let b = open(&dir, Some(Edition::Full), None);
            set(&b, json!({"pool_url": choice}));
            b.close();

            let b = open(&dir, None, Some(run));
            let used = if run.is_empty() {
                let r = b.call("settings.set", &json!({"own_node": false}));
                assert_eq!(
                    r["error"],
                    "light mode needs a goose pool: type its address in the Mine tab first"
                );
                assert_eq!(b.edition(), Edition::Full);
                assert_eq!(saved(&dir)["pool_url"], A);
                set(&b, json!({"pool_url": C}));
                C
            } else {
                B
            };
            assert_eq!(set(&b, json!({"own_node": false}))["pool_url"], used);
            assert_eq!(b.edition(), Edition::Mini);
            assert_eq!(saved(&dir)["pool_url"], persisted);
            assert_eq!(saved(&dir)["solo"], false);
            b.close();

            let b = open(&dir, None, None);
            assert_eq!(b.edition(), Edition::Mini);
            assert_eq!(get(&b)["pool_url"], persisted);
            b.close();
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    #[test]
    fn a_mistyped_run_pool_never_replaces_the_saved_one() {
        let dir = folder("switch-mistyped");
        let b = open(&dir, Some(Edition::Full), None);
        set(&b, json!({"pool_url": A}));
        b.close();
        for run in ["http://pool.example.org", "https://pool.example.org/x", "pool"] {
            let b = open(&dir, None, Some(run));
            let r = b.call("settings.set", &json!({"own_node": false}));
            assert_eq!(r["ok"], false, "{run}: {r}");
            assert_eq!(b.edition(), Edition::Full);
            assert_eq!((&saved(&dir)["pool_url"], &saved(&dir)["own_node"]), (&json!(A), &json!(true)));
            b.close();

            let before = std::fs::read(dir.join("settings.json")).unwrap();
            let cfg = Config {
                edition: Some(Edition::Mini),
                data: dir.clone(),
                net: "goosecoin-3-test".into(),
                test_params: vec![],
                genesis_time: None,
                peers: vec![A.into()],
                pool_url: None,
                allow_private_peers: false,
            };
            let why = Backend::open_with_run_pool(cfg, true, None, Some(run.into())).err().expect(run);
            assert!(why.contains("--pool cannot be used"), "{run}: {why}");
            assert_eq!(std::fs::read(dir.join("settings.json")).unwrap(), before, "{run}: a light start");
        }
        let b = open(&dir, Some(Edition::Mini), None);
        assert_eq!(get(&b)["pool_url"], A, "the next start uses the saved pool");
        b.close();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(feature = "gui")]
    #[test]
    fn a_check_with_a_run_pool_leaves_settings_byte_for_byte() {
        let dir = folder("check");
        let file = dir.join("settings.json");
        let before = b"{\n  \"own_node\": true, \"pool_url\": \"\", \"solo\": true\n}\n";
        std::fs::write(&file, before).unwrap();
        for mode in ["--light", "--own-node"] {
            let output = std::process::Command::new(env!("CARGO_BIN_EXE_goosecoin-wallet"))
                .args([
                    "--check",
                    mode,
                    "--net",
                    "goosecoin-3-test",
                    "--dev-test-net",
                    "--peer",
                    "http://127.0.0.1:9",
                    "--pool",
                    B,
                    "--data",
                ])
                .arg(&dir)
                .output()
                .unwrap();
            assert!(output.status.success(), "{mode}: {}", String::from_utf8_lossy(&output.stderr));
            assert_eq!(std::fs::read(&file).unwrap(), before, "{mode}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[test]
fn settings_science_and_the_wallet_file_without_a_node() {
    let dir = std::env::temp_dir().join(format!("goose-app-settings-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let b = mini(&dir);
    let s = b.call("science.status", &json!({}));
    assert_eq!(
        (
            s["ok"].as_bool(),
            s["pause_on_battery"].as_bool(),
            s["temp_limit_c"].as_u64()
        ),
        (Some(true), Some(true), Some(80))
    );
    assert_eq!(b.call("science.set", &json!({"gpu": "off"}))["gpu"], "off");
    assert_eq!(
        b.call("science.set", &json!({"gpu": "on", "pause_hours": 2}))["gpu"],
        "paused"
    );
    assert!(b.call("science.set", &json!({"temp_limit_c": 120}))["ok"] == Value::Bool(false));
    assert_eq!(
        b.call("science.set", &json!({"pause_hours": 0, "temp_limit_c": 70}))["temp_limit_c"],
        70
    );
    assert!(b.call("settings.set", &json!({"proxy": "socks5://127.0.0.1:9050"}))["ok"] == Value::Bool(true));
    assert!(b.call("settings.set", &json!({"proxy": "nope"}))["ok"] == Value::Bool(false));
    b.call("settings.set", &json!({"proxy": ""}));
    assert!(b.call("no.such", &json!({}))["error"]
        .as_str()
        .unwrap()
        .contains("not a command"));
    assert!(b.call("app.open_link", &json!({"url": "https://example.com"}))["ok"] == Value::Bool(false));
    let r = b.call("settings.set", &json!({"open_alone": true}));
    assert_eq!(r["error"], "there is no wallet yet", "{r}");
    // a wallet without a node: create, then the settings survive a restart and the GPU stays off
    let made = b.call("settings.set", &json!({"start_mining": false}));
    assert_eq!(made["start_mining"], false);
    assert_eq!(made["mining_toasts"], false, "mining toasts are off for a new wallet");
    let made = b.call("settings.set", &json!({"mining_toasts": true}));
    assert_eq!(made["mining_toasts"], true);
    assert!(b.call("settings.set", &json!({"mining_toasts": "yes"}))["ok"] == Value::Bool(false));
    b.call("settings.set", &json!({"mining_toasts": false}));
    assert_eq!(made["faucet_seen"], false, "a new wallet shows the Faucet tab's first screen");
    assert!(b.call("settings.set", &json!({"faucet_seen": "yes"}))["ok"] == Value::Bool(false));
    assert_eq!(b.call("settings.set", &json!({"faucet_seen": true}))["faucet_seen"], true);
    let w = b.call("wallet.create", &json!({"password": null, "passphrase": null}));
    assert!(w["warnings"][0].as_str().unwrap().contains("No password"), "{w}");
    assert!(b.call("wallet.create", &json!({}))["error"]
        .as_str()
        .unwrap()
        .contains("already"));
    b.call("science.set", &json!({"gpu": "off"}));
    b.close();
    drop(b);
    let b = mini(&dir);
    assert_eq!(b.call("app.info", &json!({}))["wallet"], "locked");
    assert_eq!(b.call("science.status", &json!({}))["gpu"], "off");
    assert_eq!(
        b.call("wallet.unlock", &json!({"password": null}))["address"],
        w["address"]
    );
    assert!(b.call("wallet.balance", &json!({}))["error"]
        .as_str()
        .unwrap()
        .contains("did not answer"));
    // goose1 only: the hex form of an address has no checksum
    let hex = goose_rules::codec::to_hex(&goose_wallet::addr::decode(w["address"].as_str().unwrap()).unwrap());
    assert_eq!(
        b.call("wallet.check_address", &json!({"to": hex}))["error"],
        "a GOOSE address starts with goose1"
    );
    assert_eq!(b.call("wallet.check_address", &json!({"to": w["address"]}))["address"], w["address"]);
    // a send to yourself is refused before anything is asked of a node (the chain refuses it: E_TX_ADDR)
    assert_eq!(b.call("wallet.check_address", &json!({"to": w["address"]}))["own"], true);
    for call in ["wallet.quote", "wallet.send"] {
        let r = b.call(call, &json!({"to": w["address"], "amount": "1"}));
        assert!(r["error"].as_str().is_some_and(|e| e.contains("own address")), "{call}: {r}");
    }
    b.close();
    let _ = std::fs::remove_dir_all(&dir);

    // a Mini wallet's pool over plain http must be this computer
    let dir2 = std::env::temp_dir().join(format!("goose-app-settings2-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir2);
    std::fs::create_dir_all(&dir2).unwrap();
    let b = quiet(Backend::open(Config {
        edition: Some(Edition::Mini),
        data: dir2.clone(),
        net: "goosecoin-3-test".into(),
        test_params: vec![],
        genesis_time: None,
        peers: vec![],
        pool_url: Some("http://pool.example:8470".into()),
        allow_private_peers: false,
    })
    .unwrap());
    b.call("wallet.create", &json!({"password": null, "passphrase": null}));
    assert!(b.call("wallet.balance", &json!({}))["error"]
        .as_str()
        .unwrap()
        .contains("https://"));
    b.close();
    let _ = std::fs::remove_dir_all(&dir2);
}

#[test]
fn kessler_link_asks_and_explains_without_a_node() {
    let dir = std::env::temp_dir().join(format!("goose-app-link-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let b = mini(&dir);
    assert_eq!(b.call("science.link", &json!({"user_id": 4242}))["code"], "no_wallet");
    let s = b.call("science.status", &json!({}));
    assert_eq!((s["link"].as_str(), s["code"].is_null()), (Some("none"), true), "{s}");
    let made = b.call("wallet.create", &json!({"password": null}));
    assert_eq!(made["ok"], Value::Bool(true), "{made}");
    let s = b.call("science.status", &json!({}));
    let code = s["code"].as_str().unwrap().to_string();
    assert!(code.starts_with("[goose:") && code.ends_with(']') && code.len() == 24, "{s}");
    assert!(s["link_note"].as_str().unwrap().contains(&code), "{s}");
    assert_eq!(s["linked"], Value::Bool(false));
    for bad in [json!(0), json!(-1), json!("abc"), json!(5_000_000_000u64)] {
        assert_eq!(b.call("science.link", &json!({"user_id": bad}))["ok"], Value::Bool(false), "{bad}");
    }
    let s = b.call("science.link", &json!({"user_id": "4242"}));
    assert_eq!((s["link"].as_str(), s["user"].as_str()), (Some("waiting for the code"), Some("4242")), "{s}");
    assert!(s["link_note"].as_str().unwrap().contains("not running on this network"), "{s}");
    b.close();
    // kept across a restart, and null stops asking
    let b = mini(&dir);
    assert_eq!(b.call("science.status", &json!({}))["user"], "4242");
    let s = std::fs::read_to_string(dir.join("settings.json")).unwrap();
    assert!(s.contains("\"sci_user\": 4242"), "{s}");
    b.call("wallet.unlock", &json!({}));
    // the person's other wallet may take the account without a cancel; a typo is refused
    let other = goose_wallet::keys::Keys::from_secret(&[9u8; 32]).address();
    let mut typo = other.clone();
    typo.pop();
    assert_eq!(b.call("science.allow_move", &json!({"to": typo}))["ok"], Value::Bool(false));
    assert_eq!(b.call("science.allow_move", &json!({"to": other}))["allow_move_to"], other.as_str());
    let s = std::fs::read_to_string(dir.join("settings.json")).unwrap();
    let hex = goose_rules::codec::to_hex(&goose_wallet::keys::Keys::from_secret(&[9u8; 32]).addr);
    assert!(s.contains(&hex) && s.contains("\"fetchers\": []"), "{s}");
    assert_eq!(b.call("science.allow_move", &json!({"to": null}))["ok"], Value::Bool(true));
    assert!(!std::fs::read_to_string(dir.join("settings.json")).unwrap().contains(&hex));
    // a locked wallet changes nothing here, as for the link
    b.call("wallet.lock", &json!({}));
    let before = std::fs::read_to_string(dir.join("settings.json")).unwrap();
    assert_eq!(b.call("science.allow_move", &json!({"to": other}))["code"], "locked");
    assert_eq!(std::fs::read_to_string(dir.join("settings.json")).unwrap(), before);
    b.call("wallet.unlock", &json!({}));
    assert_eq!(b.call("science.link", &json!({"user_id": null}))["link"], "none");
    b.close();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn sign_and_check_a_message_without_a_node() {
    let dir = std::env::temp_dir().join(format!("goose-app-message-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let b = mini(&dir);
    assert_eq!(b.call("message.sign", &json!({"text": "hi"}))["code"], "no_wallet");
    let w = b.call("wallet.create", &json!({"password": null, "passphrase": null}));
    let me = w["address"].as_str().unwrap().to_string();
    let s = b.call("message.sign", &json!({"text": "GOOSECOIN Discord check 1234"}));
    assert_eq!(
        (s["ok"].as_bool(), s["address"].as_str()),
        (Some(true), Some(me.as_str())),
        "{s}"
    );
    let proof = s["proof"].as_str().unwrap();
    let v = b.call("message.verify", &json!({ "proof": proof }));
    assert_eq!(
        (v["address"].as_str(), v["message"].as_str(), v["mine"].as_bool()),
        (Some(me.as_str()), Some("GOOSECOIN Discord check 1234"), Some(true)),
        "{v}"
    );
    let bad = b.call("message.verify", &json!({"proof": proof.replace("1234", "1235")}));
    assert_eq!(bad["ok"], false);
    assert_eq!(b.call("message.sign", &json!({"text": "two\nlines"}))["ok"], false);
    let _ = std::fs::remove_dir_all(&dir);
}

/// 08 §10.4: keep records go out only for a move of the paying account that this wallet did not ask
/// for; a move to the wallet the person named in "Allow a move" is theirs.
#[test]
fn keep_records_only_for_a_move_nobody_here_asked_for() {
    use goose_wallet_app::backend::link_view;
    let mine = "goose1aaaa";
    // no science entry, or one with no move: nothing to keep
    assert_eq!(link_view(None, ""), (None, false));
    let paid = json!({"user_id": "4242", "move_to": null});
    assert_eq!(link_view(Some(&paid), ""), (Some(4242), false));
    // a move nobody allowed: keep
    let moving = json!({"user_id": "4242", "move_to": "goose1bbbb"});
    assert_eq!(link_view(Some(&moving), ""), (Some(4242), true));
    // a move to another wallet than the one allowed: keep
    assert_eq!(link_view(Some(&moving), mine), (Some(4242), true));
    // the move the person allowed (any letter case on the chain): no keep
    let allowed = json!({"user_id": "4242", "move_to": "GOOSE1AAAA"});
    assert_eq!(link_view(Some(&allowed), mine), (Some(4242), false));
    // a user id that is not a number pays nobody, but a move is still seen
    let odd: Value = json!({"user_id": "x", "move_to": "goose1bbbb"});
    assert_eq!(link_view(Some(&odd), ""), (None, true));
}

#[test]
fn burn_and_pool_addresses_are_warned_about_not_refused() {
    use goose_rules::hash::{BURN, POOL, VAULT};
    let dir = std::env::temp_dir().join(format!("goose-app-reserved-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let b = mini(&dir);
    let burn = b.call("wallet.check_address", &json!({"to": goose_wallet::addr::encode(&BURN)}));
    assert_eq!(burn["ok"], Value::Bool(true), "{burn}");
    assert_eq!(burn["reserved"], "burn");
    assert!(burn["reserved_warning"].as_str().unwrap().contains("gone for good"));
    let pool = b.call("wallet.check_address", &json!({"to": goose_wallet::addr::encode(&POOL)}));
    assert_eq!(pool["ok"], Value::Bool(true), "{pool}");
    assert_eq!(pool["reserved"], "pool");
    assert!(!pool["reserved_warning"].as_str().unwrap().contains("gone for good"));
    // the vault's own account is one the rules refuse: the wallet says so
    let vault = b.call("wallet.check_address", &json!({"to": goose_wallet::addr::encode(&VAULT)}));
    assert_eq!(vault["ok"], Value::Bool(false), "{vault}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn after_close_a_tick_never_reaches_boinc() {
    let dir = std::env::temp_dir().join(format!("goose-app-closed-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let b = mini(&dir);
    // a stand-in boinccmd where BOINC's would be: it must not be started once the wallet is closed
    #[cfg(unix)]
    let (stub, log) = {
        use std::os::unix::fs::PermissionsExt;
        let stub = dir.with_extension("boinccmd");
        let log = dir.with_extension("calls");
        let _ = std::fs::remove_file(&log);
        std::fs::write(&stub, format!("#!/bin/sh\necho \"$*\" >> '{}'\n", log.display())).unwrap();
        std::fs::set_permissions(&stub, std::fs::Permissions::from_mode(0o755)).unwrap();
        (stub, log)
    };
    #[cfg(unix)]
    b.set_science_boinccmd(stub.clone());
    b.close();
    // drain what close itself may have tried, then a tick must add nothing
    #[cfg(unix)]
    let before = std::fs::read_to_string(&log).unwrap_or_default();
    b.tick();
    b.science_tick();
    b.call("science.status", &json!({}));
    #[cfg(unix)]
    {
        assert_eq!(std::fs::read_to_string(&log).unwrap_or_default(), before, "a tick after close reached BOINC");
        let _ = std::fs::remove_file(&stub);
        let _ = std::fs::remove_file(&log);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// A stand-in `boinccmd` (Unix) that keeps BOINC's two GPU modes as BOINC does (`MODE::set` and
/// `MODE::get_current` in its `client/app_control`): a mode set with a number of seconds is temporary and ends by
/// itself, a mode set with 0 is lasting and ends any temporary one, and `--get_cc_status` prints the one in force
/// as "current mode" and the lasting one as "perm mode". It logs every call. The wallet runs it instead of the
/// installed one.
#[cfg(unix)]
struct FakeBoinc {
    exe: std::path::PathBuf,
    dir: std::path::PathBuf,
    log: std::path::PathBuf,
}

#[cfg(unix)]
fn fake_boinc(tag: &str) -> FakeBoinc {
    use std::os::unix::fs::PermissionsExt;
    let dir = std::env::temp_dir().join(format!("goose-settings-boinccmd-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let (exe, log) = (dir.join("boinccmd"), dir.join("log"));
    std::fs::write(dir.join("perm"), "according to prefs").unwrap();
    let script = format!(
        r#"#!/bin/sh
D='{d}'
echo "$*" >> "$D/log"
now=$(date +%s)
perm=$(cat "$D/perm")
temp=$(cat "$D/temp" 2>/dev/null)
until=$(cat "$D/until" 2>/dev/null || echo 0)
cur=$perm; left=0
if [ -n "$temp" ] && [ "$until" -gt "$now" ]; then cur=$temp; left=$((until-now)); fi
case "$*" in
*--get_cc_status*)
  printf 'CPU status\n    not suspended\n    current mode: according to prefs\n    perm mode: according to prefs\n    perm becomes current in 0 sec\nGPU status\n    not suspended\n    current mode: %s\n    perm mode: %s\n    perm becomes current in %s sec\nNetwork status\n    not suspended\n    current mode: always\n' "$cur" "$perm" "$left" ;;
*--set_gpu_mode*)
  set -- $*
  while [ "$1" != "--set_gpu_mode" ]; do shift; done
  case "$2" in never) m=never;; always) m=always;; *) m='according to prefs';; esac
  if [ "$3" = "0" ]; then printf '%s' "$m" > "$D/perm"; rm -f "$D/temp" "$D/until"
  else printf '%s' "$m" > "$D/temp"; echo $((now+$3)) > "$D/until"; fi ;;
esac
"#,
        d = dir.display()
    );
    std::fs::write(&exe, script).unwrap();
    std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
    FakeBoinc { exe, dir, log }
}

#[cfg(unix)]
impl FakeBoinc {
    fn read(&self, f: &str) -> String {
        std::fs::read_to_string(self.dir.join(f)).unwrap_or_default()
    }
    /// every GPU mode the wallet set, in order: "never", "auto" or "always"
    fn sets(&self) -> Vec<String> {
        self.calls("--set_gpu_mode ").iter().map(|m| m.split_whitespace().next().unwrap_or("").to_string()).collect()
    }
    /// every call that has `what` in it, as what follows it ("--set_gpu_mode " -> "never 90", ...)
    fn calls(&self, what: &str) -> Vec<String> {
        std::fs::read_to_string(&self.log).unwrap_or_default().lines().filter_map(|l| l.split(what).nth(1)).map(String::from).collect()
    }
    /// how many times the wallet looked at BOINC
    fn looks(&self) -> usize {
        std::fs::read_to_string(&self.log).unwrap_or_default().lines().filter(|l| l.contains("--get_cc_status")).count()
    }
    /// the GPU mode in force now
    fn mode(&self) -> String {
        let until: u64 = self.read("until").trim().parse().unwrap_or(0);
        if until > secs() && !self.read("temp").is_empty() {
            self.read("temp")
        } else {
            self.read("perm")
        }
    }
    /// the lasting GPU mode
    fn perm(&self) -> String {
        self.read("perm")
    }
    /// when the temporary GPU mode ends (0: there is none)
    fn until(&self) -> u64 {
        self.read("until").trim().parse().unwrap_or(0)
    }
    /// the person changes BOINC's lasting GPU mode in BOINC Manager
    fn person_sets(&self, m: &str) {
        std::fs::write(self.dir.join("perm"), m).unwrap();
        let _ = std::fs::remove_file(self.dir.join("temp"));
        let _ = std::fs::remove_file(self.dir.join("until"));
    }
    /// the person uses BOINC Manager's "Snooze GPU" (a temporary "never")
    fn person_snoozes(&self, secs_: u64) {
        std::fs::write(self.dir.join("temp"), "never").unwrap();
        std::fs::write(self.dir.join("until"), (secs() + secs_).to_string()).unwrap();
    }
    /// the clock moves on: the temporary mode's time is up
    fn temporary_mode_runs_out(&self) {
        std::fs::write(self.dir.join("until"), "1").unwrap();
    }
}

fn secs() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs()
}

#[cfg(unix)]
fn mini_on(dir: &std::path::Path, boinc: &FakeBoinc) -> std::sync::Arc<Backend> {
    let b = mini(dir);
    b.set_science_boinccmd(boinc.exe.clone());
    b
}

#[cfg(unix)]
#[test]
fn science_on_means_mining_on_and_it_cannot_be_stopped_until_science_is_off_or_paused() {
    let dir = std::env::temp_dir().join(format!("goose-app-sci-cpu-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let boinc = fake_boinc("scicpu");
    let b = full(&dir);
    b.set_science_boinccmd(boinc.exe.clone());
    assert_eq!(
        b.call("wallet.create", &json!({"password": null, "passphrase": null}))["ok"],
        Value::Bool(true)
    );
    assert_eq!(b.call("mining.status", &json!({}))["on"], Value::Bool(false));
    let s = b.call("science.set", &json!({"gpu": "on"}));
    assert_eq!(s["gpu"], "on", "{s}");
    assert!(s["mining_note"].is_string(), "{s}");
    let m = b.call("mining.status", &json!({}));
    assert_eq!((m["on"].clone(), m["threads"].as_u64().unwrap() >= 1), (Value::Bool(true), true), "{m}");
    // mining cannot be stopped while science is on
    assert_ne!(b.call("mining.set", &json!({"on": false}))["ok"], Value::Bool(true));
    assert_eq!(b.call("mining.status", &json!({}))["on"], Value::Bool(true));
    // a pause gives the person the stop back
    b.call("science.set", &json!({"pause_hours": 1}));
    b.call("mining.set", &json!({"on": false}));
    assert_eq!(b.call("mining.status", &json!({}))["on"], Value::Bool(false));
    b.close();
    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(unix)]
#[test]
fn with_science_on_and_mining_that_could_not_start_the_thread_dial_still_works() {
    let dir = std::env::temp_dir().join(format!("goose-app-sci-cpu-dial-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let boinc = fake_boinc("scicpudial");
    let b = mini_on(&dir, &boinc);
    assert_eq!(
        b.call("wallet.create", &json!({"password": null, "passphrase": null}))["ok"],
        Value::Bool(true)
    );
    // the pool does not answer, so mining cannot start when science goes on
    let s = b.call("science.set", &json!({"gpu": "on"}));
    assert_eq!(s["gpu"], "on", "{s}");
    assert_eq!(b.call("mining.status", &json!({}))["on"], Value::Bool(false));
    // the dial sends on=false with mining off: not a stop, so it is taken and the threads are kept
    let m = b.call("mining.set", &json!({"on": false, "threads": 2}));
    assert_eq!((m["on"].clone(), m["threads"].clone()), (Value::Bool(false), json!(2)), "{m}");
    b.close();
    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(unix)]
#[test]
fn a_stop_in_boinc_manager_is_never_undone_by_the_wallet() {
    let dir = std::env::temp_dir().join(format!("goose-app-held-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let boinc = fake_boinc("held");
    let b = mini_on(&dir, &boinc);
    // the person turned science on here, then stops the GPU in BOINC Manager; the wallet's own switch still says on
    assert_eq!(b.call("science.set", &json!({"gpu": "on"}))["gpu"], "on");
    boinc.person_sets("never");
    b.call("science.status", &json!({}));
    b.science_tick();
    assert!(boinc.sets().iter().all(|c| c != "auto"), "{:?}", boinc.sets());
    assert_eq!(boinc.mode(), "never");
    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(unix)]
#[test]
fn a_pause_that_runs_out_and_a_quit_leave_science_stopped_until_the_person_turns_it_on() {
    let dir = std::env::temp_dir().join(format!("goose-app-pause-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let boinc = fake_boinc("pause");
    let b = mini_on(&dir, &boinc);
    assert_eq!(b.call("science.set", &json!({"gpu": "on"}))["gpu"], "on"); // science starts off: the person turns it on
    let s = b.call("science.set", &json!({"pause_hours": 1}));
    assert_eq!(s["gpu"], "paused", "{s}");
    assert_eq!(boinc.mode(), "never");
    // the hour runs out (the settings file says it ended long ago), and the wallet restarts
    b.close();
    let f = dir.join("settings.json");
    let mut v: Value = serde_json::from_slice(&std::fs::read(&f).unwrap()).unwrap();
    v["paused_until"] = json!(1);
    std::fs::write(&f, v.to_string()).unwrap();
    let b = mini_on(&dir, &boinc);
    b.science_tick();
    let s = b.call("science.status", &json!({}));
    assert_eq!(s["gpu"], "off", "{s}");
    assert!(boinc.sets().iter().all(|c| c != "auto"), "{:?}", boinc.sets());
    // only the person's own turn-on gives the GPU back
    let s = b.call("science.set", &json!({"gpu": "on"}));
    assert_eq!(s["gpu"], "on", "{s}");
    assert_eq!(boinc.sets().last().map(String::as_str), Some("auto"));
    assert_eq!(boinc.mode(), "according to prefs");
    let _ = std::fs::remove_dir_all(&dir);
}

/// The science look on its own, against the two-mode stand-in (port 1: nothing real is ever reached).
#[cfg(unix)]
fn watch_on(boinc: &FakeBoinc) -> goose_wallet_app::science::Watch {
    let mut w = goose_wallet_app::science::Watch::default();
    w.port = Some(1);
    w.boinccmd = Some(boinc.exe.clone());
    w
}

/// One forced look with science on: (on battery, with "pause on battery" on) or plugged in.
#[cfg(unix)]
fn look_on(w: &mut goose_wallet_app::science::Watch, held: &mut bool, on: bool, battery: bool) -> goose_wallet_app::science::Want {
    w.step(held, true, false, on, 0, secs(), true, Some(battery), 80)
}

/// Audit f3 (2026-12-03): quitting while the wallet's own 90-second battery or heat hold is in force stops
/// science for good. BOINC shows "never" in force then, but its lasting mode is still "auto": the quit must not
/// take the hold for a stop, or science comes back 90 seconds after the wallet is gone.
#[cfg(unix)]
#[test]
fn quitting_during_a_battery_or_heat_hold_stops_science_for_good() {
    use goose_wallet_app::science::Want;
    let boinc = fake_boinc("f3");
    let mut w = watch_on(&boinc);
    let mut held = false;
    assert_eq!(look_on(&mut w, &mut held, true, true), Want::Battery);
    assert_eq!(boinc.calls("--set_gpu_mode "), ["never 90"]);
    assert_eq!((boinc.mode().as_str(), boinc.perm().as_str()), ("never", "according to prefs"), "the hold is in force");
    // the person quits (Backend::close -> Watch::stop)
    w.stop(&mut held);
    assert_eq!(boinc.perm(), "never", "{:?}", boinc.calls("--set_gpu_mode "));
    assert!(held, "the wallet stopped it");
    boinc.temporary_mode_runs_out();
    assert_eq!(boinc.mode(), "never", "science does not come back when the hold's time is up");
    let _ = std::fs::remove_dir_all(&boinc.dir);
}

/// Audit f3b: turning science off (or pausing it) during a hold sends the lasting stop at once.
#[cfg(unix)]
#[test]
fn turning_science_off_during_a_hold_stops_it_for_good_at_once() {
    use goose_wallet_app::science::Want;
    let boinc = fake_boinc("f3b");
    let mut w = watch_on(&boinc);
    let mut held = false;
    assert_eq!(look_on(&mut w, &mut held, true, true), Want::Battery);
    assert_eq!(look_on(&mut w, &mut held, false, true), Want::Off);
    assert!(held);
    assert_eq!(boinc.perm(), "never");
    boinc.temporary_mode_runs_out();
    assert_eq!(boinc.mode(), "never");
    // a lasting stop already there is not sent again
    let before = boinc.calls("--set_gpu_mode ").len();
    assert_eq!(look_on(&mut w, &mut held, false, true), Want::Off);
    assert_eq!(boinc.calls("--set_gpu_mode ").len(), before);
    let _ = std::fs::remove_dir_all(&boinc.dir);
}

/// #187: with science off, a BOINC the person installed is looked at until it took the wallet's lasting stop, and
/// then no `boinccmd` is started at all until the settings change or science is turned on. A BOINC that runs but
/// does not take the stop is still looked at every time.
#[cfg(unix)]
#[test]
fn with_science_off_an_installed_boinc_that_took_the_stop_is_left_alone() {
    use goose_wallet_app::science::Want;
    let boinc = fake_boinc("i187");
    let mut w = watch_on(&boinc);
    w.every = Some(std::time::Duration::ZERO);
    let mut held = false;
    let off = |w: &mut goose_wallet_app::science::Watch, held: &mut bool, force: bool| {
        w.step(held, force, false, false, 0, secs(), true, Some(false), 80)
    };
    let calls = || std::fs::read_to_string(&boinc.log).unwrap_or_default().lines().count();
    // the first look with science off gives BOINC the lasting stop
    assert_eq!(off(&mut w, &mut held, false), Want::Off);
    assert!(held);
    assert_eq!(boinc.perm(), "never");
    // from now on, looks start nothing
    let n = calls();
    for _ in 0..5 {
        assert_eq!(off(&mut w, &mut held, false), Want::Off);
    }
    assert_eq!(calls(), n, "a boinccmd was started with science off and the stop already taken");
    // even when the person turns BOINC's GPU on in BOINC Manager meanwhile: their own BOINC, their choice
    boinc.person_sets("according to prefs");
    assert_eq!(off(&mut w, &mut held, false), Want::Off);
    assert_eq!(calls(), n);
    // a change of the settings looks once more, and gives the stop again
    assert_eq!(off(&mut w, &mut held, true), Want::Off);
    assert_eq!(boinc.perm(), "never");
    let n = calls();
    assert_eq!(off(&mut w, &mut held, false), Want::Off);
    assert_eq!(calls(), n);
    // science on: every look reaches BOINC again
    assert_eq!(w.step(&mut held, true, true, true, 0, secs(), true, Some(false), 80), Want::Run);
    let n = calls();
    assert_eq!(w.step(&mut held, false, false, true, 0, secs(), true, Some(false), 80), Want::Run);
    assert!(calls() > n, "science on, but BOINC was not looked at");
    let _ = std::fs::remove_dir_all(&boinc.dir);
}

/// #187: with science off, a BOINC is left alone only once it took the stop. One that never took it is looked at
/// again, whether it is not running (it may be started with its GPU on), runs but does not answer, or answers but
/// refuses the stop (here with the wallet's saved "held" left over from an earlier start); one that took it and
/// then closed is not.
#[cfg(unix)]
#[test]
fn with_science_off_only_a_boinc_that_did_not_take_the_stop_is_looked_at_again() {
    use goose_wallet_app::science::Want;
    use std::os::unix::fs::PermissionsExt;
    let dir = std::env::temp_dir().join(format!("goose-settings-i187b-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let log = dir.join("log");
    let stub = |name: &str, body: &str| {
        let exe = dir.join(name);
        std::fs::write(&exe, format!("#!/bin/sh\necho \"$*\" >> '{}'\n{body}\n", log.display())).unwrap();
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
        exe
    };
    let not_running = stub("not-running", "echo 'cannot connect to local host' >&2; exit 1");
    let deaf = stub("deaf", "echo 'something else' >&2; exit 1");
    // reads work, the GPU is on, and every set is refused
    let refuses = stub(
        "refuses",
        "case \"$*\" in *--get_cc_status*) printf 'GPU status\\n    not suspended\\n    current mode: according to prefs\\n    perm mode: according to prefs\\n    perm becomes current in 0 sec\\n' ;; *--set_gpu_mode*) echo 'Operation failed: authentication error' >&2; exit 1 ;; esac",
    );
    let calls = || std::fs::read_to_string(&log).unwrap_or_default().lines().count();
    for (exe, held_before, again) in [(not_running.clone(), false, true), (not_running, true, false), (deaf, true, true), (refuses, true, true)] {
        let _ = std::fs::remove_file(&log);
        let mut w = goose_wallet_app::science::Watch::default();
        (w.port, w.boinccmd, w.every) = (Some(1), Some(exe.clone()), Some(std::time::Duration::ZERO));
        let mut held = held_before;
        assert_eq!(w.step(&mut held, false, false, false, 0, secs(), true, Some(false), 80), Want::Off);
        let n = calls();
        assert!(n >= 1);
        assert_eq!(w.step(&mut held, false, false, false, 0, secs(), true, Some(false), 80), Want::Off);
        assert_eq!(calls() > n, again, "{} held {held_before}: {}", exe.display(), w.boinc);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// Audit f7: a battery or heat hold never cuts the person's own "Snooze GPU" short (BOINC keeps one temporary
/// mode, so a 90-second hold would replace the person's hour). The wallet's own holds are still renewed.
#[cfg(unix)]
#[test]
fn a_battery_or_heat_hold_leaves_the_persons_own_snooze_alone() {
    use goose_wallet_app::science::Want;
    let boinc = fake_boinc("f7");
    boinc.person_snoozes(3600);
    let snooze_ends = boinc.until();
    let mut w = watch_on(&boinc);
    let mut held = false;
    // unplugged for a moment, then plugged in again
    assert_eq!(look_on(&mut w, &mut held, true, true), Want::Battery);
    assert_eq!(look_on(&mut w, &mut held, true, false), Want::Run);
    assert!(boinc.calls("--set_gpu_mode ").is_empty(), "{:?}", boinc.calls("--set_gpu_mode "));
    assert_eq!(boinc.until(), snooze_ends, "the person's snooze still ends when they said");
    // a lasting stop of the person's: no hold over it either
    boinc.person_sets("never");
    assert_eq!(look_on(&mut w, &mut held, true, true), Want::Battery);
    assert!(boinc.calls("--set_gpu_mode ").is_empty());
    // with nothing of the person's in force, the wallet's own hold is set and renewed at every look
    boinc.person_sets("according to prefs");
    assert_eq!(look_on(&mut w, &mut held, true, true), Want::Battery);
    assert_eq!(look_on(&mut w, &mut held, true, true), Want::Battery);
    assert_eq!(boinc.calls("--set_gpu_mode "), ["never 90", "never 90"]);
    assert!(!held, "a hold is not the wallet's lasting stop");
    let _ = std::fs::remove_dir_all(&boinc.dir);
}

/// Audit f4: the science look has a thread and timer of its own. A tick held up by a slow link (here a goose
/// pool that takes its time to answer) does not hold it: BOINC is still looked at, so a battery or heat hold is
/// renewed before it runs out.
#[cfg(unix)]
#[test]
fn a_slow_tick_does_not_hold_up_the_science_look() {
    use std::io::Read;
    let dir = std::env::temp_dir().join(format!("goose-app-slowtick-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    // a goose pool that reads each request and then says nothing for a long while
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let pool = format!("http://127.0.0.1:{}", l.local_addr().unwrap().port());
    std::thread::spawn(move || {
        for c in l.incoming().flatten() {
            std::thread::spawn(move || {
                let mut c = c;
                let mut buf = [0u8; 4096];
                let _ = c.read(&mut buf);
                std::thread::sleep(std::time::Duration::from_secs(30));
            });
        }
    });
    let b = quiet(
        Backend::open(Config {
            edition: Some(Edition::Mini),
            data: dir.clone(),
            net: "goosecoin-3-test".into(),
            test_params: vec![],
            genesis_time: None,
            peers: vec![],
            pool_url: Some(pool),
            allow_private_peers: true,
        })
        .unwrap(),
    );
    let boinc = fake_boinc("slowtick");
    b.set_science_boinccmd(boinc.exe.clone());
    b.set_science_every(std::time::Duration::from_millis(500));
    assert_eq!(b.call("wallet.create", &json!({"password": null, "passphrase": null}))["ok"], Value::Bool(true));
    assert_eq!(b.call("science.set", &json!({"gpu": "on"}))["gpu"], "on");
    b.start_science();
    let t = b.clone();
    let tick = std::thread::spawn(move || t.tick());
    std::thread::sleep(std::time::Duration::from_millis(500));
    let before = boinc.looks();
    std::thread::sleep(std::time::Duration::from_secs(4));
    let during = boinc.looks() - before;
    assert!(!tick.is_finished(), "the tick was meant to be waiting on the pool");
    assert!(during >= 2, "BOINC was looked at {during} times in 4 s while the tick waited");
    // closing ends the science thread: nothing reaches BOINC after it
    b.close();
    std::thread::sleep(std::time::Duration::from_millis(1500));
    let after = boinc.looks();
    std::thread::sleep(std::time::Duration::from_millis(2500));
    assert_eq!(boinc.looks(), after, "a look after close");
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&boinc.dir);
}

#[test]
fn science_starts_off_and_says_which_boinc_it_has_and_the_kessler_account_commands_wait_for_the_bundle() {
    let dir = std::env::temp_dir().join(format!("goose-app-bundle-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let b = mini(&dir);
    let s = b.call("science.status", &json!({}));
    assert_eq!(s["gpu"], "off", "a new wallet starts with science off");
    assert!(matches!(s["client"].as_str(), Some("installed" | "none")), "{s}");
    assert_eq!(
        (s["account"].as_str(), s["account_name"].is_null(), s["team_state"].as_str(), s["setup_note"].as_str()),
        (Some("none"), true, Some("unknown"), Some(""))
    );
    for c in ["science.sign_in", "science.create_account", "science.sign_in_key", "science.sign_out", "science.join_team"] {
        let r = b.call(c, &json!({"email": "a@b.c", "password": "x", "name": "Goose", "invite": "i", "key": "00112233445566778899aabbccddeeff"}));
        assert_eq!(r["ok"], false, "{c}");
        assert!(!r.to_string().contains("\"x\""), "{r}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// Audit G-17: quitting stops science within the few seconds Windows gives a program at log-off and shutdown,
/// even with a BOINC that hangs and a look at it under way when the wallet quits.
#[cfg(unix)]
#[test]
fn quitting_is_done_in_under_four_seconds_even_with_a_boinc_that_hangs() {
    use std::os::unix::fs::PermissionsExt;
    let dir = std::env::temp_dir().join(format!("goose-app-hang-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let exe = dir.join("boinccmd-hangs");
    std::fs::write(&exe, "#!/bin/sh\nsleep 30\n").unwrap();
    std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
    let b = mini(&dir.join("w"));
    b.set_science_boinccmd(exe);
    // a look is under way (it would wait 8 s for BOINC) when the person quits
    let t = b.clone();
    let look = std::thread::spawn(move || t.science_tick());
    std::thread::sleep(std::time::Duration::from_millis(300));
    let t0 = std::time::Instant::now();
    b.close();
    let took = t0.elapsed();
    assert!(took < std::time::Duration::from_secs(4), "quitting took {took:?}");
    let t1 = std::time::Instant::now();
    look.join().unwrap();
    assert!(t1.elapsed() < std::time::Duration::from_secs(1), "the look did not give up");
    let _ = std::fs::remove_dir_all(&dir);
}

/// The maintainer's choice (D1, 12-03): quitting always stops BOINC's GPU work, for a person who used science in the
/// wallet and for one who never touched it. The next start reads "off" and nothing gives the GPU back by itself.
#[cfg(unix)]
#[test]
fn quitting_stops_boincs_gpu_whether_or_not_the_person_used_science() {
    for used in [false, true] {
        let dir = std::env::temp_dir().join(format!("goose-app-quit-{used}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let boinc = fake_boinc(&format!("quit-{used}"));
        let b = mini_on(&dir, &boinc);
        if used {
            assert_eq!(b.call("science.set", &json!({"gpu": "on"}))["gpu"], "on");
        }
        assert_eq!(boinc.perm(), "according to prefs");
        b.close();
        assert_eq!(boinc.perm(), "never", "used science: {used}");
        // the next start: off, and BOINC's GPU stays stopped
        let b = mini_on(&dir, &boinc);
        b.science_tick();
        assert_eq!(b.call("science.status", &json!({}))["gpu"], "off");
        assert!(boinc.sets().iter().all(|m| m != "auto"), "{:?}", boinc.sets());
        assert_eq!(boinc.perm(), "never");
        b.close();
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&boinc.dir);
    }
}

/// Issue 232: BOINC does not answer while the wallet quits, so the wallet's stop never reaches it. The next start
/// reads "off" all the same and stops it then. A restart into an update comes back as it was: on, and BOINC untouched;
/// one that is opened only long after (`late`: its note counts no more) reads "off" like any other start.
#[cfg(unix)]
#[test]
fn a_quit_leaves_science_off_also_when_boinc_did_not_answer() {
    for (restart, late) in [(false, false), (true, false), (true, true)] {
        let dir = std::env::temp_dir().join(format!("goose-app-232-{restart}-{late}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let boinc = fake_boinc(&format!("232-{restart}-{late}"));
        let b = mini_on(&dir, &boinc);
        assert_eq!(b.call("science.set", &json!({"gpu": "on"}))["gpu"], "on");
        b.set_science_boinccmd("/bin/false".into());
        if restart {
            b.close_for_restart();
        } else {
            b.close();
        }
        assert_eq!(boinc.perm(), "according to prefs", "the stop did not reach BOINC");
        if late {
            std::fs::remove_file(dir.join("restart.json")).unwrap();
        }
        let before = boinc.sets().len();
        let b = mini_on(&dir, &boinc);
        b.science_tick();
        let s = b.call("science.status", &json!({}));
        let after: Vec<String> = boinc.sets()[before..].to_vec();
        if restart && !late {
            assert_eq!((s["gpu"].as_str(), after.is_empty()), (Some("on"), true), "{s} {after:?}");
        } else {
            assert_eq!((s["gpu"].as_str(), boinc.perm().as_str()), (Some("off"), "never"), "{s}");
            assert!(after.iter().all(|m| m != "auto"), "{after:?}");
        }
        b.close();
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&boinc.dir);
    }
}

/// The maintainer's choice (12-04, "Restart when idle"): after an update is in place the wallet restarts into it, and
/// science carries on as it was. On before: the new start gives BOINC's GPU back. Off before: it stays off.
/// A restart note that is not fresh (not this restart) leaves science stopped, as any quit does.
#[cfg(unix)]
#[test]
fn a_restart_into_an_update_carries_science_on_as_it_was_and_never_turns_it_on() {
    use goose_wallet_app::backend::{restart_ok, RESTART_FILE};
    for (case, on, stale) in [("on", true, false), ("off", false, false), ("stale", true, true)] {
        let dir = std::env::temp_dir().join(format!("goose-app-restart-{case}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let boinc = fake_boinc(&format!("restart-{case}"));
        let b = mini_on(&dir, &boinc);
        assert!(!b.restart_due(), "no update is in place");
        if on {
            assert_eq!(b.call("science.set", &json!({"gpu": "on"}))["gpu"], "on");
        }
        b.close_for_restart();
        // stopped on the way out, as a quit stops it
        assert_eq!(boinc.perm(), "never", "{case}");
        let note = dir.join(RESTART_FILE);
        let v: Value = serde_json::from_slice(&std::fs::read(&note).unwrap()).unwrap();
        assert_eq!(v["science"], on, "{case}: {v}");
        assert_eq!(v["mining"], false, "{case}: {v}");
        if stale {
            std::fs::write(&note, json!({"time": 1, "mining": false, "science": true}).to_string()).unwrap();
        }
        let before = boinc.sets().len();
        let b = mini_on(&dir, &boinc);
        assert!(!note.exists(), "{case}: the note is read once");
        b.science_tick();
        let s = b.call("science.status", &json!({}));
        let after: Vec<String> = boinc.sets()[before..].to_vec();
        if on && !stale {
            assert_eq!(s["gpu"], "on", "{case}: {s}");
            assert_eq!(after.last().map(String::as_str), Some("auto"), "{case}: {after:?}");
            assert_eq!(boinc.perm(), "according to prefs");
        } else {
            assert_eq!(s["gpu"], "off", "{case}: {s}");
            assert!(after.iter().all(|m| m != "auto"), "{case}: {after:?}");
            assert_eq!(boinc.perm(), "never");
        }
        b.close();
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&boinc.dir);
    }
    // the restart waits while a send is on its way or being made, and never locks an open password wallet
    assert!(restart_ok(true, false, false));
    assert!(!restart_ok(true, true, false));
    assert!(!restart_ok(true, false, true));
    assert!(!restart_ok(false, false, false));
}

/// Issue 213: a restart into an update gives the GPU back only where the wallet's own quit stopped it. The person
/// stopped BOINC's GPU in BOINC Manager ("GPU never" or "Snooze GPU") with the wallet's switch still on: the new
/// start leaves it stopped. With the GPU running, the wallet's own stop is undone. With no restart note (or an old
/// one), nothing is given back.
#[cfg(unix)]
#[test]
fn a_restart_into_an_update_never_undoes_a_stop_made_in_boinc_manager() {
    use goose_wallet_app::backend::RESTART_FILE;
    for case in ["manager-never", "snooze", "running", "no-note", "old-note"] {
        let dir = std::env::temp_dir().join(format!("goose-app-213-{case}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let boinc = fake_boinc(&format!("213-{case}"));
        let b = mini_on(&dir, &boinc);
        assert_eq!(b.call("science.set", &json!({"gpu": "on"}))["gpu"], "on");
        match case {
            "manager-never" => boinc.person_sets("never"),
            "snooze" => boinc.person_snoozes(3600),
            _ => {}
        }
        b.close_for_restart();
        let note = dir.join(RESTART_FILE);
        let v: Value = serde_json::from_slice(&std::fs::read(&note).unwrap()).unwrap();
        let ours = matches!(case, "running" | "no-note" | "old-note");
        assert_eq!(v["science"], ours, "{case}: {v}");
        match case {
            "no-note" => std::fs::remove_file(&note).unwrap(),
            "old-note" => std::fs::write(&note, json!({"time": 1, "mining": false, "science": true}).to_string()).unwrap(),
            _ => {}
        }
        let before = boinc.sets().len();
        let b = mini_on(&dir, &boinc);
        b.science_tick();
        b.call("science.status", &json!({}));
        let after: Vec<String> = boinc.sets()[before..].to_vec();
        if case == "running" {
            assert_eq!(after.last().map(String::as_str), Some("auto"), "{case}: {after:?}");
            assert_eq!(boinc.mode(), "according to prefs", "{case}");
        } else {
            assert!(after.iter().all(|m| m != "auto"), "{case}: the GPU was given back: {after:?}");
            assert_eq!(boinc.mode(), "never", "{case}");
        }
        b.close();
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&boinc.dir);
    }
}

/// A crash, a kill or a power cut, as far as the data folder can tell: what runs below the wallet stops and
/// nothing else happens. No quit, so the settings and BOINC's GPU stay as they were.
fn crash(b: std::sync::Arc<Backend>) {
    b.stop_engines();
    drop(b);
}

/// A quit, and the folder let go of (a wallet with its own node holds it for as long as it lives).
fn quit(b: std::sync::Arc<Backend>) {
    b.close();
    drop(b);
}

fn mining_on(b: &Backend) -> Value {
    b.call("mining.status", &json!({}))["on"].clone()
}

fn saved_settings(dir: &std::path::Path) -> Value {
    serde_json::from_slice(&std::fs::read(dir.join("settings.json")).unwrap()).unwrap()
}

/// Issue 158: after a crash (no quit), the next start turns nothing on by itself. Science that was on reads
/// "off", the BOINC that kept running is stopped and never given "auto", and mining stays off although
/// "start mining when the wallet opens" is on and science was on. Both come back only by the person's own
/// turn-on, also after a quit and a new start in between; from then on the setting counts again as it always did.
#[cfg(unix)]
#[test]
fn after_a_crash_science_and_mining_stay_off_until_the_person_turns_them_on() {
    let dir = std::env::temp_dir().join(format!("goose-app-158-crash-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let boinc = fake_boinc("158-crash");
    let open = || {
        let b = full(&dir);
        b.set_science_boinccmd(boinc.exe.clone());
        b
    };
    let unlock = |b: &Backend| assert_eq!(b.call("wallet.unlock", &json!({"password": null}))["ok"], Value::Bool(true));
    let b = open();
    assert_eq!(b.call("wallet.create", &json!({"password": null, "passphrase": null}))["ok"], Value::Bool(true));
    assert_eq!(b.call("settings.set", &json!({"start_mining": true}))["start_mining"], true);
    assert_eq!(b.call("science.set", &json!({"gpu": "on"}))["gpu"], "on");
    assert_eq!(mining_on(&b), Value::Bool(true), "science on brings mining with it");
    assert_eq!(saved_settings(&dir)["running"], true, "a wallet runs on the folder");
    crash(b);
    assert_eq!(boinc.perm(), "according to prefs", "nothing stopped BOINC: the wallet was killed");
    let before = boinc.sets().len();

    let b = open();
    b.science_tick();
    let s = b.call("science.status", &json!({}));
    assert_eq!(s["gpu"], "off", "{s}");
    assert_eq!(saved_settings(&dir)["gpu_on"], false);
    assert_eq!(boinc.perm(), "never", "the BOINC that ran on after the crash is stopped");
    assert!(boinc.sets()[before..].iter().all(|m| m != "auto"), "{:?}", boinc.sets());
    unlock(&b);
    assert_eq!(mining_on(&b), Value::Bool(false), "mining came back by itself after the crash");
    assert_eq!(b.call("settings.get", &json!({}))["mining_waits"], true, "the screens can say that mining waits");
    // locked and opened again in the same run: still nothing by itself
    assert_eq!(b.call("wallet.lock", &json!({}))["ok"], Value::Bool(true));
    unlock(&b);
    assert_eq!(mining_on(&b), Value::Bool(false));
    assert_eq!(b.call("science.status", &json!({}))["gpu"], "off");
    // a quit and a new start, and the person has turned nothing on yet: still nothing by itself
    quit(b);
    let v = saved_settings(&dir);
    assert_eq!((v["running"].clone(), v["mining_waits"].clone()), (json!(false), json!(true)), "{v}");
    let b = open();
    b.science_tick();
    unlock(&b);
    assert_eq!(mining_on(&b), Value::Bool(false), "mining came back by itself at the second start after the crash");
    assert_eq!(b.call("science.status", &json!({}))["gpu"], "off");
    // the person's own start: from here the setting counts again
    assert_eq!(b.call("mining.set", &json!({"on": true}))["on"], true);
    assert_eq!(b.call("settings.get", &json!({}))["mining_waits"], false);
    assert_eq!(b.call("wallet.lock", &json!({}))["ok"], Value::Bool(true));
    assert_eq!(mining_on(&b), Value::Bool(false), "the lock stops mining");
    unlock(&b);
    assert_eq!(mining_on(&b), Value::Bool(true), "the setting starts mining again once the person started it");
    // and their own turn-on gives BOINC's GPU back
    assert_eq!(b.call("science.set", &json!({"gpu": "on"}))["gpu"], "on");
    assert_eq!(boinc.perm(), "according to prefs");
    quit(b);
    assert_eq!(saved_settings(&dir)["running"], false, "a quit takes the mark away");

    // after a quit the next start is an ordinary one, as before: science reads "off", the setting starts mining
    let b = open();
    b.science_tick();
    assert_eq!(b.call("science.status", &json!({}))["gpu"], "off");
    unlock(&b);
    assert_eq!(mining_on(&b), Value::Bool(true), "an ordinary start follows the setting");
    b.close();
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&boinc.dir);
}

/// Issue 158: turning science on after a crash is the person's own turn-on too: mining comes with it, and the
/// setting counts again from there.
#[cfg(unix)]
#[test]
fn after_a_crash_turning_science_on_brings_mining_back() {
    let dir = std::env::temp_dir().join(format!("goose-app-158-science-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let boinc = fake_boinc("158-science");
    let open = || {
        let b = full(&dir);
        b.set_science_boinccmd(boinc.exe.clone());
        b
    };
    let b = open();
    assert_eq!(b.call("wallet.create", &json!({"password": null, "passphrase": null}))["ok"], Value::Bool(true));
    assert_eq!(b.call("settings.set", &json!({"start_mining": true}))["start_mining"], true);
    assert_eq!(b.call("mining.set", &json!({"on": true}))["on"], true);
    crash(b);
    let b = open();
    assert_eq!(b.call("wallet.unlock", &json!({"password": null}))["ok"], Value::Bool(true));
    assert_eq!(mining_on(&b), Value::Bool(false));
    let s = b.call("science.set", &json!({"gpu": "on"}));
    assert_eq!((s["gpu"].clone(), s["mining_started"].clone()), (json!("on"), json!(true)), "{s}");
    // science off again, then a lock: the setting starts mining at the next open, as in any run
    assert_eq!(b.call("science.set", &json!({"gpu": "off"}))["gpu"], "off");
    assert_eq!(b.call("wallet.lock", &json!({}))["ok"], Value::Bool(true));
    assert_eq!(b.call("wallet.unlock", &json!({"password": null}))["ok"], Value::Bool(true));
    assert_eq!(mining_on(&b), Value::Bool(true));
    b.close();
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&boinc.dir);
}

/// Issue 158: a pause in force when the wallet crashed is left to run out, as after a quit: it reads "paused",
/// nothing is given back, and when its time is up (here: while the wallet is down) the switch reads "off".
#[cfg(unix)]
#[test]
fn a_pause_in_force_at_a_crash_is_left_to_run_out() {
    let dir = std::env::temp_dir().join(format!("goose-app-158-pause-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let boinc = fake_boinc("158-pause");
    let b = mini_on(&dir, &boinc);
    assert_eq!(b.call("science.set", &json!({"gpu": "on"}))["gpu"], "on");
    assert_eq!(b.call("science.set", &json!({"pause_hours": 1}))["gpu"], "paused");
    crash(b);
    let before = boinc.sets().len();
    let b = mini_on(&dir, &boinc);
    b.science_tick();
    let s = b.call("science.status", &json!({}));
    assert_eq!(s["gpu"], "paused", "{s}");
    assert!(s["paused_until"].as_u64().is_some_and(|t| t > secs()), "{s}");
    assert!(boinc.sets()[before..].iter().all(|m| m != "auto"), "{:?}", boinc.sets());
    assert_eq!(boinc.perm(), "never");
    // a second crash, and this time the pause runs out while the wallet is down: the start reads "off"
    crash(b);
    let mut v = saved_settings(&dir);
    v["paused_until"] = json!(secs() - 10);
    std::fs::write(dir.join("settings.json"), v.to_string()).unwrap();
    let b = mini_on(&dir, &boinc);
    b.science_tick();
    let s = b.call("science.status", &json!({}));
    assert_eq!(s["gpu"], "off", "{s}");
    assert!(boinc.sets()[before..].iter().all(|m| m != "auto"), "{:?}", boinc.sets());
    assert_eq!(boinc.perm(), "never");
    b.close();
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&boinc.dir);
}

/// Issue 158: a restart into an update in the run after a crash is no quit by the person: the new program still
/// starts nothing by the setting. Once the person has started mining, a restart carries it on as before.
#[test]
fn a_restart_into_an_update_in_the_run_after_a_crash_still_waits_for_the_person() {
    use goose_wallet_app::backend::RESTART_FILE;
    let dir = std::env::temp_dir().join(format!("goose-app-158-restart-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let unlock = |b: &Backend| assert_eq!(b.call("wallet.unlock", &json!({"password": null}))["ok"], Value::Bool(true));
    let note = || -> Value { serde_json::from_slice(&std::fs::read(dir.join(RESTART_FILE)).unwrap()).unwrap() };
    let b = full(&dir);
    assert_eq!(b.call("wallet.create", &json!({"password": null, "passphrase": null}))["ok"], Value::Bool(true));
    assert_eq!(b.call("settings.set", &json!({"start_mining": true}))["start_mining"], true);
    assert_eq!(b.call("mining.set", &json!({"on": true}))["on"], true);
    crash(b);
    let b = full(&dir);
    unlock(&b);
    assert_eq!(mining_on(&b), Value::Bool(false));
    b.close_for_restart();
    drop(b);
    assert_eq!((note()["mining"].clone(), saved_settings(&dir)["mining_waits"].clone()), (json!(false), json!(true)));
    let b = full(&dir);
    unlock(&b);
    assert_eq!(mining_on(&b), Value::Bool(false), "the restart started mining by the setting");
    assert_eq!(b.call("mining.set", &json!({"on": true}))["on"], true);
    b.close_for_restart();
    drop(b);
    assert_eq!((note()["mining"].clone(), saved_settings(&dir)["mining_waits"].clone()), (json!(true), json!(false)));
    let b = full(&dir);
    unlock(&b);
    assert_eq!(mining_on(&b), Value::Bool(true), "mining carries on over the restart");
    b.close();
    let _ = std::fs::remove_dir_all(&dir);
}

/// Issue 158: a crash of the window's own thread stops science as a quit does, but it is no quit: the next start
/// turns nothing on by itself.
#[cfg(unix)]
#[test]
fn a_crash_of_the_window_stops_science_and_the_next_start_turns_nothing_on() {
    let dir = std::env::temp_dir().join(format!("goose-app-158-window-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let boinc = fake_boinc("158-window");
    let open = || {
        let b = full(&dir);
        b.set_science_boinccmd(boinc.exe.clone());
        b
    };
    let b = open();
    assert_eq!(b.call("wallet.create", &json!({"password": null, "passphrase": null}))["ok"], Value::Bool(true));
    assert_eq!(b.call("settings.set", &json!({"start_mining": true}))["start_mining"], true);
    assert_eq!(b.call("science.set", &json!({"gpu": "on"}))["gpu"], "on");
    b.close_after_crash();
    drop(b);
    assert_eq!(boinc.perm(), "never", "science is stopped on the way out");
    assert_eq!(saved_settings(&dir)["running"], true, "no quit: the mark stays");
    let before = boinc.sets().len();
    let b = open();
    b.science_tick();
    assert_eq!(b.call("science.status", &json!({}))["gpu"], "off");
    assert!(boinc.sets()[before..].iter().all(|m| m != "auto"), "{:?}", boinc.sets());
    assert_eq!(b.call("wallet.unlock", &json!({"password": null}))["ok"], Value::Bool(true));
    assert_eq!(mining_on(&b), Value::Bool(false));
    b.close();
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&boinc.dir);
}

/// Issue 158: the weekly schedule starts no mining after a crash either. A change that came due while the wallet
/// was down moves the dials and nothing else, at every tick, and so does a change the person edits in. Switching
/// the schedule on is their own turn-on: the change in force acts as it always does.
#[test]
fn after_a_crash_the_weekly_schedule_moves_the_dials_and_starts_no_mining() {
    let dir = std::env::temp_dir().join(format!("goose-app-158-schedule-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let b = full(&dir);
    assert_eq!(b.call("wallet.create", &json!({"password": null, "passphrase": null}))["ok"], Value::Bool(true));
    let max = b.call("settings.get", &json!({}))["max_threads"].clone();
    // Flat every day from midnight: in force now, and it starts mining as its preset button does
    let g = b.call("settings.set", &json!({"schedule_on": true, "schedule": [{"days": 127, "at": 0, "level": "flat"}]}));
    assert_eq!((g["schedule_now"].clone(), mining_on(&b)), (json!("flat"), json!(true)), "{g}");
    assert_eq!(b.call("settings.set", &json!({"threads": 1}))["threads"], 1);
    crash(b);
    // as if the change had come due while the PC was off: it has not acted yet
    let mut v = saved_settings(&dir);
    v["schedule_done"] = json!(0);
    std::fs::write(dir.join("settings.json"), v.to_string()).unwrap();
    let b = full(&dir);
    assert_eq!(b.call("wallet.unlock", &json!({"password": null}))["ok"], Value::Bool(true));
    for _ in 0..2 {
        b.tick();
        assert_eq!(mining_on(&b), Value::Bool(false), "the schedule started mining after the crash");
    }
    let s = b.call("settings.get", &json!({}));
    assert_eq!((s["threads"].clone(), s["mining_waits"].clone()), (max, json!(true)), "the change still moves the dials: {s}");
    // an edit of its rows is no turn-on: the new change in force moves the dials too, and starts nothing
    let g = b.call("settings.set", &json!({"schedule": [{"days": 127, "at": 0, "level": "quiet"}]}));
    assert_eq!((g["mining_waits"].clone(), g["threads"].clone(), mining_on(&b)), (json!(true), json!(1), json!(false)), "{g}");
    // switched off and on again by the person: the change in force acts
    assert_eq!(b.call("settings.set", &json!({"schedule_on": false}))["mining_waits"], true);
    assert_eq!(mining_on(&b), Value::Bool(false));
    assert_eq!(b.call("settings.set", &json!({"schedule_on": true}))["mining_waits"], false);
    assert_eq!(mining_on(&b), Value::Bool(true));
    b.close();
    let _ = std::fs::remove_dir_all(&dir);
}

/// Issue 158: the wait is saved, so a start that ends before the person could do anything (its window would not
/// open, and the wallet closes as at a quit) does not use it up. Switching "start mining when the wallet opens"
/// on again is the person's own instruction: the setting counts again from the next open.
#[test]
fn the_wait_after_a_crash_outlasts_a_failed_start_and_ends_when_the_setting_is_switched_on_again() {
    let dir = std::env::temp_dir().join(format!("goose-app-158-failed-start-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let unlock = |b: &Backend| assert_eq!(b.call("wallet.unlock", &json!({"password": null}))["ok"], Value::Bool(true));
    let b = full(&dir);
    assert_eq!(b.call("wallet.create", &json!({"password": null, "passphrase": null}))["ok"], Value::Bool(true));
    assert_eq!(b.call("settings.set", &json!({"start_mining": true}))["start_mining"], true);
    assert_eq!(b.call("mining.set", &json!({"on": true}))["on"], true);
    crash(b);
    quit(full(&dir)); // the start after the crash cannot open its window: the shell closes the wallet and gives up
    let v = saved_settings(&dir);
    assert_eq!((v["running"].clone(), v["mining_waits"].clone()), (json!(false), json!(true)), "{v}");
    let b = full(&dir);
    unlock(&b);
    assert_eq!(mining_on(&b), Value::Bool(false), "a failed start in between used the wait up");
    // off changes nothing; on again is the person's word
    assert_eq!(b.call("settings.set", &json!({"start_mining": false}))["mining_waits"], true);
    assert_eq!(b.call("settings.set", &json!({"start_mining": true}))["mining_waits"], false);
    assert_eq!(mining_on(&b), Value::Bool(false), "the setting acts when the wallet opens, not when it is switched");
    assert_eq!(b.call("wallet.lock", &json!({}))["ok"], Value::Bool(true));
    unlock(&b);
    assert_eq!(mining_on(&b), Value::Bool(true));
    b.close();
    let _ = std::fs::remove_dir_all(&dir);
}

/// Issue 158: turning science on ends the wait during the schedule's Rest too. Mining rests with science as it
/// always does there, and is given back when Rest ends, as after a start by the setting.
#[cfg(unix)]
#[test]
fn after_a_crash_science_turned_on_during_rest_ends_the_wait() {
    let dir = std::env::temp_dir().join(format!("goose-app-158-rest-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let boinc = fake_boinc("158-rest");
    let open = || {
        let b = full(&dir);
        b.set_science_boinccmd(boinc.exe.clone());
        b
    };
    let b = open();
    assert_eq!(b.call("wallet.create", &json!({"password": null, "passphrase": null}))["ok"], Value::Bool(true));
    assert_eq!(b.call("settings.set", &json!({"start_mining": true}))["start_mining"], true);
    let g = b.call("settings.set", &json!({"schedule_on": true, "schedule": [{"days": 127, "at": 0, "level": "rest"}]}));
    assert_eq!(g["schedule_now"], "rest", "{g}");
    crash(b);
    let b = open();
    assert_eq!(b.call("wallet.unlock", &json!({"password": null}))["ok"], Value::Bool(true));
    b.tick();
    assert_eq!(b.call("settings.get", &json!({}))["mining_waits"], true);
    let s = b.call("science.set", &json!({"gpu": "on"}));
    assert!(s["mining_started"].is_null() && s["note"].as_str().is_some_and(|n| n.starts_with("Resting")), "{s}");
    assert_eq!(b.call("settings.get", &json!({}))["mining_waits"], false, "science on is the person's own turn-on");
    assert_eq!(mining_on(&b), Value::Bool(false), "mining rests while Rest holds science");
    // Rest ends: mining comes back, as it does when the setting met a Rest at the start
    assert_eq!(b.call("settings.set", &json!({"schedule_on": false}))["schedule_now"], Value::Null);
    assert_eq!(b.call("science.status", &json!({}))["gpu"], "on");
    assert_eq!(mining_on(&b), Value::Bool(true), "science is on and Rest is over, but mining stayed off");
    b.close();
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&boinc.dir);
}

/// Issue 158: a look (--check) is no start. After a crash it writes nothing, so the start that follows still
/// finds the mark; and a start that fails before it is complete leaves no mark of a running wallet.
#[test]
fn a_look_or_a_failed_start_never_counts_as_a_run() {
    let dir = std::env::temp_dir().join(format!("goose-app-158-look-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let cfg = || Config {
        edition: Some(Edition::Mini),
        data: dir.clone(),
        net: "goosecoin-3-test".into(),
        test_params: vec![],
        genesis_time: None,
        peers: vec![],
        pool_url: Some("http://127.0.0.1:9".into()),
        allow_private_peers: false,
    };
    let b = mini(&dir);
    assert_eq!(b.call("science.set", &json!({"gpu": "on"}))["ok"], Value::Bool(true));
    crash(b);
    let saved = std::fs::read(dir.join("settings.json")).unwrap();
    let v = saved_settings(&dir);
    assert_eq!((v["running"].clone(), v["gpu_on"].clone()), (json!(true), json!(true)), "{v}");
    let look = Backend::open_to_look(cfg()).unwrap();
    assert_eq!(look.call("app.info", &json!({}))["ok"], Value::Bool(true));
    look.stop_engines();
    drop(look);
    assert_eq!(std::fs::read(dir.join("settings.json")).unwrap(), saved, "--check wrote the settings");
    let b = mini(&dir);
    assert_eq!(b.call("science.status", &json!({}))["gpu"], "off", "the start after the look still sees the crash");
    b.close();

    // a start that fails (here: a proxy setting that does not read) is no run of the wallet
    let mut v = saved_settings(&dir);
    assert_eq!(v["running"], false);
    v["proxy"] = json!("not a proxy");
    std::fs::write(dir.join("settings.json"), v.to_string()).unwrap();
    assert!(Backend::open(cfg()).is_err());
    assert_eq!(saved_settings(&dir)["running"], false, "a failed start left the mark of a running wallet");
    let _ = std::fs::remove_dir_all(&dir);
}

/// `app.info`'s wallet ("open", "locked") and whether mining is on.
fn seen(b: &Backend) -> (Value, Value) {
    (b.call("app.info", &json!({}))["wallet"].clone(), mining_on(b))
}

fn opens_and_mines() -> (Value, Value) {
    (json!("open"), json!(true))
}

fn stays_locked() -> (Value, Value) {
    (json!("locked"), json!(false))
}

/// A folder with a new wallet that was opened by `open`.
fn new_wallet(
    tag: &str,
    password: Option<&str>,
    open: fn(&std::path::Path) -> std::sync::Arc<Backend>,
) -> (std::path::PathBuf, std::sync::Arc<Backend>) {
    let dir = std::env::temp_dir().join(format!("goose-app-alone-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let b = open(&dir);
    assert_eq!(b.call("wallet.create", &json!({"password": password, "passphrase": null}))["ok"], true);
    (dir, b)
}

/// A restart into an update: a wallet without a password that was mining opens and mines on with nobody there, also with
/// "start mining when the wallet opens" off, with its own node and in light mode (where nothing answers yet, as on a PC
/// without its network: each tick tries again). Not mining before, locked before, an old note or a password: it stays
/// locked, and so does an ordinary start.
#[test]
fn after_an_update_a_wallet_without_a_password_opens_and_mines_on_with_no_click() {
    use goose_wallet_app::backend::RESTART_FILE;
    let pw = Some("a long password");
    type Open = fn(&std::path::Path) -> std::sync::Arc<Backend>;
    let cases: [(&str, Open, Option<&str>, bool); 7] = [
        ("node", full, None, true),
        ("light", mini, None, true),
        ("off", full, None, false),
        ("locked", full, None, false),
        ("old-note", full, None, false),
        ("quit", full, None, false),
        ("password", full, pw, false),
    ];
    for (case, open, password, by_itself) in cases {
        let (dir, b) = new_wallet(case, password, open);
        assert_eq!(b.call("settings.set", &json!({"start_mining": false}))["start_mining"], false);
        // (no pool answers the light wallet here, so its mining never started: below, the note says that it had)
        b.call("mining.set", &json!({"on": case != "off", "threads": 1}));
        assert_eq!(mining_on(&b), json!(!["off", "light"].contains(&case)), "{case}");
        if case == "locked" {
            assert_eq!(b.call("wallet.lock", &json!({}))["ok"], true);
        }
        if case == "quit" {
            b.close();
        } else {
            b.close_for_restart();
        }
        drop(b);
        let note = |t: u64| std::fs::write(dir.join(RESTART_FILE), json!({"time": t, "mining": true, "science": false}).to_string());
        match case {
            "light" => note(secs()).unwrap(),
            "old-note" => note(1).unwrap(),
            _ => {}
        }
        let b = open(&dir);
        assert_eq!(seen(&b), if by_itself { opens_and_mines() } else { stays_locked() }, "{case}");
        b.tick();
        assert_eq!(seen(&b), if by_itself { opens_and_mines() } else { stays_locked() }, "{case}, after a tick");
        quit(b);
        // the note counted once: the start after it is an ordinary one
        let b = open(&dir);
        assert_eq!(seen(&b), stays_locked(), "{case}, the next start");
        quit(b);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// The update came while the schedule's Rest held mining: the wallet opens, mining rests on, and it is given back when
/// Rest ends, as it would have been without the update.
#[test]
fn an_update_during_rest_does_not_lose_the_mining_that_rests() {
    let (dir, b) = new_wallet("rest", None, full);
    assert_eq!(b.call("settings.set", &json!({"start_mining": false}))["ok"], true);
    assert_eq!(b.call("mining.set", &json!({"on": true, "threads": 1}))["on"], true);
    let g = b.call("settings.set", &json!({"schedule_on": true, "schedule": [{"days": 127, "at": 0, "level": "rest"}]}));
    assert_eq!((g["schedule_now"].clone(), mining_on(&b)), (json!("rest"), json!(false)), "{g}");
    b.close_for_restart();
    drop(b);
    let b = full(&dir);
    b.tick();
    assert_eq!(seen(&b), (json!("open"), json!(false)), "the wallet opens and mining rests");
    assert_eq!(b.call("settings.set", &json!({"schedule_on": false}))["ok"], true);
    assert_eq!(mining_on(&b), json!(true), "Rest ended");
    quit(b);
    let _ = std::fs::remove_dir_all(&dir);
}

/// The switch is on, the person stops mining, and an update restarts the wallet: it opens, mining stays off as they left
/// it, and the end of a Rest gives nothing back. The next ordinary start mines again, as the switch says.
#[test]
fn after_an_update_mining_that_the_person_stopped_stays_off_with_the_switch_on() {
    for rest in [false, true] {
        let (dir, b) = new_wallet(&format!("stopped-{rest}"), None, full);
        assert_eq!(b.call("settings.set", &json!({"open_alone": true}))["open_alone"], true);
        assert_eq!(b.call("mining.set", &json!({"on": true, "threads": 1}))["on"], true);
        assert_eq!(b.call("mining.set", &json!({"on": false}))["on"], false);
        let rows = json!([{"days": 127, "at": 0, "level": "rest"}]);
        assert_eq!(b.call("settings.set", &json!({"schedule_on": rest, "schedule": rows}))["ok"], true);
        b.close_for_restart();
        drop(b);
        let b = full(&dir);
        b.tick();
        assert_eq!(seen(&b), (json!("open"), json!(false)), "Rest: {rest}");
        assert_eq!(b.call("settings.set", &json!({"schedule_on": false}))["ok"], true);
        assert_eq!(mining_on(&b), json!(false), "Rest: {rest}, once it ended");
        quit(b);
        let b = full(&dir);
        assert_eq!(seen(&b), opens_and_mines(), "Rest: {rest}, the next start");
        quit(b);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// While the schedule's Rest holds mining nothing mines, so a crash then is not taken for mining that crashes the wallet:
/// the next start opens by itself all the same.
#[test]
fn a_crash_while_mining_rests_does_not_make_the_next_start_wait() {
    let (dir, mut b) = new_wallet("rest-crash", None, full);
    let rows = json!([{"days": 127, "at": 0, "level": "rest"}]);
    let s = b.call("settings.set", &json!({"open_alone": true, "schedule_on": true, "schedule": rows}));
    assert_eq!(s["schedule_now"], "rest", "{s}");
    for start in 1..=2 {
        crash(b);
        b = full(&dir);
        b.tick();
        assert_eq!(seen(&b), (json!("open"), json!(false)), "start {start}");
        assert_eq!(b.call("settings.get", &json!({}))["mining_waits"], false, "start {start}");
    }
    quit(b);
    let _ = std::fs::remove_dir_all(&dir);
}

/// "Open and mine by itself each time the wallet starts": off by default. Turned on, it turns the start setting on
/// too, and a wallet without a password opens and mines at every start, after a crash or a power cut as well (mining does not wait
/// then). GPU science stays off after the crash all the same. A look (--check) opens nothing.
#[cfg(unix)]
#[test]
fn with_the_switch_a_wallet_opens_and_mines_at_every_start_and_science_stays_off_after_a_crash() {
    let (dir, b) = new_wallet("switch", None, full);
    let boinc = fake_boinc("alone-switch");
    b.set_science_boinccmd(boinc.exe.clone());
    let s = b.call("settings.set", &json!({"start_mining": false}));
    assert_eq!(s["open_alone"], false, "off until the person turns it on: {s}");
    assert_eq!(b.call("settings.set", &json!({"open_alone": "yes"}))["ok"], false);
    let s = b.call("settings.set", &json!({"open_alone": true}));
    assert_eq!((&s["open_alone"], &s["start_mining"]), (&json!(true), &json!(true)), "{s}");
    assert_eq!(b.call("science.set", &json!({"gpu": "on"}))["gpu"], "on");
    crash(b);
    let before = boinc.sets().len();
    for start in ["after the crash", "after a quit"] {
        let b = full(&dir);
        b.set_science_boinccmd(boinc.exe.clone());
        assert_eq!(seen(&b), opens_and_mines(), "{start}");
        assert_eq!(b.call("settings.get", &json!({}))["mining_waits"], false, "{start}");
        b.science_tick();
        b.tick();
        let s = b.call("science.status", &json!({}));
        assert_eq!((s["gpu"].clone(), boinc.perm()), (json!("off"), "never".to_string()), "{start}: {s}");
        assert!(boinc.sets()[before..].iter().all(|m| m != "auto"), "{start}: {:?}", boinc.sets());
        quit(b);
    }
    let look = Backend::open_to_look(Config {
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
    assert_eq!(seen(&look), stays_locked(), "--check opened the wallet");
    look.stop_engines();
    drop(look);
    // no mining at the start, no opening by itself
    let b = full(&dir);
    let s = b.call("settings.set", &json!({"start_mining": false}));
    assert_eq!((&s["open_alone"], &s["start_mining"]), (&json!(false), &json!(false)), "{s}");
    quit(b);
    let b = full(&dir);
    assert_eq!(seen(&b), stays_locked());
    b.close();
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&boinc.dir);
}

/// In light mode too, and on a PC that starts before its network: the pool does not answer, the window does not wait for
/// it, and mining stays on and is tried at each tick.
#[test]
fn with_the_switch_a_light_wallet_opens_before_the_network_is_there() {
    let (dir, b) = new_wallet("switch-light", None, mini);
    assert_eq!(b.call("settings.set", &json!({"open_alone": true}))["open_alone"], true);
    crash(b);
    let b = mini(&dir);
    assert_eq!(seen(&b), opens_and_mines());
    b.tick();
    assert_eq!(seen(&b), opens_and_mines());
    b.close();
    let _ = std::fs::remove_dir_all(&dir);
}

/// Mining that crashes the wallet soon after each start would never let the person in: when the run that crashed had itself
/// opened and mined by itself and was under 10 minutes old, mining waits for the person. One power cut, or a later crash,
/// still brings it back with no click.
#[test]
fn a_crash_soon_after_the_wallet_mined_by_itself_waits_for_the_person() {
    for minutes in [9, 10] {
        let (dir, b) = new_wallet(&format!("trial-{minutes}"), None, full);
        assert_eq!(b.call("settings.set", &json!({"open_alone": true}))["open_alone"], true);
        crash(b);
        let b = full(&dir);
        assert_eq!(seen(&b), opens_and_mines(), "one power cut");
        b.tick();
        b.ran_for(std::time::Duration::from_secs(minutes * 60));
        crash(b);
        let b = full(&dir);
        if minutes == 10 {
            assert_eq!(seen(&b), opens_and_mines(), "that run was no early crash");
            quit(b);
        } else {
            assert_eq!(seen(&b), stays_locked());
            assert_eq!(b.call("settings.get", &json!({}))["mining_waits"], true);
            assert_eq!(b.call("wallet.unlock", &json!({"password": null}))["ok"], true);
            assert_eq!(seen(&b), (json!("open"), json!(false)), "the person is in, and mining waits");
            // their own start ends the wait, and the switch counts again
            assert_eq!(b.call("mining.set", &json!({"on": true, "threads": 1}))["on"], true);
            crash(b);
            let b = full(&dir);
            assert_eq!(seen(&b), opens_and_mines(), "after the person's own start");
            quit(b);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// A wallet with a password never opens itself: the switch is refused, and a password turns it off for good, so that it is
/// not on again once the password is gone. A restart note does not open the wallet either.
#[test]
fn a_wallet_with_a_password_never_opens_by_itself() {
    use goose_wallet_app::backend::RESTART_FILE;
    let (dir, b) = new_wallet("password-later", None, full);
    let words = b.call("wallet.words", &json!({}))["words"].clone();
    assert_eq!(b.call("settings.set", &json!({"open_alone": true}))["open_alone"], true);
    assert_eq!(b.call("mining.set", &json!({"on": true, "threads": 1}))["on"], true);
    assert_eq!(b.call("wallet.password", &json!({"password": null, "new_password": "a long password"}))["ok"], true);
    let r = b.call("settings.set", &json!({"open_alone": true}));
    assert_eq!(r["error"], "a wallet with a password never opens by itself", "{r}");
    quit(b);
    let v = saved_settings(&dir);
    assert_eq!((&v["open_alone"], &v["start_mining"]), (&json!(false), &json!(true)), "{v}");
    let note = json!({"time": secs(), "mining": true, "science": false}).to_string();
    for start in ["after a quit", "after an update", "after a crash"] {
        if start == "after an update" {
            std::fs::write(dir.join(RESTART_FILE), &note).unwrap();
        }
        let b = full(&dir);
        b.tick();
        assert_eq!(seen(&b), stays_locked(), "{start}");
        assert_eq!(b.call("settings.get", &json!({}))["mining_waits"], json!(start == "after a crash"));
        if start == "after an update" {
            crash(b);
        } else {
            quit(b);
        }
    }
    let b = full(&dir);
    assert_eq!(b.call("wallet.recover", &json!({"words": words, "password": null}))["ok"], true);
    assert_eq!(b.call("app.info", &json!({}))["protected"], false);
    assert_eq!(b.call("settings.get", &json!({}))["open_alone"], false, "the switch came back with the password gone");
    quit(b);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn the_gpu_work_dial_is_kept_checked_and_never_turns_science_on() {
    let dir = std::env::temp_dir().join(format!("goose-app-gpu-pct-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let b = mini(&dir);
    assert_eq!(b.call("science.status", &json!({}))["gpu_pct"], 100); // default: all of the time
    b.call("science.set", &json!({"gpu": "off"}));
    // a move while science is off leaves it off
    let s = b.call("science.set", &json!({"gpu_pct": 30}));
    assert_eq!((s["gpu_pct"].as_u64(), s["gpu"].as_str()), (Some(30), Some("off")));
    // out of range (or not a number) is refused and changes nothing
    for bad in [json!(29), json!(101), json!(0), json!(-5), json!("60"), json!(55.5)] {
        assert_eq!(b.call("science.set", &json!({"gpu_pct": bad}))["ok"], Value::Bool(false), "{bad}");
    }
    assert_eq!(b.call("science.status", &json!({}))["gpu_pct"], 30);
    // a refused dial changes nothing else in the same call
    assert_eq!(b.call("science.set", &json!({"gpu": "on", "gpu_pct": 999}))["ok"], Value::Bool(false));
    assert_eq!(b.call("science.status", &json!({}))["gpu"], "off");
    // a move during a pause leaves the pause in force
    b.call("science.set", &json!({"gpu": "on", "pause_hours": 2}));
    let s = b.call("science.set", &json!({"gpu_pct": 60}));
    assert_eq!((s["gpu_pct"].as_u64(), s["gpu"].as_str()), (Some(60), Some("paused")));
    assert!(s["paused_until"].as_u64().is_some());
    // kept across a restart
    b.call("science.set", &json!({"gpu": "off", "gpu_pct": 45}));
    b.close();
    drop(b);
    let b = mini(&dir);
    let s = b.call("science.status", &json!({}));
    assert_eq!((s["gpu_pct"].as_u64(), s["gpu"].as_str()), (Some(45), Some("off")));
}

#[test]
fn the_goose_pool_address_is_checked_and_solo_needs_the_own_node() {
    let dir = std::env::temp_dir().join(format!("goose-app-pool-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let b = mini(&dir);
    let r = b.call("settings.set", &json!({"pool_url": ""}));
    assert!(r["error"].as_str().unwrap().contains("light mode"), "{r}");
    assert_eq!(b.call("settings.get", &json!({}))["pool_url"], "http://127.0.0.1:9");
    b.close();
    drop(b);
    let full = quiet(Backend::open(Config {
        edition: Some(Edition::Full),
        data: dir.clone(),
        net: "goosecoin-3-test".into(),
        test_params: vec![],
        genesis_time: None,
        peers: vec![],
        pool_url: Some("http://127.0.0.1:9".into()),
        allow_private_peers: false,
    })
    .unwrap());
    let bad = |u: &str| full.call("settings.set", &json!({"pool_url": u}));
    assert!(bad("ftp://pool.example.org")["ok"] == Value::Bool(false));
    assert!(bad("http://pool.example.org")["error"].as_str().unwrap().contains("https://"));
    assert!(bad("https://pool .example.org")["ok"] == Value::Bool(false));
    assert_eq!(full.call("settings.get", &json!({}))["pool_url"], "http://127.0.0.1:9");
    assert_eq!(bad("https://pool.example.org/")["pool_url"], "https://pool.example.org");
    assert_eq!(bad("")["pool_url"], "");
    assert_eq!(full.call("mining.status", &json!({}))["mode"], "alone");
    assert!(bad("https://pool.example.org/path")["ok"] == Value::Bool(false));
    // solo survives a restart (the wallet is started without --pool)
    full.close();
    drop(full);
    let open = |pool: Option<String>| {
        quiet(Backend::open(Config {
            edition: Some(Edition::Full),
            data: dir.clone(),
            net: "goosecoin-3-test".into(),
            test_params: vec![],
            genesis_time: None,
            peers: vec![],
            pool_url: pool,
            allow_private_peers: false,
        })
        .unwrap())
    };
    let full = open(None);
    assert_eq!(full.call("settings.get", &json!({}))["pool_url"], "");
    assert_eq!(full.call("mining.status", &json!({}))["mode"], "alone");
    let bad = |u: &str| full.call("settings.set", &json!({"pool_url": u}));
    assert_eq!(bad("http://localhost:8080")["pool_url"], "http://localhost:8080");
    assert_eq!(full.call("mining.status", &json!({}))["mode"], "pool");
    full.close();
}

/// A stand-in pool desk: answers each POST /pool/report with the next (status, body) and keeps what it was sent.
type Sent = std::sync::Arc<std::sync::Mutex<Vec<(String, Value, String)>>>;

fn desk(answers: Vec<(u16, &'static str)>) -> (String, Sent) {
    use std::io::{BufRead, BufReader, Read, Write};
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://127.0.0.1:{}", l.local_addr().unwrap().port());
    let got = std::sync::Arc::new(std::sync::Mutex::new(vec![]));
    let g = got.clone();
    std::thread::spawn(move || {
        let mut answers = answers.into_iter();
        for s in l.incoming().flatten() {
            let mut r = BufReader::new(s.try_clone().unwrap());
            let mut line = String::new();
            r.read_line(&mut line).unwrap();
            // the sign-in the report needs (the pool's name, then a session) is answered on the side, not kept
            let side = if line.contains("/pool/info") {
                Some(r#"{"ok":true,"name":"127.0.0.1","share_work":"1/64 of a block"}"#)
            } else if line.contains("/pool/hello") {
                Some(r#"{"ok":true,"session":"abc123.4","extranonce":"1","until":"9999999999"}"#)
            } else {
                None
            };
            let Some((status, body)) = side.map(|b| (200, b)).or_else(|| answers.next()) else { break };
            let (mut len, mut heads) = (0, String::new());
            loop {
                let mut h = String::new();
                r.read_line(&mut h).unwrap();
                if h.trim().is_empty() {
                    break;
                }
                if let Some(v) = h.to_ascii_lowercase().strip_prefix("content-length:") {
                    len = v.trim().parse().unwrap();
                }
                heads += &h.to_ascii_lowercase();
            }
            let mut b = vec![0; len];
            r.read_exact(&mut b).unwrap();
            if side.is_none() {
                g.lock().unwrap().push((line.trim().to_string(), serde_json::from_slice(&b).unwrap(), heads));
            }
            let mut s = s;
            let _ = write!(s, "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
        }
    });
    (url, got)
}

fn report_wallet(dir: &std::path::Path, pool: &str) -> std::sync::Arc<Backend> {
    let _ = std::fs::remove_dir_all(dir);
    quiet(Backend::open(Config {
        edition: Some(Edition::Mini),
        data: dir.to_path_buf(),
        net: "goosecoin-3-test".into(),
        test_params: vec![],
        genesis_time: None,
        peers: vec![],
        pool_url: Some(pool.into()),
        allow_private_peers: false,
    })
    .unwrap())
}

#[test]
fn a_bug_report_goes_to_the_pool_with_the_text_the_version_and_the_system_only() {
    let (url, got) = desk(vec![
        (200, r#"{"ok":true}"#),
        (
            503,
            r#"{"ok":false,"error":"not_ready","detail":"the report desk is closed"}"#,
        ),
        (429, r#"{"ok":false,"error":"too_many","detail":"later"}"#),
        (404, r#"{"ok":false,"error":"not_found"}"#),
        (400, r#"{"ok":false,"error":"bad_request","detail":"text"}"#),
        (400, r#"{"ok":false,"error":"bad_request","detail":"text"}"#),
        (200, r#"{"ok":true}"#),
        // a pool from before `more`: the first try is refused over the key, the plain report goes
        (400, r#"{"ok":false,"error":"bad_request","detail":"keys"}"#),
        (200, r#"{"ok":true}"#),
        // the desk could not deliver it: the wallet shows "Not sent" with these words, not "closed"
        (502, r#"{"ok":false,"error":"not_sent","detail":"the report was not delivered, try again later"}"#),
    ]);
    let dir = std::env::temp_dir().join(format!("goose-app-report-{}", std::process::id()));
    let b = report_wallet(&dir, &url);
    let send = |t: &str| b.call("report.send", &json!({ "text": t }));
    assert_eq!(b.call("app.info", &json!({}))["wallet"], "none");
    // too short, or too long in characters: refused before anything is sent
    assert_eq!(send(" hi ")["ok"], false);
    assert_eq!(send(&"x".repeat(1001))["ok"], false);
    // the desk takes reports from signed-in wallets: with no wallet unlocked nothing is sent, and the words say why
    let r = send("The send button does nothing");
    assert_eq!(r["ok"], false);
    assert!(r["error"].as_str().unwrap().contains("Unlock your wallet"), "{r}");
    assert_eq!(got.lock().unwrap().len(), 0);

    let a = b.call("wallet.create", &json!({"password": null, "passphrase": null}));
    let r = send("  The send button does nothing  ");
    assert_eq!(r["ok"], true, "{r}");
    assert_eq!(r["id"].as_str().unwrap().len(), 4);
    {
        let g = got.lock().unwrap();
        assert_eq!(g[0].0, "POST /pool/report HTTP/1.1");
        assert!(!g[0].2.contains("origin:"), "no Origin header: {}", g[0].2);
        let o = g[0].1.as_object().unwrap();
        let mut keys: Vec<_> = o.keys().cloned().collect();
        keys.sort();
        assert_eq!(keys, ["app", "more", "os", "session", "text"]);
        assert_eq!(o["session"], "abc123.4");
        assert_eq!(o["text"], "The send button does nothing");
        let more = o["more"].as_object().unwrap();
        assert!(
            more.keys().all(
                |k| ["id", "edition", "tab", "uptime", "mining", "science", "chain", "cpu", "log", "doing", "contact"].contains(&k.as_str())
            ),
            "{more:?}"
        );
        assert_eq!(more["mining"], "off");
        assert!(more["uptime"].is_u64());
        assert_eq!(o["app"], env!("CARGO_PKG_VERSION"));
        assert!(["Windows", "Linux", "macOS"].contains(&o["os"].as_str().unwrap()));
        assert!(!g[0].1.to_string().contains(a["address"].as_str().unwrap()));
    }
    let err = |t: &str| send(t)["error"].as_str().unwrap().to_string();
    assert!(err("second report").contains("report desk of your goose pool is closed"));
    assert_eq!(err("third report"), "The report desk is busy. Try again later.");
    assert_eq!(err("fourth report"), "This goose pool does not take reports yet.");
    assert_eq!(err("fifth report"), "The text has characters the desk does not take.");
    // 1,000 characters of 4 bytes each are fine; a tab and a soft hyphen are made safe before sending
    assert_eq!(send(&format!("a\tb\u{ad}c {}", "\u{1F986}".repeat(10)))["ok"], true);
    assert_eq!(
        got.lock().unwrap()[6].1["text"],
        format!("a bc {}", "\u{1F986}".repeat(10))
    );
    // what the person adds goes in `more`; the address never does, even typed into the log
    goose_node::net::guard::log::info(&format!("test line for {} at 10.1.2.3", a["address"].as_str().unwrap()));
    let r = b.call(
        "report.send",
        &json!({"text": "it froze", "doing": "pressing Send", "contact": "goose.fan", "tab": "send"}),
    );
    assert_eq!(r["ok"], true, "{r}");
    // the pool was an older one: the plain report went, so there is no number to show
    assert_eq!(r["id"], Value::Null, "{r}");
    {
        let g = got.lock().unwrap();
        let id = g[7].1["more"]["id"].as_str().unwrap();
        assert!(id.len() == 4 && id.bytes().all(|c| c.is_ascii_hexdigit()), "{id}");
        assert!(g[7].1["more"]["chain"].as_str().unwrap().starts_with("goosecoin-3-test"));
        assert_eq!(g[7].1["more"]["doing"], "pressing Send");
        assert_eq!(g[7].1["more"]["contact"], "goose.fan");
        assert_eq!(g[7].1["more"]["tab"], "send");
        assert!(g[7].1["more"]["log"]
            .as_str()
            .unwrap()
            .contains(" INFO test line for [address] at [ip]"));
        // a log line starts with a UTC clock, HH:MM:SS (not "17" from a UNIX time read as one; the old check failed
        // every day from 17:00 to 17:59 UTC). Fix from community PR #74.
        let head = g[7].1["more"]["log"].as_str().unwrap().split_whitespace().next().unwrap_or("");
        assert!(
            head.len() == 8 && head.as_bytes()[2] == b':' && head.as_bytes()[5] == b':',
            "UNIX times read as a UTC clock (got {head:?})"
        );
        assert!(
            g[8].1.get("more").is_none() && g[8].1.get("session").is_none(),
            "the plain report after an old pool's refusal"
        );
        assert!(!g[7].1.to_string().contains(a["address"].as_str().unwrap()));
    }
    assert_eq!(err("a report the desk cannot deliver"), "The goose pool did not take the report. Try again later.");
    // a bad Discord name or a long "doing" is refused in words before anything is sent; log false sends none
    let n = got.lock().unwrap().len();
    assert!(
        b.call("report.send", &json!({"text": "it froze", "contact": "<@123>"}))["error"]
            .as_str()
            .unwrap()
            .contains("Discord name")
    );
    assert!(
        b.call("report.send", &json!({"text": "it froze", "doing": "x".repeat(501)}))["error"]
            .as_str()
            .unwrap()
            .contains("500")
    );
    // the preview sends nothing and shows what would go
    let p = b.call(
        "report.send",
        &json!({"text": "it froze", "doing": "pressing Send", "log": false, "preview": true}),
    );
    let p = p["preview"].as_str().unwrap();
    assert!(
        p.contains("What went wrong:\nit froze")
            && p.contains("pressing Send")
            && p.contains("Mining: off")
            && !p.contains("Recent log"),
        "{p}"
    );
    assert_eq!(got.lock().unwrap().len(), n);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_bug_report_says_so_when_the_pool_does_not_answer() {
    let dir = std::env::temp_dir().join(format!("goose-app-report-down-{}", std::process::id()));
    let b = report_wallet(&dir, "http://127.0.0.1:9");
    b.call("wallet.create", &json!({"password": null, "passphrase": null}));
    let r = b.call("report.send", &json!({"text": "nobody home"}));
    assert_eq!(r["error"], "The goose pool did not answer. Try again in a moment.");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_bug_report_without_a_goose_pool_says_so() {
    let dir = std::env::temp_dir().join(format!("goose-app-report-solo-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let b = quiet(Backend::open(Config {
        edition: Some(Edition::Full),
        data: dir.clone(),
        net: "goosecoin-3-test".into(),
        test_params: vec![],
        genesis_time: None,
        peers: vec![],
        pool_url: None,
        allow_private_peers: false,
    })
    .unwrap());
    assert_eq!(b.call("report.send", &json!({"text": "something broke"}))["error"], "Reports go through your goose pool.");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_key_file_copy_is_saved_and_opens_a_wallet_on_another_pc() {
    let root = std::env::temp_dir().join(format!("goose-app-copy-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let (here, there, copies) = (root.join("here"), root.join("there"), root.join("docs"));
    std::fs::create_dir_all(&copies).unwrap();
    let err = |r: Value| r["error"].as_str().unwrap_or("").to_string();
    let a = mini(&here);
    a.set_copy_dirs(vec![copies.clone()]);
    assert!(err(a.call("wallet.backup", &json!({}))).contains("no wallet"));
    assert!(err(a.call("wallet.show_copy", &json!({}))).contains("no key file copy"));
    // a wallet without a password is never copied
    let made = a.call("wallet.create", &json!({"password": null}));
    assert!(err(a.call("wallet.backup", &json!({}))).contains("password first"));
    a.close();
    drop(a);
    let _ = std::fs::remove_dir_all(&here);
    let a = mini(&here);
    a.set_copy_dirs(vec![copies.clone()]);
    let made2 = a.call("wallet.create", &json!({"password": "copy password"}));
    assert_ne!(made["address"], made2["address"]);
    let c1 = a.call("wallet.backup", &json!({}));
    let c2 = a.call("wallet.backup", &json!({}));
    let (p1, p2) = (c1["path"].as_str().unwrap().to_string(), c2["path"].as_str().unwrap().to_string());
    assert!(p1.starts_with(copies.to_str().unwrap()) && p1 != p2, "{c1} {c2}");
    // a name with a side file beside it (a copy being written, or one cut short) is passed over, the file untouched
    let side = format!("{}-3.key.goosecoin-new", p1.strip_suffix(".key").unwrap());
    std::fs::write(&side, "cut short").unwrap();
    let c4 = a.call("wallet.backup", &json!({}));
    assert!(c4["path"].as_str().unwrap().ends_with("-4.key"), "{c4}");
    assert_eq!(std::fs::read_to_string(&side).unwrap(), "cut short");
    // the copy is the sealed file as it is: no secret in it, and the same bytes as the wallet's own
    let copy = std::fs::read_to_string(&p1).unwrap();
    assert_eq!(copy, std::fs::read_to_string(here.join("wallet.key")).unwrap());
    assert!(!copy.contains(&made2["words"].as_str().unwrap()[..10]));
    assert_eq!(c1["can_show"], true);
    // a Documents folder that cannot be written: the copy goes to the next folder, and the answer names it
    let (gone, home) = (root.join("no-such-folder"), root.join("home"));
    std::fs::create_dir_all(&home).unwrap();
    a.set_copy_dirs(vec![gone.clone(), home.clone()]);
    let c3 = a.call("wallet.backup", &json!({}));
    let p3 = c3["path"].as_str().unwrap().to_string();
    assert!(p3.starts_with(home.to_str().unwrap()), "{c3}");
    assert_eq!(std::fs::read_to_string(&p3).unwrap(), copy);
    // a copy that something took away is said to be gone, never shown
    std::fs::remove_file(&p3).unwrap();
    assert!(err(a.call("wallet.show_copy", &json!({}))).contains("not where it was saved"));
    // no folder takes it: an error, never a path
    a.set_copy_dirs(vec![gone.clone(), gone]);
    let c4 = a.call("wallet.backup", &json!({}));
    assert!(err(c4.clone()).contains("cannot write") && c4["path"].is_null(), "{c4}");
    a.call("wallet.lock", &json!({}));
    assert!(err(a.call("wallet.backup", &json!({}))).contains("locked"));
    a.close();

    // on another PC: the copy opens with its password and is for this network
    let b = mini(&there);
    assert!(err(b.call("wallet.import", &json!({"text": copy, "password": "wrong"}))).contains("wrong password"));
    assert!(err(b.call("wallet.import", &json!({"text": copy, "password": null}))).contains("copy's password"));
    assert!(err(b.call("wallet.import", &json!({"text": "{}", "password": "copy password"}))).contains("key file"));
    let rehearsal = goose_wallet::keyfile::seal(&goose_wallet::keys::Keys::from_secret(&[5u8; 32]), "goosecoin-3-rehearsal", Some(b"copy password")).unwrap();
    assert!(err(b.call("wallet.import", &json!({"text": rehearsal, "password": "copy password"}))).contains("this wallet runs"));
    // a copy without a password is never kept, typed password or not
    let open_copy = goose_wallet::keyfile::seal(&goose_wallet::keys::Keys::from_secret(&[5u8; 32]), "goosecoin-3-test", None).unwrap();
    for pw in [json!(null), json!("typed anyway")] {
        assert!(err(b.call("wallet.import", &json!({"text": open_copy, "password": pw}))).contains("24 words"));
    }
    assert!(err(b.call("wallet.import", &json!({"text": " ".repeat(65 * 1024), "password": "copy password"}))).contains("too big"));
    assert!(!there.join("wallet.key").exists(), "a refused copy leaves no key file");
    let r = b.call("wallet.import", &json!({"text": copy, "password": "copy password"}));
    assert_eq!(r["address"], made2["address"], "{r}");
    assert_eq!(b.call("app.info", &json!({}))["wallet"], "open");
    assert_eq!(b.call("wallet.words", &json!({"password": "copy password"}))["words"], made2["words"]);
    // the kept file is sealed afresh: the same key, not the copy's bytes
    let kept = std::fs::read_to_string(there.join("wallet.key")).unwrap();
    assert_ne!(kept, copy);
    assert_eq!(goose_wallet::keyfile::read_head(&kept).unwrap().addr, made2["address"].as_str().unwrap());
    // never over a wallet that is there
    assert!(err(b.call("wallet.import", &json!({"text": copy, "password": "copy password"}))).contains("already"));
    b.close();

    // a wallet with a passphrase: the copy keeps the words' bytes, and the words come back the same
    let (p3, q3) = (root.join("pp-here"), root.join("pp-there"));
    let c = mini(&p3);
    c.set_copy_dirs(vec![copies.clone()]);
    let made3 = c.call("wallet.create", &json!({"password": "passphrase pw 1", "passphrase": "extra words"}));
    let saved = std::fs::read_to_string(c.call("wallet.backup", &json!({}))["path"].as_str().unwrap()).unwrap();
    c.close();
    let d = mini(&q3);
    let r = d.call("wallet.import", &json!({"text": saved, "password": "passphrase pw 1"}));
    assert_eq!(r["address"], made3["address"], "{r}");
    let shown = d.call("wallet.words", &json!({"password": "passphrase pw 1"}));
    assert_eq!((shown["passphrase"].as_bool(), &shown["words"]), (Some(true), &made3["words"]));
    d.close();
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn a_new_password_needs_ten_characters_but_an_older_short_one_still_opens() {
    let dir = std::env::temp_dir().join(format!("goose-app-pwfloor-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let b = mini(&dir);
    let err = |r: Value| r["error"].as_str().unwrap_or("").to_string();
    // create: nine characters are refused, and nothing is made
    let e = err(b.call("wallet.create", &json!({"password": "123456789", "passphrase": null})));
    assert!(e.contains("at least 10"), "{e}");
    assert!(!dir.join("wallet.key").exists());
    // ten are fine (counted in characters, not bytes)
    let made = b.call("wallet.create", &json!({"password": "ÄÖÜäöüßéèê", "passphrase": null}));
    assert_eq!(made["ok"], Value::Bool(true), "{made}");
    let words = made["words"].as_str().unwrap().to_string();
    // change: a short new password is refused and the old one still opens the wallet
    let e = err(b.call("wallet.password", &json!({"password": "ÄÖÜäöüßéèê", "new_password": "short"})));
    assert!(e.contains("at least 10"), "{e}");
    b.call("wallet.lock", &json!({}));
    assert_eq!(b.call("wallet.unlock", &json!({"password": "ÄÖÜäöüßéèê"}))["ok"], Value::Bool(true));
    // recover with the words: a short password is refused too
    b.call("wallet.lock", &json!({}));
    let e = err(b.call("wallet.recover", &json!({"words": words, "password": "tiny"})));
    assert!(e.contains("at least 10"), "{e}");
    b.close();
    let _ = std::fs::remove_dir_all(&dir);

    // a key file sealed earlier with a short password still unlocks, shows its words and can move to a long password
    let old = std::env::temp_dir().join(format!("goose-app-pwold-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&old);
    std::fs::create_dir_all(&old).unwrap();
    let keys = goose_wallet::keys::Keys::from_secret(&[5u8; 32]);
    let text = goose_wallet::keyfile::seal(&keys, "goosecoin-3-test", Some(b"short")).unwrap();
    goose_wallet::keyfile::write_new(&old.join("wallet.key"), &text).unwrap();
    let c = mini(&old);
    assert_eq!(c.call("wallet.unlock", &json!({"password": "short"}))["ok"], Value::Bool(true));
    assert_eq!(c.call("wallet.words", &json!({"password": "short"}))["ok"], Value::Bool(true));
    assert_eq!(
        c.call("wallet.password", &json!({"password": "short", "new_password": "a much longer one"}))["ok"],
        Value::Bool(true)
    );
    c.close();
    let _ = std::fs::remove_dir_all(&old);
}

#[test]
fn a_new_passphrase_needs_ten_characters_but_an_older_short_one_still_restores_and_recovers() {
    let dir = std::env::temp_dir().join(format!("goose-app-ppfloor-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let b = mini(&dir);
    let err = |r: Value| r["error"].as_str().unwrap_or("").to_string();
    // create: short passphrases are refused and nothing is written
    for short in ["x", " ", "TREZOR", "123456789", "äöüäöüäöü"] {
        let e = err(b.call("wallet.create", &json!({"password": "hunter-pass-22", "passphrase": short})));
        assert!(e.contains("at least 10"), "{short:?}: {e}");
        assert!(!dir.join("wallet.key").exists());
    }
    // create: 10 Unicode characters are accepted
    let made = b.call("wallet.create", &json!({"password": "hunter-pass-22", "passphrase": "ÄÖÜäöüßéèê"}));
    assert_eq!(made["ok"], Value::Bool(true), "{made}");
    b.close();
    let _ = std::fs::remove_dir_all(&dir);

    // older wallets with short passphrases (pinned 5e404a7 addresses across lengths 1..=9, spaces, NFC/NFD, NFKD)
    // still restore, unlock, recover, sign, and import cleanly
    let words_bytes = [7u8; 32];
    let words_text = goose_wallet::words::to_words(&words_bytes);
    for (idx, (restore_pp, want_addr)) in [
        ("x", "goose1nl3adz5gqklxa0fs4gxp9paysq5u3uvylflcfval6zg3709vwllqw9v9fl"),
        (" ", "goose1fxzldmhefyddpqu3wkhz2j0fqsj2csxkwwmqg0ur2utndrf86qesf5jzh4"),
        ("pp", "goose19j9srqd98l4lu5rwgrczsz3vx5v5u3c3cppdxes3mx53vhm543jqn6qw0k"),
        ("123", "goose1p7f6ar6a6z6zw2xdt960mfcqqtsyqg0p3dfhevgnefetc3ang2hq3h498h"),
        ("1234", "goose1tdk8pnq2lt45q6s2aj8ltek672y5vvtvaqajnhp5xjqctq3eql5slqeqw0"),
        ("12345", "goose1g4rhd0sfl5tqzpn0gzvae4882823ypcd0nw0fwclkjkyzg6xe65sm74c20"),
        ("TREZOR", "goose1j0e0ygsq764z3ct2m5zgepyr70ngl026c2vt2kr2ktgt6jpn5sqstxhlt8"),
        ("gu\u{0308}nther", "goose1wfssuyccz94l9rmn5gn4slmtg795gptnjardpahjfp0ah00csj2sarfz6c"),
        ("12345678", "goose1fhz6uwpy0eh5gmeeve2z3uzyarkmrjjwelc2yp86t70gm2vnqfjqyj2fmd"),
        ("123456789", "goose1f2wjsmy45pa9mwe2zmmgjhrtux9p0rttu7dz0jls4shwnktv75csqeshrk"),
        ("fish", "goose18cel0ts5p0czyptajwwrmq3s6qg0zx8hmpk8f04e836ncr9kufms4ypav0"),
        (" a ", "goose1yf6468t9smdptsqlc2n3d7u348vmgx4hy65gvyhh8ps9x3ulctxswyx7s7"),
    ]
    .into_iter()
    .enumerate()
    {
        let d = std::env::temp_dir().join(format!("goose-app-ppold-{}-{idx}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let w = mini(&d);
        let r = w.call(
            "wallet.restore",
            &json!({"words": words_text.as_str(), "password": "hunter-pass-22", "passphrase": restore_pp}),
        );
        assert_eq!(r["ok"], Value::Bool(true), "{restore_pp:?}: {r}");
        assert_eq!(r["address"].as_str(), Some(want_addr));
        let signed = w.call("message.sign", &json!({"text": "legacy restore"}));
        assert_eq!(signed["ok"], Value::Bool(true), "{signed}");
        assert_eq!(signed["address"].as_str(), Some(want_addr));
        w.call("wallet.lock", &json!({}));
        assert_eq!(
            w.call("wallet.unlock", &json!({"password": "hunter-pass-22"}))["address"].as_str(),
            Some(want_addr)
        );
        // forgotten password recovery with the same short passphrase works
        w.call("wallet.lock", &json!({}));
        let rec = w.call(
            "wallet.recover",
            &json!({"words": words_text.as_str(), "password": "second-pass-99", "passphrase": restore_pp}),
        );
        assert_eq!(rec["ok"], Value::Bool(true), "{restore_pp:?}: {rec}");
        assert_eq!(rec["address"].as_str(), Some(want_addr));
        w.close();
        let _ = std::fs::remove_dir_all(&d);
    }

    // pinned 5e404a7 keyfile combining a legacy short password ("short") and 1-char passphrase ("x"):
    // import, unlock, sign, password upgrade, relock, and reopen all succeed
    const LEGACY_KF: &str = "{\n  \"file\": \"goosecoin-3 key\",\n  \"version\": 1,\n  \"net\": \"goosecoin-3-test\",\n  \"addr\": \"goose1nl3adz5gqklxa0fs4gxp9paysq5u3uvylflcfval6zg3709vwllqw9v9fl\",\n  \"protected\": true,\n  \"kdf\": {\n    \"name\": \"argon2id\",\n    \"m_kib\": 65536,\n    \"t\": 3,\n    \"p\": 1,\n    \"salt\": \"59bc9d4aee2f772819021d1adc7f6a73\"\n  },\n  \"cipher\": \"xchacha20poly1305\",\n  \"nonce\": \"08cb6f75262e831e20d005ed4a5c7ffeaf3ec33c99f5b57a\",\n  \"sealed\": \"b44a543ee8b8f57db972eb2e610a83cad250e323cf3d438391192d48533eaee037cbf44934a08ea618ca0c24e109895f0bf259b38fd8e2303ccf43e90101cfa9bd656bee7ffb7b13216d172cf7868a9f\",\n  \"passphrase\": true\n}\n";
    let d_comb = std::env::temp_dir().join(format!("goose-app-ppcomb-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d_comb);
    let w = mini(&d_comb);
    let imp = w.call("wallet.import", &json!({"text": LEGACY_KF, "password": "short"}));
    assert_eq!(imp["address"].as_str(), Some("goose1nl3adz5gqklxa0fs4gxp9paysq5u3uvylflcfval6zg3709vwllqw9v9fl"), "{imp}");
    // explicit lock -> unlock using legacy 5-char password before upgrading
    w.call("wallet.lock", &json!({}));
    assert_eq!(
        w.call("wallet.unlock", &json!({"password": "short"}))["address"].as_str(),
        Some("goose1nl3adz5gqklxa0fs4gxp9paysq5u3uvylflcfval6zg3709vwllqw9v9fl")
    );
    assert_eq!(w.call("message.sign", &json!({"text": "combo ok"}))["ok"], Value::Bool(true));
    assert_eq!(
        w.call("wallet.password", &json!({"password": "short", "new_password": "upgraded-password-10"}))["ok"],
        Value::Bool(true)
    );
    w.call("wallet.lock", &json!({}));
    w.close();
    let w2 = mini(&d_comb);
    assert_eq!(
        w2.call("wallet.unlock", &json!({"password": "upgraded-password-10"}))["address"].as_str(),
        Some("goose1nl3adz5gqklxa0fs4gxp9paysq5u3uvylflcfval6zg3709vwllqw9v9fl")
    );
    w2.close();
    let _ = std::fs::remove_dir_all(&d_comb);
}

/// Words pasted with the invisible U+FEFF (at the start, at the end and between words) bring back the same wallet
/// as the clean words, by `wallet.restore` and by `wallet.recover`. A passphrase is never cleaned that way: one that
/// begins with U+FEFF opens its own wallet (both addresses are in web/tests/vectors/passphrases.json).
#[test]
fn pasted_words_lose_an_invisible_mark_and_a_passphrase_keeps_it() {
    let words = goose_wallet::words::to_words(&[7u8; 32]);
    let pasted = format!("\u{feff}{}\u{feff}", words.replacen(' ', "\u{feff}", 1).replacen(' ', " \u{feff} ", 1));
    // inside a word the mark breaks it in two
    let broken = format!("{}\u{feff}{}", &words[..1], &words[1..]);
    for (i, (pp, want)) in [
        ("x", "goose1nl3adz5gqklxa0fs4gxp9paysq5u3uvylflcfval6zg3709vwllqw9v9fl"),
        ("\u{feff}x", "goose1gk7sdnvau253zfdck68625nqeeq9es65wl8lra0emhv6xhlxe0dqfhm3ue"),
    ]
    .into_iter()
    .enumerate()
    {
        let dir = std::env::temp_dir().join(format!("goose-app-pasted-{}-{i}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let w = mini(&dir);
        let no = w.call("wallet.restore", &json!({"words": broken, "password": "hunter-pass-22", "passphrase": pp}));
        assert_eq!(no["error"].as_str(), Some("24 words are needed, not 25"));
        assert!(!dir.join("wallet.key").exists());
        let r = w.call("wallet.restore", &json!({"words": pasted, "password": "hunter-pass-22", "passphrase": pp}));
        assert_eq!(r["address"].as_str(), Some(want), "{pp:?}: {}", r["error"]);
        w.call("wallet.lock", &json!({}));
        let rec = w.call("wallet.recover", &json!({"words": pasted, "password": "second-pass-99", "passphrase": pp}));
        assert_eq!(rec["address"].as_str(), Some(want), "{pp:?}: {}", rec["error"]);
        w.close();
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[test]
fn unlock_removes_an_old_versions_leftover_wallet_new_safely() {
    let dir = std::env::temp_dir().join(format!("goose-app-unlock-leftover-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let b = mini(&dir);
    let made = b.call("wallet.create", &json!({"password": "first password", "passphrase": null}));
    let (file, left) = (dir.join("wallet.key"), dir.join("wallet.new"));
    let plain = {
        let w = goose_wallet::words::from_words(made["words"].as_str().unwrap()).unwrap();
        let k = goose_wallet::keys::Keys::from_words(&w, None).unwrap();
        goose_wallet::keyfile::seal(&k, "goosecoin-3-test", None).unwrap()
    };
    b.call("wallet.lock", &json!({}));

    // wrong password leaves wallet.new untouched
    std::fs::write(&left, &plain).unwrap();
    assert_eq!(b.call("wallet.unlock", &json!({"password": "wrong password"}))["ok"], false);
    assert!(left.exists());

    // successful unlock removes matching plaintext leftover for (addr, net)
    assert_eq!(b.call("wallet.unlock", &json!({"password": "first password"}))["ok"], true);
    assert!(!left.exists(), "plaintext wallet.new should be removed on unlock");
    b.call("wallet.lock", &json!({}));

    // wallet.new for another network, another address, or larger than 64 KiB is left alone
    let other_net = {
        let w = goose_wallet::words::from_words(made["words"].as_str().unwrap()).unwrap();
        let k = goose_wallet::keys::Keys::from_words(&w, None).unwrap();
        goose_wallet::keyfile::seal(&k, "goosecoin-main", None).unwrap()
    };
    let other_addr = {
        let k = goose_wallet::keys::Keys::from_secret(&[9u8; 32]);
        goose_wallet::keyfile::seal(&k, "goosecoin-3-test", None).unwrap()
    };
    let oversized = format!("{}{}", plain, " ".repeat(65 * 1024));
    for keep_left in [other_net, other_addr, oversized] {
        std::fs::write(&left, &keep_left).unwrap();
        assert_eq!(b.call("wallet.unlock", &json!({"password": "first password"}))["ok"], true);
        assert_eq!(std::fs::read_to_string(&left).unwrap(), keep_left);
        std::fs::remove_file(&left).unwrap();
        b.call("wallet.lock", &json!({}));
    }

    // hard-linked wallet.new (as a crash in pre-1.0.5 write_new leaves it) is removed on unlock while wallet.key stays intact
    std::fs::hard_link(&file, &left).unwrap();
    assert_eq!(b.call("wallet.unlock", &json!({"password": "first password"}))["ok"], true);
    assert!(!left.exists(), "hard-linked wallet.new should be removed on unlock");
    assert!(file.is_file(), "wallet.key must remain intact after unlinking hard-linked wallet.new");
    b.call("wallet.lock", &json!({}));

    // cached unlock when wallet.key on disk keeps its header (addr+net) but has a damaged sealed payload
    // must NOT delete wallet.new (which may be the last usable key copy on disk)
    let keep = std::fs::read(&file).unwrap();
    let mut damaged: Value = serde_json::from_slice(&keep).unwrap();
    damaged["sealed"] = Value::from("00".repeat(48));
    std::fs::write(&file, serde_json::to_string_pretty(&damaged).unwrap()).unwrap();
    std::fs::write(&left, &plain).unwrap();
    assert_eq!(b.call("wallet.unlock", &json!({"password": "first password"}))["ok"], true);
    assert!(left.exists(), "wallet.new must not be deleted when wallet.key payload is damaged");
    std::fs::remove_file(&left).unwrap();
    b.call("wallet.lock", &json!({}));

    // if wallet.key on disk is missing (KeyFile::Gone while key_kept is in memory), unlock must not delete wallet.new
    std::fs::remove_file(&file).unwrap();
    std::fs::write(&left, &plain).unwrap();
    assert_eq!(b.call("wallet.unlock", &json!({"password": "first password"}))["ok"], true);
    assert!(left.exists(), "wallet.new must not be deleted when wallet.key is missing");
    std::fs::write(&file, &keep).unwrap();
    std::fs::remove_file(&left).unwrap();
    b.call("wallet.lock", &json!({}));

    // symlink wallet.new -> victim is never followed or deleted, AND reverse symlink wallet.key -> wallet.new
    // must never delete wallet.new (leaving wallet.key dangling)
    #[cfg(unix)]
    {
        let victim = dir.join("victim.key");
        std::fs::write(&victim, &plain).unwrap();
        std::os::unix::fs::symlink(&victim, &left).unwrap();
        assert_eq!(b.call("wallet.unlock", &json!({"password": "first password"}))["ok"], true);
        assert!(std::fs::symlink_metadata(&left).is_ok(), "symlink wallet.new must not be removed");
        assert!(victim.exists(), "symlink target must not be removed");
        std::fs::remove_file(&left).unwrap();
        std::fs::remove_file(&victim).unwrap();
        b.close();

        // reverse symlink: wallet.key -> wallet.new (regular file)
        std::fs::remove_file(&file).unwrap();
        std::fs::write(&left, &keep).unwrap();
        std::os::unix::fs::symlink(&left, &file).unwrap();
        let b2 = mini(&dir);
        assert_eq!(b2.call("wallet.unlock", &json!({"password": "first password"}))["address"], made["address"]);
        assert!(left.exists(), "reverse symlink target wallet.new must not be removed");
        b2.close();
        // reopening a fresh backend still reads and unlocks through wallet.key -> wallet.new
        let b3 = mini(&dir);
        assert_eq!(b3.call("wallet.unlock", &json!({"password": "first password"}))["address"], made["address"]);
        b3.close();
    }
    #[cfg(not(unix))]
    b.close();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn unlock_cleans_copied_leftover_only_while_the_live_key_is_good() {
    let dir = std::env::temp_dir().join(format!("goose-app-unlock-copy-{}", std::process::id()));
    let b = mini(&dir);
    let words = goose_wallet::words::to_words(&[0u8; 32]);
    let made = b.call("wallet.restore", &json!({"words": words.as_str(), "password": "first password"}));
    assert_eq!(made["ok"], true);
    let (file, left) = (dir.join("wallet.key"), dir.join("wallet.new"));
    let unlock = || b.call("wallet.unlock", &json!({"password": "first password"}));

    b.call("wallet.lock", &json!({}));
    std::fs::copy(&file, &left).unwrap();
    let good = std::fs::read(&left).unwrap();
    let mut live: Value = serde_json::from_slice(&good).unwrap();
    let reformatted = serde_json::to_vec(&live).unwrap();
    std::fs::write(&file, &reformatted).unwrap();
    assert_eq!(unlock()["address"], made["address"]);
    assert!(!left.exists());
    assert!(std::fs::read(&file).unwrap() == reformatted, "unlock changed wallet.key");

    std::fs::copy(&file, &left).unwrap();
    live["sealed"] = Value::Null;
    std::fs::write(&file, serde_json::to_vec(&live).unwrap()).unwrap();
    b.call("wallet.lock", &json!({}));
    assert_eq!(unlock()["address"], made["address"]);
    assert!(std::fs::read(&left).unwrap() == reformatted, "unlock changed the copy after damage");

    std::fs::remove_file(&file).unwrap();
    b.call("wallet.lock", &json!({}));
    assert_eq!(unlock()["address"], made["address"]);
    assert!(std::fs::read(&left).unwrap() == reformatted, "unlock changed the only copy");
    b.close();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn unlock_keeps_an_incomplete_wallet_new() {
    let dir = std::env::temp_dir().join(format!("goose-app-incomplete-leftover-{}", std::process::id()));
    let b = mini(&dir);
    let words = goose_wallet::words::to_words(&[0u8; 32]);
    let made = b.call("wallet.restore", &json!({"words": words.as_str(), "password": null}));
    assert_eq!(made["ok"], true);
    let (file, left) = (dir.join("wallet.key"), dir.join("wallet.new"));
    let mut header: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    header.as_object_mut().unwrap().remove("secret");
    let incomplete = serde_json::to_vec(&header).unwrap();
    std::fs::write(&left, &incomplete).unwrap();

    b.call("wallet.lock", &json!({}));
    let opened = b.call("wallet.unlock", &json!({"password": null}));
    let kept = std::fs::read(&left).is_ok_and(|bytes| bytes == incomplete);
    b.close();
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(opened["address"], made["address"]);
    assert!(kept, "unlock removed an incomplete wallet.new that only had a matching header");
}

#[test]
fn a_forgotten_password_comes_back_with_the_words_and_a_password_can_change() {
    let dir = std::env::temp_dir().join(format!("goose-app-rekey-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let b = mini(&dir);
    let err = |r: Value| r["error"].as_str().unwrap_or("").to_string();
    // nothing to recover before there is a wallet
    assert!(err(b.call("wallet.recover", &json!({"words": "x", "password": "a long password"}))).contains("no wallet"));
    let made = b.call("wallet.create", &json!({"password": "first password", "passphrase": null}));
    let (addr, words) = (made["address"].clone(), made["words"].as_str().unwrap().to_string());
    let file = dir.join("wallet.key");
    b.call("wallet.lock", &json!({}));

    // words of another wallet change nothing: the file stays as it was, the wallet stays locked
    let other = goose_wallet::keys::Keys::from_secret(&[9u8; 32]).words();
    let before = std::fs::read(&file).unwrap();
    let r = b.call("wallet.recover", &json!({"words": other.as_str(), "password": "new password 1"}));
    assert!(err(r).contains("different wallet"));
    assert!(err(b.call("wallet.recover", &json!({"words": words, "password": "new password 1", "passphrase": "p"})))
        .contains("no passphrase"));
    assert!(err(b.call("wallet.recover", &json!({"words": "one two", "password": "new password 1"}))).contains("24 words"));
    assert_eq!(std::fs::read(&file).unwrap(), before);
    assert_eq!(b.call("app.info", &json!({}))["wallet"], "locked");

    // an open wallet changes its password in Settings, not with the words
    b.call("wallet.unlock", &json!({"password": "first password"}));
    assert!(err(b.call("wallet.recover", &json!({"words": words, "password": "some password"}))).contains("is open"));
    b.call("wallet.lock", &json!({}));
    assert_eq!(std::fs::read(&file).unwrap(), before);
    // its own words seal the file again with the new password and open the wallet
    let r = b.call("wallet.recover", &json!({"words": words.to_uppercase(), "password": "new password 1"}));
    assert_eq!((r["ok"].as_bool(), &r["address"]), (Some(true), &addr), "{r}");
    assert_eq!(b.call("app.info", &json!({}))["wallet"], "open");
    b.call("wallet.lock", &json!({}));
    assert!(b.call("wallet.unlock", &json!({"password": "first password"}))["ok"] == Value::Bool(false));
    assert_eq!(b.call("wallet.unlock", &json!({"password": "new password 1"}))["address"], addr);

    // a new password: the current one is needed, and the old one no longer opens the file
    assert!(err(b.call("wallet.password", &json!({"new_password": "third password"}))).contains("current password"));
    assert!(err(b.call("wallet.password", &json!({"password": "nope", "new_password": "third password"})))
        .contains("wrong password"));
    assert!(err(b.call("wallet.password", &json!({"password": "new password 1", "new_password": ""}))).contains("empty"));
    assert!(err(b.call("wallet.password", &json!({"password": "new password 1"}))).contains("new password"));
    let r = b.call("wallet.password", &json!({"password": "new password 1", "new_password": "third password"}));
    assert_eq!(r["protected"], true, "{r}");
    assert_eq!(b.call("app.info", &json!({}))["wallet"], "open", "a new password keeps the wallet open");
    b.call("wallet.lock", &json!({}));
    assert!(b.call("wallet.unlock", &json!({"password": "new password 1"}))["ok"] == Value::Bool(false));
    assert_eq!(b.call("wallet.unlock", &json!({"password": "third password"}))["address"], addr);
    assert_eq!(b.call("wallet.words", &json!({"password": "third password"}))["words"].as_str(), Some(words.as_str()));
    // two new passwords at once: one at a time, and the file opens with the one that went last
    let (b1, b2) = (b.clone(), b.clone());
    let t1 = std::thread::spawn(move || b1.call("wallet.password", &json!({"password": "third password", "new_password": "password-one"})));
    let t2 = std::thread::spawn(move || b2.call("wallet.password", &json!({"password": "third password", "new_password": "password-two"})));
    let (r1, r2) = (t1.join().unwrap(), t2.join().unwrap());
    // the second one in finds the file already sealed with the other password and is refused
    assert!(r1["ok"].as_bool().unwrap() ^ r2["ok"].as_bool().unwrap(), "{r1} {r2}");
    let won = if r1["ok"] == true { "password-one" } else { "password-two" };
    assert!(!dir.join("wallet.key.goosecoin-new").exists());
    b.call("wallet.lock", &json!({}));
    assert_eq!(b.call("wallet.unlock", &json!({"password": won}))["address"], addr);
    b.call("wallet.password", &json!({"password": won, "new_password": "third password"}));
    // a locked wallet cannot change its password
    b.call("wallet.lock", &json!({}));
    assert!(err(b.call("wallet.password", &json!({"password": "third password", "new_password": "another password"}))).contains("locked"));
    // no secret ever shows in an error
    let e = err(b.call("wallet.recover", &json!({"words": other.as_str(), "password": "zz-secret-123"})));
    assert!(!e.is_empty() && !e.contains(other.as_str()) && !e.contains("zz-secret-123"), "{e}");
    b.close();
    let _ = std::fs::remove_dir_all(&dir);

    // a wallet made without a password gets one, and the words then open it with a password again
    let dir = std::env::temp_dir().join(format!("goose-app-rekey2-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let b = mini(&dir);
    let made = b.call("wallet.create", &json!({"password": null, "passphrase": "extra words"}));
    let words = made["words"].as_str().unwrap().to_string();
    assert_eq!(b.call("wallet.password", &json!({"new_password": "now one password"}))["protected"], true);
    b.call("wallet.lock", &json!({}));
    assert_eq!(b.call("app.info", &json!({}))["protected"], true);
    assert!(err(b.call("wallet.recover", &json!({"words": words, "password": "passphrase-pw1"}))).contains("has a passphrase"));
    assert!(err(b.call("wallet.recover", &json!({"words": words, "password": "passphrase-pw1", "passphrase": "wrong"})))
        .contains("different wallet"));
    let r = b.call("wallet.recover", &json!({"words": words, "password": "passphrase-pw1", "passphrase": "extra words"}));
    assert_eq!(r["address"], made["address"], "{r}");
    let shown = b.call("wallet.words", &json!({"password": "passphrase-pw1"}));
    assert_eq!((shown["passphrase"].as_bool(), shown["words"].as_str()), (Some(true), Some(words.as_str())));
    b.close();
    let _ = std::fs::remove_dir_all(&dir);
}

/// Versions up to 1.0.4 wrote the key file as `wallet.new` first; a crash there could leave it behind, for a
/// wallet without a password with the key in plain text.
#[test]
fn a_new_password_removes_an_old_versions_left_over_key_file() {
    let dir = std::env::temp_dir().join(format!("goose-app-leftover-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let b = mini(&dir);
    let made = b.call("wallet.create", &json!({"password": null, "passphrase": null}));
    let (file, left) = (dir.join("wallet.key"), dir.join("wallet.new"));
    // as the crash leaves it: a second name for the key file
    std::fs::hard_link(&file, &left).unwrap();
    assert_eq!(b.call("wallet.password", &json!({"new_password": "first password"}))["protected"], true);
    assert!(!left.exists(), "the key in plain text is still there");
    b.call("wallet.lock", &json!({}));
    assert_eq!(b.call("wallet.unlock", &json!({"password": "first password"}))["address"], made["address"]);
    // the same when the words bring the wallet back
    b.call("wallet.lock", &json!({}));
    std::fs::copy(&file, &left).unwrap();
    let r = b.call("wallet.recover", &json!({"words": made["words"], "password": "second password"}));
    assert_eq!(r["address"], made["address"], "{r}");
    assert!(!left.exists());
    // a password change that is refused removes nothing
    std::fs::copy(&file, &left).unwrap();
    assert_eq!(b.call("wallet.password", &json!({"password": "nope", "new_password": "third password"}))["ok"], false);
    assert!(left.exists());
    b.close();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn password_change_and_recovery_clean_copied_leftovers_after_success() {
    let dir = std::env::temp_dir().join(format!("goose-app-rekey-copy-{}", std::process::id()));
    let b = mini(&dir);
    let words = goose_wallet::words::to_words(&[0u8; 32]);
    let made = b.call("wallet.restore", &json!({"words": words.as_str(), "password": null}));
    assert_eq!(made["ok"], true);
    let (file, left) = (dir.join("wallet.key"), dir.join("wallet.new"));
    std::fs::copy(&file, &left).unwrap();
    assert_eq!(b.call("wallet.password", &json!({"new_password": "first password"}))["protected"], true);
    assert!(!left.exists());

    std::fs::copy(&file, &left).unwrap();
    let before = std::fs::read(&left).unwrap();
    let refused = b.call("wallet.password", &json!({"password": "wrong password", "new_password": "second password"}));
    assert_eq!(refused["ok"], false);
    assert!(std::fs::read(&left).unwrap() == before, "refused password change changed the copy");

    b.call("wallet.lock", &json!({}));
    let recovered = b.call("wallet.recover", &json!({"words": words.as_str(), "password": "second password"}));
    assert_eq!(recovered["address"], made["address"]);
    assert!(!left.exists());
    b.close();
    let b = mini(&dir);
    assert_eq!(b.call("wallet.unlock", &json!({"password": "second password"}))["address"], made["address"]);
    b.close();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_new_password_leaves_a_wallet_new_that_is_not_its_own_alone() {
    let dir = std::env::temp_dir().join(format!("goose-app-not-leftover-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let b = mini(&dir);
    b.call("wallet.create", &json!({"password": "password number", "passphrase": null}));
    let left = dir.join("wallet.new");
    let other = goose_wallet::keys::Keys::from_secret(&[9u8; 32]);
    let other = goose_wallet::keyfile::seal(&other, "goosecoin-3-test", None).unwrap();
    let mut pw = "password number".to_string();
    for (n, own) in ["somebody's own file", other.as_str()].into_iter().enumerate() {
        std::fs::write(&left, own).unwrap();
        let new = format!("password number {n}");
        assert_eq!(b.call("wallet.password", &json!({"password": pw, "new_password": new}))["protected"], true);
        assert_eq!(std::fs::read_to_string(&left).unwrap(), own);
        pw = new;
    }
    b.close();
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn open_by_itself_removes_old_leftover_and_leaves_foreign_alone() {
    let dir = std::env::temp_dir().join(format!("goose-app-auto-leftover-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let b = mini(&dir);
    let made = b.call("wallet.create", &json!({"password": null, "passphrase": null}));
    assert_eq!(b.call("settings.set", &json!({"open_alone": true}))["open_alone"], true);
    b.close();
    drop(b);

    let (file, left) = (dir.join("wallet.key"), dir.join("wallet.new"));
    std::fs::copy(&file, &left).unwrap();
    let b = mini(&dir);
    assert_eq!(b.call("app.info", &json!({}))["wallet"], "open");
    assert_eq!(b.call("app.info", &json!({}))["address"], made["address"]);
    assert!(!left.exists(), "open_by_itself must remove a matching legacy wallet.new leftover");
    b.close();
    drop(b);

    let other = goose_wallet::keys::Keys::from_secret(&[9u8; 32]);
    let other = goose_wallet::keyfile::seal(&other, "goosecoin-3-test", None).unwrap();
    std::fs::write(&left, &other).unwrap();
    let b = mini(&dir);
    assert_eq!(b.call("app.info", &json!({}))["wallet"], "open");
    assert_eq!(std::fs::read_to_string(&left).unwrap(), other);
    b.close();
    let _ = std::fs::remove_dir_all(&dir);
}

/// A fee given as a number is refused in words, not quietly replaced by the smallest fee.
#[test]
fn a_fee_that_is_not_text_is_refused() {
    let dir = std::env::temp_dir().join(format!("goose-app-fee-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let b = mini(&dir);
    assert_eq!(
        b.call("wallet.create", &json!({"password": null, "passphrase": null}))["ok"],
        Value::Bool(true)
    );
    let to = goose_wallet::addr::encode(&[7u8; 32]);
    for call in ["wallet.quote", "wallet.send"] {
        let r = b.call(call, &json!({"to": to, "amount": "0.5", "fee": 0.05}));
        assert_eq!(r["ok"], Value::Bool(false), "{call}: {r}");
        assert!(r["error"].as_str().unwrap_or("").contains("fee is text"), "{call}: {r}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// settings.set checks every argument before it changes anything.
#[test]
fn a_wrong_setting_changes_nothing() {
    let dir = std::env::temp_dir().join(format!("goose-app-setall-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let b = mini(&dir);
    let before = b.call("settings.get", &json!({}));
    for bad in [
        json!({"proxy": "socks5://127.0.0.1:9050", "start_mining": true, "threads": 0}),
        json!({"proxy": "not a proxy", "start_mining": true}),
        json!({"start_mining": true, "mining_toasts": "yes"}),
        json!({"start_mining": true, "own_node": 1}),
        json!({"start_mining": true, "pool_url": "https://pool.example.org"}), // light mode keeps its pool
    ] {
        let r = b.call("settings.set", &bad);
        assert_eq!(r["ok"], Value::Bool(false), "{bad}: {r}");
        let after = b.call("settings.get", &json!({}));
        for k in ["proxy", "start_mining", "mining_toasts", "threads", "own_node"] {
            assert_eq!(after[k], before[k], "{bad}: {k} changed: {after}");
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// `--check` (Backend::open_to_look) also leaves a file with keys of older wallets as it is; an ordinary start drops them.
#[test]
fn a_look_with_check_leaves_a_file_with_old_keys_alone() {
    let dir = std::env::temp_dir().join(format!("goose-app-check-old-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("settings.json");
    let old = r#"{"threads": 1, "tuned": {"threads": 2}, "tune_tries": 1}"#;
    std::fs::write(&file, old).unwrap();
    let look = quiet(
        Backend::open_to_look(Config {
            edition: Some(Edition::Mini),
            data: dir.clone(),
            net: "goosecoin-3-test".into(),
            test_params: vec![],
            genesis_time: None,
            peers: vec![],
            pool_url: Some("http://127.0.0.1:9".into()),
            allow_private_peers: false,
        })
        .unwrap(),
    );
    look.stop_engines();
    drop(look);
    assert_eq!(std::fs::read_to_string(&file).unwrap(), old, "--check wrote the settings");
    let b = mini(&dir);
    b.stop_engines();
    let now: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    assert!(now.get("tuned").is_none() && now.get("tune_tries").is_none(), "{now}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// `--check` (Backend::open_to_look) writes no setting, and a folder that was there keeps its permissions.
#[cfg(unix)]
#[test]
fn a_look_with_check_writes_no_setting() {
    use std::os::unix::fs::PermissionsExt;
    let dir = std::env::temp_dir().join(format!("goose-app-check-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let b = mini(&dir);
    drop(b);
    let saved = std::fs::read(dir.join("settings.json")).unwrap();
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
    let cfg = |pool: &str| Config {
        edition: Some(Edition::Mini),
        data: dir.clone(),
        net: "goosecoin-3-test".into(),
        test_params: vec![],
        genesis_time: None,
        peers: vec![],
        pool_url: Some(pool.into()),
        allow_private_peers: false,
    };
    let look = Backend::open_to_look(cfg("http://127.0.0.1:8")).unwrap();
    assert_eq!(look.call("app.info", &json!({}))["ok"], Value::Bool(true));
    look.stop_engines();
    assert_eq!(
        std::fs::read(dir.join("settings.json")).unwrap(),
        saved,
        "--check wrote the settings"
    );
    assert_eq!(std::fs::metadata(&dir).unwrap().permissions().mode() & 0o777, 0o755);
    // an ordinary start on a folder that was there does not change its permissions either
    let b = Backend::open(cfg("http://127.0.0.1:9")).unwrap();
    b.stop_engines();
    assert_eq!(std::fs::metadata(&dir).unwrap().permissions().mode() & 0o777, 0o755);
    // a folder the wallet makes is owner-only
    let fresh = dir.join("made");
    let b = Backend::open(Config {
        data: fresh.clone(),
        ..cfg("http://127.0.0.1:9")
    })
    .unwrap();
    b.stop_engines();
    assert_eq!(std::fs::metadata(&fresh).unwrap().permissions().mode() & 0o777, 0o700);
    let _ = std::fs::remove_dir_all(&dir);
}

fn full(dir: &std::path::Path) -> std::sync::Arc<Backend> {
    let cfg = || Config {
        edition: Some(Edition::Full),
        data: dir.to_path_buf(),
        net: "goosecoin-3-test".into(),
        test_params: vec![],
        genesis_time: None,
        peers: vec![],
        pool_url: None, // mining alone: no pool, no network
        allow_private_peers: false,
    };
    // A test that opens its folder again right after letting it go can find it still held: a program that
    // another test starts at that instant carries a copy of the folder's lock until it runs. So that one
    // answer is tried again for a few seconds; anything else fails the test at once.
    let began = std::time::Instant::now();
    loop {
        match Backend::open(cfg()) {
            Ok(b) => return quiet(b),
            Err(e) if e.contains("is using this folder") && began.elapsed().as_secs() < 10 => {
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            Err(e) => panic!("{e}"),
        }
    }
}

/// The idle lock is the person's choice: off by default (nothing locks, however long), and with it on, 15
/// minutes without use lock the wallet exactly as the Lock button does, and not before. A touch starts the
/// 15 minutes again, the switch is saved, and a wrong value changes nothing.
#[test]
fn the_idle_lock_is_off_by_default_and_locks_after_fifteen_minutes_when_on() {
    let dir = std::env::temp_dir().join(format!("goose-app-idle-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let b = mini(&dir);
    let s = b.call("settings.get", &json!({}));
    assert_eq!(
        (s["idle_lock"].clone(), s["idle_lock_minutes"].clone()),
        (Value::Bool(false), json!(15)),
        "{s}"
    );
    assert_eq!(
        b.call("wallet.create", &json!({"password": "hunter-pass-22", "passphrase": null}))["ok"],
        Value::Bool(true)
    );
    let state = || b.call("app.info", &json!({}))["wallet"].clone();
    // off: a day without use locks nothing
    b.set_idle_for(24 * 3600);
    b.tick();
    assert_eq!(state(), "open");
    // on: the time counts from the switch
    assert_eq!(
        b.call("settings.set", &json!({"idle_lock": "yes"}))["ok"],
        Value::Bool(false)
    );
    assert_eq!(b.call("settings.get", &json!({}))["idle_lock"], Value::Bool(false));
    assert_eq!(
        b.call("settings.set", &json!({"idle_lock": true}))["idle_lock"],
        Value::Bool(true)
    );
    b.tick();
    assert_eq!(state(), "open");
    // not before 15 minutes
    b.set_idle_for(14 * 60 + 50);
    b.tick();
    assert_eq!(state(), "open");
    // a touch starts the 15 minutes again: without it this tick would lock
    b.set_idle_for(15 * 60);
    assert_eq!(b.call("app.touch", &json!({}))["ok"], Value::Bool(true));
    b.tick();
    assert_eq!(state(), "open");
    let _ = b.take_events();
    b.set_idle_for(15 * 60);
    b.tick();
    assert_eq!(state(), "locked");
    let ev = b.take_events();
    assert!(ev.iter().any(|(n, v)| n == "locked" && v["why"] == "idle"), "{ev:?}");
    // the password opens it again, and the 15 minutes start again
    assert_eq!(
        b.call("wallet.unlock", &json!({"password": "hunter-pass-22"}))["ok"],
        Value::Bool(true)
    );
    b.tick();
    assert_eq!(state(), "open");
    // the switch is saved
    b.close();
    drop(b);
    let saved: Value = serde_json::from_str(&std::fs::read_to_string(dir.join("settings.json")).unwrap()).unwrap();
    assert_eq!(saved["idle_lock"], Value::Bool(true), "{saved}");
    let b = mini(&dir);
    assert_eq!(b.call("settings.get", &json!({}))["idle_lock"], Value::Bool(true));
    b.close();
    let _ = std::fs::remove_dir_all(&dir);
}

/// Locking by the idle lock stops mining like the Lock button, and leaves GPU science as the person set it.
#[test]
fn the_idle_lock_stops_mining_like_lock_and_leaves_science_alone() {
    let dir = std::env::temp_dir().join(format!("goose-app-idle-mine-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let b = full(&dir);
    assert_eq!(
        b.call("wallet.create", &json!({"password": "hunter-pass-22", "passphrase": null}))["ok"],
        Value::Bool(true)
    );
    assert_eq!(
        b.call("settings.set", &json!({"idle_lock": true}))["ok"],
        Value::Bool(true)
    );
    assert_eq!(
        b.call("mining.set", &json!({"on": true, "threads": 1}))["ok"],
        Value::Bool(true)
    );
    assert_eq!(b.call("mining.status", &json!({}))["on"], Value::Bool(true));
    let gpu = b.call("science.status", &json!({}))["gpu"].clone();
    b.set_idle_for(15 * 60);
    b.tick();
    assert_eq!(b.call("app.info", &json!({}))["wallet"], "locked");
    assert_eq!(
        b.call("science.status", &json!({}))["gpu"],
        gpu,
        "the idle lock touched science"
    );
    // locked and opened again: mining stays off until the person turns it on (start_mining is off)
    assert_eq!(
        b.call("wallet.unlock", &json!({"password": "hunter-pass-22"}))["ok"],
        Value::Bool(true)
    );
    assert_eq!(
        b.call("mining.status", &json!({}))["on"],
        Value::Bool(false),
        "mining carried on after the lock"
    );
    b.close();
    let _ = std::fs::remove_dir_all(&dir);
}

/// A wallet with no password has nothing to lock: the idle lock leaves it open and mining carries on.
#[test]
fn the_idle_lock_leaves_a_wallet_with_no_password_alone() {
    let dir = std::env::temp_dir().join(format!("goose-app-idle-nopw-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let b = full(&dir);
    assert_eq!(
        b.call("wallet.create", &json!({"password": null, "passphrase": null}))["ok"],
        Value::Bool(true)
    );
    assert_eq!(
        b.call("settings.set", &json!({"idle_lock": true}))["ok"],
        Value::Bool(true)
    );
    assert_eq!(
        b.call("mining.set", &json!({"on": true, "threads": 1}))["ok"],
        Value::Bool(true)
    );
    b.set_idle_for(24 * 3600);
    b.tick();
    assert_eq!(b.call("app.info", &json!({}))["wallet"], "open");
    assert_eq!(b.call("mining.status", &json!({}))["on"], Value::Bool(true));
    assert_eq!(
        b.call("settings.set", &json!({"idle_lock": false}))["idle_lock"],
        Value::Bool(false)
    );
    b.close();
    let _ = std::fs::remove_dir_all(&dir);
}

/// Science is off, but the BOINC on this PC runs and will not take the wallet's stop: the screen must not say science
/// is stopped as if it were. Once BOINC answers, the stop is made and the alarm ends; a BOINC that goes silent after
/// it took the lasting stop is no alarm.
#[cfg(unix)]
#[test]
fn a_stop_boinc_did_not_take_is_not_shown_as_stopped() {
    use std::os::unix::fs::PermissionsExt;
    let dir = std::env::temp_dir().join(format!("goose-app-deaf-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let boinc = fake_boinc("deaf");
    let deaf = boinc.dir.join("deaf-boinccmd");
    std::fs::write(&deaf, "#!/bin/sh\necho 'Operation failed: authentication error' >&2\nexit 1\n").unwrap();
    std::fs::set_permissions(&deaf, std::fs::Permissions::from_mode(0o755)).unwrap();
    let b = mini(&dir);
    b.set_science_boinccmd(deaf.clone());
    b.set_science_every(std::time::Duration::from_millis(1));
    b.science_tick();
    let s = b.call("science.status", &json!({}));
    assert_eq!(s["gpu"], "off", "{s}");
    assert_eq!(s["stop_unsure"], true, "{s}");
    let note = s["note"].as_str().unwrap();
    assert!(note.contains("could not stop BOINC") && note.contains("BOINC Manager"), "{note}");
    assert!(!note.contains("GPU science is off"), "{note}");
    // BOINC answers: the stop is made and the screen no longer doubts it
    b.set_science_boinccmd(boinc.exe.clone());
    std::thread::sleep(std::time::Duration::from_millis(5));
    b.science_tick();
    let s = b.call("science.status", &json!({}));
    assert_eq!(s["stop_unsure"], false, "{s}");
    assert_eq!(boinc.perm(), "never");
    assert!(boinc.sets().iter().all(|c| c != "auto"), "{:?}", boinc.sets());
    // BOINC took the lasting stop: with science off it is not looked at again (#187), so a BOINC gone silent
    // meanwhile is not even asked
    b.set_science_boinccmd(deaf);
    std::thread::sleep(std::time::Duration::from_millis(5));
    b.science_tick();
    let s = b.call("science.status", &json!({}));
    assert_eq!((s["boinc"].as_str(), s["stop_unsure"].as_bool()), (Some("connected"), Some(false)), "{s}");
    // a change of the settings looks once more: going silent after the lasting stop does not undo it, so no alarm
    b.call("science.set", &json!({"temp_limit_c": 81}));
    let s = b.call("science.status", &json!({}));
    assert_ne!(s["boinc"], "connected", "{s}");
    assert_eq!(s["stop_unsure"], false, "{s}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A battery spell during a heat pause does not end it; with no reading after it, the pause goes on, and turning
/// science off ends it.
#[cfg(unix)]
#[test]
fn a_battery_spell_does_not_end_a_heat_pause() {
    use goose_wallet_app::science::Want;
    if goose_wallet_app::science::gpu_temp_c().is_some() {
        return; // a PC whose GPU temperature can be read: this case needs one that cannot be
    }
    let boinc = fake_boinc("hotbat");
    let mut w = watch_on(&boinc);
    let mut held = false;
    w.hot = true; // a heat pause under way
    assert_eq!(look_on(&mut w, &mut held, true, true), Want::Battery);
    assert_eq!(look_on(&mut w, &mut held, true, false), Want::Hot);
    // turning science off ends it; on again, it runs
    assert_eq!(look_on(&mut w, &mut held, false, false), Want::Off);
    assert_eq!(look_on(&mut w, &mut held, true, false), Want::Run);
    let _ = std::fs::remove_dir_all(&boinc.dir);
}

/// A wallet is paid by one Kessler user at most (08 section 2): asking to link another user while one pays it is refused,
/// because it could never be confirmed. A settings file that asked before keeps saying "linked", and the tick forgets it.
#[test]
fn a_second_kessler_user_is_refused_while_one_pays() {
    let dir = std::env::temp_dir().join(format!("goose-app-second-user-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let b = mini(&dir);
    assert_eq!(b.call("wallet.create", &json!({"password": null}))["ok"], Value::Bool(true));
    b.set_science_seen(json!({"user_id": "4242", "move_to": null}));
    let s = b.call("science.link", &json!({"user_id": 777}));
    assert_eq!(s["ok"], Value::Bool(false), "{s}");
    assert!(s["error"].as_str().unwrap_or_default().contains("one Kessler user at most"), "{s}");
    let s = b.call("science.status", &json!({}));
    assert_eq!((s["link"].as_str(), s["linked"].as_bool(), s["user"].as_str()), (Some("linked"), Some(true), Some("4242")), "{s}");
    // the same user, or stop asking, is fine
    assert_eq!(b.call("science.link", &json!({"user_id": 4242}))["link"], "linked");
    assert_eq!(b.call("science.link", &json!({"user_id": null}))["link"], "linked");
    // a settings file from before this asked for user 777 while 4242 pays: still linked, with the reason in the note
    b.close();
    let f = dir.join("settings.json");
    let mut v: Value = serde_json::from_slice(&std::fs::read(&f).unwrap()).unwrap();
    v["sci_user"] = json!(777);
    std::fs::write(&f, v.to_string()).unwrap();
    let b = mini(&dir);
    assert_eq!(b.call("wallet.unlock", &json!({"password": null}))["ok"], Value::Bool(true));
    b.set_science_seen(json!({"user_id": "4242", "move_to": null}));
    let s = b.call("science.status", &json!({}));
    assert_eq!((s["link"].as_str(), s["linked"].as_bool()), (Some("linked"), Some(true)), "{s}");
    // the tick forgot 777: nothing is sent for it later
    let v: Value = serde_json::from_slice(&std::fs::read(&f).unwrap()).unwrap();
    assert_eq!(v["sci_user"], 0, "{v}");
    b.close();
    let _ = std::fs::remove_dir_all(&dir);
}

/// The note for a settings file that asked before: shown until the tick looks.
#[test]
fn an_older_ask_keeps_showing_linked_with_the_reason_until_the_tick_looks() {
    let dir = std::env::temp_dir().join(format!("goose-app-older-ask-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let b = mini(&dir);
    assert_eq!(b.call("wallet.create", &json!({"password": null}))["ok"], Value::Bool(true));
    b.close();
    let f = dir.join("settings.json");
    let mut v: Value = serde_json::from_slice(&std::fs::read(&f).unwrap()).unwrap();
    v["sci_user"] = json!(777);
    std::fs::write(&f, v.to_string()).unwrap();
    let b = mini(&dir);
    // locked: the wallet cannot take a look, so the chain's entry is only stored
    b.set_science_seen(json!({"user_id": "4242", "move_to": null}));
    let s = b.call("science.status", &json!({}));
    assert_eq!((s["link"].as_str(), s["linked"].as_bool()), (Some("linked"), Some(true)), "{s}");
    assert!(s["link_note"].as_str().unwrap().contains("user 777 cannot be linked here"), "{s}");
    b.close();
    let _ = std::fs::remove_dir_all(&dir);
}

/// While the paying user moves to the person's other wallet, as allowed, another user may be asked for (sent once the
/// move is done); the moving user itself is never asked for again, and a wanted user that is never sent is forgotten.
#[test]
fn another_user_may_be_asked_for_while_the_paying_one_moves_away_as_allowed() {
    let dir = std::env::temp_dir().join(format!("goose-app-moving-away-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let b = mini(&dir);
    assert_eq!(b.call("wallet.create", &json!({"password": null}))["ok"], Value::Bool(true));
    let f = dir.join("settings.json");
    let wanted = || -> Value { serde_json::from_slice::<Value>(&std::fs::read(&f).unwrap()).unwrap()["sci_user"].clone() };
    let keys = goose_wallet::keys::Keys::from_secret(&[9u8; 32]);
    let other = keys.address();
    let hex = goose_rules::codec::to_hex(&keys.addr);
    // a move nobody allowed: 777 is refused, as while the user stays
    b.set_science_seen(json!({"user_id": "4242", "move_to": hex}));
    let s = b.call("science.link", &json!({"user_id": 777}));
    assert_eq!(s["ok"], Value::Bool(false), "{s}");
    assert_eq!(b.call("science.allow_move", &json!({"to": other}))["allow_move_to"], other.as_str());
    // allowed: 777 is accepted, kept by the tick while 4242 is still on its way out, and shown once the move is done
    let s = b.call("science.link", &json!({"user_id": 777}));
    assert_eq!(s["link"], "linked", "{s}");
    b.set_science_seen(json!({"user_id": "4242", "move_to": hex}));
    assert_eq!(wanted(), 777);
    b.set_science_seen(Value::Null);
    assert_eq!(b.call("science.status", &json!({}))["link"], "waiting for the code");
    assert_eq!(wanted(), 777);
    // the wanted user is the one moving away as allowed: forgotten
    assert_eq!(b.call("science.link", &json!({"user_id": 4242}))["link"], "waiting for the code");
    b.set_science_seen(json!({"user_id": "4242", "move_to": hex}));
    assert_eq!(wanted(), 0);
    let s = b.call("science.status", &json!({}));
    assert_eq!((s["link"].as_str(), s["linked"].as_bool()), (Some("linked"), Some(true)), "{s}");
    b.close();
    let _ = std::fs::remove_dir_all(&dir);
}

/// Keeping the wallet in the tray when the window closes is on by default, is the person's switch (a wrong value
/// changes nothing), is saved, and never touches science. The hint that says the wallet is still running comes
/// once, and not again after a restart (issue #132).
#[test]
fn keep_in_the_tray_is_on_by_default_is_saved_and_the_hint_comes_once() {
    let dir = std::env::temp_dir().join(format!("goose-app-tray-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let b = mini(&dir);
    assert_eq!(b.call("settings.get", &json!({}))["keep_in_tray"], Value::Bool(true));
    assert!(b.keep_in_tray());
    let gpu = b.call("science.status", &json!({}))["gpu"].clone();
    assert_eq!(b.call("settings.set", &json!({"keep_in_tray": "yes"}))["ok"], Value::Bool(false));
    assert_eq!(b.call("settings.get", &json!({}))["keep_in_tray"], Value::Bool(true));
    assert_eq!(b.call("settings.set", &json!({"keep_in_tray": false}))["keep_in_tray"], Value::Bool(false));
    assert!(!b.keep_in_tray());
    assert_eq!(b.call("science.status", &json!({}))["gpu"], gpu, "science is not touched");
    // the hint: once
    assert!(b.tray_hint_due());
    assert!(!b.tray_hint_due());
    b.close();
    drop(b);
    let saved: Value = serde_json::from_str(&std::fs::read_to_string(dir.join("settings.json")).unwrap()).unwrap();
    assert_eq!((saved["keep_in_tray"].clone(), saved["tray_hint_seen"].clone()), (Value::Bool(false), Value::Bool(true)), "{saved}");
    let b = mini(&dir);
    assert_eq!(b.call("settings.get", &json!({}))["keep_in_tray"], Value::Bool(false));
    assert!(!b.tray_hint_due(), "not again after a restart");
    b.close();
    // a settings file from before this existed keeps the new default: on
    std::fs::write(dir.join("settings.json"), "{\"threads\": 1}\n").unwrap();
    let b = mini(&dir);
    assert!(b.keep_in_tray() && b.tray_hint_due());
    b.close();
    let _ = std::fs::remove_dir_all(&dir);
}

/// Issue 81: the weekly schedule is kept, a wrong one is refused whole, and Rest only ever holds science: off
/// stays off, and science goes on when Rest is no longer in force.
#[test]
fn a_schedule_is_kept_checked_and_never_turns_science_on() {
    let dir = std::env::temp_dir().join(format!("goose-app-schedule-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let b = mini(&dir);
    let g = b.call("settings.get", &json!({}));
    assert_eq!((g["schedule_on"].as_bool(), g["schedule"].as_array().map(Vec::len)), (Some(false), Some(0)));
    // Rest every day at midnight: the one change, so it is in force all week
    let rest = json!([{"days": 127, "at": 0, "level": "rest"}]);
    assert_eq!(b.call("settings.set", &json!({"schedule": rest}))["schedule"], rest);
    for bad in [json!([{"days": 0, "at": 0, "level": "rest"}]), json!([{"days": 1, "at": 1440, "level": "rest"}]),
                json!([{"days": 1, "at": 0, "level": "turbo"}]), json!("rest")] {
        let r = b.call("settings.set", &json!({"schedule": bad, "schedule_on": true}));
        assert_eq!(r["ok"], false, "{bad}");
    }
    let g = b.call("settings.get", &json!({}));
    assert_eq!((g["schedule"].clone(), g["schedule_on"].as_bool()), (rest.clone(), Some(false)), "a refused set changes nothing");
    assert!(std::fs::read_to_string(dir.join("settings.json")).unwrap().contains("\"schedule\""));
    // science off, schedule on: science stays off
    assert_eq!(b.call("science.set", &json!({"gpu": "off"}))["gpu"], "off");
    let g = b.call("settings.set", &json!({"schedule_on": true}));
    assert!(!g["schedule_now"].is_null(), "the PC's clock reads on Windows and Linux");
    assert_eq!(g["schedule_now"], "rest");
    assert_eq!(g["schedule_next"]["level"], "rest");
    assert_eq!(b.call("science.status", &json!({}))["gpu"], "off", "Rest never turns science on");
    // the person turns science on during Rest: held, with words that say why
    let s = b.call("science.set", &json!({"gpu": "on"}));
    assert_eq!((s["gpu"].as_str(), s["note"].as_str()), (Some("paused"), Some("Resting until the next change in your schedule.")));
    // the schedule off: Rest ends, and science (which the person turned on) runs
    b.call("settings.set", &json!({"schedule_on": false}));
    assert_eq!(b.call("science.status", &json!({}))["gpu"], "on");
    b.close();
    let _ = std::fs::remove_dir_all(&dir);
}

/// Issue 81: Rest is a timed hold in BOINC, as for the battery, and it is never a lasting stop.
#[cfg(unix)]
#[test]
fn rest_holds_science_as_the_battery_does() {
    use goose_wallet_app::science::Want;
    let boinc = fake_boinc("rest");
    let mut w = watch_on(&boinc);
    let mut held = false;
    w.rest = true;
    assert_eq!(look_on(&mut w, &mut held, true, false), Want::Rest);
    assert_eq!(boinc.calls("--set_gpu_mode "), ["never 90"]);
    assert!(!held, "a hold, not the person's stop");
    assert_eq!(look_on(&mut w, &mut held, false, false), Want::Off, "off comes first");
    w.rest = false;
    boinc.temporary_mode_runs_out();
    let _ = std::fs::remove_dir_all(&boinc.dir);
}

/// Issues 69 + 81 together: while the schedule's Rest holds science, mining rests too. Mining that Rest stopped may
/// stay off with science on, "Resume now" does not start it, and unlocking the wallet does not start it either.
#[cfg(unix)]
#[test]
fn rest_lets_mining_rest_with_science_on() {
    let dir = std::env::temp_dir().join(format!("goose-app-rest-sci-cpu-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let boinc = fake_boinc("restscicpu");
    let b = full(&dir);
    b.set_science_boinccmd(boinc.exe.clone());
    assert_eq!(b.call("wallet.create", &json!({"password": "pw-rest-test", "passphrase": null}))["ok"], true);
    b.call("science.set", &json!({"gpu": "on"}));
    assert_eq!(b.call("mining.status", &json!({}))["on"], true);
    // Rest every day from midnight: in force now
    let g = b.call("settings.set", &json!({"schedule_on": true, "schedule": [{"days": 127, "at": 0, "level": "rest"}]}));
    assert_eq!(g["schedule_now"], "rest", "{g}");
    assert_eq!(b.call("mining.status", &json!({}))["on"], false, "Rest stopped mining");
    // a stop is not refused, and "Resume now" does not start mining while Rest holds science
    assert_ne!(b.call("mining.set", &json!({"on": false}))["ok"], false);
    let s = b.call("science.set", &json!({"pause_hours": 0}));
    assert!(s["mining_started"].is_null(), "{s}");
    assert_eq!(b.call("mining.status", &json!({}))["on"], false);
    // lock and unlock during Rest: mining stays off
    b.call("wallet.lock", &json!({}));
    assert_eq!(b.call("wallet.unlock", &json!({"password": "pw-rest-test"}))["ok"], true);
    b.tick();
    assert_eq!(b.call("mining.status", &json!({}))["on"], false, "unlock during Rest does not start mining");
    b.close();
    let _ = std::fs::remove_dir_all(&dir);
}

/// Issue 81: a change acts as its preset button does (the CPU threads and the GPU work dial), once; a change by
/// hand afterwards stays until the next change.
#[test]
fn a_schedule_change_sets_the_dials_once() {
    let dir = std::env::temp_dir().join(format!("goose-app-schedule-dials-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let b = mini(&dir);
    assert_eq!(b.call("wallet.create", &json!({"password": null, "passphrase": null}))["ok"], true);
    let max = b.call("settings.get", &json!({}))["max_threads"].as_u64().unwrap();
    let g = b.call("settings.set", &json!({"schedule_on": true, "schedule": [{"days": 127, "at": 0, "level": "flat"}]}));
    assert!(!g["schedule_now"].is_null());
    assert_eq!((g["threads"].as_u64(), b.call("science.status", &json!({}))["gpu_pct"].as_u64()), (Some(max), Some(100)));
    // by hand: Quiet's dials. The next tick does not undo it (the change already acted)
    b.call("settings.set", &json!({"threads": 1}));
    b.call("science.set", &json!({"gpu_pct": 30}));
    b.tick();
    assert_eq!(b.call("settings.get", &json!({}))["threads"], 1);
    assert_eq!(b.call("science.status", &json!({}))["gpu_pct"], 30);
    b.close();
    let _ = std::fs::remove_dir_all(&dir);
}

/// The screens' language (issue #115) is English by default, takes only a language code (a wrong value changes
/// nothing), is saved, and a settings file with a bad code reads as English. The tray menu's words follow it.
#[test]
fn the_language_is_english_by_default_takes_a_code_and_is_saved() {
    let dir = std::env::temp_dir().join(format!("goose-app-lang-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let b = mini(&dir);
    assert_eq!(b.call("settings.get", &json!({}))["language"], json!("en"));
    for bad in [json!(true), json!("Chinese"), json!("zh_CN"), json!("../x"), json!("zh-CN-x"), json!("")] {
        assert_eq!(b.call("settings.set", &json!({ "language": bad }))["ok"], Value::Bool(false), "{bad}");
    }
    assert_eq!(b.language(), "en");
    assert_eq!(b.call("settings.set", &json!({"language": "zh-CN"}))["language"], json!("zh-CN"));
    assert_eq!(goose_wallet_app::store::tray_words(&b.language()), ("打开", "退出"));
    b.close();
    drop(b);
    let saved: Value = serde_json::from_str(&std::fs::read_to_string(dir.join("settings.json")).unwrap()).unwrap();
    assert_eq!(saved["language"], json!("zh-CN"));
    let b = mini(&dir);
    assert_eq!(b.language(), "zh-CN");
    b.close();
    drop(b);
    std::fs::write(dir.join("settings.json"), "{\"threads\": 1, \"language\": \"<b>\"}\n").unwrap();
    let b = mini(&dir);
    assert_eq!(b.language(), "en");
    assert_eq!(goose_wallet_app::store::tray_words("xx"), ("Open", "Quit"));
    b.close();
    let _ = std::fs::remove_dir_all(&dir);
}

// ---- the address book is never written over a file it could not read whole ----

const MUM: &str = r#"{"name":"Mum","address":"goose1aaa"}"#;

fn book_dir(tag: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("goose-app-book-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn aside(dir: &std::path::Path) -> Vec<std::path::PathBuf> {
    std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.file_name().unwrap().to_string_lossy().starts_with("contacts.json.damaged-"))
        .collect()
}

fn save_contact(b: &Backend, name: &str, seed: u8) -> Value {
    let address = goose_wallet::addr::encode(&[seed; 32]);
    b.call("contacts.save", &json!({"name": name, "address": address}))
}

#[test]
fn a_missing_address_book_starts_empty() {
    let dir = book_dir("missing");
    let b = mini(&dir);
    assert_eq!(b.call("contacts.list", &json!({}))["contacts"], json!([]));
    let r = save_contact(&b, "Pool", 7);
    assert_eq!(r["ok"], true, "{r}");
    assert_eq!(r["contacts"].as_array().unwrap().len(), 1);
    assert!(aside(&dir).is_empty(), "a whole file is never copied aside");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_file_that_is_not_json_is_kept_as_a_copy_before_the_next_save() {
    let dir = book_dir("notjson");
    std::fs::write(dir.join("contacts.json"), b"not json").unwrap();
    let b = mini(&dir);
    let r = save_contact(&b, "Pool", 7);
    assert_eq!(r["ok"], true, "{r}");
    let c = aside(&dir);
    assert_eq!(c.len(), 1, "{c:?}");
    assert_eq!(std::fs::read(&c[0]).unwrap(), b"not json");
    assert_eq!(b.call("contacts.list", &json!({}))["contacts"].as_array().unwrap().len(), 1);
    // the file is whole now: a second save makes no second copy
    assert_eq!(save_contact(&b, "Other", 8)["ok"], true);
    assert_eq!(aside(&dir).len(), 1);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn one_bad_line_among_good_ones_is_kept_as_a_copy_and_the_good_ones_stay() {
    let dir = book_dir("badline");
    let old = format!(r#"{{"contacts":[{MUM},{{"name":"","address":"goose1bbb"}},{{"nonsense":1}}]}}"#);
    std::fs::write(dir.join("contacts.json"), &old).unwrap();
    let b = mini(&dir);
    let r = b.call("contacts.delete", &json!({"address": "goose1zzz"}));
    assert_eq!(r["ok"], false, "an entry that is not there changes nothing: {r}");
    let r = save_contact(&b, "Pool", 7);
    assert_eq!(r["ok"], true, "{r}");
    let names: Vec<&str> = r["contacts"].as_array().unwrap().iter().map(|c| c["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["Mum", "Pool"]);
    let c = aside(&dir);
    assert_eq!(c.len(), 1, "{c:?}");
    assert_eq!(std::fs::read_to_string(&c[0]).unwrap(), old);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn an_unreadable_file_changes_nothing_and_works_again_without_a_restart() {
    let dir = book_dir("unreadable");
    let file = dir.join("contacts.json");
    // a folder in the file's place cannot be read on any system
    std::fs::create_dir(&file).unwrap();
    let b = mini(&dir);
    assert_eq!(b.call("contacts.list", &json!({}))["contacts"], json!([]));
    let r = save_contact(&b, "Pool", 7);
    assert_eq!(r["ok"], false, "{r}");
    assert!(r["error"].as_str().unwrap().starts_with("cannot read contacts.json: "), "{r}");
    let r = b.call("contacts.delete", &json!({"address": "goose1aaa"}));
    assert!(r["error"].as_str().unwrap().starts_with("cannot read contacts.json: "), "a delete says why too: {r}");
    assert!(file.is_dir(), "nothing was written over it");
    assert!(aside(&dir).is_empty());
    // the file is held only for a moment: it is a good file again
    std::fs::remove_dir(&file).unwrap();
    let good = format!(r#"{{"contacts":[{MUM}]}}"#);
    std::fs::write(&file, &good).unwrap();
    // the screen lists it without a save or a restart
    let l = b.call("contacts.list", &json!({}));
    assert_eq!(l["contacts"][0]["name"], "Mum", "{l}");
    // and a save keeps the old entries
    let r = save_contact(&b, "Pool", 7);
    assert_eq!(r["ok"], true, "{r}");
    assert_eq!(r["contacts"].as_array().unwrap().len(), 2);
    assert!(aside(&dir).is_empty());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_save_after_a_failed_start_read_keeps_the_entries_that_came_back() {
    // no list in between: the save itself reads the file again
    let dir = book_dir("saveonly");
    let file = dir.join("contacts.json");
    std::fs::create_dir(&file).unwrap();
    let b = mini(&dir);
    std::fs::remove_dir(&file).unwrap();
    std::fs::write(&file, format!(r#"{{"contacts":[{MUM}]}}"#)).unwrap();
    let r = save_contact(&b, "Pool", 7);
    assert_eq!(r["ok"], true, "{r}");
    assert_eq!(r["contacts"].as_array().unwrap().len(), 2, "{r}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_file_spoiled_after_a_good_start_does_not_cost_the_entries_in_memory() {
    let dad = r#"{"name":"Dad","address":"goose1bbb"}"#;
    let good = format!(r#"{{"contacts":[{MUM},{dad}]}}"#);
    // cut in the middle, empty, and removed
    for (tag, spoil) in [("cut", Some(&good[..good.len() - 20])), ("empty", Some("")), ("gone", None)] {
        let dir = book_dir(&format!("spoiled-{tag}"));
        let file = dir.join("contacts.json");
        std::fs::write(&file, &good).unwrap();
        let b = mini(&dir);
        match spoil {
            Some(t) => std::fs::write(&file, t).unwrap(),
            None => std::fs::remove_file(&file).unwrap(),
        }
        // the list keeps showing both
        assert_eq!(b.call("contacts.list", &json!({}))["contacts"].as_array().unwrap().len(), 2, "{tag}");
        let r = save_contact(&b, "Pool", 7);
        assert_eq!(r["ok"], true, "{tag}: {r}");
        let names: Vec<&str> = r["contacts"].as_array().unwrap().iter().map(|c| c["name"].as_str().unwrap()).collect();
        assert_eq!(names, ["Mum", "Dad", "Pool"], "{tag}");
        let on_disk: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
        assert_eq!(on_disk["contacts"].as_array().unwrap().len(), 3, "{tag}");
        // a damaged file is copied aside; a missing one has nothing to copy
        assert_eq!(aside(&dir).len(), if tag == "gone" { 0 } else { 1 }, "{tag}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[test]
fn a_delete_after_the_file_was_cut_keeps_the_rest_and_a_readable_entry_comes_back() {
    let dir = book_dir("cutdelete");
    let file = dir.join("contacts.json");
    let dad = r#"{"name":"Dad","address":"goose1bbb"}"#;
    std::fs::write(&file, format!(r#"{{"contacts":[{MUM},{dad}]}}"#)).unwrap();
    let b = mini(&dir);
    // a line is damaged, and one more entry is readable that the wallet did not hold
    std::fs::write(&file, r#"{"contacts":[{"name":"Gran","address":"goose1ccc"},{"bad":1}]}"#).unwrap();
    let r = b.call("contacts.delete", &json!({"address": "goose1bbb"}));
    assert_eq!(r["ok"], true, "{r}");
    let names: Vec<&str> = r["contacts"].as_array().unwrap().iter().map(|c| c["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["Mum", "Gran"]);
    assert_eq!(aside(&dir).len(), 1);
    let _ = std::fs::remove_dir_all(&dir);
}
