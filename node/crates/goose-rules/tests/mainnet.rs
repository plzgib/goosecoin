//! 06 §1, §2: goosecoin-main, the main chain, and goosecoin-main-rehearsal. The main chain has its own launch
//! keys (crate::launch_main, written from spec/launch-keys-mainnet.json), goosecoin-3's values except
//! DAY_BLOCKS 2,880, WINDOW_DAYS 7, MIN_ACCOUNTS 3 and no dev share (DEV_SHARE 0), and a GENESIS_TIME that is set at launch. It refuses the
//! public test keys and goosecoin-3's launch keys in every role, starts from the empty first state at height 0
//! and takes no change made on purpose. Its rehearsal network has the same values with the public test keys and
//! takes only a first time of its own.

use std::path::PathBuf;

use goose_rules::codec::{from_hex, to_hex};
use goose_rules::hash::address_of;
use goose_rules::launch_main;
use goose_rules::params::{
    has_main_values, launch_admin_pk, launch_dev_addr, launch_oracle_keys, main_admin_pk, main_dev_addr,
    main_oracle_keys, public_dev_address, public_oracle_pks, public_test_keys_and_addresses, public_test_pk, Params,
    Values, HASHED_U64, MAIN_DAY_BLOCKS, MAIN_DEV_SHARE, MAIN_MIN_ACCOUNTS, MAIN_NET, MAIN_REHEARSAL_DAY_BLOCKS,
    MAIN_REHEARSAL_GENESIS_TIME, MAIN_REHEARSAL_HOLD_BLOCKS, MAIN_REHEARSAL_NET, MAIN_REHEARSAL_VAULT_DRIP_BLOCKS,
    MAIN_WINDOW_DAYS,
};
use goose_rules::pinned::{check_against, check_built_in, pin_of, Deliberate, Pin, Pinned, MAIN_GENESIS_TIME, MAIN_LAUNCH_SEED};

/// A first time for tests of goosecoin-main's values: 2026-12-13 16:00:00 UTC, a sample
/// time only (the real first time is the maintainer's choice, set with the launch pin).
const T: u64 = 1_797_177_600;

/// A LAUNCH_SEED for tests, in the form of a Bitcoin block hash (issue 28); the real one is set with the launch pin.
const S: &str = "000000000000000000010538edbfd2d5b809a33dd83f284aeea41c6d0d96968a";

/// The constants of goosecoin-main at `T`, written by the Python reference (`node/tools/pin_launch.py --net
/// goosecoin-main --genesis-time 1797177600`). The Rust rules must rebuild the same from the same values.
const MAIN_AT_T: (&str, &str, &str) = (
    "573df7d9544cffc5f708a12e5d985c07c9c9e5ab3973ccbe77760f4f330bb7a9",
    "0a9cee557b125556a80f16bcc849a3454866e6068fe1006a7ed8c6736255d583",
    "c1c62d9821ae34912391fa6ef7855935d78b1555a44fad06d3e5b10601d0a7a1",
);

fn repo() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../..")
}

/// goosecoin-main's built-in values with a first time and a launch seed (its own are 0 until the launch pin).
fn main_values() -> Values {
    let mut v = Values::network(MAIN_NET).unwrap();
    if v.genesis_time == 0 {
        v.genesis_time = T;
    }
    if v.launch_seed.iter().all(|&b| b == 0) {
        v.launch_seed = from_hex(S).unwrap();
    }
    v
}

fn refused(v: Values, want: &str) {
    match Params::new(v) {
        Ok(_) => panic!("accepted, wanted a refusal with {want:?}"),
        Err(e) => assert!(e.0.contains(want), "{e}"),
    }
}

