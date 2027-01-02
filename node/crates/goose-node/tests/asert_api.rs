//! Issue #37: `ASERT_HALF_LIFE` is accepted as a `--test-param` on `goosecoin-3-test` and reported
//! in `GET /api/status`'s `rules` object.

use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use serde_json::Value;

use goose_node::core::Core;
use goose_node::limits::Limits;
use goose_node::net::limits::NetLimits;
use goose_node::net::node::{Node, Options};
use goose_node::testnet::{start_params, TEST_PARAMS};
use goose_rules::bigint::U512;
use goose_rules::params::Params;

const GENESIS: i128 = 1_800_000_000;

fn dir(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("goose-asert-api-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn get_status(port: u16) -> Value {
    let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
    s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    let req = format!("GET /api/status HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n");
    s.write_all(req.as_bytes()).unwrap();
    let mut raw = Vec::new();
    s.read_to_end(&mut raw).unwrap();
    let body = raw
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .map(|i| &raw[i + 4..])
        .expect("http headers");
    serde_json::from_slice(body).unwrap()
}

fn start_node(name: &str, p: Arc<Params>) -> (Arc<Node>, PathBuf) {
    let d = dir(name);
    let core = Core::open(p, &d, None, &[], U512::ZERO, Limits::default()).unwrap();
    let opts = Options {
        host: "127.0.0.1".into(),
        port: 0,
        public: false,
        peers: vec![],
        proxies: vec![],
        allow_private: true,
        origins: vec![],
        alone: true,
        discovery: false,
        start_sync: false,
        clock_offset: 0,
    };
    let n = Node::new(core, NetLimits::default(), opts, Some(&d)).unwrap();
    n.start();
    (n, d)
}

#[test]
fn asert_half_life_is_a_valid_test_param_on_test_net_only() {
    assert!(TEST_PARAMS.contains(&"ASERT_HALF_LIFE"));

    let base = start_params("goosecoin-3-test", &[], Some(GENESIS), None).unwrap();
    assert_eq!(base.values.asert_half_life, 0);
    assert_eq!(base.asert_anchor_height(), None);

    let asert = start_params(
        "goosecoin-3-test",
        &["ASERT_HALF_LIFE=3600".into()],
        Some(GENESIS),
        None,
    )
    .unwrap();
    assert_eq!(asert.values.asert_half_life, 3_600);
    assert_eq!(asert.asert_anchor_height(), Some(242));
    assert_ne!(asert.chain_id(), base.chain_id());

    let zero = start_params(
        "goosecoin-3-test",
        &["ASERT_HALF_LIFE=0".into()],
        Some(GENESIS),
        None,
    )
    .unwrap();
    assert_eq!(zero.values.asert_half_life, 0);
    assert_eq!(zero.asert_anchor_height(), None);
    assert_eq!(zero.chain_id(), base.chain_id());

    // Below BLOCK_TIME (30), equal to BLOCK_TIME (default and overridden), 2^32, above 2^32, and u64 overflow.
    assert!(start_params("goosecoin-3-test", &["ASERT_HALF_LIFE=29".into()], Some(GENESIS), None).is_err());
    let min_ok = start_params("goosecoin-3-test", &["ASERT_HALF_LIFE=30".into()], Some(GENESIS), None).unwrap();
    assert_eq!(min_ok.values.asert_half_life, 30);
    assert!(start_params(
        "goosecoin-3-test",
        &["BLOCK_TIME=60".into(), "ASERT_HALF_LIFE=59".into()],
        Some(GENESIS),
        None,
    )
    .is_err());
    let custom_min = start_params(
        "goosecoin-3-test",
        &["BLOCK_TIME=60".into(), "ASERT_HALF_LIFE=60".into()],
        Some(GENESIS),
        None,
    )
    .unwrap();
    assert_eq!(custom_min.values.asert_half_life, 60);
    let max_ok = start_params(
        "goosecoin-3-test",
        &["ASERT_HALF_LIFE=4294967296".into()],
        Some(GENESIS),
        None,
    )
    .unwrap();
    assert_eq!(max_ok.values.asert_half_life, 4_294_967_296);
    assert!(start_params(
        "goosecoin-3-test",
        &["ASERT_HALF_LIFE=4294967297".into()],
        Some(GENESIS),
        None,
    )
    .is_err());
    assert!(start_params(
        "goosecoin-3-test",
        &["ASERT_HALF_LIFE=18446744073709551616".into()],
        Some(GENESIS),
        None,
    )
    .is_err());

    // Non-test networks still refuse --test-param.
    assert!(start_params(
        "goosecoin-main-rehearsal",
        &["ASERT_HALF_LIFE=3600".into()],
        Some(GENESIS),
        None,
    )
    .is_err());
}

#[test]
fn api_status_rules_includes_asert_half_life() {
    for (name, net, tp, want) in [
        ("test-default", "goosecoin-3-test", vec![], "0"),
        ("test-asert", "goosecoin-3-test", vec!["ASERT_HALF_LIFE=3600".into()], "3600"),
        ("main-rehearsal", "goosecoin-main-rehearsal", vec![], "3600"),
    ] {
        let p = Arc::new(start_params(net, &tp, Some(GENESIS), None).unwrap());
        let (n, d) = start_node(name, p);
        let st = get_status(n.port());
        assert_eq!(st["rules"]["ASERT_HALF_LIFE"], want, "{name}: {st}");
        n.stop();
        let _ = std::fs::remove_dir_all(&d);
    }
}
