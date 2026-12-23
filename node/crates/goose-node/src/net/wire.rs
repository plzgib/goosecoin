//! Reading what strangers send: hex, decimal strings, counts, query strings and peer addresses
//! (INTERFACE §1, §2; chain3/goosenode/net/wire.py). Everything here gives `Refused` and nothing
//! else for input the caller may have sent: the word of INTERFACE §7 and the HTTP status.

use std::collections::BTreeMap;

use goose_rules::bigint::U512;
use serde_json::{Map, Value};

#[derive(Debug, Clone)]
pub struct Refused {
    pub error: &'static str,
    pub detail: String,
    pub status: u16,
}

impl Refused {
    pub fn new(error: &'static str, detail: impl Into<String>, status: u16) -> Refused {
        Refused { error, detail: detail.into(), status }
    }
}

pub fn bad(detail: impl Into<String>) -> Refused {
    Refused::new("bad_request", detail, 400)
}

fn bad_hex(detail: impl Into<String>) -> Refused {
    Refused::new("bad_hex", detail, 400)
}

pub type W<T> = Result<T, Refused>;

/// Where `n` starts in `h`, for a reader that gets `h` in pieces: an earlier search of its first `seen` bytes
/// found nothing, so only the new ones are looked at (and those before them that could begin `n`).
pub(super) fn find_new(h: &[u8], n: &[u8], seen: usize) -> Option<usize> {
    let from = seen.saturating_sub(n.len() - 1);
    h[from..].windows(n.len()).position(|w| w == n).map(|i| from + i)
}

pub fn parse_object(raw: &[u8], depth: usize) -> W<Map<String, Value>> {
    super::json::parse_object(raw, depth).map_err(bad)
}

/// [`parse_object`] with the lists of `specs` read straight into bytes (no tree of values for them).
pub fn parse_object_lists(raw: &[u8], depth: usize, specs: &[super::json::ListSpec]) -> W<super::json::Parsed> {
    super::json::parse_object_lists(raw, depth, specs).map_err(bad)
}

/// Lowercase hex of even length (01 §10) -> bytes. `exact` and `maxlen` count bytes.
pub fn hexbytes(v: &Value, name: &str, exact: Option<usize>, maxlen: Option<usize>, minlen: usize) -> W<Vec<u8>> {
    let Some(s) = v.as_str() else {
        return Err(bad_hex(format!("{name}: hex text expected")));
    };
    hexstr(s, name, exact, maxlen, minlen)
}

pub fn hexstr(s: &str, name: &str, exact: Option<usize>, maxlen: Option<usize>, minlen: usize) -> W<Vec<u8>> {
    if !s.len().is_multiple_of(2) || !s.bytes().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c)) {
        return Err(bad_hex(format!("{name}: lowercase hex of even length expected")));
    }
    let n = s.len() / 2;
    if let Some(e) = exact {
        if n != e {
            return Err(bad_hex(format!("{name}: {e} bytes expected")));
        }
    }
    if let Some(m) = maxlen {
        if n > m {
            return Err(Refused::new("too_large", format!("{name}: at most {m} bytes"), 413));
        }
    }
    if n < minlen {
        return Err(bad_hex(format!("{name}: empty")));
    }
    Ok((0..n).map(|i| u8::from_str_radix(&s[2 * i..2 * i + 2], 16).unwrap()).collect())
}

pub fn id32(v: &Value, name: &str) -> W<[u8; 32]> {
    Ok(hexbytes(v, name, Some(32), None, 1)?.try_into().unwrap())
}

pub fn id32_str(s: &str, name: &str) -> W<[u8; 32]> {
    Ok(hexstr(s, name, Some(32), None, 1)?.try_into().unwrap())
}

fn dec_ok(s: &str, maxdigits: usize) -> bool {
    !s.is_empty()
        && s.len() <= maxdigits
        && s.bytes().all(|c| c.is_ascii_digit())
        && (s == "0" || !s.starts_with('0'))
}

