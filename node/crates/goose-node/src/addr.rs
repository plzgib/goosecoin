//! The text form of an address (01 §3, not a chain rule): `goose1` and the bech32m encoding
//! (BIP-350, human-readable part `goose`) of the 32 bytes, 64 characters with a typo check.

use goose_rules::hash::Addr;

const HRP: &str = "goose";
const CHARSET: &[u8; 32] = b"qpzry9x8gf2tvdw0s3jn54khce6mua7l";
const BECH32M: u32 = 0x2bc8_30a3;

fn polymod(values: &[u8]) -> u32 {
    const GEN: [u32; 5] = [0x3b6a_57b2, 0x2650_8e6d, 0x1ea1_19fa, 0x3d42_33dd, 0x2a14_62b3];
    let mut chk: u32 = 1;
    for &v in values {
        let b = chk >> 25;
        chk = ((chk & 0x1ff_ffff) << 5) ^ v as u32;
        for (i, g) in GEN.iter().enumerate() {
            if (b >> i) & 1 == 1 {
                chk ^= g;
            }
        }
    }
    chk
}

fn hrp_expand(hrp: &str) -> Vec<u8> {
    let b = hrp.as_bytes();
    let mut v: Vec<u8> = b.iter().map(|c| c >> 5).collect();
    v.push(0);
    v.extend(b.iter().map(|c| c & 31));
    v
}

/// Regroups bits; `pad` false refuses leftover bits that are not zero padding.
fn convert(data: &[u8], from: u32, to: u32, pad: bool) -> Option<Vec<u8>> {
    let (mut acc, mut bits) = (0u32, 0u32);
    let maxv = (1u32 << to) - 1;
    let mut out = Vec::new();
    for &d in data {
        if (d as u32) >> from != 0 {
            return None;
        }
        acc = (acc << from) | d as u32;
        bits += from;
        while bits >= to {
            bits -= to;
            out.push(((acc >> bits) & maxv) as u8);
        }
    }
    if pad {
        if bits > 0 {
            out.push(((acc << (to - bits)) & maxv) as u8);
        }
    } else if bits >= from || ((acc << (to - bits)) & maxv) != 0 {
        return None;
    }
    Some(out)
}

/// True when `s` is a valid bech32m string of any human-readable part (BIP-350), for tests.
pub fn bech32m_valid(s: &str) -> bool {
    split(s).is_some()
}

fn split(s: &str) -> Option<(String, Vec<u8>)> {
    if s.len() > 90 || (s.to_lowercase() != s && s.to_uppercase() != s) {
        return None;
    }
    let s = s.to_lowercase();
    let pos = s.rfind('1')?;
    let (hrp, rest) = (&s[..pos], &s[pos + 1..]);
    if hrp.is_empty() || rest.len() < 6 || !hrp.bytes().all(|c| (33..=126).contains(&c)) {
        return None;
    }
    let data: Vec<u8> = rest
        .bytes()
        .map(|c| CHARSET.iter().position(|&x| x == c).map(|i| i as u8))
        .collect::<Option<_>>()?;
    let mut v = hrp_expand(hrp);
    v.extend_from_slice(&data);
    if polymod(&v) != BECH32M {
        return None;
    }
    Some((hrp.to_string(), data[..data.len() - 6].to_vec()))
}

pub fn encode(a: &Addr) -> String {
    let data = convert(a, 8, 5, true).unwrap();
    let mut v = hrp_expand(HRP);
    v.extend_from_slice(&data);
    v.extend_from_slice(&[0; 6]);
    let m = polymod(&v) ^ BECH32M;
    let mut out = format!("{HRP}1");
    for d in data
        .iter()
        .copied()
        .chain((0..6).map(|i| ((m >> (5 * (5 - i))) & 31) as u8))
    {
        out.push(CHARSET[d as usize] as char);
    }
    out
}

/// A `goose1...` address (lowercase or uppercase, not mixed), or 64 lowercase hex digits.
pub fn decode(s: &str) -> Option<Addr> {
    let s = s.trim();
    if s.len() == 64 && s.bytes().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c)) {
        let mut a = [0u8; 32];
        for (i, b) in a.iter_mut().enumerate() {
            *b = u8::from_str_radix(&s[2 * i..2 * i + 2], 16).ok()?;
        }
        return Some(a);
    }
    let (hrp, data) = split(s)?;
    if hrp != HRP {
        return None;
    }
    convert(&data, 5, 8, false)?.try_into().ok()
}
