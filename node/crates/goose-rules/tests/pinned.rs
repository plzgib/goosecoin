//! 06 §2: the constants built into the program for each built-in network. They must equal the
//! tables of 06 §2 (read from the rulebook itself), the Python reference's network vectors
//! (`spec/vectors/prim/nets.jsonl`, written by its generator), and what the program's own built-in
//! values rebuild; and the start-up check must refuse a changed value.

use std::collections::BTreeMap;
use std::path::PathBuf;

use goose_rules::codec::to_hex;
use goose_rules::params::{Params, Values, NETWORKS};
use goose_rules::pinned::{check_against, check_built_in, pin_of, Deliberate, Pin, Pinned, PINNED};

fn repo() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../..")
}

fn pin(net: &str) -> Pin {
    match pin_of(net) {
        Some(Pinned::Yes(p)) => p,
        other => panic!("{net} is not pinned: {other:?}"),
    }
}

/// The tables of 06 §2 by network: "The constants of NET, ..." then rows "| NAME | `hex` |".
fn spec_tables() -> BTreeMap<String, BTreeMap<String, String>> {
    let text = std::fs::read_to_string(repo().join("spec/06-parameters.md")).unwrap();
    let start = text.find("\n## 2. The first block").expect("06 §2");
    let end = start + text[start..].find("\n## 3.").expect("06 §3");
    let mut out: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();
    let mut net: Option<String> = None;
    for line in text[start..end].lines() {
        if let Some(rest) = line.strip_prefix("The constants of ") {
            let name = rest.split([',', ' ', ':']).next().unwrap().trim_matches('`');
            net = Some(name.to_string());
            continue;
        }
        let cells: Vec<&str> = line.split('|').map(str::trim).collect();
        if cells.len() == 4 && cells[0].is_empty() && cells[3].is_empty() {
            let v = cells[2].trim_matches('`');
            if v.len() == 64 && v.bytes().all(|c| c.is_ascii_hexdigit()) {
                let n = net.clone().expect("a constants table names its network first");
                let key = match cells[1] {
                    "`PARAMS_HASH`" => "params_hash",
                    "root of the first state" => "first_state_root",
                    "`CHAIN_ID`" => "chain_id",
                    other => panic!("unknown row {other:?} in 06 §2"),
                };
                out.entry(n).or_default().insert(key.into(), v.into());
            }
        }
    }
    out
}

/// The value of `"key":"hex"` in one JSON line (no JSON library in this crate's tests).
fn json_hex(line: &str, key: &str) -> String {
    let k = format!("\"{key}\":\"");
    let i = line.find(&k).unwrap_or_else(|| panic!("{key} in {line}")) + k.len();
    line[i..i + 64].to_string()
}

#[test]
fn goosecoin_3_test_equals_the_table_of_06_section_2() {
    // exact hex of 06 §2, written out here as well so that a change shows in this file
    let p = pin("goosecoin-3-test");
    assert_eq!(
        p.params_hash,
        "8e637d1a305871ee886ec4ccc7e210d81e8b4ab9a31a318b8b126e1ea1006a4b"
    );
    assert_eq!(
        p.first_state_root,
        "c19224b413fce6474237f0339733d4722361a4aa96bb5f204cbfeca2e8c5ea59"
    );
    assert_eq!(
        p.chain_id,
        "7d272681a63705b1763e437010fb3d9c351d1689f5e3af48a7fca60927110bf6"
    );
    let t = &spec_tables()["goosecoin-3-test"];
    assert_eq!(t["params_hash"], p.params_hash);
    assert_eq!(t["first_state_root"], p.first_state_root);
    assert_eq!(t["chain_id"], p.chain_id);
}

