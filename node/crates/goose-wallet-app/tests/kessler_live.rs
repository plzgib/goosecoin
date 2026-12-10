//! A live check of linking by itself against kesslerathome.org, run by hand on a PC whose wallet is signed in
//! to Kessler@Home (never in CI: it is ignored, and it needs `GOOSE_LIVE_CODE`, the wallet's own public code).
//!
//! It reads the account key from the wallet's own BOINC account file, as the wallet's team join does, holds it in
//! `Zeroizing` memory and never prints it. When the name already ends in the code, it takes the code out
//! and lets `auto_link` put it back, so the name ends as it began. Run:
//! `GOOSE_LIVE_CODE=[goose:...] cargo test -p goose-wallet-app --test kessler_live -- --ignored --nocapture`

use goose_wallet_app::{account, kessler};
use zeroize::Zeroizing;

fn key() -> Zeroizing<String> {
    let dir = std::env::var_os("LOCALAPPDATA").expect("Windows only: LOCALAPPDATA");
    let file = std::path::PathBuf::from(dir)
        .join("GOOSECOIN-3")
        .join("science")
        .join(format!("account_{}.xml", kessler::HOST));
    let text = Zeroizing::new(std::fs::read_to_string(file).expect("the wallet is not signed in to Kessler@Home"));
    let i = text.find("<authenticator>").expect("no key in the account file") + "<authenticator>".len();
    let j = text[i..].find("</authenticator>").expect("broken account file") + i;
    let k = Zeroizing::new(text[i..j].trim().to_string());
    assert!(kessler::is_key(&k), "the account file is not one the wallet understands");
    k
}

#[test]
#[ignore]
fn live_auto_link_round_trip() {
    let code = std::env::var("GOOSE_LIVE_CODE").expect("set GOOSE_LIVE_CODE to the wallet's code");
    assert!(code.starts_with("[goose:") && code.ends_with(']'));
    let (web, key) = (kessler::Site, key());
    let first = kessler::account_info(&web, &key).unwrap();
    println!("user {} is named {:?}", first.id, first.name);
    let tail = format!(" {code}");
    if let Some(bare) = first.name.strip_suffix(&tail) {
        kessler::set_name(&web, &key, bare).unwrap();
        println!("took the code out: {:?}", kessler::account_info(&web, &key).unwrap().name);
    }
    let id = account::auto_link(&web, &key, &code, 0, &std::sync::atomic::AtomicBool::new(false)).unwrap();
    let last = kessler::account_info(&web, &key).unwrap();
    println!("auto_link: user {id}, named {:?}", last.name);
    assert_eq!(id, first.id);
    assert!(last.name.contains(&code));
    if first.name.ends_with(&tail) {
        assert_eq!(last.name, first.name, "the name ends as it began");
    }
}
