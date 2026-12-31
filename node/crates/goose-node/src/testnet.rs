//! The values of a test network (06 §1): `goosecoin-3-test` with its parameters changed for a test
//! (`--test-param NAME=N`, `--genesis-time`). The node and the wallet take the same flags, so that a
//! wallet signs for the chain a test node runs. [`start_params`] is where goosenode gets the parameters
//! it starts with, checked against the constants built into the program (06 §2).

use goose_rules::bigint::U512;
use goose_rules::params::{Params, Values};
use goose_rules::pinned::{check_against, pin_for, Deliberate, Pin};
use goose_rules::statefile;

pub const TEST_NET: &str = "goosecoin-3-test";

pub const TEST_PARAMS: [&str; 15] = [
    "BLOCK_TIME",
    "RETARGET_WINDOW",
    "ASERT_HALF_LIFE",
    "DAY_BLOCKS",
    "WINDOW_DAYS",
    "HOLD_BLOCKS",
    "VAULT_DRIP_BLOCKS",
    "EMISSION_K",
    "MAX_SPLIT",
    "MAX_NEW_MEMBERS",
    "START_TARGET",
    "POW_LIMIT",
    "SNAP_AGE_BLOCKS",
    "ORACLE_DELAY_BLOCKS",
    "REBIND_BLOCKS",
];

pub fn decimal_u512(s: &str) -> Option<U512> {
    if s.is_empty() || !s.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let mut x = U512::ZERO;
    for c in s.bytes() {
        if x.bits() > 500 {
            return None;
        }
        x = x.mul_u64(10).add(&U512::from_u64((c - b'0') as u64));
    }
    Some(x)
}

/// The values of `net` with the test changes made. Changes are for goosecoin-3-test only.
pub fn test_values(net: &str, test_params: &[String], genesis_time: Option<i128>) -> Result<Values, String> {
    with_test_changes(
        Values::network(net).map_err(|e| e.to_string())?,
        test_params,
        genesis_time,
    )
}

/// `v` with the test changes made. Test parameters are for goosecoin-3-test only; a first time for
/// goosecoin-3-test and goosecoin-main-rehearsal.
fn with_test_changes(mut v: Values, test_params: &[String], genesis_time: Option<i128>) -> Result<Values, String> {
    let net = v.net_id.clone();
    for t in test_params {
        if net != TEST_NET {
            return Err("--test-param is for goosecoin-3-test only".into());
        }
        let bad = || {
            format!(
                "--test-param wants NAME=N with NAME one of {}, not {t:?}",
                TEST_PARAMS.join(", ")
            )
        };
        let (k, n) = t.split_once('=').ok_or_else(bad)?;
        if !TEST_PARAMS.contains(&k) || n.is_empty() || !n.bytes().all(|c| c.is_ascii_digit()) {
            return Err(bad());
        }
        match k {
            "START_TARGET" | "POW_LIMIT" => {
                let x = decimal_u512(n).ok_or_else(bad)?;
                if k == "START_TARGET" {
                    v.start_target = x;
                } else {
                    v.pow_limit = x;
                }
            }
            _ => {
                let x: u64 = n.parse().map_err(|_| format!("--test-param: {k} is too large"))?;
                v.set(k, x);
            }
        }
    }
    if let Some(g) = genesis_time {
        // 06 §1: goosecoin-main-rehearsal also takes a first time of its own, so that the exact build of
        // a release can rehearse the main chain's values at any time
        if net != TEST_NET && net != goose_rules::params::MAIN_REHEARSAL_NET {
            return Err("--genesis-time is for goosecoin-3-test and goosecoin-main-rehearsal only".into());
        }
        if !(0 < g && g < (1i128 << 63)) {
            return Err("--genesis-time wants seconds since 1970".into());
        }
        v.genesis_time = g as u64;
    }
    Ok(v)
}

/// The height in a state file's head (05 §6), or None if the head is too short to hold it.
fn file_height(d: &[u8]) -> Option<u64> {
    if d.len() < 13 {
        return None;
    }
    let n = d[12] as usize;
    if d.len() < 13 + n + 8 {
        return None;
    }
    Some(u64::from_le_bytes(d[13 + n..21 + n].try_into().unwrap()))
}

/// The parameters goosenode starts the built-in network `net` with: its built-in values with the test
/// changes and the first state (`--first-state`, the file's bytes) made, and checked against the
/// constants this program has built in for `net` (06 §2). Refused if they differ.
pub fn start_params(
    net: &str,
    test_params: &[String],
    genesis_time: Option<i128>,
    first_state: Option<&[u8]>,
) -> Result<Params, String> {
    let built_in = Values::network(net).map_err(|e| e.to_string())?;
    let pin = pin_for(net).map_err(|e| format!("refused at start: {e}"))?;
    start_params_with(&built_in, &pin, test_params, genesis_time, first_state)
}

/// [`start_params`] with the built-in values and their pinned constants given (a test gives changed ones).
pub fn start_params_with(
    built_in: &Values,
    pin: &Pin,
    test_params: &[String],
    genesis_time: Option<i128>,
    first_state: Option<&[u8]>,
) -> Result<Params, String> {
    let v = with_test_changes(built_in.clone(), test_params, genesis_time)?;
    let mut params = Params::new(v.clone()).map_err(|e| format!("--test-param: {e}"))?;
    if let Some(data) = first_state {
        // the first block commits to the root of the first state (06 §2): a test network's first block
        // sits at the height of the file's state (06 §1 GENESIS_HEIGHT)
        let refused = |e: String| format!("--first-state is refused: {e}");
        if let Some(h) = file_height(data) {
            let mut v2 = v.clone();
            v2.genesis_height = h;
            params = Params::new(v2).map_err(|e| refused(e.to_string()))?;
        }
        let (state, h) = statefile::read_state(&params, data, None).map_err(|e| refused(e.to_string()))?;
        let mut v2 = v.clone();
        v2.genesis_height = h;
        params = Params::new(v2)
            .and_then(|p| p.with_first_state(state))
            .map_err(|e| refused(e.to_string()))?;
    }
    // 06 §2: a value changed on purpose (a test parameter, a first time, a first state) is compared
    // only where it cannot reach; the built-in values themselves are always compared in full.
    let deliberate = Deliberate {
        params: !test_params.is_empty(),
        genesis_time: genesis_time.is_some(),
        first_state: first_state.is_some(),
    };
    check_against(&params, deliberate, built_in, pin).map_err(|e| format!("refused at start: {e}"))?;
    Ok(params)
}
