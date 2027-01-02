"""Optional layout check, not part of the build or CI: with the pool warning showing, the first screen of the
mini wallet keeps its controls visible, clear of the sky picture and above the run bar's shadow.
Needs Python Playwright with Edge (or its Chromium). Run: python dev/check_layout.py  (exit 1 on a failing target)."""
import sys
from pathlib import Path
from playwright.sync_api import sync_playwright

URL = (Path(__file__).resolve().parent / 'index.html').as_uri() + '?bar=0&wallet=open&edition=mini&gpu=off&mining=off&update=off'
# A box is [top, bottom, left, right], or null when the element is missing, hidden or has no size.
MEASURE = r"""sels => {
  const box = e => { if (!e || !e.checkVisibility({checkOpacity: true, checkVisibilityCSS: true})) return null;
    const r = e.getBoundingClientRect(); return r.width > 0 && r.height > 0 ? [r.top, r.bottom, r.left, r.right].map(Math.round) : null; };
  const bar = document.querySelector('#runbar'), b = box(bar);
  const [, y = 0, blur = 0, spread = 0] = ((bar && getComputedStyle(bar).boxShadow.match(/-?[\d.]+(?=px)/g)) || []).map(Number);
  return {edge: b && b[0] - Math.max(0, -y + blur + spread), boxes: sels.map(s => box(document.querySelector(s)))};
}"""
# Layout counts once the boxes stay the same for 8 frames in a row.
STABLE = "sels => { const m = JSON.stringify((" + MEASURE + ")(sels)); if (m !== window.__m) { window.__m = m; window.__n = 0; } return ++window.__n >= 8; }"
# (width, tab, must be above the run bar's shadow, (button, picture) pairs that must not overlap)
SCENES = [
    (380, 'science', ['#sx-head'], [('#sky [data-act=sx-real]', '#sky canvas')]),
    (380, 'mine', ['#mRate'], []),
    (380, 'wallet', ['[data-b=min-t]'], []),
    (1100, 'pool', ['#pStrip'], []),
    (900, 'leaderboard', ['.lb-line'], []),
    (1060, 'leaderboard', ['.lb-line'], []),
    (1100, 'leaderboard', ['.lb-bot', '.lb-line'], []),
    (1100, 'science', ['#sci-btn', '#sci-bat', '#sci-temp', '#sci-pause',
                       '#sx-head', '.sx-tiles .mt-grid', '.sx-tiles .mt-th .stepper'], []),
]


def scene(page, w, tab, above, pairs):
    page.set_viewport_size({'width': w, 'height': 698})
    page.locator(f'.nav[data-tab={tab}]:visible').first.click()
    page.wait_for_selector(f'body[data-tab={tab}]')
    # The initial loading cards are shorter than the populated ones.
    if tab == 'pool':
        page.wait_for_selector('#pStrip .sc:nth-child(8)')
    if tab == 'leaderboard':
        page.wait_for_selector('#lbFig svg')
    page.evaluate("() => { document.scrollingElement.scrollTop = 0; const s = document.querySelector('#stage'); if (s) s.scrollTop = 0; }")
    page.evaluate('document.fonts.ready.then(() => 1)')
    sels = above + [s for p in pairs for s in p]
    where = f'{tab}@{w}'
    try:
        page.wait_for_function(STABLE, arg=sels, timeout=10000)
    except Exception:
        return [f'{where} layout never settled']
    m = page.evaluate(MEASURE, sels)
    box = dict(zip(sels, m['boxes']))
    edge, fails = m['edge'], []
    if edge is None:
        return [f'{where} #runbar missing']
    for s in above:
        b = box[s]
        if b is None:
            fails.append(f'{where} {s} missing/hidden')
        elif b[0] < 0 or b[1] > edge:
            fails.append(f'{where} {s} top {b[0]} bottom {b[1]} > shadow {edge}')
    for btn, pic in pairs:
        a, c = box[btn], box[pic]
        if a is None or c is None:
            fails.append(f'{where} {btn if a is None else pic} missing/hidden')
        elif a[0] < c[1] and c[0] < a[1] and a[2] < c[3] and c[2] < a[3]:
            fails.append(f'{where} {btn} overlaps {pic}')
    return fails


def main():
    args = ['--disable-gpu', '--disable-background-networking', '--no-first-run']
    with sync_playwright() as p:
        try:
            browser = p.chromium.launch(channel='msedge', headless=True, args=args)
        except Exception:
            browser = p.chromium.launch(headless=True, args=args)
        page = browser.new_page(viewport={'width': 1100, 'height': 698}, offline=True, reduced_motion='reduce')
        page.goto(URL)
        page.wait_for_function('() => window.gooseMock && document.body.dataset.tab')
        fails = [f for s in SCENES for f in scene(page, *s)]
        # The warning shows 60 s after the pool goes down: date the cut 61 s back instead of waiting.
        page.evaluate("""() => { const now = performance.now.bind(performance); performance.now = () => now() - 61000;
          gooseMock.poolDown(true); delete performance.now; }""")
        page.wait_for_selector('#poolbar', state='visible', timeout=22000)
        fails += ['warning ' + f for s in SCENES for f in scene(page, *s)]
        browser.close()
    total = 2 * sum(len(a) + len(p) for _, _, a, p in SCENES)
    print(f'check_layout: FAIL {len(fails)}/{total}: ' + '; '.join(fails) if fails else f'check_layout: ok {total}/{total}')
    return 1 if fails else 0


if __name__ == '__main__':
    sys.exit(main())
