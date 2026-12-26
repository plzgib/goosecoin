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
fn the_send_screen_says_what_is_left_to_spend() {
    // less the sends on their way; a page without that figure shows the balance
    assert!(APP.contains("S.bal.spendable_goose || S.bal.balance_goose"));
}

#[test]
fn an_own_node_that_is_not_running_is_explained_with_its_ways_out() {
    assert!(APP.contains("put('w-node-h', nodeTitle(t)); put('w-node-t', nodeWords(t));"), "the Wallet tab says so");
    assert!(APP.contains("t.running ? 'Your own node had a problem' : 'Your own node is not running'"));
    assert!(APP.contains("The wallet started it again.") && APP.contains("The wallet starts it again by itself, after a pause."));
    assert!(APP.contains("way('again', 'Try again'") && APP.contains("way('light', 'Use light mode'"));
    // a new folder: only when the wallet says that it helps, and only through the person's click
    assert!(APP.contains("(t.renew ? way('renew', 'Start with a new folder'"));
    assert_eq!(APP.matches("call('node.renew')").count(), 1);
    assert!(APP.contains("if (renew) NODE.kept = (await call('node.renew')).kept;") && APP.contains("nodeGo(how !== 'light', how === 'renew')"));
    assert!(APP.contains("The old folder is kept: ' + NODE.kept"), "it says where the old folder is");
}

