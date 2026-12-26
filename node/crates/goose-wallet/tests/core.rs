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
    // any blanks, line ends and capitals between and in the words (U+212A is a capital "k" too)
    let odd = w.replace('k', "\u{212a}").to_uppercase();
    for gap in ["\t", "\r\n", " \n ", "\u{85}", "\u{a0}", "\u{2028}", "\u{3000}"] {
        assert_eq!(*words::from_words(&format!("{gap}{}{gap}", odd.replace(' ', gap))).unwrap(), fixed, "{gap:?}");
    }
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

    // a NEW passphrase needs at least PASSPHRASE_MIN characters, while older shorter ones still derive and restore
    assert_eq!(words::PASSPHRASE_MIN, 10);
    for short in ["x", "pp", " ", "TREZOR", "123456789", "äöüäöüäöü"] {
        assert!(words::new_passphrase_ok(short).unwrap_err().contains("at least 10"));
        assert!(Keys::generate(Some(short)).unwrap_err().contains("at least 10"));
        assert!(words::passphrase_ok(short).is_ok());
        assert!(words::secret_with_passphrase(&[0u8; 32], short).is_ok());
        assert!(Keys::from_words(&[0u8; 32], Some(short)).is_ok());
    }
    assert!(words::new_passphrase_ok("").unwrap_err().contains("empty"));
    assert!(Keys::generate(Some("")).unwrap_err().contains("empty"));
    assert!(words::new_passphrase_ok("ÄÖÜäöüßéèê").is_ok());
    assert!(Keys::generate(Some("ÄÖÜäöüßéèê")).unwrap().has_passphrase());
    assert!(Keys::generate(None).is_ok());
    assert!(words::new_passphrase_ok(&"a".repeat(256)).is_ok());
    assert!(words::new_passphrase_ok(&"a".repeat(257)).unwrap_err().contains("256"));
    assert!(Keys::generate(Some(&"a".repeat(257))).unwrap_err().contains("256"));

    // fixed golden vectors generated on unmodified 5e404a7 (lengths 1..=9, spaces, NFC/NFD, NFKD)
    const LEGACY_VECTORS: &[(&str, &str, &str)] = &[
        ("x", "b68516a1ffd5c181bd7719dac560a84c5e75cf1fe0280a50ea5fde87793ce702", "goose1nl3adz5gqklxa0fs4gxp9paysq5u3uvylflcfval6zg3709vwllqw9v9fl"),
        (" ", "962bbf87cda1c5b44a277206393bc99078365cc12cf97fc271f454a4c1768d73", "goose1fxzldmhefyddpqu3wkhz2j0fqsj2csxkwwmqg0ur2utndrf86qesf5jzh4"),
        ("pp", "0068ff0b531c611ab82306d1676674a47b2cb46468a2d57e61a3365686398c1f", "goose19j9srqd98l4lu5rwgrczsz3vx5v5u3c3cppdxes3mx53vhm543jqn6qw0k"),
        ("123", "c599dbd451cff8538506a9f524d0240ba1569db950ad045a57feed81790190bf", "goose1p7f6ar6a6z6zw2xdt960mfcqqtsyqg0p3dfhevgnefetc3ang2hq3h498h"),
        ("1234", "d4b111aa421329934fa2484ed7a4f5beb77bfff96afa8b6b1e07b2e0e95cdec0", "goose1tdk8pnq2lt45q6s2aj8ltek672y5vvtvaqajnhp5xjqctq3eql5slqeqw0"),
        ("12345", "6a68d28051b6bcb29001fa61c9d1300ca863d792df0bce57da3cd179ab3d0352", "goose1g4rhd0sfl5tqzpn0gzvae4882823ypcd0nw0fwclkjkyzg6xe65sm74c20"),
        ("TREZOR", "a83f881e47bd274d61ab054b4c7c40308409c254d4cf5103529bedd7c347f307", "goose1j0e0ygsq764z3ct2m5zgepyr70ngl026c2vt2kr2ktgt6jpn5sqstxhlt8"),
        ("g\u{00fc}nther", "f3120e0dd0bcf2deee4062ba75765bacf2b80df8fc54742cb999f9917f6d40eb", "goose1wfssuyccz94l9rmn5gn4slmtg795gptnjardpahjfp0ah00csj2sarfz6c"),
        ("gu\u{0308}nther", "f3120e0dd0bcf2deee4062ba75765bacf2b80df8fc54742cb999f9917f6d40eb", "goose1wfssuyccz94l9rmn5gn4slmtg795gptnjardpahjfp0ah00csj2sarfz6c"),
        ("12345678", "2ebaa393bccda827d91c45a4beea33bbc1e2d58f7c14a8282b46d4624d1ef5c6", "goose1fhz6uwpy0eh5gmeeve2z3uzyarkmrjjwelc2yp86t70gm2vnqfjqyj2fmd"),
        ("123456789", "caa4db77811175bd88e9bc13729fccdd9ca517374882509a6858503336ae03c0", "goose1f2wjsmy45pa9mwe2zmmgjhrtux9p0rttu7dz0jls4shwnktv75csqeshrk"),
        ("\u{fb01}sh", "6b69e1dc704b319c1fd9ad37c55fad0d5bbb4744a526cf2e7a6669b63c9a12a6", "goose18cel0ts5p0czyptajwwrmq3s6qg0zx8hmpk8f04e836ncr9kufms4ypav0"),
        ("fish", "6b69e1dc704b319c1fd9ad37c55fad0d5bbb4744a526cf2e7a6669b63c9a12a6", "goose18cel0ts5p0czyptajwwrmq3s6qg0zx8hmpk8f04e836ncr9kufms4ypav0"),
        (" a ", "a7c756866b6d5c901250378aec2088fe2efd9be98379a8fb6d0427ee233a8687", "goose1yf6468t9smdptsqlc2n3d7u348vmgx4hy65gvyhh8ps9x3ulctxswyx7s7"),
    ];
    for &(pp, want_sec, want_addr) in LEGACY_VECTORS {
        let lk = Keys::from_words(&[7u8; 32], Some(pp)).unwrap();
        assert_eq!(goose_rules::codec::to_hex(lk.secret()), want_sec, "{pp:?}");
        assert_eq!(lk.address(), want_addr, "{pp:?}");
    }
    // pinned 5e404a7 key file combining legacy 5-char password ("short") and 1-char passphrase ("x")
    const LEGACY_KF: &str = "{\n  \"file\": \"goosecoin-3 key\",\n  \"version\": 1,\n  \"net\": \"goosecoin-3-test\",\n  \"addr\": \"goose1nl3adz5gqklxa0fs4gxp9paysq5u3uvylflcfval6zg3709vwllqw9v9fl\",\n  \"protected\": true,\n  \"kdf\": {\n    \"name\": \"argon2id\",\n    \"m_kib\": 65536,\n    \"t\": 3,\n    \"p\": 1,\n    \"salt\": \"59bc9d4aee2f772819021d1adc7f6a73\"\n  },\n  \"cipher\": \"xchacha20poly1305\",\n  \"nonce\": \"08cb6f75262e831e20d005ed4a5c7ffeaf3ec33c99f5b57a\",\n  \"sealed\": \"b44a543ee8b8f57db972eb2e610a83cad250e323cf3d438391192d48533eaee037cbf44934a08ea618ca0c24e109895f0bf259b38fd8e2303ccf43e90101cfa9bd656bee7ffb7b13216d172cf7868a9f\",\n  \"passphrase\": true\n}\n";
    let (lh, lk) = keyfile::open(LEGACY_KF, Some(b"short")).unwrap();
    assert!(lh.protected && lh.passphrase);
    assert_eq!(lk.address(), "goose1nl3adz5gqklxa0fs4gxp9paysq5u3uvylflcfval6zg3709vwllqw9v9fl");
    let proof = goose_wallet::message::sign(&lk, "legacy ok").unwrap();
    assert_eq!(goose_wallet::message::verify(&proof).unwrap().address, lk.address());
    let p = params("goosecoin-3-test").unwrap();
    let (txid, raw_tx) = send::build_send(&p, &lk, [2u8; 32], 1_000_000, p.min_fee, 0).unwrap();
    let tx = decode_tx(&p, 1, &raw_tx).unwrap();
    assert_eq!(tx.txid(&p), txid);
    let Tx::Send(s) = tx else { panic!("not a send") };
    let mut msg = p.chain_id().to_vec();
    msg.extend_from_slice(&s.core());
    assert!(crypto::verify(&lk.pk, &msg, &p.ctx_tx, &s.sig));

    // Rust White_Space splitting on 24 words: U+0085 splits (U+FEFF: pasted_words_may_carry_the_invisible_mark)
    let nel = k.words().replace(' ', "\u{0085}");
    assert_eq!(*words::from_words(&nel).unwrap(), [0u8; 32]);
}

