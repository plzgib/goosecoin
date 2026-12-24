//! 06 §2 at start: goosenode rebuilds the first block of a built-in network and compares it with the
//! constants built into the program. Most of these run the real binary with `--chain-id`, which goes
//! through the same start-up checks and stops before any file is opened, on the command shapes that are
//! used (`node/deploy/start.sh`). No command line can make the program's own built-in values differ
//! from its pin, so the refusal itself is tested on `testnet::start_params_with` with changed built-in
//! values, and a last test holds goosenode's `build()` to getting its parameters from `start_params`.

use std::process::Command;

use goose_node::testnet::{start_params, start_params_with};
use goose_rules::codec::to_hex;
use goose_rules::params::Values;
use goose_rules::pinned::{pin_of, Pinned};

fn pinned_id(net: &str) -> &'static str {
    match pin_of(net) {
        Some(Pinned::Yes(p)) => p.chain_id,
        _ => panic!("{net} is not pinned"),
    }
}

fn data() -> String {
    // never created: --chain-id stops before the data folder is touched
    std::env::temp_dir()
        .join(format!("goose-start-check-{}", std::process::id()))
        .display()
        .to_string()
}

/// (exit code, stdout, stderr)
fn goosenode(args: &[&str]) -> (i32, String, String) {
    let o = Command::new(env!("CARGO_BIN_EXE_goosenode"))
        .args(args)
        .output()
        .unwrap();
    (
        o.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&o.stdout).trim().to_string(),
        String::from_utf8_lossy(&o.stderr).trim().to_string(),
    )
}

fn chain_id(args: &[&str]) -> String {
    let mut a = args.to_vec();
    a.push("--chain-id");
    let (code, out, err) = goosenode(&a);
    assert_eq!(code, 0, "{args:?}: {err}");
    assert!(out.len() == 64 && out.bytes().all(|c| c.is_ascii_hexdigit()), "{out}");
    out
}

#[test]
fn the_built_in_test_and_rehearsal_networks_start_with_their_pinned_ids() {
    let d = data();
    assert_eq!(
        chain_id(&["--net", "goosecoin-3-test", "--data", &d]),
        pinned_id("goosecoin-3-test")
    );
    assert_eq!(
        chain_id(&["--net", "goosecoin-3-rehearsal", "--data", &d]),
        pinned_id("goosecoin-3-rehearsal")
    );
}

#[test]
fn the_railway_test_network_starts_with_its_own_genesis_time() {
    let d = data();
    let probe = format!("{d}/probe");
    // start.sh: the probe that names the chain folder
    let id = chain_id(&[
        "--net",
        "goosecoin-3-test",
        "--data",
        &probe,
        "--genesis-time",
        "1790000000",
    ]);
    assert_ne!(id, pinned_id("goosecoin-3-test"));
    // start.sh: seed, node and pool, each with the probe's CHAIN_ID
    let listen = "0.0.0.0:8470";
    let base = [
        "--net",
        "goosecoin-3-test",
        "--data",
        &d,
        "--public",
        "--listen",
        listen,
        "--genesis-time",
        "1790000000",
    ];
    let op = "11".repeat(32);
    let shapes: [Vec<&str>; 3] = [
        vec!["--alone"],
        vec!["--peer", "https://seed.example.org", "--proxy", "100.64.0.0/10"],
        vec![
            "--pool-name",
            "pool.example.org",
            "--pool-operator",
            &op,
            "--peer",
            "https://seed.example.org",
        ],
    ];
    for extra in shapes {
        let mut a = base.to_vec();
        a.extend(extra);
        assert_eq!(chain_id(&a), id, "{a:?}");
    }
    // with a test parameter from EXTRA_ARGS as well
    let mut a = base.to_vec();
    a.extend(["--test-param", "DAY_BLOCKS=10"]);
    assert_ne!(chain_id(&a), id);
}

#[test]
fn a_rehearsal_from_a_state_file_starts() {
    // the first state of the Python reference's rehearsal network vector
    let v = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../spec/vectors/nets/rehearsal.json"
    ))
    .unwrap();
    let field = |k: &str| {
        let key = format!("\"{k}\": \"");
        let i = v.find(&key).unwrap() + key.len();
        v[i..i + v[i..].find('"').unwrap()].to_string()
    };
    let hex = field("first_state");
    let bytes: Vec<u8> = (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
        .collect();
    let file = std::env::temp_dir().join(format!("goose-start-check-{}.state", std::process::id()));
    std::fs::write(&file, bytes).unwrap();
    let d = data();
    let id = chain_id(&[
        "--net",
        "goosecoin-3-rehearsal",
        "--data",
        &d,
        "--first-state",
        file.to_str().unwrap(),
    ]);
    let _ = std::fs::remove_file(&file);
    assert_eq!(id, field("chain_id"));
}

