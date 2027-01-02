// Offline desktop mock. Run with Node Playwright and Edge: node dev/check_overlaps.cjs [path-to-ui]
const path = require('node:path');
const { pathToFileURL } = require('node:url');
const { chromium } = require('playwright');

const languages = ['en', 'zh-CN', 'ar', 'ur', 'es', 'fr', 'pt-BR', 'ru', 'id', 'hi', 'bn'];
// Case: language, viewport (width × height), tab, state.
const scenes = [
  { width: 1024, height: 698, tab: 'science', state: 'GPU running' },
  { width: 1001, height: 698, tab: 'science', state: 'GPU running' },
  { width: 1100, height: 698, tab: 'leaderboard', state: 'pool warning' },
  { width: 1155, height: 698, tab: 'leaderboard', state: 'pool warning' },
  { width: 1060, height: 698, tab: 'leaderboard', state: 'pool warning', resize: [
    1100, 1090, 1100, 1110, 1100, 1090, 1100,
    ...Array.from({ length: 60 }, (_, i) => 1101 + i),
  ] },
];

// Measurement: text rectangles [left, top, right, bottom] and the run bar's shadow top.
function measure({ tab }) {
  const visible = e => e?.checkVisibility({ checkOpacity: true, checkVisibilityCSS: true });
  const rect = r => [r.left, r.top, r.right, r.bottom];
  const textBox = selector => {
    const e = document.querySelector(selector);
    if (!visible(e) || !e.textContent.trim()) return null;
    const range = document.createRange();
    range.selectNodeContents(e);
    const r = range.getBoundingClientRect();
    return r.width > 0 && r.height > 0 ? rect(r) : null;
  };
  const bar = document.querySelector('#runbar');
  const shadow = visible(bar) && getComputedStyle(bar).boxShadow.match(/-?[\d.]+(?=px)/g);
  const [, y = 0, blur = 0, spread = 0] = (shadow || []).map(Number);
  return {
    shadowTop: shadow ? bar.getBoundingClientRect().top - Math.max(0, -y + blur + spread) : null,
    chartHeight: document.querySelector('#lbFig svg')?.getBoundingClientRect().height,
    texts: tab === 'science'
      ? [textBox('[data-b=sx-pu]'), textBox('[data-b=sx-temp]')]
      : [textBox('.lb-line')],
  };
}

function overlaps(a, b) {
  return a[0] < b[2] && b[0] < a[2] && a[1] < b[3] && b[1] < a[3];
}

async function prepare(page, url, { language, width, height, tab }) {
  await page.setViewportSize({ width, height });
  await page.goto(url.href);
  await page.waitForFunction(lang => window.gooseMock && document.documentElement.lang === lang &&
    document.body.dataset.tab, language);
  await page.locator('.nav[data-tab=' + tab + ']:visible').first().click();
  await page.waitForSelector('body[data-tab=' + tab + ']');
  if (tab === 'science') {
    await page.waitForSelector('#sx-hero.running');
    await page.waitForFunction(() => /\d/.test(document.querySelector('[data-b=sx-temp]')?.textContent));
  } else {
    await page.waitForSelector('#lbFig svg');
    // Date the mock pool cut 61 seconds back so the next health poll shows the warning.
    await page.evaluate(() => {
      const now = performance.now.bind(performance);
      performance.now = () => now() - 61000;
      try { gooseMock.poolDown(true); } finally { delete performance.now; }
    });
    await page.waitForSelector('#poolbar', { state: 'visible', timeout: 22000 });
  }
}

async function check(page, { language, width, height, tab, state }, step) {
  const name = language + ' ' + width + 'x' + height + ' ' + tab + ' (' + state + ')' + step;
  let measurement;
  try {
    await page.evaluate(async () => {
      document.scrollingElement.scrollTop = 0;
      document.querySelector('#stage').scrollTop = 0;
      await document.fonts.ready;
      // Let resize observers redraw and the new geometry settle before measuring.
      for (let frame = 0; frame < 4; frame++) await new Promise(requestAnimationFrame);
    });
    measurement = await page.evaluate(measure, { tab });
    const { shadowTop, chartHeight, texts: [first, second] } = measurement;
    if (tab === 'leaderboard') {
      if (!await page.locator('#poolbar').isVisible()) throw new Error('pool warning missing');
      if (!(chartHeight > 0)) throw new Error('climb chart missing');
    }
    if (shadowTop === null) throw new Error('run bar shadow missing');
    if (!first || (tab === 'science' && !second)) throw new Error('text missing or hidden');
    if (tab === 'science' ? overlaps(first, second) : first[3] > shadowTop) {
      throw new Error(tab === 'science' ? 'progress overlaps GPU temperature' : 'pace text crosses run bar shadow');
    }
    console.log('PASS ' + name + ' ' + JSON.stringify(measurement));
    return true;
  } catch (error) {
    console.log('FAIL ' + name + ' ' + error.message.split('\n')[0] +
      (measurement ? ' ' + JSON.stringify(measurement) : ''));
    return false;
  }
}

async function runLanguage(browser, ui, language) {
  const page = await browser.newPage({ offline: true, reducedMotion: 'reduce' });
  page.setDefaultTimeout(10000);
  try {
    // Mock progress follows the second of the minute. Exercise a two-digit percentage.
    await page.addInitScript(() => {
      if (new URLSearchParams(location.search).get('gpu') === 'on') {
        Date.now = () => Date.parse('2026-01-01T00:00:48.700Z');
      }
    });
    const url = pathToFileURL(path.join(ui, 'dev/index.html'));
    const common = { bar: '0', wallet: 'open', edition: 'mini', mining: 'off', update: 'off', lang: language };
    const results = [];
    for (const spec of scenes) {
      const running = spec.tab === 'science';
      url.search = new URLSearchParams({ ...common, gpu: running ? 'on' : 'off', temp: '67' }).toString();
      const widths = [spec.width, ...(spec.resize || [])];
      const names = widths.map((width, i) => spec.resize
        ? ' resize step ' + i + (i ? ' from ' + widths[i - 1] : ' fresh')
        : '');
      try {
        await prepare(page, url, { language, ...spec });
      } catch (error) {
        for (const [i, width] of widths.entries()) {
          console.log('FAIL ' + language + ' ' + width + 'x' + spec.height + ' ' + spec.tab +
            ' (' + spec.state + ')' + names[i] + ' setup: ' + error.message.split('\n')[0]);
          results.push(false);
        }
        continue;
      }
      for (const [i, width] of widths.entries()) {
        if (i) await page.setViewportSize({ width, height: spec.height });
        results.push(await check(page, { language, ...spec, width }, names[i]));
      }
    }
    return results;
  } finally {
    await page.close();
  }
}

async function main() {
  const ui = path.resolve(process.argv[2] || path.join(__dirname, '..'));
  const browser = await chromium.launch({ channel: 'msedge', headless: true,
    args: ['--disable-gpu', '--disable-background-networking', '--no-first-run'] });
  try {
    const results = [];
    for (let i = 0; i < languages.length; i += 4) {
      const batch = languages.slice(i, i + 4);
      results.push(...(await Promise.all(batch.map(lang => runLanguage(browser, ui, lang)))).flat());
    }
    const failures = results.filter(ok => !ok).length;
    console.log('check_overlaps: ' + (failures ? 'FAIL ' + failures : 'ok ' + results.length) + '/' + results.length);
    process.exitCode = failures ? 1 : 0;
  } finally {
    await browser.close();
  }
}

main().catch(error => { console.error(error); process.exitCode = 1; });
