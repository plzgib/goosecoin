//! goosewallet: the wallet core on the command line, one JSON object per answer, so any UI layer
//! (the wallet's screens, a script) can sit on top of it.
//!
//!     goosewallet --file F [--net NET] new [--no-password] [--passphrase]      a new key; shows the 24 words once
//!     goosewallet --file F [--net NET] restore [--no-password] [--passphrase]  the key from 24 words (stdin)
//!     goosewallet --file F address                              the address (no password needed)
//!     goosewallet --file F words                                the 24 words again
//!     goosewallet --file F --node URL balance
//!     goosewallet --file F --node URL send TO AMOUNT [--fee AMOUNT] [--nonce N]
//!     goosewallet --file F signin POOL_NAME [--hours N]         a sign-in for --join-pool
//!     goosewallet --file F sign-message TEXT                    a signed message (proof of holding the address)
//!     goosewallet verify-message [PROOF_FILE]                   checks a signed message (stdin without a file); no key file
//!
//! A wallet for a test node takes the node's --test-param and --genesis-time flags (goosecoin-3-test).
//!
//! --passphrase (advanced, off by default) adds a BIP-39 passphrase to the words: the words alone
//! then restore nothing, and a forgotten passphrase means the wallet is lost for good. A new
//! wallet requires at least 10 characters (Unicode scalar values, up to 256 UTF-8 bytes); restoring
//! an older wallet still accepts any non-empty passphrase up to 256 bytes. A screen that offers it
//! asks for the passphrase twice and says so plainly before the wallet is made.
//!
//! On stdin, one per line and in this order: the 24 words (restore), the passphrase (with
//! --passphrase, unless GOOSE_WALLET_PASSPHRASE is set), the password (unless GOOSE_WALLET_PASSWORD
//! is set or --no-password). Amounts are
//! in GOOSE ("1.5"); answers give base units as decimal strings and GOOSE as text.

use std::io::{BufRead, Read};
use std::path::PathBuf;

use serde_json::{json, Value};
use zeroize::Zeroizing;

use goose_wallet::{addr, keyfile, keys::Keys, message, node::NodeClient, params_for, send, signin, words};

const USAGE: &str = "usage: goosewallet --file FILE [--net NET] [--node URL] COMMAND ...
commands: new [--no-password] [--passphrase] | restore [--no-password] [--passphrase] | address | words | balance |
          send TO AMOUNT [--fee AMOUNT] [--nonce N] | signin POOL_NAME [--hours N] | sign-message TEXT
       goosewallet verify-message [PROOF_FILE]   (no --file: reads the proof from PROOF_FILE or stdin)
a test node's chain: [--test-param NAME=N]... (goosecoin-3-test) [--genesis-time SECONDS] (goosecoin-3-test, goosecoin-main-rehearsal)";

const PASSPHRASE_WARNING: &str = "a passphrase: the 24 words restore this wallet only with the same passphrase, \
and nobody can recover a forgotten one; forgetting it means losing access for good";

struct Args {
    file: Option<PathBuf>,
    net: String,
    node: Option<String>,
    no_password: bool,
    passphrase: bool,
    fee: Option<String>,
    nonce: Option<u64>,
    hours: u64,
    test_param: Vec<String>,
    genesis_time: Option<i128>,
    rest: Vec<String>,
}