#[test]
fn goosecoin_3_starts_only_once_pinned() {
    let (code, out, err) = goosenode(&["--net", "goosecoin-3", "--data", &data(), "--chain-id"]);
    match pin_of("goosecoin-3") {
        Some(Pinned::Yes(p)) => {
            assert_eq!(code, 0, "{err}");
            assert_eq!(out.trim(), p.chain_id);
        }
        _ => {
            assert_eq!(code, 1);
            assert!(err.contains("goosecoin-3"), "{err}");
        }
    }
}

fn pin(net: &str) -> goose_rules::pinned::Pin {
    match pin_of(net) {
        Some(Pinned::Yes(p)) => p,
        _ => panic!("{net} is not pinned"),
    }
}

#[test]
fn start_params_gives_the_pinned_ids() {
    for net in ["goosecoin-3-test", "goosecoin-3-rehearsal"] {
        let p = start_params(net, &[], None, None).unwrap();
        assert_eq!(to_hex(&p.chain_id()), pinned_id(net), "{net}");
    }
    let p = start_params("goosecoin-3-test", &[], Some(1_790_000_000), None).unwrap();
    assert_ne!(to_hex(&p.chain_id()), pinned_id("goosecoin-3-test"));
    match pin_of("goosecoin-3") {
        Some(Pinned::Yes(p)) => {
            let g = start_params("goosecoin-3", &[], None, None).unwrap();
            assert_eq!(to_hex(&g.chain_id()), p.chain_id);
            // and nothing may be changed on purpose on it
            assert!(start_params("goosecoin-3", &[], Some(1_790_000_000), None).is_err());
        }
        _ => assert!(start_params("goosecoin-3", &[], None, None)
            .err()
            .expect("refused")
            .contains("refused at start")),
    }
}

#[test]
fn start_params_refuses_changed_built_in_values() {
    // as if Values::network had been edited and the pin had not
    let net = "goosecoin-3-test";
    let time = Some(1_790_000_000);
    let test_param = ["DAY_BLOCKS=10".to_string()];
    let mut hashed = Values::network(net).unwrap();
    hashed.min_fee += 1;
    // ORACLE_K is fixed at 2 (01 §7.4), so change another oracle value that is hashed
    let mut oracles = Values::network(net).unwrap();
    oracles.max_oracles = if oracles.max_oracles == 8 { 7 } else { 8 };
    let mut first_time = Values::network(net).unwrap();
    first_time.genesis_time += 1;
    for built_in in [hashed, oracles, first_time] {
        for (tp, t) in [
            (&[][..], None),
            (&[][..], time),
            (&test_param[..], None),
            (&test_param[..], time),
        ] {
            let e = start_params_with(&built_in, &pin(net), tp, t, None)
                .err()
                .expect("refused");
            assert!(
                e.starts_with("refused at start: the built-in values"),
                "{tp:?} {t:?}: {e}"
            );
        }
    }
    // the built-in values with another network's pin
    let built_in = Values::network(net).unwrap();
    let e = start_params_with(&built_in, &pin("goosecoin-3-rehearsal"), &[], time, None)
        .err()
        .expect("refused");
    assert!(e.starts_with("refused at start"), "{e}");
    // and unchanged, with its own pin, the same starts go through
    for (tp, t) in [
        (&[][..], None),
        (&[][..], time),
        (&test_param[..], None),
        (&test_param[..], time),
    ] {
        start_params_with(&built_in, &pin(net), tp, t, None).unwrap();
    }
}

#[test]
fn goosenode_starts_with_the_checked_parameters_only() {
    // build() must take its parameters from start_params, with the command line's values, and must not
    // make parameters of its own that skip the check
    let src = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/src/main.rs")).unwrap();
    // a Windows checkout may end lines with \r\n
    let src = src.replace("\r\n", "\n");
    let i = src.find("\nfn build(a: &Args)").expect("build() in main.rs");
    let body = &src[i..i + src[i..].find("\n}\n").expect("end of build()")];
    assert!(
        body.contains(
            "let params = start_params(net, &a.test_param, a.genesis_time, first.as_deref()).map_err(Usage)?;"
        ),
        "build() takes its parameters from start_params"
    );
    for other in [
        "Params::new",
        "with_first_state",
        "test_values",
        "Values::",
        "start_params_with",
    ] {
        assert!(!src.contains(other), "main.rs makes parameters itself with {other}");
    }
}

