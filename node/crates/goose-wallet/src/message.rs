//! Signed messages: a wallet proves it holds an address by signing a short line of text, and anyone
//! (a Discord bot, a website, another wallet) checks it with nothing but the text. Not a chain rule:
//! no node checks these, and nothing here touches the chain. The format is in
//! `node/docs/SIGNED-MESSAGES.md`.
//!
//! Domain separation, so a signed message can never be used as a send or any other record:
//! - the ML-DSA-44 context is `goosecoin|msg`. Every context of the rules and of the pool sign-in is
//!   `NET_ID || "/" || kind` (01 §4), so it holds a `/` and this one does not: they never match, and
//!   pure ML-DSA (FIPS 204) signs the context together with the message, so a signature made under
//!   one context never verifies under another;
//! - the signed bytes start with `goosecoin|signed-message|`, where every signed record of the rules
//!   starts with the 32-byte `CHAIN_ID`.
//!
//! The proof does not name a network: an address is the same on every GOOSECOIN network (01 §3), and
//! so is the proof that someone holds it. A checker that wants fresh proofs puts its own one-time
//! code and time in the text and checks them.

use goose_rules::crypto::{self, PK_BYTES, SIG_BYTES};
use goose_rules::hash::{address_of, Addr};

use crate::addr;
use crate::keys::Keys;

/// The ML-DSA-44 context of a signed message.
pub const CONTEXT: &[u8] = b"goosecoin|msg";
/// The first bytes of every signed message.
pub const PREFIX: &[u8] = b"goosecoin|signed-message|";
/// The longest text, in bytes of UTF-8.
pub const MAX_BYTES: usize = 1024;

pub const BEGIN: &str = "-----BEGIN GOOSECOIN SIGNED MESSAGE-----";
pub const SIGNATURE: &str = "-----BEGIN SIGNATURE-----";
pub const END: &str = "-----END GOOSECOIN SIGNED MESSAGE-----";

/// What a good proof shows: this address signed this text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Verified {
    pub address: String,
    pub addr: Addr,
    pub message: String,
}

/// A text that can be signed: one line of 1 to 1024 bytes, no control characters, no line or
/// paragraph separators, no byte-order mark, no direction overrides (they make a screen show other words than the bytes
/// say), no blank at either end, and not starting with `-----`.
pub fn text_ok(text: &str) -> Result<(), String> {
    if text.is_empty() {
        return Err("the message is empty".into());
    }
    if text.len() > MAX_BYTES {
        return Err(format!("the message is longer than {MAX_BYTES} bytes"));
    }
    if text.trim() != text {
        return Err("the message starts or ends with a blank".into());
    }
    if text.starts_with("-----") {
        return Err("the message starts with -----".into());
    }
    let bad = |c: char| {
        c.is_control()
            || matches!(
                c,
                '\u{2028}' | '\u{2029}' | '\u{200E}' | '\u{200F}' | '\u{061C}' | '\u{FEFF}'
            )
            || ('\u{202A}'..='\u{202E}').contains(&c)
            || ('\u{2066}'..='\u{2069}').contains(&c)
    };
    if text.chars().any(bad) {
        return Err("the message is one line of plain text: no line breaks, tabs or hidden direction marks".into());
    }
    Ok(())
}

/// The bytes that are signed: `PREFIX || u16(len(text)) || text`, the length little-endian.
pub fn signed_bytes(text: &str) -> Vec<u8> {
    let mut m = Vec::with_capacity(PREFIX.len() + 2 + text.len());
    m.extend_from_slice(PREFIX);
    m.extend_from_slice(&(text.len() as u16).to_le_bytes());
    m.extend_from_slice(text.as_bytes());
    m
}

/// Signs `text` with the wallet's key and gives the proof as text, ready to copy.
pub fn sign(keys: &Keys, text: &str) -> Result<String, String> {
    text_ok(text)?;
    let sig = keys.sign(&signed_bytes(text), CONTEXT)?;
    let proof = armor(text, &keys.pk, &sig);
    verify(&proof).map_err(|e| format!("the new signature does not check: {e}"))?;
    Ok(proof)
}

/// The proof's text from its parts (the signature already made).
pub fn armor(text: &str, pk: &[u8], sig: &[u8]) -> String {
    format!(
        "{BEGIN}\n{text}\n{SIGNATURE}\naddress: {}\nkey: {}\nsig: {}\n{END}\n",
        addr::encode(&address_of(pk)),
        b64_encode(pk),
        b64_encode(sig)
    )
}

/// Upper bound on proof input size accepted by [`verify`] (a normal proof is ~5 KiB).
pub const MAX_PROOF_BYTES: usize = 64 * 1024;