fn parse(argv: &[String]) -> Result<Args, String> {
    let mut a = Args {
        file: None,
        net: "goosecoin-3-test".into(),
        node: None,
        no_password: false,
        passphrase: false,
        fee: None,
        nonce: None,
        hours: 6,
        test_param: vec![],
        genesis_time: None,
        rest: vec![],
    };
    let mut i = 0;
    let mut net_given = false;
    while i < argv.len() {
        let f = argv[i].as_str();
        let mut val = || -> Result<String, String> {
            i += 1;
            argv.get(i).cloned().ok_or(format!("{f} wants a value"))
        };
        match f {
            "--file" => a.file = Some(PathBuf::from(val()?)),
            "--net" => {
                a.net = val()?;
                net_given = true;
            }
            "--node" => a.node = Some(val()?),
            "--no-password" => a.no_password = true,
            "--passphrase" => a.passphrase = true,
            "--fee" => a.fee = Some(val()?),
            "--nonce" => {
                if a.nonce.is_some() {
                    return Err("--nonce may only be given once".to_string());
                }
                a.nonce = Some(
                    val()?
                        .parse()
                        .map_err(|_| "--nonce wants a whole number".to_string())?,
                )
            }
            "--test-param" => a.test_param.push(val()?),
            "--genesis-time" => {
                a.genesis_time = Some(
                    val()?
                        .parse()
                        .map_err(|_| "--genesis-time wants seconds since 1970".to_string())?,
                )
            }
            "--hours" => a.hours = val()?.parse().map_err(|_| "--hours wants a whole number".to_string())?,
            "-h" | "--help" => return Err(USAGE.into()),
            s if s.starts_with("--") => return Err(format!("unknown flag {s:?}\n{USAGE}")),
            s => a.rest.push(s.to_string()),
        }
        i += 1;
    }
    if !net_given {
        a.net = String::new(); // from the key file, or goosecoin-3-test for a new one
    }
    if a.nonce.is_some() && a.rest.first().map(String::as_str) != Some("send") {
        return Err("--nonce is only for send".to_string());
    }
    Ok(a)
}

/// The shortest password for a NEW key file, as in the wallet app (`PASSWORD_MIN` there). Opening an older, shorter
/// one still works.
const PASSWORD_MIN: usize = 10;

fn too_short() -> String {
    format!("a password needs at least {PASSWORD_MIN} characters: a short one is easy to guess, and a copy of the key file can end up in a synced folder (or use --no-password)")
}

struct Input {
    stdin: std::io::StdinLock<'static>,
}

impl Input {
    fn line(&mut self, what: &str) -> Result<Zeroizing<String>, String> {
        let mut l = Zeroizing::new(String::new());
        if !self.stdin.read_line(&mut l).is_ok_and(|n| n > 0) {
            return Err(format!("{what} was expected on stdin"));
        }
        let end = l.trim_end_matches(['\r', '\n']).len();
        l.truncate(end);
        Ok(l)
    }

    fn password(&mut self) -> Result<Zeroizing<String>, String> {
        match std::env::var("GOOSE_WALLET_PASSWORD") {
            Ok(p) => {
                std::env::remove_var("GOOSE_WALLET_PASSWORD");
                Ok(Zeroizing::new(p))
            }
            Err(std::env::VarError::NotUnicode(_)) => {
                std::env::remove_var("GOOSE_WALLET_PASSWORD");
                self.line("the password")
            }
            Err(std::env::VarError::NotPresent) => self.line("the password"),
        }
    }

    fn passphrase(&mut self, wanted: bool, is_new: bool) -> Result<Option<Zeroizing<String>>, String> {
        if !wanted {
            return Ok(None);
        }
        let p = match std::env::var("GOOSE_WALLET_PASSPHRASE") {
            Ok(p) => {
                std::env::remove_var("GOOSE_WALLET_PASSPHRASE");
                Zeroizing::new(p)
            }
            Err(std::env::VarError::NotUnicode(_)) => {
                std::env::remove_var("GOOSE_WALLET_PASSPHRASE");
                self.line("the passphrase")?
            }
            Err(std::env::VarError::NotPresent) => self.line("the passphrase")?,
        };
        if is_new
            && p.chars().any(|c| c.is_control() || matches!(c, '\u{feff}' | '\u{200b}'..='\u{200d}' | '\u{2060}'))
        {
            return Err("the passphrase contains an invisible or control character; check the input and try again".into());
        }
        if is_new {
            words::new_passphrase_ok(&p)?;
        } else {
            words::passphrase_ok(&p)?;
        }
        Ok(Some(p))
    }
}

