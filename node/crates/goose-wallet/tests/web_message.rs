//! Signed messages the web wallet made (web/, issue #116) check here, and the web wallet agrees with this wallet on
//! every case in web/tests/vectors/web-messages.json (written by web/tests/test_reads.mjs): the text rules, good
//! and changed proofs, and which characters are white space or control characters (what trims and what is refused).

use goose_wallet::{keys::Keys, message};
use serde_json::Value;

fn secret(n: u64) -> [u8; 32] {
    let mut s = [0u8; 32];
    s[24..].copy_from_slice(&n.to_be_bytes());
    s
}

#[test]
fn web_signed_messages_check_here() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../web/tests/vectors/web-messages.json");
    let v: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let proofs = v["proofs"].as_array().unwrap();
    assert!(proofs.len() >= 3);
    for p in proofs {
        let got = message::verify(p["proof"].as_str().unwrap()).unwrap();
        assert_eq!(got.address, p["address"].as_str().unwrap());
        assert_eq!(got.message, p["text"].as_str().unwrap());
        assert_eq!(Keys::from_secret(&secret(p["secret"].as_u64().unwrap())).address(), got.address);
    }
    let texts = v["texts"].as_array().unwrap();
    assert!(texts.len() >= 30);
    for t in texts {
        let text = t["text"].as_str().unwrap();
        assert_eq!(message::text_ok(text).is_ok(), t["ok"].as_bool().unwrap(), "{text:?}");
    }
    let cases = v["proof_cases"].as_array().unwrap();
    assert!(cases.len() >= 20);
    for c in cases {
        let proof = c["proof"].as_str().unwrap();
        assert_eq!(message::verify(proof).is_ok(), c["ok"].as_bool().unwrap(), "{proof:?}");
    }
    let table = |k: &str| -> Vec<u32> { v[k].as_array().unwrap().iter().map(|x| x.as_u64().unwrap() as u32).collect() };
    let all = || (0..=0x10ffffu32).filter_map(char::from_u32);
    assert_eq!(table("spaces"), all().filter(|c| c.is_whitespace()).map(|c| c as u32).collect::<Vec<_>>());
    assert_eq!(table("controls"), all().filter(|c| c.is_control()).map(|c| c as u32).collect::<Vec<_>>());
}
