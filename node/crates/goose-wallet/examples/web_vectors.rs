//! Test vectors for the web wallet (web/, issue #116): what this wallet makes for fixed inputs, so the
//! browser's code can be checked against it byte for byte. Prints JSON lines to stdout.
//!
//!   cargo run -q -p goose-wallet --example web_vectors > ../web/tests/vectors/wallet.jsonl
//!
//! Key files are sealed with a random salt and nonce, so those lines differ on every run; the browser
//! must open them with the password given. Everything else is the same on every run.

use goose_wallet::{addr, keyfile, keys::Keys, params, send, words};
use serde_json::json;

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn secret(i: u8) -> [u8; 32] {
    let mut s = [0u8; 32];
    for (j, b) in s.iter_mut().enumerate() {
        *b = (j as u8).wrapping_mul(31).wrapping_add(i.wrapping_mul(97));
    }
    s
}

fn main() {
    let nets = ["goosecoin-main", "goosecoin-main-rehearsal"];
    for net in nets {
        let p = match params(net) {
            Ok(p) => p,
            Err(e) => {
                eprintln!("{net}: {e}");
                continue;
            }
        };
        println!(
            "{}",
            json!({"op": "net", "net": net, "chain_id": hex(&p.chain_id()),
                              "ctx_tx": String::from_utf8_lossy(&p.ctx_tx), "coin": p.coin})
        );
        for i in 0u8..4 {
            let s = secret(i);
            let k = Keys::from_secret(&s);
            let to = Keys::from_secret(&secret(i + 100)).addr;
            for (nonce, amount, fee) in [(0u64, 150_000_000u64, 1_000_000u64), (7, 1, 1_000_000)] {
                let (id, bytes) = send::build_send(&p, &k, to, amount, fee, nonce).unwrap();
                println!(
                    "{}",
                    json!({"op": "send", "net": net, "secret": hex(&s), "to": addr::encode(&to),
                    "amount": amount, "fee": fee, "nonce": nonce, "txid": hex(&id), "tx": hex(&bytes)})
                );
            }
        }
    }
    for i in 0u8..4 {
        let s = secret(i);
        let k = Keys::from_secret(&s);
        println!(
            "{}",
            json!({"op": "words", "secret": hex(&s), "words": words::to_words(&s).as_str(),
                              "addr": k.address()})
        );
        let pp = Keys::from_words(&s, Some("goose passphrase ü")).unwrap();
        println!(
            "{}",
            json!({"op": "passphrase", "words_bytes": hex(&s), "passphrase": "goose passphrase ü",
                              "secret": hex(pp.secret()), "addr": pp.address()})
        );
    }
    for (i, pp) in [(1u8, None), (2, Some("goose passphrase ü"))] {
        let k = Keys::from_words(&secret(i), pp).unwrap();
        for pw in [Some("correct horse 8"), None] {
            let f = keyfile::seal(&k, nets[0], pw.map(str::as_bytes)).unwrap();
            println!(
                "{}",
                json!({"op": "keyfile", "password": pw, "addr": k.address(),
                                  "secret": hex(k.secret()), "words_bytes": hex(&secret(i)),
                                  "file": f})
            );
        }
    }
}