#[test]
fn goosecoin_main_has_its_launch_keys_and_fixed_values_built_in() {
    let v = Values::network(MAIN_NET).unwrap();
    assert_eq!(v.admin_pk, main_admin_pk());
    assert_eq!(v.dev_addr, main_dev_addr().to_vec());
    assert_eq!(v.oracle_keys, main_oracle_keys());
    assert_eq!(v.admin_pk.len(), 1312);
    assert!(v.oracle_keys.iter().all(|k| k.len() == 1312));
    assert!(v.oracle_keys.windows(2).all(|w| w[0] < w[1]), "ascending, no repeat");
    assert_eq!(launch_main::ORACLE_KEYS_HEX.len(), 3);
    // the dev wallet as people write it is the same address
    assert_eq!(
        goose_rules::codec::from_hex(launch_main::DEV_ADDR_HEX).unwrap(),
        main_dev_addr().to_vec()
    );
    assert!(launch_main::DEV_ADDRESS.starts_with("goose1"));
    assert_eq!(
        (v.day_blocks, v.window_days, v.min_accounts),
        (MAIN_DAY_BLOCKS, MAIN_WINDOW_DAYS, MAIN_MIN_ACCOUNTS)
    );
    assert_eq!((v.day_blocks, v.window_days, v.min_accounts), (2_880, 7, 3));
    // no dev share (g, 2026-12-08): the dev wallet's address is kept in the values but is never paid
    assert_eq!((v.dev_share, MAIN_DEV_SHARE), (0, 0));
    assert!(!Params::new(main_values()).unwrap().dev_share);
    assert!(Params::new(Values::network("goosecoin-3-test").unwrap()).unwrap().dev_share);
    assert_eq!((v.genesis_height, v.header_format, v.pow_algo, v.oracle_k), (0, 1, 1, 2));
    assert_eq!(v.sci_projects, vec![(1, 79)]);
    assert_eq!(v.version_schedule, vec![(0, 1)]);
    assert_eq!(v.genesis_time, MAIN_GENESIS_TIME);
    assert!(has_main_values(MAIN_NET) && has_main_values(MAIN_REHEARSAL_NET));
    assert!(!has_main_values("goosecoin-3") && !has_main_values("goosecoin-3-rehearsal"));
}

#[test]
fn goosecoin_main_keeps_every_other_value_of_goosecoin_3() {
    let m = main_values();
    let g = Values::network("goosecoin-3").unwrap();
    for name in HASHED_U64 {
        let want = match name {
            "DAY_BLOCKS" => 2_880,
            "WINDOW_DAYS" => 7,
            "MIN_ACCOUNTS" => 3,
            _ => g.get(name).unwrap(),
        };
        assert_eq!(m.get(name), Some(want), "{name}");
    }
    assert_eq!(m.get("POW_ALGO"), g.get("POW_ALGO"));
    assert_eq!(m.get("HEADER_FORMAT"), g.get("HEADER_FORMAT"));
    assert_eq!((m.get("DEV_SHARE"), g.get("DEV_SHARE")), (Some(0), Some(1)));
    assert_eq!(m.start_target, g.start_target);
    assert_eq!(m.pow_limit, g.pow_limit);
    let p = Params::new(m).unwrap();
    assert_eq!(p.window_blocks(), 20_160);
    assert_eq!(p.cap_milli(), 24_192_000_000);
}

#[test]
fn goosecoin_main_equals_the_python_reference_at_a_given_time() {
    let p = Params::new(Values {
        genesis_time: T,
        launch_seed: from_hex(S).unwrap(),
        ..Values::network(MAIN_NET).unwrap()
    })
    .unwrap();
    assert_eq!(to_hex(&p.params_hash), MAIN_AT_T.0);
    assert_eq!(to_hex(&p.genesis_state_root()), MAIN_AT_T.1);
    assert_eq!(to_hex(&p.chain_id()), MAIN_AT_T.2);
}

#[test]
fn goosecoin_main_is_refused_until_pinned_and_then_matches_its_pin() {
    match pin_of(MAIN_NET) {
        Some(Pinned::Yes(pin)) => {
            assert_ne!(MAIN_GENESIS_TIME, 0, "a pinned goosecoin-main has its first time built in");
            assert_ne!(from_hex(MAIN_LAUNCH_SEED).unwrap(), vec![0; 32], "a pinned goosecoin-main has its launch seed built in");
            let p = Params::new(Values::network(MAIN_NET).unwrap()).unwrap();
            check_built_in(&p, Deliberate::default()).unwrap();
            assert_eq!(to_hex(&p.chain_id()), pin.chain_id);
        }
        other => {
            assert_eq!(other, Some(Pinned::NotYet));
            // the built-in first time is 0 until the pin, and 0 is refused
            assert_eq!(MAIN_GENESIS_TIME, 0);
            refused(Values::network(MAIN_NET).unwrap(), "GENESIS_TIME");
            // and so is the all-zero launch seed (issue 28)
            assert_eq!(from_hex(MAIN_LAUNCH_SEED).unwrap(), vec![0; 32]);
            refused(Values { genesis_time: T, ..Values::network(MAIN_NET).unwrap() }, "LAUNCH_SEED");
            // with a first time the values pass every constraint, but no program starts it unpinned
            let p = Params::new(main_values()).unwrap();
            let e = check_built_in(&p, Deliberate::default()).unwrap_err();
            assert!(e.0.contains("no CHAIN_ID built in yet"), "{e}");
        }
    }
}

