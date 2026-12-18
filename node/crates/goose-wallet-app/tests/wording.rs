//! The plain words of the screens (UI-CONTRACT.md): a cheap guard so a later edit does not bring the old wording back.

const APP: &str = include_str!("../ui/app.js");

#[test]
fn the_idle_lock_toast_and_the_switch_use_the_same_words() {
    assert!(APP.contains("minutes without use"));
    assert!(!APP.contains("minutes of no use"));
    assert!(APP.contains("Locked after ${"), "the locked event shows a toast that says why");
}

#[test]
fn settings_and_error_words_stay_plain() {
    assert!(!APP.contains("pop-up"), "the screens say a message or a toast, not a pop-up");
    assert!(APP.contains("Saved. Traffic goes direct."));
    assert!(!APP.contains("Saved. No proxy."));
    assert!(APP.contains("esc(dot(e.message))"), "the start-up error line ends in a full stop like the others");
}

#[test]
fn every_tab_has_the_bug_button() {
    // issue #200: the shell draws it once, so every tab has it; it opens the report sheet and names the tab
    assert!(APP.contains("${bugBtn('rail')}") && APP.contains("${bugBtn('fab')}"));
    assert!(APP.contains(r#"data-act="report" data-from="tab" title="Report a bug" aria-label="Report a bug""#));
}

#[test]
fn science_workers_show_their_kessler_name_as_text() {
    // issue 95: the pool's public names are text from another site; both lists escape them
    const POOL: &str = include_str!("../ui/pool.js");
    assert!(APP.contains("<span class=\"sx-gl-n\">${esc(r.name)}</span>"));
    assert!(POOL.contains("<b class=\"gwn\">${x.esc(w.name)}</b>"));
    assert!(APP.contains("<span>On team</span>") && APP.contains("<span>Total</span>"));
}

#[test]
fn the_rail_tag_says_node_only_and_home_offers_a_waiting_update() {
    // g, 12-12: no LIGHT tag; a wallet that runs its own node says NODE
    assert!(APP.contains("const edLabel = () => mini() ? '' : 'NODE'"));
    assert!(!APP.contains("'LIGHT'") && !APP.contains("'OWN NODE'"));
    // the Home line: only while waiting with update_now, never during a key move or while installing
    assert!(APP.contains("if (!k || !k.latest || k.withdrawn) return '';"));
    assert!(APP.contains("k.state === 'waiting' && k.update_now ? 'ready'"));
    assert!(APP.contains("is ready</span>") && APP.contains("upBtn('up-now', 'link', 'Update now'"));
}

#[test]
fn the_science_sign_and_the_kessler_sheets_say_what_happens() {
    // #103: science on with no task is not "off" on the picture's sign
    const SKY: &str = include_str!("../ui/sky.js");
    // (#169: the sign's words come from the language pack; English is the same words, uppercased)
    assert!(SKY.contains(r#"if (data.on) return [TR("Science is on").toUpperCase(), TR("no science task on the GPU now")];"#));
    assert!(APP.contains("on: st === 'run' || st === 'idle' });"));
    // #105: the sign-in sheets say the code goes in the Kessler name, and no longer that the account is never changed
    assert!(APP.contains("adds this wallet\\'s code to your Kessler@Home user name"));
    assert_eq!(APP.matches("${sxName()}").count(), 3, "email, account key and the installed BOINC's account");
    assert!(!APP.contains("never makes or changes a Kessler account"));
    // #106: the sign-out sheet says a waiting link stops
    assert!(APP.contains("This wallet also stops asking to be linked to"));
}

#[test]
fn the_leaderboard_escapes_team_names_and_only_guesses_at_todays_pace() {
    // issue #124: team names are other people's text; a projection is "at today's pace", never a date or a promise
    const BOARD: &str = include_str!("../ui/board.js");
    assert!(BOARD.contains("${x.esc(r.us ? 'GOOSECOIN' : tn(r))}"));
    assert!(BOARD.contains("x.esc(tn(next, 22))") && BOARD.contains("x.esc(tn(second, 22))"));
    assert!(BOARD.contains("at today's pace") && BOARD.contains("a guide, not a promise"));
    for word in ["takeover", "founder", "hijack", "security", "toLocaleDateString"] {
        assert!(!BOARD.to_lowercase().contains(&word.to_lowercase()), "{word}");
    }
}


#[test]
fn signed_message_text_and_proof_are_excluded_from_translation() {
    let app = std::str::from_utf8(goose_wallet_app::assets::get("app.js").unwrap().0).unwrap();
    let css = std::str::from_utf8(goose_wallet_app::assets::get("app.css").unwrap().0).unwrap();
    let i18n = std::str::from_utf8(goose_wallet_app::assets::get("lang/i18n.js").unwrap().0).unwrap();
    assert!(!app.contains("<span class=\"said\">"), "all .said spans must carry translate=\"no\" and dir=\"auto\"");
    assert_eq!(
        app.matches("<span class=\"said\" translate=\"no\" dir=\"auto\">${esc(r.message)}</span>").count(),
        2,
        "both sign and verify .said spans must carry translate=\"no\" and dir=\"auto\""
    );
    assert!(
        app.contains("class=\"proofbox\" id=\"m-proof\" translate=\"no\" dir=\"auto\""),
        "signed-message proof box must carry translate=\"no\" and dir=\"auto\""
    );
    let said_css = css.lines().find(|l| l.starts_with(".said{")).unwrap();
    assert!(
        said_css.contains("unicode-bidi:plaintext") && said_css.contains("text-align:start"),
        ".said must resolve direction from its content: {said_css}"
    );
    let proof_css = css.lines().find(|l| l.starts_with(".proofbox{")).unwrap();
    assert!(
        proof_css.contains("unicode-bidi:plaintext") && proof_css.contains("text-align:start"),
        ".proofbox must resolve each proof line from its content: {proof_css}"
    );
    let skip = i18n.lines().find(|l| l.contains("const SKIP =")).unwrap();
    assert!(skip.contains(".said") && skip.contains(".proofbox"), "i18n SKIP must exclude .said and .proofbox: {skip}");
}
