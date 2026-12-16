//! The wallet core against fixed values: the Python reference's keys, BIP-350's bech32m strings,
//! the BIP-39 list, and the signatures the rules check.

use goose_rules::codec::Tx;
use goose_rules::crypto;
use goose_rules::offer::decode_tx;
use goose_wallet::{addr, keyfile, keys::Keys, params, send, signin, words};

fn secret(n: u64) -> [u8; 32] {
    let mut s = [0u8; 32];
    s[24..].copy_from_slice(&n.to_be_bytes());
    s
}

#[test]
fn keys_match_the_python_reference() {
    // chain3: goose3.chain.Wallet.from_int(n).addr (01 §4)
    for (n, want) in [
        (1, "d44a50505f77b1f90fcc479f65551ecface9e415514919f3940613fd793c0221"),
        (
            12345,
            "b11177497b8ec1353e906c7414ddeab0683b734778bb96a4ecf89e937882d4cb",
        ),
    ] {
        assert_eq!(goose_rules::codec::to_hex(&Keys::from_secret(&secret(n)).addr), want);
    }
}

#[test]
fn bech32m_of_bip350() {
    for s in [
        "A1LQFN3A",
        "a1lqfn3a",
        "an83characterlonghumanreadablepartthatcontainsthetheexcludedcharactersbioandnumber11sg7hg6",
        "abcdef1l7aum6echk45nj3s0wdvt2fg8x9yrzpqzd3ryx",
        "11llllllllllllllllllllllllllllllllllllllllllllllllllllllllllllllllllllllllllllllllllludsr8",
        "split1checkupstagehandshakeupstreamerranterredcaperredlc445v",
        "?1v759aa",
    ] {
        assert!(addr::bech32m_valid(s), "{s}");
    }
    // a bech32 (not m) string, mixed case, a changed character
    for s in [
        "a12uel5l",
        "A1lqfn3a",
        "a1lqfn3b",
        "abcdef1l7aum6echk45nj3s0wdvt2fg8x9yrzpqzd3ryy",
    ] {
        assert!(!addr::bech32m_valid(s), "{s}");
    }
}

#[test]
fn goose1_addresses() {
    let k = Keys::from_secret(&secret(1));
    let t = addr::encode(&k.addr);
    assert!(t.starts_with("goose1") && t.len() == 64, "{t}");
    assert_eq!(addr::decode(&t), Some(k.addr));
    assert_eq!(addr::decode(&t.to_uppercase()), Some(k.addr));
    assert_eq!(addr::decode(&goose_rules::codec::to_hex(&k.addr)), Some(k.addr));
    // every one-character change is caught
    let b = t.as_bytes();
    for i in 6..b.len() {
        for c in b"qpzry9x8gf2tvdw0s3jn54khce6mua7l" {
            if *c != b[i] {
                let mut x = b.to_vec();
                x[i] = *c;
                assert_eq!(addr::decode(std::str::from_utf8(&x).unwrap()), None);
            }
        }
    }
    assert_eq!(addr::decode(&t.replacen("goose1", "gooze1", 1)), None);
}

#[test]
fn recovery_words() {
    // BIP-39's own vector: 32 bytes of zero are "abandon" x 23 and "art"
    let z = words::to_words(&[0u8; 32]);
    assert_eq!(z.as_str(), format!("{}art", "abandon ".repeat(23)));
    let k = Keys::generate(None).unwrap();
    let w = k.words();
    assert_eq!(*words::from_words(&w).unwrap(), *k.secret());
    assert_eq!(
        *words::from_words(&format!("  {}  ", w.to_uppercase())).unwrap(),
        *k.secret()
    );
    // two words swapped: the 8-bit checksum misses 1 swap in 256, so a fixed key (not a random one)
    let fixed: [u8; 32] = std::array::from_fn(|i| i as u8 + 1);
    let w = words::to_words(&fixed);
    let mut v: Vec<&str> = w.split(' ').collect();
    assert!(words::from_words(&v[..23].join(" ")).unwrap_err().contains("24 words"));
    v.swap(0, 1);
    assert_ne!(v[0], v[1]);
    assert!(words::from_words(&v.join(" ")).is_err());
    v[3] = "honk"; // ("goose" itself is on the list)
    assert!(words::from_words(&v.join(" ")).unwrap_err().contains("word 4"));
}