#[test]
fn goosecoin_main_refuses_the_public_test_keys_in_every_role() {
    let (pks, addrs) = public_test_keys_and_addresses();
    assert_eq!((pks.len(), addrs.len()), (5, 5));
    for (i, pk) in pks.iter().enumerate() {
        let mut v = main_values();
        v.admin_pk = pk.clone();
        refused(v, "public test key");
        let mut v = main_values();
        v.dev_addr = addrs[i].to_vec();
        refused(v, "public test key");
        for slot in 0..3 {
            let mut v = main_values();
            v.oracle_keys[slot] = pk.clone();
            v.oracle_keys.sort();
            refused(v, "public test key");
        }
    }
    // the whole test set, as on the test networks
    let mut v = main_values();
    v.admin_pk = public_test_pk().to_vec();
    v.dev_addr = public_dev_address().to_vec();
    v.oracle_keys = public_oracle_pks().to_vec();
    refused(v, "public test key");
}

#[test]
fn goosecoin_main_refuses_the_launch_keys_of_goosecoin_3_in_every_role() {
    let admin = launch_admin_pk();
    let oracles = launch_oracle_keys();
    let mut keys = vec![admin.clone()];
    keys.extend(oracles.iter().cloned());
    for k in &keys {
        let mut v = main_values();
        v.admin_pk = k.clone();
        refused(v, "launch key of goosecoin-3");
        for slot in 0..3 {
            let mut v = main_values();
            v.oracle_keys[slot] = k.clone();
            v.oracle_keys.sort();
            refused(v, "launch key of goosecoin-3");
        }
        // the address of any of them as the dev wallet
        let mut v = main_values();
        v.dev_addr = address_of(k).to_vec();
        refused(v, "launch key of goosecoin-3");
    }
    let mut v = main_values();
    v.dev_addr = launch_dev_addr().to_vec();
    refused(v, "launch key of goosecoin-3");
    // and goosecoin-3's whole launch set
    let mut v = main_values();
    v.admin_pk = admin;
    v.dev_addr = launch_dev_addr().to_vec();
    v.oracle_keys = oracles;
    refused(v, "launch key of goosecoin-3");
}

#[test]
fn goosecoin_main_has_fixed_values_the_empty_first_state_and_header_format_1() {
    for (name, x) in [("DAY_BLOCKS", 120), ("WINDOW_DAYS", 48), ("MIN_ACCOUNTS", 25), ("MIN_ACCOUNTS", 1)] {
        let mut v = main_values();
        assert!(v.set(name, x));
        refused(v, "DAY_BLOCKS 2,880, WINDOW_DAYS 7, MIN_ACCOUNTS 3 and DEV_SHARE 0");
    }
    // the dev share is refused on the main networks, and its absence on the goosecoin-3 networks
    for net in [MAIN_NET, MAIN_REHEARSAL_NET] {
        let mut v = Values::network(net).unwrap();
        v.genesis_time = T;
        assert!(v.set("DEV_SHARE", 1));
        refused(v, "DEV_SHARE 0");
    }
    for net in ["goosecoin-3", "goosecoin-3-rehearsal", "goosecoin-3-xmrig"] {
        let mut v = Values::network(net).unwrap();
        v.genesis_time = T;
        v.dev_share = 0;
        refused(v, "DEV_SHARE 1");
    }
    let mut v = Values::network("goosecoin-3-test").unwrap();
    v.dev_share = 2;
    refused(v, "DEV_SHARE must be 0 or 1");
    let mut v = main_values();
    v.genesis_height = 5;
    v.version_schedule = vec![(5, 1)];
    refused(v, "empty first state at height 0");
    let mut v = main_values();
    v.header_format = 2;
    refused(v, "HEADER_FORMAT 1");
    // a first state given is refused like a height
    let p = Params::new(main_values()).unwrap();
    let s = p.first_state();
    let e = p.with_first_state(s).err().expect("a state file is refused on goosecoin-main");
    assert!(e.0.contains("empty first state"), "{e}");
}