/// Words pasted from an editor or read from a saved file can carry the invisible U+FEFF. It is a blank, as on the
/// wallet's screens (ui/app.js) and in the web wallet (wallet-core.js): the same pasted text gives the same wallet
/// everywhere. A passphrase is never cleaned this way (passphrases.json has one that begins with U+FEFF).
#[test]
fn pasted_words_may_carry_the_invisible_mark() {
    let w = words::to_words(&[0u8; 32]); // BIP-39's own vector
    for (place, pasted) in [
        ("at the start", format!("\u{feff}{}", *w)),
        ("at the end", format!("{}\u{feff}", *w)),
        ("between two words", w.replacen(' ', "\u{feff}", 1)),
        ("among blanks", w.replacen(' ', " \u{feff} ", 1)),
        ("everywhere", format!("\u{feff}{}\u{feff}", w.replace(' ', "\u{feff}"))),
    ] {
        assert_eq!(words::from_words(&pasted).map(|s| *s), Ok([0u8; 32]), "{place}");
    }
    // inside a word it breaks the word in two, as it always did on the screens: 25 words are refused
    let broken = w.replacen("art", "a\u{feff}rt", 1);
    assert_eq!(words::from_words(&broken).unwrap_err(), "24 words are needed, not 25");
}

/// Passphrases as 1.0.5 takes them, the short and the odd ones too: each still gives the same key, and so does a key
/// file sealed with a password shorter than a new one may be. The web wallet checks the same file.
#[test]
fn every_older_passphrase_still_gives_the_same_key() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../../web/tests/vectors/passphrases.json");
    let v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let bytes: [u8; 32] = goose_rules::codec::from_hex(v["words_bytes"].as_str().unwrap()).unwrap().try_into().unwrap();
    for c in v["passphrases"].as_array().unwrap() {
        let k = Keys::from_words(&bytes, c["passphrase"].as_str()).unwrap();
        assert_eq!(goose_rules::codec::to_hex(k.secret()), c["secret"], "{c}");
        assert_eq!(k.address(), c["addr"].as_str().unwrap(), "{c}");
    }
    let f = &v["keyfile"];
    let (_, k) = keyfile::open(f["file"].as_str().unwrap(), f["password"].as_str().map(str::as_bytes)).unwrap();
    assert_eq!(k.address(), f["addr"].as_str().unwrap());
    assert!(k.has_passphrase() && *words::from_words(&k.words()).unwrap() == bytes);
}