#[test]
fn every_pinned_network_equals_06_section_2_and_nothing_else_is_published() {
    let tables = spec_tables();
    let mut pinned = Vec::new();
    for (net, row) in PINNED {
        if let Pinned::Yes(p) = row {
            let t = tables
                .get(net)
                .unwrap_or_else(|| panic!("06 §2 has no table for {net}"));
            assert_eq!(t["params_hash"], p.params_hash, "{net}");
            assert_eq!(t["first_state_root"], p.first_state_root, "{net}");
            assert_eq!(t["chain_id"], p.chain_id, "{net}");
            pinned.push(net.to_string());
        }
    }
    let published: Vec<String> = tables.keys().cloned().collect();
    pinned.sort();
    assert_eq!(published, pinned, "06 §2 publishes exactly the pinned networks");
}

#[test]
fn every_pinned_network_equals_the_python_reference_vectors() {
    let lines = std::fs::read_to_string(repo().join("spec/vectors/prim/nets.jsonl")).unwrap();
    for (net, id) in [
        ("goosecoin-3-test", "net/goosecoin-3-test"),
        ("goosecoin-3-rehearsal", "net/rehearsal"),
        ("goosecoin-main", "net/goosecoin-main"),
    ] {
        let line = lines
            .lines()
            .find(|l| l.contains(&format!("\"id\":\"{id}\"")))
            .unwrap_or_else(|| panic!("{id} in nets.jsonl"));
        let p = pin(net);
        assert_eq!(json_hex(line, "params_hash"), p.params_hash, "{net}");
        assert_eq!(json_hex(line, "first_state_root"), p.first_state_root, "{net}");
        assert_eq!(json_hex(line, "chain_id"), p.chain_id, "{net}");
    }
}

#[test]
fn goosecoin_3_xmrig_equals_the_python_reference_vectors() {
    // spec/vectors-xmrig holds the format-2 network; spec/vectors does not change (issue 159)
    let lines = std::fs::read_to_string(repo().join("spec/vectors-xmrig/prim/nets.jsonl")).unwrap();
    let line = lines
        .lines()
        .find(|l| l.contains("\"id\":\"net/xmrig\""))
        .expect("net/xmrig in vectors-xmrig nets.jsonl");
    let p = pin("goosecoin-3-xmrig");
    assert_eq!(json_hex(line, "params_hash"), p.params_hash);
    assert_eq!(json_hex(line, "first_state_root"), p.first_state_root);
    assert_eq!(json_hex(line, "chain_id"), p.chain_id);
}

#[test]
fn the_built_in_values_rebuild_the_pinned_constants() {
    for (net, row) in PINNED {
        let Pinned::Yes(pin) = row else { continue };
        let p = Params::new(Values::network(net).unwrap()).unwrap();
        assert_eq!(to_hex(&p.params_hash), pin.params_hash, "{net}");
        assert_eq!(to_hex(&p.genesis_state_root()), pin.first_state_root, "{net}");
        assert_eq!(to_hex(&p.chain_id()), pin.chain_id, "{net}");
        check_built_in(&p, Deliberate::default()).unwrap();
    }
}

#[test]
fn goosecoin_3_is_refused_until_pinned_and_then_matches_its_pin() {
    // When g sets the first time, 06 §2 publishes the constants and PINNED gets them: from then on the
    // built-in goosecoin-3 values must rebuild exactly those constants. Until then nothing may start it.
    assert!(NETWORKS.contains(&"goosecoin-3"));
    if let Some(Pinned::Yes(_)) = pin_of("goosecoin-3") {
        let p = Params::new(Values::network("goosecoin-3").unwrap()).unwrap();
        check_built_in(&p, Deliberate::default()).unwrap();
        return;
    }
    assert_eq!(pin_of("goosecoin-3"), Some(Pinned::NotYet));
    // even with launch-shaped values (fresh keys, not the public test keys)
    let mut v = Values::network("goosecoin-3-test").unwrap();
    v.net_id = "goosecoin-3".into();
    v.pow_algo = 1;
    v.admin_pk = vec![7u8; 1312];
    v.dev_addr = vec![9u8; 32];
    v.oracle_keys = vec![vec![1u8; 1312], vec![2u8; 1312], vec![3u8; 1312]];
    let p = Params::new(v).unwrap();
    let e = check_built_in(&p, Deliberate::default()).unwrap_err();
    assert!(e.0.contains("no CHAIN_ID built in yet"), "{e}");
}