#[test]
fn goosecoin_main_takes_no_change_made_on_purpose_even_once_pinned() {
    let v = main_values();
    let p = Params::new(v.clone()).unwrap();
    let own = Pin {
        params_hash: Box::leak(to_hex(&p.params_hash).into_boxed_str()),
        first_state_root: Box::leak(to_hex(&p.genesis_state_root()).into_boxed_str()),
        chain_id: Box::leak(to_hex(&p.chain_id()).into_boxed_str()),
    };
    check_against(&p, Deliberate::default(), &v, &own).unwrap();
    for bits in 1..8u8 {
        let d = Deliberate {
            params: bits & 1 != 0,
            genesis_time: bits & 2 != 0,
            first_state: bits & 4 != 0,
        };
        let e = check_against(&p, d, &v, &own).unwrap_err();
        assert!(e.0.contains("changed on purpose is refused"), "{d:?}: {e}");
        let e = check_built_in(&p, d).unwrap_err();
        assert!(e.0.contains("changed on purpose is refused"), "{d:?}: {e}");
    }
}

#[test]
fn only_the_rehearsal_has_the_short_payout_day_and_goosecoin_main_is_unchanged() {
    // g, 2026-12-08: a short rehearsal (2-hour payout day, 1-hour hold, 2 hours of drip); goosecoin-main keeps its
    // one-day payout day and vault, and its PARAMS_HASH, first root and CHAIN_ID at T are the same as before
    assert_eq!(
        (MAIN_REHEARSAL_DAY_BLOCKS, MAIN_REHEARSAL_HOLD_BLOCKS, MAIN_REHEARSAL_VAULT_DRIP_BLOCKS),
        (240, 120, 240)
    );
    let r = Values::network(MAIN_REHEARSAL_NET).unwrap();
    let m = main_values();
    assert_eq!((r.day_blocks, r.hold_blocks, r.vault_drip_blocks), (240, 120, 240));
    assert_eq!((m.day_blocks, m.hold_blocks, m.vault_drip_blocks), (2_880, 1_440, 2_880));
    assert_eq!(MAIN_DAY_BLOCKS, 2_880);
    // compared at the stand-in T and seed (MAIN_AT_T), not at the launch pin
    let pm = Params::new(Values { genesis_time: T, launch_seed: from_hex(S).unwrap(), ..m }).unwrap();
    assert_eq!(
        (to_hex(&pm.params_hash), to_hex(&pm.genesis_state_root()), to_hex(&pm.chain_id())),
        (MAIN_AT_T.0.to_string(), MAIN_AT_T.1.to_string(), MAIN_AT_T.2.to_string())
    );
    assert_ne!(Params::new(r).unwrap().params_hash, pm.params_hash);
    for net in ["goosecoin-3", "goosecoin-3-rehearsal", "goosecoin-3-xmrig"] {
        let g = Values::network(net).unwrap();
        assert_eq!((g.day_blocks, g.hold_blocks, g.vault_drip_blocks), (120, 1_440, 2_880), "{net}");
    }
}

#[test]
fn the_main_chain_shares_no_id_or_signing_context_with_the_test_chain() {
    // the same first time on every network: only the network's own values and keys tell them apart
    let mut ids = Vec::new();
    for net in ["goosecoin-3", "goosecoin-3-rehearsal", MAIN_NET, MAIN_REHEARSAL_NET] {
        let mut v = Values::network(net).unwrap();
        v.genesis_time = T;
        if net == MAIN_NET {
            v.launch_seed = from_hex(S).unwrap();
        }
        let p = Params::new(v).unwrap();
        ids.push((net, p.chain_id(), p.params_hash, p.ctx_tx.clone(), p.ctx_snap.clone()));
    }
    for (i, a) in ids.iter().enumerate() {
        for b in &ids[i + 1..] {
            assert_ne!(a.1, b.1, "CHAIN_ID {} {}", a.0, b.0);
            assert_ne!(a.2, b.2, "PARAMS_HASH {} {}", a.0, b.0);
            assert_ne!(a.3, b.3, "send context {} {}", a.0, b.0);
            assert_ne!(a.4, b.4, "snapshot context {} {}", a.0, b.0);
        }
    }
}