#[test]
fn a_passphrase() {
    // BIP-39's vector (zero bytes, "TREZOR") gives seed bda85446...92fcc8; the secret is
    // SHA3-256("goosecoin|bip39-seed|" || seed), worked out with Python's hashlib
    let s = words::secret_with_passphrase(&[0u8; 32], "TREZOR").unwrap();
    assert_eq!(
        goose_rules::codec::to_hex(&s[..]),
        "358a244313afc9878371f6a702fb40961f20933ce19275d0e11db9913fed60c0"
    );
    let k = Keys::from_words(&[0u8; 32], Some("TREZOR")).unwrap();
    assert!(k.has_passphrase() && *k.secret() == *s);
    // the words stay the same and alone give another wallet; another passphrase gives another one
    assert_eq!(k.words().as_str(), format!("{}art", "abandon ".repeat(23)));
    assert_ne!(Keys::from_words(&[0u8; 32], None).unwrap().addr, k.addr);
    assert_ne!(Keys::from_words(&[0u8; 32], Some("TREZOr")).unwrap().addr, k.addr);
    assert!(Keys::from_words(&[0u8; 32], Some("")).is_err());
    // a new wallet with a passphrase: its words and that passphrase restore it
    let n = Keys::generate(Some("long walk off a short pier")).unwrap();
    let w = words::from_words(&n.words()).unwrap();
    assert_eq!(
        Keys::from_words(&w, Some("long walk off a short pier")).unwrap().addr,
        n.addr
    );
    // the key file keeps the words (sealed, or plain without a password) and says passphrase
    for pw in [Some(&b"hunter2"[..]), None] {
        let t = keyfile::seal(&k, "goosecoin-3-test", pw).unwrap();
        let (h, k2) = keyfile::open(&t, pw).unwrap();
        assert!(h.passphrase && k2.has_passphrase() && k2.addr == k.addr);
        assert_eq!(k2.words().as_str(), k.words().as_str());
        assert!(!t.contains("TREZOR"));
        if pw.is_some() {
            // the passphrase flag is bound to the seal
            let t2 = t.replace("\"passphrase\": true", "\"passphrase\": false");
            assert!(keyfile::open(&t2, pw).is_err());
        }
    }
    let plain = keyfile::seal(&Keys::from_secret(&secret(3)), "goosecoin-3-test", Some(b"x")).unwrap();
    assert!(!plain.contains("passphrase") && !keyfile::read_head(&plain).unwrap().passphrase);
}

#[test]
fn key_file() {
    let k = Keys::from_secret(&secret(7));
    let t = keyfile::seal(&k, "goosecoin-3-test", Some(b"hunter2")).unwrap();
    assert!(!t.contains(&goose_rules::codec::to_hex(k.secret())));
    let (h, k2) = keyfile::open(&t, Some(b"hunter2")).unwrap();
    assert!(h.protected && h.addr == k.address() && k2.addr == k.addr);
    assert!(keyfile::open(&t, Some(b"hunter3"))
        .unwrap_err()
        .contains("wrong password"));
    assert!(keyfile::open(&t, None).is_err());
    // the network and the address are bound to the seal
    let other = keyfile::seal(&Keys::from_secret(&secret(8)), "goosecoin-3-test", None).unwrap();
    let a8 = keyfile::read_head(&other).unwrap().addr;
    assert!(keyfile::open(&t.replace(&k.address(), &a8), Some(b"hunter2")).is_err());
    assert!(keyfile::open(
        &t.replace("goosecoin-3-test", "goosecoin-3-rehearsal"),
        Some(b"hunter2")
    )
    .is_err());
    // a crafted Argon2 setting is refused before any work
    assert!(keyfile::open(
        &t.replace("\"m_kib\": 65536", "\"m_kib\": 4294967295"),
        Some(b"hunter2")
    )
    .unwrap_err()
    .contains("out of bounds"));
    // without a password the file says so and still checks the address
    let (h, k3) = keyfile::open(&other, None).unwrap();
    assert!(!h.protected && k3.address() == a8);
    assert!(keyfile::seal(&k, "goosecoin-3-test", Some(b"")).is_err());
}