/// Checks a proof. Text before the first line and after the last is ignored (a pasted chat message
/// or a file), and so are `\r` and blanks at the ends of lines and blank lines inside the signature
/// part; everything else must be exactly as [`armor`] writes it.
pub fn verify(proof: &str) -> Result<Verified, String> {
    if proof.len() > MAX_PROOF_BYTES {
        return Err("the proof is too long".into());
    }
    let lines: Vec<&str> = proof.lines().map(str::trim).collect();
    let start = lines
        .iter()
        .position(|l| *l == BEGIN)
        .ok_or("no -----BEGIN GOOSECOIN SIGNED MESSAGE----- line")?;
    let text = *lines.get(start + 1).ok_or("the message line is missing")?;
    if lines.get(start + 2) != Some(&SIGNATURE) {
        return Err("the message is one line, followed by -----BEGIN SIGNATURE-----".into());
    }
    text_ok(text)?;
    let (mut address, mut key, mut sig) = (None, None, None);
    let mut ended = false;
    for l in &lines[start + 3..] {
        if *l == END {
            ended = true;
            break;
        }
        if l.is_empty() {
            continue;
        }
        let (name, value) = l.split_once(':').ok_or(format!("{l:.40?} is not a field"))?;
        let slot = match name {
            "address" => &mut address,
            "key" => &mut key,
            "sig" => &mut sig,
            _ => return Err(format!("unknown field {name:.20?}")),
        };
        if slot.replace(value.trim()).is_some() {
            return Err(format!("the field {name} is there twice"));
        }
    }
    if !ended {
        return Err("no -----END GOOSECOIN SIGNED MESSAGE----- line".into());
    }
    let address = address.ok_or("the address is missing")?;
    let pk = b64_decode(key.ok_or("the key is missing")?).ok_or("the key is not base64")?;
    let sig = b64_decode(sig.ok_or("the sig is missing")?).ok_or("the sig is not base64")?;
    if !address.starts_with("goose1") {
        return Err("the address is not a goose1 address".into());
    }
    let a = addr::decode(address).ok_or("the address has a typo")?;
    if pk.len() != PK_BYTES || sig.len() != SIG_BYTES {
        return Err("the key or the sig has the wrong length".into());
    }
    if address_of(&pk) != a {
        return Err("the key does not belong to the address".into());
    }
    if !crypto::verify(&pk, &signed_bytes(text), CONTEXT, &sig) {
        return Err("the signature does not match the message".into());
    }
    Ok(Verified {
        address: addr::encode(&a),
        addr: a,
        message: text.to_string(),
    })
}

const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// Standard base64 (RFC 4648 §4) with `=` padding.
pub fn b64_encode(b: &[u8]) -> String {
    let mut out = String::with_capacity(b.len().div_ceil(3) * 4);
    for c in b.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for i in 0..4 {
            out.push(if i <= c.len() {
                B64[(n >> (18 - 6 * i)) as usize & 63] as char
            } else {
                '='
            });
        }
    }
    out
}

/// Strict standard base64: padded to a multiple of 4, no blanks, and padding bits zero, so each
/// byte string has one text form.
pub fn b64_decode(s: &str) -> Option<Vec<u8>> {
    let s = s.as_bytes();
    if !s.len().is_multiple_of(4) {
        return None;
    }
    let mut out = Vec::with_capacity(s.len() / 4 * 3);
    for (k, q) in s.chunks(4).enumerate() {
        let last = k == s.len() / 4 - 1;
        let pad = q.iter().rev().take_while(|&&c| c == b'=').count();
        if pad > 2 || (pad > 0 && !last) {
            return None;
        }
        let mut n = 0u32;
        for &c in &q[..4 - pad] {
            n = n << 6 | B64.iter().position(|&x| x == c)? as u32;
        }
        n <<= 6 * pad as u32;
        let bytes = [(n >> 16) as u8, (n >> 8) as u8, n as u8];
        if pad > 0 && bytes[3 - pad..].iter().any(|&x| x != 0) {
            return None;
        }
        out.extend_from_slice(&bytes[..3 - pad]);
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_round_trip_and_strict() {
        // RFC 4648 §10
        for (raw, enc) in [
            ("", ""),
            ("f", "Zg=="),
            ("fo", "Zm8="),
            ("foo", "Zm9v"),
            ("foob", "Zm9vYg=="),
            ("fooba", "Zm9vYmE="),
            ("foobar", "Zm9vYmFy"),
        ] {
            assert_eq!(b64_encode(raw.as_bytes()), enc);
            assert_eq!(b64_decode(enc).unwrap(), raw.as_bytes());
        }
        for bad in ["Zg=", "Zg", "Zh==", "Z===", "Zg==Zg==", "Zm9v Yg==", "Zm9-"] {
            assert_eq!(b64_decode(bad), None, "{bad}");
        }
    }

    #[test]
    fn text_rules() {
        assert!(text_ok("GOOSECOIN Discord check 7f3a").is_ok());
        assert!(text_ok("héllo 🪿").is_ok());
        assert!(text_ok(&"a".repeat(MAX_BYTES)).is_ok());
        for bad in [
            "",
            " x",
            "x ",
            "a\nb",
            "a\tb",
            "a\u{2028}b",
            "a\u{202E}b",
            "\u{FEFF}x",
            "-----BEGIN",
            &"a".repeat(MAX_BYTES + 1),
        ] {
            assert!(text_ok(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn contexts_never_meet_the_rules() {
        // every rule and sign-in context is NET_ID || "/" || kind
        assert!(!CONTEXT.contains(&b'/'));
        assert_ne!(PREFIX, b"pool-signin");
    }

    #[test]
    fn verify_rejects_oversized_proof_before_line_splitting() {
        let huge = "\n".repeat(MAX_PROOF_BYTES + 1);
        let err = verify(&huge).unwrap_err();
        assert!(err.contains("too long"), "{err}");
    }
}