#[test]
fn goosecoin_main_rehearsal_has_the_main_values_with_the_public_test_keys() {
    let v = Values::network(MAIN_REHEARSAL_NET).unwrap();
    let m = main_values();
    for name in HASHED_U64 {
        // g, 2026-12-08: the rehearsal alone has a short payout day and vault
        let want = match name {
            "DAY_BLOCKS" => Some(MAIN_REHEARSAL_DAY_BLOCKS),
            "HOLD_BLOCKS" => Some(MAIN_REHEARSAL_HOLD_BLOCKS),
            "VAULT_DRIP_BLOCKS" => Some(MAIN_REHEARSAL_VAULT_DRIP_BLOCKS),
            _ => m.get(name),
        };
        assert_eq!(v.get(name), want, "{name}");
    }
    assert_eq!((v.start_target, v.pow_limit, v.pow_algo, v.header_format), (m.start_target, m.pow_limit, 1, 1));
    assert_eq!(v.admin_pk, public_test_pk().to_vec());
    assert_eq!(v.dev_addr, public_dev_address().to_vec());
    assert_eq!(v.oracle_keys, public_oracle_pks().to_vec());
    assert_eq!((v.genesis_time, v.genesis_height), (MAIN_REHEARSAL_GENESIS_TIME, 0));
    let p = Params::new(v).unwrap();
    check_built_in(&p, Deliberate::default()).unwrap();
}

#[test]
fn goosecoin_main_rehearsal_equals_06_section_2_and_the_python_reference_vectors() {
    let pin = match pin_of(MAIN_REHEARSAL_NET) {
        Some(Pinned::Yes(p)) => p,
        other => panic!("goosecoin-main-rehearsal is not pinned: {other:?}"),
    };
    let lines = std::fs::read_to_string(repo().join("spec/vectors/prim/nets.jsonl")).unwrap();
    let line = lines
        .lines()
        .find(|l| l.contains("\"id\":\"net/main-rehearsal\""))
        .expect("net/main-rehearsal in nets.jsonl");
    for (key, want) in [
        ("params_hash", pin.params_hash),
        ("first_state_root", pin.first_state_root),
        ("chain_id", pin.chain_id),
    ] {
        let k = format!("\"{key}\":\"");
        let i = line.find(&k).unwrap() + k.len();
        assert_eq!(&line[i..i + 64], want, "{key}");
    }
    let spec = std::fs::read_to_string(repo().join("spec/06-parameters.md")).unwrap();
    for want in [pin.params_hash, pin.first_state_root, pin.chain_id] {
        assert!(spec.contains(want), "06 §2 publishes {want}");
    }
}

#[test]
fn goosecoin_main_rehearsal_takes_a_first_time_and_nothing_else() {
    let time = Deliberate {
        genesis_time: true,
        ..Default::default()
    };
    for t in [1_797_000_000u64, T, 1_900_000_000] {
        let mut v = Values::network(MAIN_REHEARSAL_NET).unwrap();
        v.genesis_time = t;
        check_built_in(&Params::new(v).unwrap(), time).unwrap();
    }
    // a first time not given is still compared
    let mut v = Values::network(MAIN_REHEARSAL_NET).unwrap();
    v.genesis_time = T;
    let e = check_built_in(&Params::new(v).unwrap(), Deliberate::default()).unwrap_err();
    assert!(e.0.contains("CHAIN_ID"), "{e}");
    // a test parameter or a first state is refused, with or without a first time
    let p = Params::new(Values::network(MAIN_REHEARSAL_NET).unwrap()).unwrap();
    for d in [
        Deliberate { params: true, ..Default::default() },
        Deliberate { first_state: true, ..Default::default() },
        Deliberate { params: true, genesis_time: true, first_state: false },
        Deliberate { params: false, genesis_time: true, first_state: true },
    ] {
        let e = check_built_in(&p, d).unwrap_err();
        assert!(e.0.contains("takes only a first time"), "{d:?}: {e}");
    }
    // the main values with another hashed value are refused even with a first time
    let mut v = Values::network(MAIN_REHEARSAL_NET).unwrap();
    v.genesis_time = T;
    v.min_accounts = 1;
    let e = check_built_in(&Params::new(v).unwrap(), time).unwrap_err();
    assert!(e.0.contains("PARAMS_HASH"), "{e}");
}