#[test]
fn a_network_that_is_not_built_in_is_not_checked_here() {
    let mut v = Values::network("goosecoin-3-test").unwrap();
    v.net_id = "some-other-net".into();
    let p = Params::new(v).unwrap();
    assert!(pin_of("some-other-net").is_none());
    assert!(check_built_in(&p, Deliberate::default())
        .unwrap_err()
        .0
        .contains("not a built-in network"));
}

#[test]
fn one_changed_parameter_fails_the_check() {
    let changed = [
        ("EMISSION_K", 4_549_685),
        ("BLOCK_TIME", 31),
        ("DAY_BLOCKS", 121),
        ("MIN_FEE", 1_000_001),
        ("MAX_TXS", 81),
        ("SNAP_AGE_BLOCKS", 241),
        ("SPREAD_DAYS", 23),
    ];
    for net in ["goosecoin-3-test", "goosecoin-3-rehearsal"] {
        for (name, x) in changed {
            let mut v = Values::network(net).unwrap();
            assert!(v.set(name, x));
            let p = Params::new(v).unwrap();
            let e = check_built_in(&p, Deliberate::default()).unwrap_err();
            assert!(e.0.contains("PARAMS_HASH"), "{net} {name}: {e}");
        }
        // values outside PARAMS_HASH: the first time and the oracle set
        let mut v = Values::network(net).unwrap();
        v.genesis_time += 1;
        let e = check_built_in(&Params::new(v).unwrap(), Deliberate::default()).unwrap_err();
        assert!(e.0.contains("CHAIN_ID"), "{net}: {e}");
        let mut v = Values::network(net).unwrap();
        v.oracle_keys = vec![vec![1u8; 1312], vec![2u8; 1312], vec![3u8; 1312]];
        let e = check_built_in(&Params::new(v).unwrap(), Deliberate::default()).unwrap_err();
        assert!(e.0.contains("first state root"), "{net}: {e}");
    }
}

#[test]
fn a_change_made_on_purpose_is_allowed_only_where_it_reaches() {
    let net = "goosecoin-3-test";
    // its own first time (the Railway test network's start): CHAIN_ID differs, the rest is checked
    let mut v = Values::network(net).unwrap();
    v.genesis_time = 1_790_000_000;
    let p = Params::new(v).unwrap();
    assert_ne!(to_hex(&p.chain_id()), pin(net).chain_id);
    let time = Deliberate {
        genesis_time: true,
        ..Default::default()
    };
    check_built_in(&p, time).unwrap();
    // ... but a changed hashed value next to it is still refused
    let mut v = Values::network(net).unwrap();
    v.genesis_time = 1_790_000_000;
    v.min_fee += 1;
    let e = check_built_in(&Params::new(v).unwrap(), time).unwrap_err();
    assert!(e.0.contains("PARAMS_HASH"), "{e}");
    // ... and so is a changed oracle set
    let mut v = Values::network(net).unwrap();
    v.genesis_time = 1_790_000_000;
    v.oracle_keys = vec![vec![1u8; 1312], vec![2u8; 1312], vec![3u8; 1312]];
    let e = check_built_in(&Params::new(v).unwrap(), time).unwrap_err();
    assert!(e.0.contains("first state root"), "{e}");
    // a test parameter: PARAMS_HASH and CHAIN_ID differ, the root is still checked
    let mut v = Values::network(net).unwrap();
    v.set("DAY_BLOCKS", 10);
    let p = Params::new(v).unwrap();
    let test = Deliberate {
        params: true,
        ..Default::default()
    };
    check_built_in(&p, test).unwrap();
    assert!(check_built_in(&p, Deliberate::default()).is_err());
}

