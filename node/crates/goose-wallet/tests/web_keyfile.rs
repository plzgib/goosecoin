//! Key files the web wallet wrote (web/, issue #116) open in this wallet: the same address, the same 24 words,
//! the passphrase flag kept, and a wrong password refused. The files are in web/tests/vectors/web-keyfiles.json.

use goose_wallet::keyfile;
use serde_json::Value;

#[test]
fn web_key_files_open_here() {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../web/tests/vectors/web-keyfiles.json"
    );
    let list: Vec<Value> = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    assert!(list.len() >= 2);
    for v in list {
        let file = v["file"].as_str().unwrap();
        let pw = v["password"].as_str().unwrap().as_bytes();
        let (head, keys) = keyfile::open(file, Some(pw)).unwrap();
        assert_eq!(keys.address(), v["addr"].as_str().unwrap());
        assert_eq!(head.net, "goosecoin-main");
        assert_eq!(keys.has_passphrase(), !v["passphrase"].is_null());
        assert_eq!(keys.words().as_str(), v["words"].as_str().unwrap());
        assert!(keyfile::open(file, Some(b"wrong password 1")).is_err());
    }
}