/// A number of the rulebook: a decimal string, no sign, blanks or leading zeros (as u64).
pub fn decimal_str(s: &str, name: &str, maxdigits: usize, maxval: Option<u64>) -> W<u64> {
    if !dec_ok(s, maxdigits) {
        return Err(bad(format!("{name}: a decimal string without sign or leading zeros expected")));
    }
    let n: u64 = s.parse().map_err(|_| bad(format!("{name}: too large")))?;
    if maxval.is_some_and(|m| n > m) {
        return Err(bad(format!("{name}: too large")));
    }
    Ok(n)
}

pub fn decimal(v: &Value, name: &str, maxdigits: usize, maxval: Option<u64>) -> W<u64> {
    match v.as_str() {
        Some(s) => decimal_str(s, name, maxdigits, maxval),
        None => Err(bad(format!("{name}: a decimal string without sign or leading zeros expected"))),
    }
}

/// A large decimal (chain work).
pub fn decimal_big(v: &Value, name: &str, maxdigits: usize) -> W<U512> {
    let s = v.as_str().unwrap_or("");
    if !dec_ok(s, maxdigits) {
        return Err(bad(format!("{name}: a decimal string without sign or leading zeros expected")));
    }
    let mut x = U512::ZERO;
    for c in s.bytes() {
        if x.bits() > 500 {
            return Err(bad(format!("{name}: too large")));
        }
        x = x.mul_u64(10).add(&U512::from_u64((c - b'0') as u64));
    }
    Ok(x)
}

/// A count that belongs to this interface only: a JSON number (a real integer, not a bool).
pub fn count(v: &Value, name: &str, lo: i64, hi: i64) -> W<i64> {
    match v.as_i64() {
        Some(n) if !v.is_boolean() && (lo..=hi).contains(&n) => Ok(n),
        _ => Err(bad(format!("{name}: a whole number from {lo} to {hi} expected"))),
    }
}

pub fn boolean(v: &Value, name: &str) -> W<bool> {
    v.as_bool().ok_or_else(|| bad(format!("{name}: true or false expected")))
}

pub fn hexlist(v: &Value, name: &str, exact: Option<usize>, maxitems: usize, minitems: usize) -> W<Vec<Vec<u8>>> {
    let Some(a) = v.as_array() else {
        return Err(bad(format!("{name}: a list expected")));
    };
    if a.len() > maxitems {
        return Err(Refused::new("too_large", format!("{name}: at most {maxitems} items"), 413));
    }
    if a.len() < minitems {
        return Err(bad(format!("{name}: too few items")));
    }
    a.iter().map(|x| hexbytes(x, name, exact, None, 1)).collect()
}

/// Exactly the keys of the call: none missing, none more (INTERFACE §1).
pub fn exact_keys(obj: &Map<String, Value>, keys: &[&str]) -> W<()> {
    let same = obj.len() == keys.len() && keys.iter().all(|k| obj.contains_key(*k));
    if same {
        Ok(())
    } else {
        let mut ks: Vec<&str> = keys.to_vec();
        ks.sort();
        Err(bad(format!("keys: expected {ks:?}")))
    }
}

/// The part after `?` as {name: text}; a name twice is refused; names are lowercase words.
pub fn parse_query(qs: &str, qmax: usize) -> W<BTreeMap<String, String>> {
    if qs.len() > qmax {
        return Err(Refused::new("too_large", "query too long", 413));
    }
    let mut out = BTreeMap::new();
    if qs.is_empty() {
        return Ok(out);
    }
    for part in qs.split('&') {
        let Some((k, v)) = part.split_once('=') else {
            return Err(bad("query: name=value pairs, each name once"));
        };
        let name_ok = (1..=16).contains(&k.len()) && k.bytes().all(|c| c.is_ascii_lowercase() || c == b'_');
        if !name_ok || out.contains_key(k) {
            return Err(bad("query: name=value pairs, each name once"));
        }
        let mut val = Vec::new();
        let b = v.as_bytes();
        let mut i = 0;
        while i < b.len() {
            if b[i] == b'%' {
                let h = b.get(i + 1..i + 3).and_then(|x| std::str::from_utf8(x).ok());
                match h.and_then(|h| u8::from_str_radix(h, 16).ok()) {
                    Some(c) => {
                        val.push(c);
                        i += 3;
                        continue;
                    }
                    None => val.push(b'%'),
                }
            } else {
                val.push(b[i]);
            }
            i += 1;
        }
        if !val.iter().all(|c| (0x21..=0x7e).contains(c)) {
            return Err(bad("query: plain characters expected"));
        }
        out.insert(k.to_string(), String::from_utf8(val).unwrap());
    }
    Ok(out)
}