#[test]
fn the_chain_id_probe_takes_extra_args_with_advertise() {
    // node/deploy/start.sh asks for the chain id with EXTRA_ARGS but without --public; --advertise there must not
    // stop the container (docs/PUBLIC-NODE.md, issue 108)
    let d = data();
    let args = ["--net", "goosecoin-main-rehearsal", "--data", &d, "--advertise", "http://203.0.113.7:8475"];
    let (code, out, err) = goosenode(&[&args[..], &["--chain-id"]].concat());
    assert_eq!(code, 0, "{err}");
    assert_eq!(out.trim().len(), 64, "{out}");
    // a real start still wants --public
    let (code, _, err) = goosenode(&args);
    assert_eq!(code, 1);
    assert!(err.contains("--advertise wants --public"), "{err}");
}

#[test]
fn goosecoin_main_starts_only_once_pinned_and_its_rehearsal_takes_a_first_time() {
    let d = data();
    let (code, out, err) = goosenode(&["--net", "goosecoin-main", "--data", &d, "--chain-id"]);
    match pin_of("goosecoin-main") {
        Some(Pinned::Yes(p)) => {
            assert_eq!(code, 0, "{err}");
            assert_eq!(out.trim(), p.chain_id);
            assert!(start_params("goosecoin-main", &[], Some(1_790_000_000), None).is_err());
        }
        _ => {
            assert_eq!(code, 1);
            assert!(err.contains("goosecoin-main values pinned"), "{err}");
            assert!(start_params("goosecoin-main", &[], None, None)
                .err()
                .expect("refused")
                .contains("refused at start"));
        }
    }
    // the rehearsal network: its pinned id, or the id of its values with a first time of its own
    assert_eq!(
        chain_id(&["--net", "goosecoin-main-rehearsal", "--data", &d]),
        pinned_id("goosecoin-main-rehearsal")
    );
    let own = chain_id(&["--net", "goosecoin-main-rehearsal", "--data", &d, "--genesis-time", "1797177600"]);
    assert_ne!(own, pinned_id("goosecoin-main-rehearsal"));
    let mut v = Values::network("goosecoin-main-rehearsal").unwrap();
    v.genesis_time = 1_797_177_600;
    assert_eq!(own, to_hex(&goose_rules::params::Params::new(v).unwrap().chain_id()));
    // ... and no test parameter
    let (code, _, err) = goosenode(&[
        "--net", "goosecoin-main-rehearsal", "--data", &d, "--test-param", "DAY_BLOCKS=10", "--chain-id",
    ]);
    assert_eq!(code, 1, "{err}");
    assert!(err.contains("goosecoin-3-test only"), "{err}");
}

#[test]
fn goosecoin_main_refuses_a_clock_offset() {
    let d = data();
    for offset in ["60", "-60"] {
        let args = ["--net", "goosecoin-main", "--data", &d, "--clock-offset", offset];
        let (code, _, err) = goosenode(&[&args[..], &["--chain-id"]].concat());
        assert_eq!(code, 1, "{offset}: {err}");
        assert!(err.contains("--clock-offset is for test networks"), "{err}");
    }
    // 0 is no offset, and the rehearsal may still have one
    for (net, offset) in [("goosecoin-main", "0"), ("goosecoin-main-rehearsal", "60")] {
        let id = chain_id(&["--net", net, "--data", &d, "--clock-offset", offset]);
        assert_eq!(id, pinned_id(net));
    }
}

#[test]
fn the_main_networks_have_their_own_port() {
    use goose_node::net::peers::{default_port, MAIN_PORT, TEST_PORT};
    assert_eq!((TEST_PORT, MAIN_PORT), (8470, 8475));
    for net in ["goosecoin-main", "goosecoin-main-rehearsal"] {
        assert_eq!(default_port(net), 8475, "{net}");
    }
    for net in ["goosecoin-3", "goosecoin-3-test", "goosecoin-3-rehearsal", "goosecoin-3-xmrig"] {
        assert_eq!(default_port(net), 8470, "{net}");
    }
}
