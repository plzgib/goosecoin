//! The language packs (ui/lang/, issue #115): every pack that the list names is there, every line of a pack keeps
//! the tokens of its English (a number `#` or other text `{*}` becomes `{1}`, `{2}`, ... in the same count), and the
//! tray has its words for each pack.

const INDEX: &str = include_str!("../ui/lang/index.js");
const ENGINE: &str = include_str!("../ui/lang/i18n.js");

fn packs() -> Vec<(String, String)> {
    INDEX
        .lines()
        .filter_map(|l| l.trim().strip_prefix("GOOSE_I18N.have('"))
        .map(|l| {
            let code = l.split('\'').next().unwrap().to_string();
            let path = format!("{}/ui/lang/{code}.js", env!("CARGO_MANIFEST_DIR"));
            (
                code,
                std::fs::read_to_string(&path)
                    .unwrap_or_else(|_| panic!("{path}: the list names it, the file is missing")),
            )
        })
        .collect()
}

fn unquote(s: &str) -> String {
    serde_json::from_str::<String>(s).unwrap_or_else(|e| panic!("{s}: {e}"))
}

#[test]
fn every_pack_line_keeps_its_tokens() {
    let packs = packs();
    assert!(packs.iter().any(|(c, _)| c == "zh-CN"));
    for (code, text) in packs {
        assert!(
            text.contains(&format!("GOOSE_I18N.pack('{code}'")),
            "{code}: the pack names itself"
        );
        let mut n = 0;
        for line in text
            .lines()
            .map(str::trim)
            .filter(|l| l.starts_with('"') && l.ends_with("\","))
        {
            let (k, v) = line[..line.len() - 1]
                .split_once("\": \"")
                .unwrap_or_else(|| panic!("{code}: {line}"));
            let (k, v) = (unquote(&format!("{k}\"")), unquote(&format!("\"{v}")));
            // "today ##": a literal # before a number, one number
            let tokens = if k == "today ##" {
                1
            } else {
                k.matches('#').count() + k.matches("{*}").count()
            };
            for i in 1..=tokens {
                assert_eq!(
                    v.matches(&format!("{{{i}}}")).count(),
                    1,
                    "{code}: {k:?} -> {v:?} needs {{{i}}} once"
                );
            }
            assert!(
                !v.contains(&format!("{{{}}}", tokens + 1)),
                "{code}: {k:?} -> {v:?} has a token too many"
            );
            let tag = v
                .char_indices()
                .any(|(i, c)| c == '<' && v[i + 1..].starts_with(|n: char| n.is_ascii_alphabetic() || n == '/'));
            assert!(!tag, "{code}: {k:?}: words, not markup");
            n += 1;
        }
        assert!(n > 1000, "{code}: only {n} lines");
    }
}

#[test]
fn the_tray_and_the_screens_know_the_same_languages() {
    for (code, _) in packs() {
        assert_ne!(
            goose_wallet_app::store::tray_words(&code),
            ("Open", "Quit"),
            "{code}: the tray has no words for it"
        );
        assert!(
            goose_wallet_app::store::language_ok(&code),
            "{code}: the setting would refuse it"
        );
    }
    // the engine never touches the recovery words, addresses or what a person types
    for skip in ["textarea", "input", "[translate=\"no\"]", ".words", ".addr"] {
        assert!(ENGINE.contains(skip), "{skip}");
    }
}

/// Issue 220: what the screens say once an update is installed has its words in every pack, for a wallet that
/// restarts by itself and for one that is open with a password, and no pack still holds the old promise.
#[test]
fn every_pack_has_the_installed_update_sentences() {
    const APP: &str = include_str!("../ui/app.js");
    let said = [
        "The wallet restarts into it when no send is on its way. Mining and science carry on as they were.",
        "Quit the wallet and open it again to finish the update. A wallet with a password does not restart by itself while it is open: the restart would lock it and stop mining.",
        "is installed: the wallet restarts into it when no send is on its way",
        "is installed: quit the wallet and open it again to finish the update",
    ];
    for s in said {
        assert!(APP.contains(s), "the screens no longer say: {s}");
    }
    for (code, text) in packs() {
        for k in said
            .iter()
            .copied()
            .chain(["Version # is installed", "Version {*} is installed and checked."])
        {
            assert!(text.contains(&format!("    \"{k}\": \"")), "{code}: no words for {k:?}");
        }
        assert!(
            text.contains("    \"that version is already installed: it starts the next time the wallet starts\": \""),
            "{code}: the refusal"
        );
        for old in [
            "installed: the wallet restarts into it when no send is on its way\": \"",
            "(mining and science carry on as they were).",
        ] {
            let n = text.matches(old).count();
            assert_eq!(
                n,
                usize::from(old.starts_with("installed: the wallet")),
                "{code}: {old:?}"
            );
        }
    }
}