/// The query has exactly these names.
pub fn query_names(q: &BTreeMap<String, String>, names: &[&str]) -> W<()> {
    if q.len() == names.len() && names.iter().all(|n| q.contains_key(*n)) {
        Ok(())
    } else {
        Err(bad("query: the names of the call are expected, each once"))
    }
}

/// `http(s)://host[:port]`: no path, no user, lowercase, at most 128 characters.
/// Returns (scheme, host, port).
pub fn peer_address(text: &str) -> Option<(String, String, u16)> {
    if text.len() > 128 {
        return None;
    }
    let (scheme, rest) = if let Some(r) = text.strip_prefix("https://") {
        ("https", r)
    } else {
        let r = text.strip_prefix("http://")?;
        ("http", r)
    };
    let (host, port) = if let Some(r) = rest.strip_prefix('[') {
        let (h, after) = r.split_once(']')?;
        if !(2..=45).contains(&h.len()) || !h.bytes().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c) || c == b':') {
            return None;
        }
        (h.to_string(), after)
    } else {
        let end = rest.find(':').unwrap_or(rest.len());
        let h = &rest[..end];
        let ok = !h.is_empty()
            && h.len() <= 122
            && h.bytes().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'.' || c == b'-')
            && h.as_bytes()[0].is_ascii_alphanumeric()
            && h.as_bytes()[h.len() - 1].is_ascii_alphanumeric();
        if !ok {
            return None;
        }
        // a name made only of numbers (503382273, 0x1e.1.1.1, 30.1.257) is an address in disguise: the
        // system's resolver reads it as one, so it must be written as a plain IPv4 address or not at all
        let numeric = |l: &str| {
            l.bytes().all(|c| c.is_ascii_digit())
                || l.strip_prefix("0x").is_some_and(|x| x.bytes().all(|c| c.is_ascii_hexdigit()))
        };
        if h.split('.').all(numeric) && h.parse::<std::net::Ipv4Addr>().is_err() {
            return None;
        }
        (h.to_string(), &rest[end..])
    };
    let port = if port.is_empty() {
        if scheme == "https" {
            443
        } else {
            80
        }
    } else {
        let p = port.strip_prefix(':')?;
        if p.is_empty() || p.len() > 5 || p.starts_with('0') || !p.bytes().all(|c| c.is_ascii_digit()) {
            return None;
        }
        let n: u32 = p.parse().ok()?;
        if n > 65535 {
            return None;
        }
        n as u16
    };
    Some((scheme.to_string(), host, port))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses() {
        assert_eq!(peer_address("http://127.0.0.1:8470"), Some(("http".into(), "127.0.0.1".into(), 8470)));
        assert_eq!(peer_address("https://seed.example.org"), Some(("https".into(), "seed.example.org".into(), 443)));
        assert!(peer_address("https://A.b").is_none());
        assert!(peer_address("https://a.b/x").is_none());
        assert!(peer_address("https://u@a.b").is_none());
        assert!(peer_address("https://a.b:0").is_none());
        assert!(peer_address("https://a.b:99999").is_none());
        assert_eq!(peer_address("http://[::1]:80"), Some(("http".into(), "::1".into(), 80)));
    }

    #[test]
    fn numbers() {
        assert_eq!(decimal_str("0", "x", 20, None).unwrap(), 0);
        assert!(decimal_str("01", "x", 20, None).is_err());
        assert!(decimal_str("-1", "x", 20, None).is_err());
        assert!(decimal_str("18446744073709551616", "x", 20, None).is_err());
        assert!(hexstr("0A", "x", None, None, 1).is_err());
    }
}
