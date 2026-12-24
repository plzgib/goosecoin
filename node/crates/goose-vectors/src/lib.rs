//! Helpers shared by the runners: reading the vector files and making the networks they name.

use goose_rules::bigint::U512;
use goose_rules::codec::to_hex;
use goose_rules::params::{Params, Values, HASHED_U64, MAIN_NET};
use goose_rules::statefile;
use serde_json::Value;

pub type Res = Result<Value, String>;

pub fn hx(b: &[u8]) -> Value {
    Value::String(to_hex(b))
}
pub fn n<T: ToString>(x: T) -> Value {
    Value::String(x.to_string())
}
pub fn s<'a>(v: &'a Value, k: &str) -> Result<&'a str, String> {
    v.get(k).and_then(|x| x.as_str()).ok_or_else(|| format!("missing {k}"))
}
pub fn bytes(v: &Value, k: &str) -> Result<Vec<u8>, String> {
    unhex(s(v, k)?)
}
pub fn unhex(t: &str) -> Result<Vec<u8>, String> {
    if !t.len().is_multiple_of(2) || !t.bytes().all(|c| c.is_ascii_hexdigit()) {
        return Err(format!("not hex: {}", &t[..t.len().min(40)]));
    }
    Ok((0..t.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&t[i..i + 2], 16).unwrap())
        .collect())
}
pub fn b32(v: &Value, k: &str) -> Result<[u8; 32], String> {
    bytes(v, k)?.try_into().map_err(|_| format!("{k} is not 32 bytes"))
}
pub fn num(v: &Value, k: &str) -> Result<u64, String> {
    s(v, k)?.parse::<u64>().map_err(|e| format!("{k}: {e}"))
}
pub fn num_s(t: &str) -> Result<u64, String> {
    t.parse::<u64>().map_err(|e| format!("{t}: {e}"))
}
/// A hex number of any length (as Python's int(x, 16)), as long as it fits 512 bits.
pub fn big_hex(t: &str) -> Result<U512, String> {
    let t = t.trim_start_matches('0');
    if t.len() > 128 || !t.bytes().all(|c| c.is_ascii_hexdigit()) {
        return Err("hex number too large or not hex".into());
    }
    let mut v = U512::ZERO;
    for c in t.chars() {
        v = v.mul_u64(16).add(&U512::from_u64(c.to_digit(16).unwrap() as u64));
    }
    Ok(v)
}
pub fn target_hex(t: &[u8; 32]) -> Value {
    hx(t)
}
pub fn list<'a>(v: &'a Value, k: &str) -> Result<&'a Vec<Value>, String> {
    v.get(k)
        .and_then(|x| x.as_array())
        .ok_or_else(|| format!("missing list {k}"))
}
pub fn pairs(v: &Value, k: &str) -> Result<Vec<(u64, u64)>, String> {
    list(v, k)?
        .iter()
        .map(|p| {
            let a = p.as_array().ok_or("pair")?;
            Ok((
                num_s(a[0].as_str().ok_or("pair")?)?,
                num_s(a[1].as_str().ok_or("pair")?)?,
            ))
        })
        .collect()
}

// ---------------------------------------------------------------- networks

/// (k, keys) read from the start of a state file, without any other check.
pub fn oracles_of_state_file(d: &[u8]) -> Result<(u64, Vec<Vec<u8>>), String> {
    let mut pos = 12;
    pos += 1 + *d.get(pos).ok_or("short")? as usize;
    pos += 24;
    let k = *d.get(pos).ok_or("short")? as u64;
    let cnt = *d.get(pos + 1).ok_or("short")? as usize;
    pos += 2;
    let mut keys = Vec::new();
    for i in 0..cnt {
        keys.push(d.get(pos + 1312 * i..pos + 1312 * (i + 1)).ok_or("short")?.to_vec());
    }
    Ok((k, keys))
}

pub fn params_from_net(o: &Value) -> Result<Params, String> {
    let q = o.get("params").ok_or("params")?;
    let fs = bytes(o, "first_state")?;
    let (mut k, mut keys) = oracles_of_state_file(&fs)?;
    if let Some(l) = o.get("launch_oracles") {
        k = num(l, "k")?;
        keys = list(l, "keys")?
            .iter()
            .map(|x| unhex(x.as_str().unwrap_or("x")))
            .collect::<Result<_, _>>()?;
    }
    let mut v = Values::network("goosecoin-3-test").map_err(|e| e.0)?;
    for name in HASHED_U64.iter().chain(["POW_ALGO"].iter()) {
        v.set(name, num(q, name)?);
    }
    // 01 §5: a net without HEADER_FORMAT has format 1 (spec/vectors-xmrig/README.md)
    v.header_format = match q.get("HEADER_FORMAT") {
        None => 1,
        Some(_) => num(q, "HEADER_FORMAT")?,
    };
    // 06 §1: a net without DEV_SHARE has the dev share (1), like every goosecoin-3 network
    v.dev_share = match q.get("DEV_SHARE") {
        None => 1,
        Some(_) => num(q, "DEV_SHARE")?,
    };
    // 06 §1: a net without LAUNCH_SEED has none (all zero), like every goosecoin-3 network
    v.launch_seed = match q.get("LAUNCH_SEED") {
        None => vec![0; 32],
        Some(_) => bytes(q, "LAUNCH_SEED")?,
    };
    // 04 §2, 06 §1 (issue 29): a net without ASERT_HALF_LIFE has the average rule (0), like every goosecoin-3 network
    v.asert_half_life = match q.get("ASERT_HALF_LIFE") {
        None => 0,
        Some(_) => num(q, "ASERT_HALF_LIFE")?,
    };
    v.net_id = s(o, "net_id")?.to_string();
    v.start_target = big_hex(s(q, "START_TARGET")?)?;
    v.pow_limit = big_hex(s(q, "POW_LIMIT")?)?;
    v.admin_pk = bytes(q, "ADMIN_PK")?;
    v.dev_addr = bytes(q, "DEV_ADDR")?;
    v.genesis_height = num(o, "genesis_height")?;
    v.genesis_time = num(o, "genesis_time")?;
    v.version_schedule = pairs(o, "version_schedule")?;
    v.oracle_k = k;
    v.oracle_keys = keys;
    // 08a §2: a net without SCI_PROJECTS has one project, (1, SCI_TEAM)
    v.sci_projects = match q.get("SCI_PROJECTS") {
        None => vec![(1, v.sci_team)],
        Some(rows) => rows
            .as_array()
            .ok_or("SCI_PROJECTS")?
            .iter()
            .map(|r| Ok((num(r, "id")?, num(r, "team")?)))
            .collect::<Result<_, String>>()?,
    };
    let p = Params::new(v).map_err(|e| e.0)?;
    // 05 §5: goosecoin-main takes no first state, not even the empty one it starts from; any other goes on and is refused
    if p.net_id == MAIN_NET && fs == statefile::write_state(&p, &p.first_state(), p.genesis_height)? {
        return Ok(p);
    }
    let (state, h) = statefile::read_state(&p, &fs, None).map_err(|e| e.to_string())?;
    let p = p.with_first_state(state.clone()).map_err(|e| e.0)?;
    statefile::check_first_state(&p, &state).map_err(|e| e.to_string())?;
    if h != p.genesis_height {
        return Err("the height of the first state is not GENESIS_HEIGHT".into());
    }
    Ok(p)
}
