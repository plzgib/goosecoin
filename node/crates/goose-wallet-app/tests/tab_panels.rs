//! The Science and Mine tabs share one layout of three top panels (UI-CONTRACT.md, "Rules for the screens"). These
//! checks read the page code itself: the big Mine button sends what the bar's switch sends, the GPU effort slider never
//! turns science on, and the contract says what the screens do.

const APP: &str = include_str!("../ui/app.js");
const CONTRACT: &str = include_str!("../UI-CONTRACT.md");
const CSS: &str = include_str!("../ui/app.css");

#[test]
fn the_big_mine_button_uses_the_same_action_as_the_bar_switch() {
    assert!(APP.contains(r#"id="mv-btn" data-act="mine-toggle""#), "Start / Stop mining must use the bar's mine-toggle");
    assert!(APP.contains(r#"data-act="mine-toggle" disabled><i class="rb-tr">"#), "the bar's switch must still use mine-toggle");
    assert_eq!(APP.matches("ACT['mine-toggle'] =").count(), 1, "one mining action for both");
}

/// #71: the big button is painted grey while S.mBusy holds, and the answer is painted before it lets go. So the action
/// must paint the Mine tab again after it lets go, on every path (an answer, an error), or the button stays grey until
/// the next 5-second repaint after a switch in the bar.
#[test]
fn the_big_mine_button_comes_back_after_either_switch_is_answered() {
    let start = APP.find("ACT['mine-toggle'] =").expect("mine-toggle");
    let body = &APP[start..start + APP[start..].find("WIRE.mine =").expect("WIRE.mine after mine-toggle")];
    let fin = body.find("finally {").expect("S.mBusy is let go in a finally, so an error lets go too");
    let tail = &body[fin..];
    let free = tail.find("S.mBusy = false").expect("the finally lets go of S.mBusy");
    let paint = tail.find("mineUpd()").expect("the finally paints the Mine tab again");
    assert!(free < paint, "the Mine tab is painted after S.mBusy is let go, not before");
    assert_eq!(body.matches("S.mBusy = false").count(), 1, "S.mBusy is let go in one place only");
}

#[test]
fn the_gpu_effort_slider_only_sends_gpu_pct() {
    let start = APP.find("function setGpu(").expect("setGpu");
    let body = &APP[start..start + APP[start..].find('\n').unwrap()];
    assert!(body.contains("sendWork(v)"), "the slider sends gpu_pct through sendWork");
    assert!(!body.contains("gpu:") && !body.contains("pause_hours"), "the slider never turns science on or ends a pause");
    assert!(APP.contains("const sendWork = debounce(v => sciSet({ gpu_pct: v }), 350);"));
}

#[test]
fn both_tabs_have_the_big_button_in_the_first_cell() {
    assert!(APP.contains(r#"<button class="btn big" id="sci-btn""#));
    assert!(APP.contains(r#"<button class="btn big go" id="mv-btn""#));
    assert!(APP.contains("Resume now"), "a paused science shows Resume now in the big button");
}

#[test]
fn the_contract_describes_the_shared_layout() {
    assert!(CONTRACT.contains("Science and Mine share one layout of three top panels"));
    assert!(!CONTRACT.contains("It has no mining button (the bar has\n  the switch)"), "the Mine tab now has its button");
    assert!(CONTRACT.contains("GPU effort slider (`gpu_pct`"));
}

/// #160: on Linux (WebKitGTK) the Mine picture and its two links stayed away until mining was turned on. Its scene
/// took `height:100%` of its frame, and WebKitGTK read that as 0 while the card's own `min-height` set the card's
/// height, until the page was laid out again. The scene must take the frame's height by flexing, which every engine
/// lays out alike.
#[test]
fn the_scene_fills_its_frame_by_flexing_not_by_a_percentage() {
    let rules = |sel: &str| -> Vec<&str> {
        CSS.match_indices(sel).map(|(at, _)| { let rest = &CSS[at + sel.len()..]; &rest[..rest.find('}').expect("the rule ends")] }).collect()
    };
    let frame = rules("\n.sx-hero .raid:not(.full){");
    assert_eq!(frame.len(), 1, "one rule for the frame at every width");
    assert!(frame[0].contains("display:flex") && frame[0].contains("flex-direction:column"), "the frame is a column: {}", frame[0]);
    // every rule for the scene in the two heroes, at any width
    let scene = rules(".sx-hero .raid:not(.full) .raid-scene{");
    assert!(scene.iter().any(|r| r.contains("flex:1 1 auto")), "the scene flexes to the frame's height: {scene:?}");
    assert!(scene.iter().all(|r| !r.contains('%')), "no percentage height for the scene in the two heroes: {scene:?}");
}