fn verify_message(a: &Args) -> Result<Value, String> {
    let proof = match &a.rest[1..] {
        [] => std::io::read_to_string(std::io::stdin().lock().take(MAX_PROOF)).map_err(|e| e.to_string())?,
        [f] => std::io::read_to_string(
            std::fs::File::open(f)
                .map_err(|e| format!("cannot read {f}: {e}"))?
                .take(MAX_PROOF),
        )
        .map_err(|e| format!("cannot read {f}: {e}"))?,
        _ => return Err(USAGE.into()),
    };
    let v = message::verify(&proof)?;
    Ok(json!({"ok": true, "address": v.address, "hex": goose_rules::codec::to_hex(&v.addr), "message": v.message}))
}

/// A proof is about 5 KB; a bigger input is not read further.
const MAX_PROOF: u64 = 64 * 1024;

fn run(a: Args) -> Result<Value, String> {
    if a.rest.first().map(String::as_str) == Some("verify-message") {
        return verify_message(&a);
    }
    let file = a.file.clone().ok_or(format!("--file is required\n{USAGE}"))?;
    let mut inp = Input {
        stdin: std::io::stdin().lock(),
    };
    let cmd = a.rest.first().map(String::as_str).ok_or(USAGE.to_string())?;
    let create = |keys: Keys, inp: &mut Input| -> Result<Value, String> {
        let net = if a.net.is_empty() {
            "goosecoin-3-test".to_string()
        } else {
            a.net.clone()
        };
        params_for(&net, &a.test_param, a.genesis_time)?;
        let pw = if a.no_password { None } else { Some(inp.password()?) };
        if pw.as_ref().is_some_and(|p| p.chars().count() < PASSWORD_MIN) {
            return Err(too_short());
        }
        let text = keyfile::seal(&keys, &net, pw.as_ref().map(|p| p.as_bytes()))?;
        keyfile::write_new(&file, &text)?;
        let mut warnings = vec![];
        if pw.is_none() {
            warnings.push("no password: anyone who can read this file can spend from it");
        }
        if keys.has_passphrase() {
            warnings.push(PASSPHRASE_WARNING);
        }
        Ok(
            json!({"ok": true, "net": net, "address": keys.address(), "protected": pw.is_some(),
                  "passphrase": keys.has_passphrase(), "warnings": warnings}),
        )
    };
    match cmd {
        "new" => {
            let pp = inp.passphrase(a.passphrase, true)?;
            let keys = Keys::generate(pp.as_ref().map(|p| p.as_str()))?;
            let w = keys.words();
            let mut v = create(keys, &mut inp)?;
            v["words"] = Value::from(w.as_str()); // shown once: write them down
            return Ok(v);
        }
        "restore" => {
            let w = inp.line("the 24 words")?;
            let s = words::from_words(&w)?;
            let pp = inp.passphrase(a.passphrase, false)?;
            return create(Keys::from_words(&s, pp.as_ref().map(|p| p.as_str()))?, &mut inp);
        }
        _ => {}
    }
    let text = std::fs::read_to_string(&file).map_err(|e| format!("cannot read {}: {e}", file.display()))?;
    let head = keyfile::read_head(&text)?;
    if !a.net.is_empty() && a.net != head.net {
        return Err(format!("the key file is for {}, not {}", head.net, a.net));
    }
    let p = params_for(&head.net, &a.test_param, a.genesis_time)?;
    if cmd == "address" {
        return Ok(json!({"ok": true, "net": head.net, "address": head.addr,
                          "hex": addr::decode(&head.addr).map(|x| goose_rules::codec::to_hex(&x)), "protected": head.protected,
                          "passphrase": head.passphrase}));
    }
    let pw = if head.protected { Some(inp.password()?) } else { None };
    let (_, keys) = keyfile::open(&text, pw.as_ref().map(|p| p.as_bytes()))?;
    let coin = p.coin;
    let node = || -> Result<NodeClient, String> {
        let n = NodeClient::new(a.node.as_deref().ok_or("--node is required for this command")?, &p)?;
        n.status()?;
        Ok(n)
    };
    match (cmd, &a.rest[1..]) {
        ("words", []) => Ok(
            json!({"ok": true, "words": keys.words().as_str(), "passphrase": keys.has_passphrase(),
                                   "warnings": if keys.has_passphrase() { vec![PASSPHRASE_WARNING] } else { vec![] }}),
        ),
        ("balance", []) => {
            let n = node()?;
            let acc = n.account(&keys.addr)?;
            Ok(
                json!({"ok": true, "address": keys.address(), "balance": acc.balance.to_string(),
                      "goose": send::show_amount(acc.balance, coin), "nonce": acc.nonce.to_string(),
                      "account": Value::Object(acc.raw)}),
            )
        }
        ("send", [to, amount]) => {
            let to = addr::decode(to).ok_or(format!("{to:?} is not a goose1 address"))?;
            let amount = send::parse_amount(amount, coin)?;
            let fee = match &a.fee {
                None => p.min_fee,
                Some(f) => send::parse_amount(f, coin)?,
            };
            let n = node()?;
            let acc = n.account(&keys.addr)?;
            if let Some(expected_nonce) = a.nonce {
                if acc.nonce != expected_nonce {
                    return Err(format!(
                        "the node says this send would be refused: nonce_changed (expected {expected_nonce}, got {})",
                        acc.nonce
                    ));
                }
            }
            let q = n.quote(&keys.addr, amount, fee)?;
            if q.get("enough") != Some(&Value::Bool(true)) {
                let code = q.get("code").and_then(Value::as_str).unwrap_or("?");
                return Err(format!("the node says this send would be refused: {code}"));
            }
            let (txid, raw) = send::build_send(&p, &keys, to, amount, fee, acc.nonce)?;
            let r = n.post_tx(&raw)?;
            Ok(
                json!({"ok": r.get("ok") == Some(&Value::Bool(true)), "id": goose_rules::codec::to_hex(&txid),
                      "status": r.get("status"), "code": r.get("code"), "to": addr::encode(&to),
                      "amount": amount.to_string(), "fee": fee.to_string(), "nonce": acc.nonce.to_string()}),
            )
        }
        ("signin", [name]) => {
            if !(1..=signin::MAX_HOURS).contains(&a.hours) {
                return Err(format!("--hours is 1 to {}", signin::MAX_HOURS));
            }
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_err(|e| e.to_string())?;
            signin::sign_in(&p, &keys, name, now.as_secs() + a.hours * 3600)
        }
        ("sign-message", [text]) => {
            let proof = message::sign(&keys, text)?;
            Ok(json!({"ok": true, "address": keys.address(), "message": text, "proof": proof}))
        }
        _ => Err(USAGE.into()),
    }
}