/// The constants `p` rebuilds, as a pin (for values that are not the built-in ones).
fn own_pin(p: &Params) -> Pin {
    let leak = |s: String| -> &'static str { Box::leak(s.into_boxed_str()) };
    Pin {
        params_hash: leak(to_hex(&p.params_hash)),
        first_state_root: leak(to_hex(&p.genesis_state_root())),
        chain_id: leak(to_hex(&p.chain_id())),
    }
}

/// Every combination of the three flags but none.
fn every_change() -> Vec<Deliberate> {
    let mut out = Vec::new();
    for bits in 1..8u8 {
        out.push(Deliberate {
            params: bits & 1 != 0,
            genesis_time: bits & 2 != 0,
            first_state: bits & 4 != 0,
        });
    }
    out
}

#[test]
fn changed_built_in_values_are_refused_whatever_was_changed_on_purpose() {
    // the program's own defaults changed (as by an edit of Values::network), the pin left as it is
    let net = "goosecoin-3-test";
    let pin = pin(net);
    let mut built_in = Values::network(net).unwrap();
    built_in.min_fee += 1;
    let p = Params::new(built_in.clone()).unwrap();
    let e = check_against(&p, Deliberate::default(), &built_in, &pin).unwrap_err();
    assert!(
        e.0.contains("the built-in values") && e.0.contains("PARAMS_HASH"),
        "{e}"
    );
    // a first time of its own on top changes nothing about that
    let mut v = built_in.clone();
    v.genesis_time = 1_790_000_000;
    let p = Params::new(v).unwrap();
    let time = Deliberate {
        genesis_time: true,
        ..Default::default()
    };
    let e = check_against(&p, time, &built_in, &pin).unwrap_err();
    assert!(
        e.0.contains("the built-in values") && e.0.contains("PARAMS_HASH"),
        "{e}"
    );
    for d in every_change() {
        assert!(check_against(&p, d, &built_in, &pin).is_err(), "{d:?}");
    }
    // a changed value outside PARAMS_HASH: the oracle keys (root) and the first time (CHAIN_ID)
    let mut built_in = Values::network(net).unwrap();
    built_in.oracle_keys = vec![vec![1u8; 1312], vec![2u8; 1312], vec![3u8; 1312]];
    let p = Params::new(built_in.clone()).unwrap();
    let e = check_against(&p, time, &built_in, &pin).unwrap_err();
    assert!(e.0.contains("first state root"), "{e}");
    let mut built_in = Values::network(net).unwrap();
    built_in.genesis_time += 1;
    let p = Params::new(built_in.clone()).unwrap();
    let e = check_against(&p, time, &built_in, &pin).unwrap_err();
    assert!(e.0.contains("the built-in values") && e.0.contains("CHAIN_ID"), "{e}");
    // and the same values with their own pin pass, so it is the pin that refuses them
    check_against(&p, Deliberate::default(), &built_in, &own_pin(&p)).unwrap();
}

#[test]
fn only_the_first_time_given_may_differ_with_a_first_time() {
    let net = "goosecoin-3-test";
    let time = Deliberate {
        genesis_time: true,
        ..Default::default()
    };
    // GENESIS_HEIGHT is in no constant but CHAIN_ID: with a first time given it is still compared
    let mut v = Values::network(net).unwrap();
    v.genesis_time = 1_790_000_000;
    v.genesis_height = 5;
    v.version_schedule = vec![(5, 1)];
    let p = Params::new(v).unwrap();
    let e = check_built_in(&p, time).unwrap_err();
    assert!(e.0.contains("GENESIS_HEIGHT"), "{e}");
    // ... and with a test parameter given
    let test = Deliberate {
        params: true,
        ..Default::default()
    };
    assert!(check_built_in(&p, test).unwrap_err().0.contains("GENESIS_HEIGHT"));
    // a first time that was not given is compared too, with a test parameter given
    let mut v = Values::network(net).unwrap();
    v.set("DAY_BLOCKS", 10);
    v.genesis_time += 1;
    let e = check_built_in(&Params::new(v).unwrap(), test).unwrap_err();
    assert!(e.0.contains("GENESIS_TIME"), "{e}");
    // with a first time given, CHAIN_ID is the id of the built-in values carrying that time
    for t in [1_790_000_000u64, 1_800_000_000, 1_900_000_000] {
        let mut v = Values::network(net).unwrap();
        v.genesis_time = t;
        check_built_in(&Params::new(v).unwrap(), time).unwrap();
    }
}

