//! Signed messages the web wallet made (web/, issue #116) check here, and the web wallet's text rules agree with
//! this wallet's on every case in web/tests/vectors/web-messages.json (written by web/tests/test_reads.mjs).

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
}
