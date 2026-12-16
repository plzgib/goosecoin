//! 1.0.2 hides the Leaderboard tab and the language picker (marker HIDDEN-1.0.2).
//! 1.0.3 turns them back on and deletes this file.

const APP: &str = include_str!("../ui/app.js");
const I18N: &str = include_str!("../ui/lang/i18n.js");
const SHELL: &str = include_str!("../src/shell.rs");
const BOARD: &str = include_str!("../ui/board.js");

fn live_lines(s: &str) -> impl Iterator<Item = &str> {
    s.lines().filter(|l| !l.trim_start().starts_with("//"))
}

#[test]
fn leaderboard_tab_is_not_listed_or_registered() {
    let tabs = live_lines(APP).find(|l| l.contains("const TABS =")).expect("TABS line");
    assert!(!tabs.contains("leaderboard"));
    for l in live_lines(APP) {
        assert!(!l.contains("V.leaderboard ="), "{l}");
        assert!(!l.contains("WIRE.leaderboard ="), "{l}");
    }
}

#[test]
fn language_packs_are_off() {
    assert!(I18N.contains("const PACKS_SHOWN = false"));
    let have = live_lines(I18N).find(|l| l.contains("have:")).expect("have line");
    assert!(have.contains("PACKS_SHOWN &&"), "{have}");
    let u = live_lines(I18N).find(|l| l.contains("code === 'en'") && l.contains("done('en')")).expect("use line");
    assert!(u.trim_start().starts_with("if (!PACKS_SHOWN"), "{u}");
}

#[test]
fn tray_words_stay_english() {
    let open = SHELL.split("Tray::open(").nth(1).expect("Tray::open call");
    let call = open.split("pick)").next().unwrap();
    assert!(call.contains("\"en\""));
    assert!(!call.contains("backend.language()") || call.contains("was &backend.language()"));
}

#[test]
fn board_has_no_timer_outside_wire() {
    let before = BOARD.split("function wire(").next().unwrap();
    for t in ["setInterval", "setTimeout", ".every("] {
        assert!(!before.contains(t), "{t} outside wire()");
    }
}
