//! The language packs (ui/lang/, issue #115): every pack that the list names is there, every line of a pack keeps
//! the tokens of its English (a number `#` or other text `{*}` becomes `{1}`, `{2}`, ... in the same count), and the
//! tray has its words for each pack.

const INDEX: &str = include_str!("../ui/lang/index.js");
const ENGINE: &str = include_str!("../ui/lang/i18n.js");
const APP: &str = include_str!("../ui/app.js");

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
fn pool_bar_keys() {
    for (code, text) in packs() {
        for sentence in [
            "The goose pool is not answering.",
            "Your balance may be out of date.",
            "Your balance comes from your own node.",
        ] {
            let key = format!("\"{sentence}\":");
            let mut values = text.lines().filter_map(|line| line.trim().strip_prefix(key.as_str()));
            let value = values.next().unwrap_or_else(|| panic!("{code}: missing {sentence:?}"));
            assert!(values.next().is_none(), "{code}: duplicate {sentence:?}");
            let translation = unquote(value.trim_end_matches(','));
            assert!(!translation.trim().is_empty(), "{code}: empty translation of {sentence:?}");
            assert_ne!(translation.trim(), sentence, "{code}: untranslated {sentence:?}");
        }
    }
}

#[test]
fn faucet_errors_have_exact_entries() {
    let packs = packs();
    assert_eq!(packs.len(), 10);
    for (code, text) in packs {
        for sentence in [
            "another rocket payment is still being confirmed",
            "another rocket payment is still being sent or confirmed",
            "the faucet session changed while checking; refresh status",
            "the wallet could not save the dismissed rocket order",
            "the wallet has no space to safely record another rocket payment",
            "this rocket invoice already has a sent payment",
            "the faucet did not return the rocket payment status",
            "the faucet returned a different rocket invoice",
        ] {
            let key = format!("\"{sentence}\":");
            let mut values = text.lines().filter_map(|line| line.trim().strip_prefix(key.as_str()));
            let value = values.next().unwrap_or_else(|| panic!("{code}: missing {sentence:?}"));
            assert!(values.next().is_none(), "{code}: duplicate {sentence:?}");
            let translation = unquote(value.trim().trim_end_matches(','));
            assert!(!translation.trim().is_empty(), "{code}: empty translation of {sentence:?}");
            assert_ne!(translation.trim(), sentence, "{code}: untranslated {sentence:?}");
        }
    }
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

/// Issue 180: what Send says of a comma it does not guess (1,000) has its words in every pack.
#[test]
fn every_pack_has_the_comma_sentence() {
    let s = "That comma can be read two ways. For thousands leave it out; for decimals add a zero at the end.";
    assert!(
        include_str!("../ui/app.js").contains(s),
        "the screens no longer say: {s}"
    );
    for (code, text) in packs() {
        assert!(text.contains(&format!("    \"{s}\": \"")), "{code}: no words for {s:?}");
    }
}

/// Issue 104: the form for a new Kessler@Home account has its words in every pack, and no pack still says that the
/// wallet makes none.
#[test]
fn every_pack_has_the_new_account_sentences() {
    const APP: &str = include_str!("../ui/app.js");
    const KESSLER: &str = include_str!("../src/kessler.rs");
    for (code, text) in packs() {
        let has = |k: &str| assert!(text.contains(&format!("    \"{k}\": \"")), "{code}: no words for {k:?}");
        for s in [
            "New here? Create an account",
            "Create a Kessler@Home account",
            "Kessler@Home runs the GPU science. The wallet uses the password once to make your account there, then drops it: it is never saved and never logged.",
            "User name (anyone can see it)",
            "Invite code",
            "Create account",
            "Creating your account…",
            "Check the email twice: you need it if you forget the password. The wallet also adds its code to your user name, so that this account pays this wallet for its science. Science stays off until you turn it on.",
            "You can also sign up on Kessler's web site, then sign in here. It asks for this invite code:",
            "Open the sign-up page",
            "I have an account",
            "Fill in all of the fields.",
            "Your Kessler@Home account is ready",
            "Signing in does not turn science on.",
        ] {
            assert!(APP.contains(s), "the screens no longer say: {s}");
            has(s);
        }
        for s in [
            "Kessler@Home knows that email already: sign in instead, or use another email.",
            "Kessler@Home does not take that user name: no quotes, < > or &, and not only digits.",
            "Kessler@Home does not take that invite code: look for the new one on its front page.",
            "Kessler@Home did not make the account: sign up on its web site, then sign in here.",
        ] {
            assert!(KESSLER.contains(s), "the wallet no longer says: {s}");
            has(s);
        }
        has("Kessler@Home wants a password of # characters or more, with no accents or other special letters.");
        // the wallet's own words as the form shows them: a capital first and a full stop last
        has("The wallet could not reach Kessler@Home ({*}).");
        has("A sign-in or sign-out is running: wait for it to end.");
        has("Your Kessler@Home account is made, but this wallet is not signed in to it yet: {*}.");
        assert!(!text.contains("never makes a Kessler account"), "{code}");
    }
}

/// The messages the screens join from sentences and numbers (a refused send, a landed one, the tray note) and the
/// wallet's own words for a wrong password or recovery word: every pack has each sentence as the engine looks it up,
/// a number as `#`. web/tests/test_words.mjs runs the engine itself on the whole messages.
#[test]
fn every_pack_has_the_joined_message_sentences() {
    const APP: &str = include_str!("../ui/app.js");
    for s in [
        "'Landed in block ' + num(l.height) : n + ' sends landed'",
        "' GOOSE reached ' + shortA(a.other)",
        "n + ' sends were refused'",
        "' GOOSE did not land. '",
        "' Reason: ' + why(r.code) + '.'",
        "`Science carries on. Mining stops when the wallet locks after ${st.idle_lock_minutes} minutes. `",
    ] {
        assert!(APP.contains(s), "the screens no longer say: {s}");
    }
    assert!(
        APP.contains(r#"<span translate="no">· ${esc(bkName(SEND.addr))}</span>"#),
        "a saved name in the Send review stays as written"
    );
    assert!(
        ENGINE.contains("parts.every(p => /[.!?]$/.test(p))") && ENGINE.contains("out.includes(null)"),
        "only whole sentences are taken apart, and a message is in the pack's words whole, or not at all"
    );
    for (code, text) in packs() {
        for k in [
            "Landed in block #",
            "# sends landed",
            "# GOOSE reached {*}",
            "# sends were refused",
            "# GOOSE did not land.",
            "Reason: {*}.",
            "Science carries on.",
            "Mining stops when the wallet locks after # minutes.",
            "wrong password, or the key file was changed",
            "word # is not on the list",
            "the words do not check out: one is wrong or out of order",
        ] {
            assert!(text.contains(&format!("    \"{k}\": \"")), "{code}: no words for {k:?}");
        }
    }
}

/// Issue 182: the sentences the web wallet shows too name no device, the "no password" warning speaks of no test
/// coins, and every pack has the words.
#[test]
fn every_pack_has_the_sentences_that_fit_any_device() {
    let app = include_str!("../ui/app.js")
        .replace("${PW_MIN}", "{*}")
        .replace("24 words", "# words")
        + include_str!("../ui/pool.js");
    assert!(!app.contains("test coins"));
    for (code, text) in packs() {
        for k in [
            "The password seals the key file. You type it each time you open the wallet. Use at least {*} characters.",
            "It seals the key file again. Your address and your GOOSE stay the same. Use at least {*} characters.",
            "# words that bring this wallet back anywhere. Write them on paper. Anyone who has them can take your GOOSE.{*}",
        ] {
            assert!(app.contains(k.trim_end_matches("{*}")), "the screens no longer say: {k}");
            assert!(text.contains(&format!("    \"{k}\": \"")), "{code}: no words for {k:?}");
        }
        assert!(!text.contains("test coins"), "{code}");
        // the note on a missing font can show in a browser too
        assert!(!text.contains("This PC has no"), "{code}: the font note names a device");
    }
}

/// A new passphrase that is too short: the setup screen refuses it in the passphrase's own words, not the password's.
/// They are the wallet's own refusal (words.rs) as a screen shows it, a capital first and a full stop last, so the one
/// line that every pack has for it gives the words (web/tests/test_words.mjs runs the engine on that form).
#[test]
fn every_pack_has_the_short_passphrase_sentence() {
    let key = "a passphrase needs at least # characters: a short one can be guessed quickly if the # words are found";
    let own = goose_wallet::words::new_passphrase_ok("x").unwrap_err();
    assert_eq!(own, key.replacen('#', "10", 1).replacen('#', "24", 1), "the wallet's own words");
    let said = format!("const PP_MIN = 10, PP_SHORT = `A{}.`;", &own[1..]).replacen("10 ch", "${PP_MIN} ch", 1);
    assert!(APP.contains(&said), "the screens no longer say: {said}");
    for (code, text) in packs() {
        for k in [key, "Use at least # characters for a new passphrase."] {
            assert!(text.contains(&format!("    \"{k}\": \"")), "{code}: no words for {k:?}");
        }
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

/// The active science workers: what the Pool and the Science tab say of them has its words in every pack, a number as
/// `#` (`{*}` where a comma follows it: the engine reads "100," as one number).
#[test]
fn every_pack_has_the_active_worker_sentences() {
    let ui = [include_str!("../ui/base.js"), include_str!("../ui/pool.js"), APP].concat();
    for (said, key) in [
        ("Active workers, last 3 days", "Active workers, last # days"),
        (" of the fastest ${num(W.all.length)}", "# of the fastest #"),
        ("'active workers, recent average'", "active workers, recent average"),
        ("`active, of the fastest ${P.x.num(W.all.length)}, recent average`", "active, of the fastest {*}, recent average"),
        ("No active workers are listed for the last 3 days.", "No active workers are listed for the last # days."),
        ("Last seen on the team under your Kessler name:", "Last seen on the team under your Kessler name:"),
    ] {
        assert!(ui.contains(said), "the screens no longer say: {said}");
        for (code, text) in packs() {
            assert!(text.contains(&format!("    \"{key}\": \"")), "{code}: no words for {key:?}");
        }
    }
}

#[test]
fn signed_messages_and_proofs_are_never_translated() {
    // A proof is copied and checked byte for byte, and a signed message must show what was signed, so the engine skips
    // them. Read the SKIP line itself, and the markup in app.js that a browser's own translator obeys.
    let skip = ENGINE
        .lines()
        .find(|l| l.trim_start().starts_with("const SKIP ="))
        .expect("i18n.js has no SKIP line");
    for sel in [".said", ".proofbox"] {
        assert!(skip.contains(sel), "{sel} is translated: it is not in SKIP");
    }
    for mark in [
        r#"<span class="said" translate="no">"#,
        r#"<pre class="proofbox" translate="no" id="m-proof""#,
        r#"<pre class="proofbox" translate="no" id="r-prev""#,
    ] {
        assert!(APP.contains(mark), "app.js lost {mark}");
    }
}