#[cfg(test)]
mod nonce_tests {
    use super::parse;

    fn argv(xs: &[&str]) -> Vec<String> {
        xs.iter().map(|s| (*s).to_string()).collect()
    }

    #[test]
    fn nonce_flag_requires_single_send_command() {
        let ok = parse(&argv(&["--nonce", "7", "send", "goose1abc", "1"])).unwrap();
        assert_eq!(ok.nonce, Some(7));

        let dup = parse(&argv(&["--nonce", "1", "--nonce", "2", "send", "goose1abc", "1"]))
            .err()
            .expect("duplicate --nonce should fail");
        assert!(dup.contains("only be given once"), "{dup}");

        let wrong_cmd = parse(&argv(&["--nonce", "1", "balance"]))
            .err()
            .expect("--nonce on balance should fail");
        assert!(wrong_cmd.contains("only for send"), "{wrong_cmd}");

        let bad_num = parse(&argv(&["--nonce", "nope", "send", "goose1abc", "1"]))
            .err()
            .expect("non-numeric --nonce should fail");
        assert!(bad_num.contains("whole number"), "{bad_num}");
    }
}

fn main() {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let r = parse(&argv).and_then(run);
    match r {
        Ok(v) => println!("{}", serde_json::to_string_pretty(&v).unwrap()),
        Err(e) => {
            println!("{}", json!({"ok": false, "error": e}));
            std::process::exit(1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_short_password_words_name_the_floor() {
        assert!(too_short().contains("at least 10 characters"));
        assert_eq!(PASSWORD_MIN, 10);
        assert_eq!(words::PASSPHRASE_MIN, 10);
    }
}