#[test]
fn the_mainnet_launch_key_file_is_the_one_built_in() {
    // spec/launch-keys-mainnet.json, read here with no JSON library: every hex value of the file is in launch_main
    let text = std::fs::read_to_string(repo().join("spec/launch-keys-mainnet.json")).unwrap();
    let field = |k: &str| -> String {
        let key = format!("\"{k}\": \"");
        let i = text.find(&key).unwrap_or_else(|| panic!("{k}")) + key.len();
        text[i..i + text[i..].find('"').unwrap()].to_string()
    };
    assert_eq!(field("admin_pk"), launch_main::ADMIN_PK_HEX);
    assert_eq!(field("dev_addr_hex"), launch_main::DEV_ADDR_HEX);
    assert_eq!(field("dev_address"), launch_main::DEV_ADDRESS);
    for k in launch_main::ORACLE_KEYS_HEX {
        assert!(text.contains(k));
        assert_eq!(from_hex(k).unwrap().len(), 1312);
    }
    // and none of it is a key of goosecoin-3
    let t3 = std::fs::read_to_string(repo().join("spec/launch-keys.json")).unwrap();
    assert!(!t3.contains(launch_main::ADMIN_PK_HEX) && !t3.contains(launch_main::DEV_ADDR_HEX));
    assert!(launch_main::ORACLE_KEYS_HEX.iter().all(|k| !t3.contains(k)));
}

#[test]
fn without_the_dev_share_the_reward_and_fees_split_with_no_dev_part() {
    use goose_rules::block::{dev_part, fee_parts, miners_part};
    // a reward of 2,200,000 base units: 1% to the dev wallet and a fifth of the rest to the miners on goosecoin-3,
    // no dev part and a fifth of the whole on goosecoin-main
    assert_eq!((dev_part(2_200_000, true), miners_part(2_200_000, true)), (22_000, 435_600));
    assert_eq!((dev_part(2_200_000, false), miners_part(2_200_000, false)), (0, 440_000));
    // rounding: 99 base units leave the dev 0 either way, 199 give it 1 only with the share
    assert_eq!((dev_part(99, true), miners_part(99, true)), (0, 19));
    assert_eq!((dev_part(199, true), miners_part(199, true), miners_part(199, false)), (1, 39, 39));
    // a fee: 40% pool, 30% dev, 30% burned with the share; 70% pool, 30% burned without
    assert_eq!(fee_parts(1_000, true), (400, 300, 300));
    assert_eq!(fee_parts(1_000, false), (700, 0, 300));
    assert_eq!(fee_parts(17, true), (7, 5, 5));
    assert_eq!(fee_parts(17, false), (12, 0, 5));
    for fee in [0u64, 1, 9, 10, 11, 1_000_003] {
        for share in [true, false] {
            let (pool, dev, burn) = fee_parts(fee, share);
            assert_eq!(pool + dev + burn, fee, "{fee} {share}");
        }
    }
}

#[test]
fn the_launch_seed_is_in_the_first_block_and_only_goosecoin_main_has_one() {
    // issue 28: the seed is hashed into PARAMS_HASH, which the first block carries, so CHAIN_ID changes with it
    let a = Params::new(main_values()).unwrap();
    let mut v = main_values();
    v.launch_seed[31] ^= 1;
    let b = Params::new(v).unwrap();
    assert_ne!(a.params_hash, b.params_hash);
    assert_ne!(a.chain_id(), b.chain_id());
    refused(Values { launch_seed: vec![0; 32], ..main_values() }, "goosecoin-main needs LAUNCH_SEED");
    refused(Values { launch_seed: from_hex(S).unwrap()[..31].to_vec(), ..main_values() }, "LAUNCH_SEED must be 32 bytes");
    for net in ["goosecoin-3", "goosecoin-3-rehearsal", "goosecoin-3-xmrig", MAIN_REHEARSAL_NET] {
        let v = Values::network(net).unwrap();
        assert_eq!(v.launch_seed, vec![0; 32], "{net}");
        refused(Values { launch_seed: from_hex(S).unwrap(), ..v }, "no LAUNCH_SEED");
    }
    // all zero is none and is not hashed, so no other network's PARAMS_HASH changed; a test variant may have one
    let t = Values::network("goosecoin-3-test").unwrap();
    let plain = Params::new(t.clone()).unwrap().params_hash;
    let seeded = Params::new(Values { launch_seed: from_hex(S).unwrap(), ..t }).unwrap().params_hash;
    assert_ne!(plain, seeded);
}
