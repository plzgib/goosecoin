//! `cargo test` runs the rule vectors too (audit G-78), so a rule change can't look green locally
//! while CI's vector steps fail. Each test runs one of this crate's runners on a vector folder, the
//! same commands as node-ci.yml, and fails if the runner reports any failed vector.

use std::path::PathBuf;
use std::process::Command;

fn spec(dir: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../spec").join(dir)
}

fn run(bin: &str, dir: &str) {
    let folder = spec(dir);
    assert!(folder.is_dir(), "missing vector folder {}", folder.display());
    let out = Command::new(bin).arg(&folder).output().expect("start the runner");
    let text = String::from_utf8_lossy(&out.stdout);
    let tail: Vec<&str> = text.lines().rev().take(20).collect();
    assert!(
        out.status.success(),
        "{bin} {} failed:\n{}\n{}",
        folder.display(),
        tail.into_iter().rev().collect::<Vec<_>>().join("\n"),
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn rules_pass_every_vector() {
    run(env!("CARGO_BIN_EXE_goose-vectors"), "vectors");
}

#[test]
fn node_core_passes_every_vector() {
    run(env!("CARGO_BIN_EXE_core-vectors"), "vectors");
}

// The runner reads the goosecoin-main vectors and does not pass them by accident: one wrong digit fails the vector.
#[test]
fn a_wrong_digit_in_a_goosecoin_main_vector_fails() {
    let dir = std::env::temp_dir().join(format!("goose-vectors-wrong-{}", std::process::id()));
    for sub in ["nets", "chains"] {
        std::fs::create_dir_all(dir.join(sub)).unwrap();
    }
    let failed = |id: &str| {
        let bin = env!("CARGO_BIN_EXE_goose-vectors");
        let out = Command::new(bin).arg(&dir).output().expect("start the runner");
        let text = String::from_utf8_lossy(&out.stdout).into_owned();
        assert!(text.contains("\"summary\""), "{text}");
        text.contains(&format!("\"id\":\"{id}\",\"ok\":false"))
    };
    // the chains use the networks, so the networks come first
    for (file, id, key) in [
        ("nets/goosecoin-main.json", "net/goosecoin-main", "\"chain_id\": \""),
        ("nets/main-values-rounding.json", "net/main-values-rounding", "\"chain_id\": \""),
        ("chains/goosecoin-main-first.jsonl", "chain/goosecoin-main-first", "\"tip\":\""),
        ("chains/main-values-rounding-walk.jsonl", "chain/main-values-rounding-walk", "\"state_root\":\""),
    ] {
        let mut text = std::fs::read_to_string(spec("vectors").join(file)).unwrap();
        std::fs::write(dir.join(file), &text).unwrap();
        assert!(!failed(id), "{id} passes as it is");
        let at = text.find(key).unwrap() + key.len();
        let other = if text[at..].starts_with('0') { "1" } else { "0" };
        text.replace_range(at..at + 1, other);
        std::fs::write(dir.join(file), &text).unwrap();
        assert!(failed(id), "{id} fails with one wrong digit");
        std::fs::copy(spec("vectors").join(file), dir.join(file)).unwrap();
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn rules_pass_every_two_project_vector() {
    run(env!("CARGO_BIN_EXE_goose-vectors"), "vectors-2proj");
}

#[test]
fn node_core_passes_every_two_project_vector() {
    run(env!("CARGO_BIN_EXE_core-vectors"), "vectors-2proj");
}

// Header format 2 (the XMRig layout, issue 159): the vectors are in their own folder so that spec/vectors
// stays byte for byte what it was. No CI workflow step: this test is how CI and a developer run them.
#[test]
fn rules_pass_every_xmrig_header_vector() {
    run(env!("CARGO_BIN_EXE_goose-vectors"), "vectors-xmrig");
}

// The node core reads headers at 194 bytes today; part 3 of issue 159 makes it follow the network's
// format. Until then core-vectors cannot run the format-2 folder: run this with --ignored after part 3.
#[test]
#[ignore = "waits for the node core to follow HEADER_FORMAT (issue 159, part 3)"]
fn node_core_passes_every_xmrig_header_vector() {
    run(env!("CARGO_BIN_EXE_core-vectors"), "vectors-xmrig");
}
