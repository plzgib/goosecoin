use std::io::Write;
use std::process::{Command, Stdio};

// No password follows the test input, so even an accepted input stops before writing a file.
fn response(input: &str, via_env: bool) -> String {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_goosewallet"));
    cmd.args(["--file", "unused", "new", "--passphrase"])
        .env_remove("GOOSE_WALLET_PASSWORD")
        .env_remove("GOOSE_WALLET_PASSPHRASE");
    if via_env {
        cmd.env("GOOSE_WALLET_PASSPHRASE", input);
    }
    let mut child = cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
    if !via_env {
        write!(child.stdin.take().unwrap(), "{input}\r\n").unwrap();
    }
    String::from_utf8(child.wait_with_output().unwrap().stdout).unwrap()
}

#[test]
fn cli_rejects_invisible_passphrase_characters_without_echoing_input() {
    for via_env in [false, true] {
        for c in ['\u{feff}', '\u{200b}', '\u{200c}', '\u{200d}', '\u{2060}', '\t', '\r', '\u{7f}', '\u{85}'] {
            let r = response(&format!("example{c}input"), via_env);
            assert!(r.contains("invisible") && r.contains("passphrase") && !r.contains("example"));
        }
        assert!(response(" visible input ", via_env).contains("password was expected"));
    }
}

#[test]
fn cli_restores_legacy_zwj_passphrase() {
    // The 1.0.8 `new` command passed this input through to Keys::generate.
    let passphrase = "test 👩\u{200d}👩\u{200d}👧\u{200d}👦 wallet";
    let original = goose_wallet::keys::Keys::generate(Some(passphrase)).unwrap();
    let words = original.words();
    let dir = std::env::temp_dir().join(format!("goose-cli-zwj-{}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();

    let mut child = Command::new(env!("CARGO_BIN_EXE_goosewallet"))
        .current_dir(&dir)
        .args(["--file", "restored.key", "--net", "goosecoin-3-test", "restore", "--passphrase", "--no-password"])
        .env_remove("GOOSE_WALLET_PASSPHRASE")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    write!(child.stdin.take().unwrap(), "{}\n{passphrase}\n", words.as_str()).unwrap();
    let output = child.wait_with_output().unwrap();
    std::fs::remove_dir_all(&dir).unwrap();

    let response: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert!(output.status.success(), "CLI restore failed: {}", response["error"]);
    assert_eq!(response["address"], original.address());
}