#[test]
fn passphrase_limits_count_scalars_and_utf8_bytes() {
    let astral = "\u{1f600}";
    assert!(words::new_passphrase_ok(&astral.repeat(9)).unwrap_err().contains("at least 10"));
    assert!(words::new_passphrase_ok(&astral.repeat(10)).is_ok());
    assert!(words::new_passphrase_ok(&astral.repeat(64)).is_ok());
    let too_long = astral.repeat(64) + "x";
    assert!(words::passphrase_ok(&too_long).unwrap_err().contains("256 bytes"));
    assert!(words::new_passphrase_ok(&too_long).unwrap_err().contains("256 bytes"));
}

#[test]
fn cli_requires_ten_passphrase_characters_only_for_new_wallets() {
    use std::io::Write;
    use std::process::{Command, Stdio};

    let dir = std::env::temp_dir().join(format!("goose-cli-passphrase-{}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    let run = |command: &str, name: &str, input: &str| {
        let mut child = Command::new(env!("CARGO_BIN_EXE_goosewallet"))
            .arg("--file")
            .arg(dir.join(name))
            .args([command, "--passphrase", "--no-password"])
            .env_remove("GOOSE_WALLET_PASSPHRASE")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child.stdin.take().unwrap().write_all(input.as_bytes()).unwrap();
        child.wait_with_output().unwrap()
    };

    let entropy = [7u8; 32];
    let words = words::to_words(&entropy);
    let restored = run("restore", "restored.key", &format!("{}\nx\n", words.as_str()));
    assert!(restored.status.success(), "CLI refused a legacy short passphrase on restore");
    let response: serde_json::Value = serde_json::from_slice(&restored.stdout).unwrap();
    let expected = Keys::from_words(&entropy, Some("x")).unwrap().address();
    assert!(response["address"] == expected, "CLI restore returned the wrong address");

    let refused = run("new", "short.key", "123456789\n");
    assert!(!refused.status.success(), "CLI accepted nine passphrase characters");
    let response: serde_json::Value = serde_json::from_slice(&refused.stdout).expect("CLI refusal is not JSON");
    assert!(
        response["error"] == "a passphrase needs at least 10 characters: a short one can be guessed quickly if the 24 words are found",
        "CLI did not return the short-passphrase error"
    );
    assert!(!dir.join("short.key").exists(), "CLI wrote a key file for a refused passphrase");

    let created = run("new", "created.key", "1234567890\n");
    assert!(created.status.success(), "CLI refused ten passphrase characters");
    assert!(dir.join("created.key").is_file(), "CLI did not write the new key file");
    std::fs::remove_dir_all(&dir).unwrap();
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
    // a new password for the same key takes the old file's place, also over a side file left by a cut-short write
    std::fs::write(dir.join("wallet.key.goosecoin-new"), "junk").unwrap();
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
    // no side file is left behind
    assert!(!dir.join("wallet.key.goosecoin-new").exists());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(&f).unwrap().permissions().mode() & 0o777, 0o600);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// A folder that lets files in but cannot be opened, so not flushed either: the key file in it is made and sealed again
/// all the same, and nothing else is left there.
#[cfg(unix)]
#[test]
fn a_folder_that_cannot_be_flushed_keeps_its_key_file() {
    use std::os::unix::fs::PermissionsExt;
    let dir = std::env::temp_dir().join(format!("goose3-unread-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mode = |m: u32| std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(m)).unwrap();
    let f = dir.join("wallet.key");
    let k = Keys::from_secret(&secret(7));
    let new = keyfile::seal(&k, "goosecoin-3-test", Some(b"new")).unwrap();
    mode(0o300);
    let made = keyfile::write_new(&f, &keyfile::seal(&k, "goosecoin-3-test", Some(b"old")).unwrap());
    let again = keyfile::write_new(&f, "another");
    let sealed = keyfile::replace(&f, &new);
    mode(0o700);
    assert_eq!((made, sealed), (Ok(()), Ok(())));
    assert!(again.unwrap_err().contains("never overwritten"));
    assert_eq!(std::fs::read_to_string(&f).unwrap(), new);
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1, "no side file is left behind");
    let _ = std::fs::remove_dir_all(&dir);
}

/// Windows refuses a rename over a file that another program has open without sharing its deletion, as a virus scan
/// does for a moment: that is waited out. One that never lets go ends in words, with the old key file as it was.
#[cfg(windows)]
#[test]
fn a_key_file_that_is_held_open_for_a_moment_is_still_sealed_again() {
    use std::os::windows::fs::OpenOptionsExt;
    let dir = std::env::temp_dir().join(format!("goose3-rekey-held-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let f = dir.join("wallet.key");
    let k = Keys::from_secret(&secret(7));
    keyfile::write_new(&f, &keyfile::seal(&k, "goosecoin-3-test", Some(b"old")).unwrap()).unwrap();
    let new = keyfile::seal(&k, "goosecoin-3-test", Some(b"new")).unwrap();
    // others may read and write it meanwhile (1, 2), not delete it or rename over it (4)
    let hold = || std::fs::OpenOptions::new().read(true).share_mode(1 | 2).open(&f).unwrap();

    let held = hold();
    let before = std::fs::read_to_string(&f).unwrap();
    assert!(keyfile::replace(&f, &new).unwrap_err().contains("cannot write the key file"));
    assert_eq!(std::fs::read_to_string(&f).unwrap(), before, "the old key file is as it was");
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1, "no side file is left behind");
    drop(held);

    let held = hold();
    let scan = std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(300));
        drop(held);
    });
    keyfile::replace(&f, &new).unwrap();
    scan.join().unwrap();
    assert!(keyfile::open(&std::fs::read_to_string(&f).unwrap(), Some(b"new")).is_ok());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn saving_a_key_file_leaves_the_files_beside_it_alone() {
    let dir = std::env::temp_dir().join(format!("goose3-beside-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let k = Keys::from_secret(&secret(7));
    let seal = |pw: &[u8]| keyfile::seal(&k, "goosecoin-3-test", Some(pw)).unwrap();
    // somebody's own files, next to a key file with an ending and one without
    let own = ["a.new", "a.key.new", "wallet.new"].map(|n| dir.join(n));
    for o in &own {
        std::fs::write(o, "somebody's own file").unwrap();
    }
    let kept = |when: &str| {
        for o in &own {
            assert_eq!(std::fs::read_to_string(o).ok().as_deref(), Some("somebody's own file"), "{} {when}", o.display());
        }
    };
    for f in ["a.key", "wallet"].map(|n| dir.join(n)) {
        keyfile::write_new(&f, &seal(b"old")).unwrap();
        kept("after a new key file");
        keyfile::replace(&f, &seal(b"new")).unwrap();
        kept("after a new password");
    }
    // the side file's own name is refused for a key file, so the next save beside it has no key to delete
    // nor in capitals, or with a dot or a blank at the end: Windows takes them all for the same name
    for name in ["a.key.goosecoin-new", "a.key.GOOSECOIN-NEW", "a.key.goosecoin-new.", "a.key.goosecoin-new. "] {
        let e = keyfile::write_new(&dir.join(name), &seal(b"old")).expect_err(name);
        assert!(e.contains("another name"), "{name}: {e}");
    }
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 5);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn an_empty_key_file_name_is_refused_and_nothing_is_deleted() {
    let dir = std::env::temp_dir().join(format!("goose3-noname-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    // the side file name of an empty path, in the program's own folder
    let own = dir.join(keyfile::side_file(std::path::Path::new("")));
    std::fs::write(&own, "somebody's own file").unwrap();
    let o = std::process::Command::new(env!("CARGO_BIN_EXE_goosewallet"))
        .args(["--file", "", "--no-password", "new"])
        .current_dir(&dir)
        .output()
        .unwrap();
    assert!(!o.status.success());
    let said = format!("{}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
    assert!(said.contains("needs a name"), "{said}");
    assert_eq!(std::fs::read_to_string(&own).unwrap(), "somebody's own file");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_key_file_may_itself_be_called_new() {
    let dir = std::env::temp_dir().join(format!("goose3-dotnew-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let k = Keys::from_secret(&secret(7));
    let f = dir.join("x.new");
    let opens = |pw: &[u8]| keyfile::open(&std::fs::read_to_string(&f).unwrap(), Some(pw)).unwrap().1.addr == k.addr;
    keyfile::write_new(&f, &keyfile::seal(&k, "goosecoin-3-test", Some(b"old")).unwrap()).unwrap();
    assert!(opens(b"old"));
    keyfile::replace(&f, &keyfile::seal(&k, "goosecoin-3-test", Some(b"new")).unwrap()).unwrap();
    assert!(opens(b"new"));
    // the key file is the only file there
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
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