#[test]
fn goosecoin_3_takes_no_change_made_on_purpose() {
    // launch-shaped values (fresh keys, not the public test keys)
    let mut v = Values::network("goosecoin-3-test").unwrap();
    v.net_id = "goosecoin-3".into();
    v.pow_algo = 1;
    v.admin_pk = vec![7u8; 1312];
    v.dev_addr = vec![9u8; 32];
    v.oracle_keys = vec![vec![1u8; 1312], vec![2u8; 1312], vec![3u8; 1312]];
    let p = Params::new(v.clone()).unwrap();
    for d in every_change() {
        let e = check_built_in(&p, d).unwrap_err();
        assert!(e.0.contains("changed on purpose is refused"), "{d:?}: {e}");
    }
    // the same once it is pinned: its own constants pass with nothing changed, never with a change
    let launch_pin = own_pin(&p);
    check_against(&p, Deliberate::default(), &v, &launch_pin).unwrap();
    for d in every_change() {
        let e = check_against(&p, d, &v, &launch_pin).unwrap_err();
        assert!(e.0.contains("changed on purpose is refused"), "{d:?}: {e}");
    }
}

/// A rule change is announced at least 7 days ahead (CLAUDE.md): 20,160 blocks of 30 seconds.
const NOTICE_BLOCKS: u64 = 20_160;

/// (network, version, height of the chain when the release that adds the version came out), one row for every pair of
/// a VERSION_SCHEDULE after its first. No program knows that height: it is written here by hand, for the review of
/// that release to check. Empty, because no network has a later version yet.
const RELEASED_AT: [(&str, u64, u64); 0] = [];

fn enough_notice(net: &str, schedule: &[(u64, u64)], released_at: &[(&str, u64, u64)]) -> Result<(), String> {
    for &(height, version) in &schedule[1..] {
        let Some(row) = released_at.iter().find(|r| r.0 == net && r.1 == version) else {
            return Err(format!("{net}: version {version} has no row in RELEASED_AT"));
        };
        if height < row.2 + NOTICE_BLOCKS {
            return Err(format!("{net}: version {version} starts less than 7 days after its release"));
        }
    }
    Ok(())
}

#[test]
fn every_later_version_starts_at_least_seven_days_after_the_release_that_adds_it() {
    // VERSION_SCHEDULE is in no hash and no pin (06 §3), so nothing else would notice
    for net in NETWORKS {
        let schedule = Values::network(net).unwrap().version_schedule;
        enough_notice(net, &schedule, &RELEASED_AT).unwrap();
    }
    // the check itself: 7 days to the block, one block less, and a version nobody wrote down
    let released_at = [("a", 2, 50_000), ("a", 3, 60_000)];
    enough_notice("a", &[(0, 1), (70_160, 2), (80_160, 3)], &released_at).unwrap();
    let refused = |net: &str, schedule: &[(u64, u64)]| enough_notice(net, schedule, &released_at).unwrap_err();
    assert!(refused("a", &[(0, 1), (70_159, 2)]).contains("7 days"));
    assert!(refused("a", &[(0, 1), (70_160, 2), (80_159, 3)]).contains("7 days"));
    assert!(refused("a", &[(0, 1), (90_000, 4)]).contains("no row"));
    assert!(refused("b", &[(0, 1), (70_160, 2)]).contains("no row"));
}