#[test]
fn a_key_file_is_sealed_again_only_for_its_own_key() {
    let dir = std::env::temp_dir().join(format!("goose3-rekey-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let f = dir.join("wallet.key");
    let k = Keys::from_secret(&secret(7));
    // nothing to seal again before there is a file
    assert!(keyfile::replace(&f, &keyfile::seal(&k, "goosecoin-3-test", None).unwrap()).is_err());
    keyfile::write_new(&f, &keyfile::seal(&k, "goosecoin-3-test", Some(b"old")).unwrap()).unwrap();
    // a new password for the same key takes the old file's place without touching a sibling `.new` file
    let sibling_new = f.with_extension("new");
    let sibling_body = keyfile::seal(&Keys::from_secret(&secret(9)), "goosecoin-3-test", None).unwrap();
    std::fs::write(&sibling_new, &sibling_body).unwrap();
    keyfile::replace(&f, &keyfile::seal(&k, "goosecoin-3-test", Some(b"new")).unwrap()).unwrap();
    let t = std::fs::read_to_string(&f).unwrap();
    assert!(keyfile::open(&t, Some(b"old")).is_err());
    assert_eq!(keyfile::open(&t, Some(b"new")).unwrap().1.addr, k.addr);
    // another key, or the same key on another network, never writes over it
    let other = keyfile::seal(&Keys::from_secret(&secret(8)), "goosecoin-3-test", Some(b"x")).unwrap();
    assert!(keyfile::replace(&f, &other).unwrap_err().contains("nothing changed"));
    let net = keyfile::seal(&k, "goosecoin-3-rehearsal", Some(b"x")).unwrap();
    assert!(keyfile::replace(&f, &net).is_err());
    assert!(keyfile::replace(&f, "not a key file").is_err());
    // the same address with a passphrase flag that differs never replaces it (the words' bytes would be lost)
    let flagged = keyfile::seal(&k, "goosecoin-3-test", Some(b"x")).unwrap().replace("\"protected\": true", "\"protected\": true,\n  \"passphrase\": true");
    assert!(keyfile::replace(&f, &flagged).is_err());
    assert_eq!(std::fs::read_to_string(&f).unwrap(), t);
    // the unrelated sibling `.new` wallet is untouched and no temporary side file is left behind
    assert_eq!(std::fs::read_to_string(&sibling_new).unwrap(), sibling_body);
    let left_tmp = std::fs::read_dir(&dir)
        .unwrap()
        .filter_map(|e| e.ok())
        .any(|e| e.file_name().to_string_lossy().starts_with(".goose-key.tmp."));
    assert!(!left_tmp, "no temporary side file may be left behind");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(&f).unwrap().permissions().mode() & 0o777, 0o600);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn amounts() {
    let c = 100_000_000;
    assert_eq!(send::parse_amount("1.5", c), Ok(150_000_000));
    assert_eq!(send::parse_amount("0.00000001", c), Ok(1));
    assert_eq!(send::parse_amount(".5", c), Ok(50_000_000));
    assert_eq!(send::parse_amount("7", c), Ok(700_000_000));
    for bad in ["", ".", "1.000000001", "-1", "1e3", "1,5", "184467440737.09551616"] {
        assert!(send::parse_amount(bad, c).is_err(), "{bad}");
    }
    assert_eq!(send::show_amount(150_000_000, c), "1.5");
    assert_eq!(send::show_amount(1, c), "0.00000001");
    assert_eq!(send::show_amount(0, c), "0");
}

#[test]
fn a_send_is_what_the_rules_check() {
    let p = params("goosecoin-3-test").unwrap();
    let k = Keys::from_secret(&secret(3));
    let to = Keys::from_secret(&secret(4)).addr;
    for nonce in [0u64, 5] {
        let (id, raw) = send::build_send(&p, &k, to, 12_345, p.min_fee, nonce).unwrap();
        let tx = decode_tx(&p, 1, &raw).unwrap();
        assert_eq!(tx.txid(&p), id);
        let Tx::Send(s) = tx else { panic!("not a send") };
        assert_eq!(
            (s.from, s.to, s.amount, s.fee, s.nonce),
            (k.addr, to, 12_345, p.min_fee, nonce)
        );
        assert_eq!(s.pk.is_some(), nonce == 0);
        let mut msg = p.chain_id().to_vec();
        msg.extend_from_slice(&s.core());
        assert!(crypto::verify(&k.pk, &msg, &p.ctx_tx, &s.sig));
    }
}

#[test]
fn a_pool_signin_verifies() {
    let p = params("goosecoin-3-test").unwrap();
    let k = Keys::from_secret(&secret(5));
    let v = signin::sign_in(&p, &k, "pool.example", 1_900_000_000).unwrap();
    let sig: Vec<u8> = (0..crypto::SIG_BYTES)
        .map(|i| u8::from_str_radix(&v["sig"].as_str().unwrap()[2 * i..2 * i + 2], 16).unwrap())
        .collect();
    let msg = goose_node::mine::pool::signin_message(&p, "pool.example", 1_900_000_000);
    assert!(crypto::verify(
        &k.pk,
        &msg,
        &goose_node::mine::pool::signin_context(&p),
        &sig
    ));
    assert!(signin::sign_in(&p, &k, "Pool.example", 1).is_err());
}

#[test]
fn the_launch_dev_wallet_is_the_address_written_beside_it() {
    // spec/launch-keys.json gives the dev wallet both as hex and as an address; they must be one wallet
    let a = goose_rules::params::launch_dev_addr();
    assert_eq!(goose_wallet::addr::encode(&a), goose_rules::launch::DEV_ADDRESS);
    assert_eq!(goose_wallet::addr::decode(goose_rules::launch::DEV_ADDRESS), Some(a));
}

#[test]
fn the_mainnet_dev_wallet_is_the_address_written_beside_it() {
    // spec/launch-keys-mainnet.json gives goosecoin-main's dev wallet both as hex and as an address: one wallet
    let a = goose_rules::params::main_dev_addr();
    assert_eq!(goose_wallet::addr::encode(&a), goose_rules::launch_main::DEV_ADDRESS);
    assert_eq!(goose_wallet::addr::decode(goose_rules::launch_main::DEV_ADDRESS), Some(a));
}

#[test]
fn the_wallet_refuses_mainnet_until_it_is_pinned() {
    // goosecoin-main's constants are not pinned in this build: the wallet signs for no chain it cannot check
    if goose_rules::pinned::pin_of("goosecoin-main") == Some(goose_rules::pinned::Pinned::NotYet) {
        let e = goose_wallet::params("goosecoin-main").err().expect("refused");
        assert!(e.contains("goosecoin-main values pinned"), "{e}");
        assert!(goose_wallet::params_for("goosecoin-main", &[], Some(1_800_000_000)).is_err());
    }
    // its rehearsal network opens, with or without a first time of its own
    assert!(goose_wallet::params("goosecoin-main-rehearsal").is_ok());
    assert!(goose_wallet::params_for("goosecoin-main-rehearsal", &[], Some(1_800_000_000)).is_ok());
}

#[test]
fn the_wallet_runs_the_same_start_check_as_the_node() {
    use goose_rules::pinned::{pin_of, Pinned};
    // every pinned network opens as built, with the chain id of its pin
    for net in [
        "goosecoin-3",
        "goosecoin-3-test",
        "goosecoin-3-rehearsal",
        "goosecoin-3-xmrig",
        "goosecoin-main",
        "goosecoin-main-rehearsal",
    ] {
        match pin_of(net) {
            Some(Pinned::Yes(pin)) => {
                let p = goose_wallet::params(net).unwrap_or_else(|e| panic!("{net}: {e}"));
                assert_eq!(goose_rules::codec::to_hex(&p.chain_id()), pin.chain_id, "{net}");
                let n = goose_node::testnet::start_params(net, &[], None, None).unwrap();
                assert_eq!(p.chain_id(), n.chain_id(), "{net}");
            }
            _ => assert!(goose_wallet::params(net).is_err(), "{net} is not pinned and must not open"),
        }
    }
    // a launched network takes no first time of its own, in the wallet as in the node
    for net in ["goosecoin-3", "goosecoin-main"] {
        assert!(goose_node::testnet::start_params(net, &[], Some(1_790_000_000), None).is_err(), "{net}");
        assert!(goose_wallet::params_for(net, &[], Some(1_790_000_000)).is_err(), "{net}");
    }
    // the test networks still take their test changes
    let tp = ["DAY_BLOCKS=10".to_string()];
    assert!(goose_wallet::params_for("goosecoin-3-test", &tp, Some(1_790_000_000)).is_ok());
}