#[test]
fn every_tab_has_the_bug_button() {
    // issue #200: the shell draws it once, so every tab has it; it opens the report sheet and names the tab
    assert!(APP.contains("${bugBtn('rail')}") && APP.contains("${bugBtn('fab')}"));
    assert!(APP.contains(r#"data-act="report" data-from="tab" title="Report a bug" aria-label="Report a bug""#));
}

#[test]
fn a_browser_never_translates_the_recovery_words() {
    // the web wallet draws these screens in a browser: its page translator leaves alone only what says translate="no",
    // and a translated word does not bring the wallet back
    assert_eq!(APP.matches("class=\"words\"").count(), 1, "the 24 words are drawn in one place");
    for mark in [
        r#"<ol class="words" translate="no">"#,
        r#"<textarea class="field" id="g-rw" translate="no" rows="4" autocomplete="off" autocorrect="off" autocapitalize="none" spellcheck="false">"#,
        r#"<input class="field mono" id="g-c1" translate="no" ${FIELD_OFF}>"#,
        r#"<input class="field mono" id="g-c2" translate="no" ${FIELD_OFF}>"#,
        r#"<input class="field" type="password" id="g-pp" ${FIELD_OFF}>"#,
        r#"<input class="field" type="password" id="g-pp2" ${FIELD_OFF}>"#,
    ] {
        assert!(APP.contains(mark), "app.js lost {mark}");
    }
    assert!(APP.contains(r#"const FIELD_OFF = 'autocomplete="off" autocapitalize="none" autocorrect="off" spellcheck="false"';"#));
}

#[test]
fn a_new_passphrase_that_is_too_short_is_refused_in_its_own_words() {
    // the password's words ("Use at least ... Three or four words in a row work well.") under the passphrase boxes
    // pointed at the wrong box. Only a NEW wallet has the floor: an older, shorter passphrase still restores
    assert!(APP.contains("if (GATE.mode === 'create' && [...a].length < PP_MIN) return gateErr(PP_SHORT);"));
    assert!(
        APP.contains(r#"${restore ? '' : `<p class="hint">At least ${PP_MIN} characters.</p>`}"#),
        "the hint under the two boxes names the same floor"
    );
    let make = &APP[APP.find("async function gateMake(").expect("gateMake")..];
    let make = &make[..make.find("gateErr('');").expect("gateMake goes on to the wallet")];
    assert!(!make.contains("PW_"), "a passphrase is never measured or refused as a password");
    // it goes to the wallet as it was typed: a passphrase that is changed opens another wallet
    assert!(make.contains("const a = $('#g-pp').value, b = $('#g-pp2').value;") && make.contains("passphrase = a;"));
}

#[test]
fn the_sheet_of_the_24_words_takes_no_answer_once_it_is_closed() {
    // an answer that comes after its sheet was closed is dropped, the words and a refusal alike, whatever sheet is
    // open by then
    let form = &APP[APP.find("FORMS.words =").expect("FORMS.words")..];
    let (words, refusal) = form.split_at(form.find("catch").expect("FORMS.words ends in a catch"));
    let gone = "if (!f.isConnected) return;";
    assert!(words.find(gone).expect("checked") < words.find("sheetBody(").expect("the words are drawn"));
    assert!(refusal.find(gone).expect("checked") < refusal.find("textContent").expect("the refusal is written"));
}

#[test]
fn a_quit_or_a_failed_start_is_never_in_the_way_of_the_next_start() {
    const SHELL: &str = include_str!("../src/shell.rs");
    // in the part of shell.rs that begins with `from`, `first` comes before `then`
    let in_order = |from: &str, first: &str, then: &str| {
        let part = &SHELL[SHELL.find(from).expect(from)..];
        part.find(first).expect(first) < part.find(then).expect(then)
    };
    // Quit: this wallet takes no more notes before its window goes, so a start from then on opens a wallet of its
    // own, and it waits for this one longer than a slow quit takes
    assert!(in_order(r#"if name == "app.quit" {"#, "instance::mark_quitting();", "Ui::Hide"));
    assert!(SHELL.contains("claim_or_ask(&cfg.data, Duration::from_secs(20))"));
    // a start that failed: before its message waits for a click, the folder is free and no empty window is left
    assert!(in_order("fn cannot_start(", "instance::release();", "MessageBoxW("));
    assert!(in_order("let webview = match webview {", "window.set_visible(false);", "cannot_start("));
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
fn both_lists_of_science_workers_show_the_active_ones_by_one_rule() {
    // seen today or in the 3 UTC days before; the heading counts the workers shown, never everyone the pool counts
    const BASE: &str = include_str!("../ui/base.js");
    const POOL: &str = include_str!("../ui/pool.js");
    assert!(BASE.contains("const ACTIVE_DAYS = 3;") && BASE.contains("days(w) <= ACTIVE_DAYS"));
    assert!(APP.contains("const W = gpuTeam(g), w = W.active;") && APP.contains("gpuHead(W)"));
    assert!(POOL.contains("const W = x.gpuTeam(G)") && POOL.contains("x.gpuHead(W)"));
    // the pool's first day of records is read from every worker it lists, before anyone is hidden
    assert!(APP.contains("const t0 = Math.min(...W.all.map(") && POOL.contains("const firstDay = W => Math.min(...W.all.map("));
    for (name, text) in [("app.js", APP), ("pool.js", POOL)] {
        assert!(!text.contains("last_seen / 86400"), "{name} counts the days by itself");
    }
}

#[test]
fn the_rail_tag_says_node_only_and_home_offers_a_waiting_update() {
    // the maintainer, 12-12: no LIGHT tag; a wallet that runs its own node says NODE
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
    // #104: the sign-in sheet offers a new account, the form's fields are wiped, and the web site stays the other way
    assert!(APP.contains("${sxNew()}") && !APP.contains("never makes a Kessler account"));
    assert!(APP.contains("$$('#k-nname,#k-nemail,#k-npw,#k-npw2').forEach(i => { i.value = ''; })"));
    assert!(APP.contains("linkBtn('kessler_signup', 'Open the sign-up page')") && APP.contains("data-act=\"sx-invcopy\""));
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
fn an_installed_update_promises_a_restart_only_to_a_wallet_that_restarts_by_itself() {
    // issue 220: a wallet that is open with a password never restarts into an update by itself (backend.rs
    // restart_ok), so its screens ask the person to quit and open it again
    const UPDATE: &str = include_str!("../src/update.rs");
    const MOCK: &str = include_str!("../ui/dev/mock.js");
    assert!(APP.contains("const upByHand = () => !!S.info && S.info.wallet === 'open' && !!S.info.protected;"));
    assert!(APP.contains("`Version ${monoS(k.latest)} ${UP_ROW[+upByHand()]}`"), "the row in Settings' checks");
    assert!(APP.contains("lines: [[keyLost() ? keyLine() : UP_CARD[+upByHand()], 'plain']]"), "the Updates card");
    assert_eq!(APP.matches("restarts into it when no send is on its way").count(), 2, "said in those two only");
    // in each pair the wallet that restarts by itself comes first (index 0), the open password wallet second
    assert!(APP.contains("const UP_ROW = ['is installed: the wallet restarts into it when no send is on its way', 'is installed: quit the wallet and open it again to finish the update'];"));
    assert!(APP.contains("const UP_CARD = ['The wallet restarts into it when no send is on its way. Mining and science carry on as they were.', 'Quit the wallet and open it again to finish the update. A wallet with a password does not restart by itself while it is open: the restart would lock it and stop mining.'];"));
    // the wallet under the screens does not know which wallet reads its words: they promise no restart
    for (name, text) in [("update.rs", UPDATE), ("mock.js", MOCK)] {
        assert!(!text.contains("no send is on its way (mining"), "{name}");
        assert!(text.contains("that version is already installed: it starts the next time the wallet starts"), "{name}");
    }
    assert!(UPDATE.contains(r#"format!("Version {v} is installed and checked.")"#));
    assert!(MOCK.contains("note: `Version ${NEWER} is installed and checked.` }"));
}

#[test]
fn settings_say_whether_gpu_science_uses_the_proxy() {
    // the wallet gives its proxy to the client it runs itself (bundle.rs); a BOINC the person installed keeps its own
    assert!(APP.contains("Everything the wallet sends can go through a proxy of yours."));
    assert!(APP.contains("GPU science uses it too. The science client starts again when you change it."));
    assert!(APP.contains("GPU science does not use it: it runs in the BOINC you installed, which has a proxy setting of its own."));
    assert!(APP.contains(r#"data-b="st-px-sci""#));
}

#[test]
fn the_unlock_screen_says_that_a_locked_wallet_cannot_cancel_a_move() {
    assert!(APP.contains("This wallet cannot cancel that while it is locked."));
    // it is heard from the start of the page, not only once the wallet is open
    let boot = APP.split("async function boot").nth(1).or_else(|| APP.split("const boot").nth(1)).expect("boot");
    assert!(boot.contains("G.on('science_move', onMove)"));
    // a running wallet that is locked cancels nothing, so no text may promise it
    assert!(!APP.contains("that wallet is still running"));
}

#[test]
fn the_faucet_screen_has_no_network_or_storage_and_is_gated_to_desktop() {
    const FAUCET: &str = include_str!("../ui/faucet.js");
    const SCENE: &str = include_str!("../ui/faucet-scene.js");
    const CONTRACT: &str = include_str!("../UI-CONTRACT.md");
    for bad in ["fetch(", "XMLHttpRequest", "WebSocket", "localStorage", "sessionStorage"] {
        assert!(!FAUCET.contains(bad), "faucet.js must not use {bad}");
        assert!(!SCENE.contains(bad), "faucet-scene.js must not use {bad}");
    }
    // the tab is there only where the network has a faucet
    assert!(APP.contains(
        "const hasFaucet = () => !!(S.info && S.info.faucet && S.info.faucet.configured && typeof GOOSE_FAUCET !== 'undefined');"
    ));
    assert!(CONTRACT.contains("`faucet.prepare`"));
}
