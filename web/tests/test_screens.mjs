// The wallet's own screens (ui/app.js, with every script of ui/index.html), which the desktop wallet and the web wallet share, run
// over a page made of stand-ins and a made-up window.goose: an amount typed with a comma, the 24 words at the idle lock, no
// toast for an old payment.   sh web/tests/run.sh
import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import vm from 'node:vm';
import { El, page as domPage, SCRIPTS, UI } from './dom.mjs';

const NET = 'goosecoin-3-test', PW = 'correct horse battery';
let ok = 0, bad = 0;
const check = (cond, what) => { if (cond) ok++; else { bad++; console.error('FAIL', what); } };
const settle = () => new Promise((r) => setTimeout(r, 25));   // lets everything already started finish
const to = 'goose1nl3adz5gqklxa0fs4gxp9paysq5u3uvylflcfval6zg3709vwllqw9v9fl';   // test address fixture

// every element is the same kind of stand-in: it remembers what is put on it and answers anything else with nothing
const els = new Map(), handlers = {};
const el = (sel) => {
  if (!els.has(sel)) {
    const e = { id: sel[0] === '#' ? sel.slice(1) : '', value: '', checked: false, disabled: false, hidden: false, textContent: '', innerHTML: '', className: '', dataset: {}, style: { setProperty() {} },
      classList: { add() {}, remove() {}, toggle() {}, contains: () => false }, files: [], offsetHeight: 0, gone: false, remove() { this.gone = true; } };
    els.set(sel, new Proxy(e, { get: (o, k) => (k in o ? o[k] : k === 'closest' ? (s) => (s === '[data-act]' && o.dataset.act ? els.get(sel) : null)
      : k === 'querySelector' ? el : k === 'querySelectorAll' ? () => [] : k === 'children' ? [0, 1, 2, 3].map((i) => el(`${sel} child ${i}`)) : typeof k === 'symbol' ? undefined : () => undefined) }));
  }
  return els.get(sel);
};
const asked = [];
let state = 'none', items = [];
const listeners = {};
const goose = {
  on: (ev, fn) => { (listeners[ev] = listeners[ev] || []).push(fn); },
  call: async (name, args) => {
    asked.push({ name, ...args });
    if (name === 'app.info') return { edition: 'mini', version: 'test', net: NET, wallet: state, protected: true, passphrase: false, address: state === 'none' ? null : to, links: {} };
    if (name === 'wallet.create') { state = 'open'; return { address: to, words: Array.from({ length: 24 }, (_, i) => `word${i + 1}`).join(' '), warnings: [] }; }
    if (name === 'wallet.check_address') return { address: args.to, own: false, reserved: null, reserved_warning: null };
    if (name === 'wallet.quote') return { to: args.to, amount_goose: args.amount, fee_goose: '0.01', total_goose: '0', enough: true, why: null };
    if (name === 'wallet.activity') return { items };
    if (name === 'wallet.balance') throw new Error('the goose pool did not answer');
    return {};
  },
};
const page = vm.createContext({
  console, setTimeout: (fn, ms, ...a) => (ms < 6000 ? setTimeout(fn, 0, ...a) : 0),   // waits pass at once, and a toast stays
  clearTimeout, setInterval: () => 0, clearInterval() {}, requestAnimationFrame() {}, scrollTo() {},
  matchMedia: () => ({ matches: false, addEventListener() {} }), addEventListener() {}, location: { reload() {}, hash: '' }, ResizeObserver: class { observe() {} disconnect() {} }, goose,
  document: { querySelector: el, querySelectorAll: () => [], createElement: () => el(`new ${els.size}`), body: el('body'), documentElement: el('html'),
    addEventListener: (ev, fn) => { handlers[ev] = fn; } },
});
page.window = page;
for (const f of SCRIPTS) vm.runInContext(readFileSync(join(UI, f), 'utf8'), page, { filename: f });
await settle();
const input = async (id, value) => { el(`#${id}`).value = value; handlers.input({ target: el(`#${id}`) }); await settle(); };
const quotes = () => asked.filter((x) => x.name === 'wallet.quote').map((x) => x.amount);
const hint = () => el('#s-amt-msg').textContent;

// amounts: a comma for the decimals is read; "1,000" is asked again, never guessed; two kinds of mark are refused
await input('s-to', to);
await input('s-amt', '2.5');
await input('s-amt', '0,5');
check(quotes().join() === '2.5,0.5', `0,5 is half a GOOSE (${quotes()})`);
check(hint() === '', `no "You can spend 0.00" while nobody has told the balance (${hint()})`);
await input('s-amt', '1,000');
check(quotes().at(-1) !== '1,000' && quotes().at(-1) !== '1.000' && /comma/.test(hint()), `1,000 is not guessed, and the screen says why (${quotes()}; ${hint()})`);
const before = quotes().length;
for (const both of ['1,000.5', '1.000,5', '1,5,5']) await input('s-amt', both);
check(quotes().length === before && /Type an amount/.test(hint()), `a comma and a point together are refused (${quotes()}; ${hint()})`);
await input('s-amt', '1,0000');
check(quotes().at(-1) === '1.0000', `a zero at the end makes it decimals (${quotes()})`);

// a new wallet's 24 words are on the setup screen when the idle lock comes: they go, and the unlock screen shows
const click = async (act) => { const b = el(`button ${act}`); b.dataset.act = act; handlers.click({ target: b, preventDefault() {} }); await settle(); };
const form = async (name) => { const f = el(`form ${name}`); f.dataset.form = name; handlers.submit({ target: f, preventDefault() {} }); await settle(); };
await click('g-new');
el('#g-pw').value = el('#g-pw2').value = PW;
await form('g-pass');
check(el('#root').innerHTML.includes('word24'), 'the new wallet shows its 24 words');
state = 'locked';
(listeners.locked || []).forEach((fn) => fn({ why: 'idle' }));
await settle();
check(!el('#root').innerHTML.includes('word24') && el('#root').innerHTML.includes('data-form="unlock"'), 'the idle lock takes the 24 words off the setup screen');
check(/autocorrect="off"/.test(/<textarea[^>]*id="g-rw"[^>]*>/.exec(readFileSync(join(UI, 'app.js'), 'utf8'))[0]), 'the box for the 24 words takes no help from the keyboard');

// in the wallet: a payment that Activity brings late and marks old gets no toast; the next one does
state = 'open';
await form('unlock');
const toasts = () => [...els.values()].filter((e) => e.innerHTML.startsWith('<b>From ') && !e.gone).length;
const line = (id, more) => ({ kind: 'received', amount_goose: '3', other: to, id: id.repeat(64), height: 4, time: 1, status: 'in block 4', ...more });
const look = async (list) => { items = list; listeners.block.forEach((fn) => fn({ height: 5, time: 5 })); await settle(); };
await look([line('a', { old: true })]);
check(toasts() === 0, 'an old payment that shows late is not announced');
await look([line('b'), line('a', { old: true })]);
check(toasts() === 1, `a new payment is (${toasts()})`);
// a balance nobody has told is no 0, and a send whose number another one used may still have arrived
await click('activity');
check(el('#sheet-root').innerHTML.includes('data-b="held">–<') && el('#sheet-root').innerHTML.includes('data-b="drip">–<'), 'no 0.00 where no balance was read');
listeners.refused.forEach((fn) => fn({ id: 'c'.repeat(64), code: 'nonce_used_elsewhere' }));
const said = [...els.values()].map((e) => e.innerHTML).find((h) => h.startsWith('<b>A send was refused'));
check(said.includes('Payment status may still change.') && said.includes('Check with the person you paid before you pay again.') && !/did not land|stays in your wallet|never/.test(said), 'the toast explains a provisional payment status');
listeners.refused.forEach((fn) => fn({ id: 'd'.repeat(64), code: 'E_TX_FEE' }));
const grouped = [...els.values()].map((e) => e.innerHTML).find((h) => h.startsWith('<b>2 sends were refused'));
check(grouped?.includes('Payment status may still change.') && !/did not land|stays in your wallet/.test(grouped), 'a grouped toast preserves the provisional status');
state = 'locked';
await click('lock');
check(el('#root').innerHTML.includes('data-form="unlock"') && toasts() === 0, `"Lock now" takes the toasts, with their amounts and addresses, off the screen (${toasts()} left)`);

async function poolWarning() {
  Object.defineProperty(El.prototype, 'parentNode', { get() { return this.parentElement; } });
  const timers = [], events = {}, calls = [];
  let edition = 'mini', wallet = 'open', chainFails = false, health = async () => ({ warning: null });
  const settings = { own_node: false, pool_url: 'http://localhost:8001' };
  const mount = () => domPage('', {
    GOOSE_RAID: { createRaid: () => ({ readColors() {}, setLevel() {}, setData() {}, setShown() {}, keepClear() {}, resize() {} }) },
    setInterval: (fn, ms) => { timers.push({ fn, ms }); return timers.length; },
    setTimeout: () => 0,
    goose: {
      on: (ev, fn) => { events[ev] = fn; },
      call: async (name, args) => {
        calls.push(name);
        if (name === 'app.info') return { edition, wallet, net: NET, address: to };
        if (name === 'pool.health') return health();
        if (name === 'pool.stats') return { blocks: {} };
        if (name === 'chain.status') {
          if (chainFails) throw new Error('chain unavailable');
          return { height: 42, synced: true };
        }
        if (name === 'settings.set') {
          Object.assign(settings, args);
          edition = settings.own_node ? 'full' : 'mini';
        }
        if (name.startsWith('settings.')) return settings;
        return {};
      },
    },
  });
  const boot = () => {
    const page = mount();
    for (const f of SCRIPTS) if (f !== 'raid.js') page.run(f);
    return page;
  };
  const p = boot();
  await p.settle(5);
  const $ = (sel) => p.document.querySelector(sel), bar = $('#poolbar');
  const poll = async () => { timers.find(({ ms }) => ms === 15000).fn(); await p.settle(5); };
  const secondLine = (text) => bar.querySelector('p')?.kids[1] === ' ' + text &&
    bar.querySelector('p b')?.textContent === 'The goose pool is not answering.';
  const watching = (warning) => { health = async () => ({ warning }); };
  const bridgeUnavailable = async () => { throw new Error('pool.health unavailable'); };
  const holdReply = async () => {
    let reply;
    health = () => new Promise((resolve) => { reply = resolve; });
    await poll();
    return reply;
  };
  check(bar.hidden && calls.includes('pool.health') && bar.getAttribute('role') === 'status' &&
    bar.parentElement.children.slice(-5).map((e) => e.id).join() === 'keybar,setbar,upbar,poolbar,root',
    'pool status is asked on entry and starts hidden below the other bars');
  health = bridgeUnavailable;
  await poll();
  check(bar.hidden && !bar.textContent && !$('#toasts'), 'a bridge without pool.health stays quiet');

  let color;
  $('#pill-chain').style.setProperty = (name, val) => { if (name === '--d') color = val; };
  chainFails = true;
  watching('light');
  let moved = 0;
  p.window.GOOSE_FAUCET.onLayout = () => { moved++; };
  await poll(); await poll();
  check(moved > 0, 'the faucet game hears that the bar moved the page');
  check(!bar.hidden && secondLine('Your balance may be out of date.'), 'light pool warning shows after chain.status rejects');
  check(color === 'var(--yolk-d)' && $('#pill-chain').classList.contains('wait') &&
    $('#pill-chain').textContent.includes('42'), 'light warning sets the waiting dot and keeps the last block');
  const hidden = Object.getOwnPropertyDescriptor(El.prototype, 'hidden');
  let barWrites = 0;
  Object.defineProperty(bar, 'hidden', { get: hidden.get, set(value) { barWrites++; hidden.set.call(this, value); } });
  p.go('settings');
  check(!bar.hidden && $('#stage h1').textContent === 'Settings' && barWrites === 0,
    'tab navigation leaves the existing pool warning in place without repainting it');
  health = bridgeUnavailable;
  await poll();
  check(!bar.hidden && secondLine('Your balance may be out of date.'), 'a failed health call keeps the visible warning');
  watching(null);
  await poll();
  check($('#poolbar') === bar && bar.hidden && !bar.textContent &&
    !$('#pill-chain').classList.contains('wait'), 'the next healthy reply clears the bar and dot without a reload');

  chainFails = false;
  const beforeEdition = await holdReply();
  const node = $('#st-node');
  node.checked = true;
  watching('node');
  p.document.on.change.forEach((fn) => fn({ target: node }));
  await p.settle(5);
  beforeEdition({ warning: 'light' });
  await p.settle(5);
  check(!bar.hidden && secondLine('Your balance comes from your own node.') &&
    !$('#pill-chain').classList.contains('wait'), 'own-node warning leaves the synced dot alone and drops the old edition reply');

  const beforeProxy = await holdReply();
  health = bridgeUnavailable;
  $('#st-proxy').value = 'socks5://localhost:8003';
  p.submit($('form[data-form="proxy"]'));
  await p.settle(5);
  beforeProxy({ warning: 'node' });
  await p.settle(5);
  check(settings.proxy === 'socks5://localhost:8003' && bar.hidden && !bar.textContent,
    'changing proxy clears the old warning and discards its late reply');

  watching('node');
  await poll();
  check(!bar.hidden && secondLine('Your balance comes from your own node.'), 'the next warning shows after changing proxy');
  const oldPool = await holdReply();
  health = bridgeUnavailable;
  p.go('mine');
  $('#pa-in').value = 'http://localhost:8002';
  p.submit($('#pa-form'));
  await p.settle(5);
  oldPool({ warning: 'node' });
  await p.settle(5);
  check(settings.pool_url === 'http://localhost:8002' && bar.hidden && !bar.textContent,
    'changing pools clears the old warning and discards its late reply');

  watching('node');
  await poll();
  check(!bar.hidden && secondLine('Your balance comes from your own node.'), 'the next warning shows after changing pools');
  const beforeLock = await holdReply();
  wallet = 'locked';
  await events.locked({ why: 'idle' });
  beforeLock({ warning: 'node' });
  await p.settle(5);
  const count = calls.filter((name) => name === 'pool.health').length;
  await poll();
  check(bar.hidden && $('form[data-form="unlock"]') && !bar.textContent &&
    calls.filter((name) => name === 'pool.health').length === count, 'the lock screen hides the warning, drops late replies and stops polling');

  watching('node');
  wallet = 'none';
  const setup = boot();
  await setup.settle(5);
  const setupBar = setup.document.querySelector('#poolbar');
  check(setup.document.querySelector('[data-act="g-new"]') && setupBar.hidden && !setupBar.textContent &&
    calls.filter((name) => name === 'pool.health').length === count, 'new wallet setup stays clear even when health would warn');
}

// Resolve the tab's flat author rules, with viewport and forced-colors media, specificity and source order.
// The browser probe covers paint, system colors and real hover behavior.
const navRules = [];
{
  const css = readFileSync(join(UI, 'app.css'), 'utf8').replace(/\/\*[\s\S]*?\*\//g, '');
  const blocks = [];
  for (const [, open, body] of css.matchAll(/([^{}]*)\{|([^{}]*)\}/g)) {
    if (open !== undefined) { blocks.push(open.trim()); continue; }
    const selector = blocks.pop();
    const declarations = [...body.matchAll(/(?:^|;)\s*(--[\w-]+|background(?:-color)?|color|forced-color-adjust)\s*:\s*([^;]+)/g)];
    if (selector && !selector.startsWith('@') && declarations.length) {
      navRules.push({ selectors: selector.split(',').map(s => s.trim()), declarations, media: blocks.map(s => s.slice(7)) });
    }
  }
}
function navColors(tab, width, forced, hover) {
  const fitsMedia = query => query.split(',').some(part => part.trim().split(/\s+and\s+/).every(test => {
    if (test === '(forced-colors:active)') return forced;
    const size = /^\((min|max)-(width|height):\s*(\d+)px\)$/.exec(test);
    if (!size) return false;
    const actual = size[2] === 'width' ? width : 900;
    return size[1] === 'min' ? actual >= +size[3] : actual <= +size[3];
  }));
  const winning = new Map();
  if (hover) tab.setAttribute('data-test-hover', '');
  for (const { selectors, declarations, media } of navRules) {
    if (!media.every(fitsMedia)) continue;
    for (const selector of selectors) {
      const inherited = selector === ':root';
      if (!inherited && !tab.matches(selector.replaceAll(':hover', '[data-test-hover]'))) continue;
      const tokens = selector.replace(/:not\(([^()]*)\)/g, '$1').match(/\[[^\]]+\]|[#.:]?[\w-]+/g) || [];
      const weight = inherited ? -1 : tokens.reduce((n, t) => n + (t[0] === '#' ? 10000 : '.[:'.includes(t[0]) ? 100 : 1), 0);
      for (const [, property, value] of declarations) {
        if (inherited && !property.startsWith('--')) continue;
        const key = property === 'background' ? 'background-color' : property;
        const rank = weight + (/!important\s*$/.test(value) ? 1000000 : 0);
        if (!winning.has(key) || rank >= winning.get(key).rank) winning.set(key, { rank, value: value.replace(/!important\s*$/, '').trim() });
      }
    }
  }
  tab.removeAttribute('data-test-hover');
  const get = key => winning.get(key)?.value;
  const resolve = value => value?.replace(/^var\((--[\w-]+)\)$/, (_, key) => get(key));
  return { color: resolve(get('color')), bg: resolve(get('background-color')) || 'transparent', adjust: get('forced-color-adjust') };
}
function tabContrast(color, bg) {
  const luminance = hex => hex.slice(1).match(/../g).map(pair => parseInt(pair, 16) / 255)
    .map(v => v <= 0.04045 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4)
    .reduce((n, v, i) => n + v * [0.2126, 0.7152, 0.0722][i], 0);
  if (![color, bg].every(v => /^#[\da-f]{6}$/i.test(v))) return 0;
  const a = luminance(color), b = luminance(bg);
  return (Math.max(a, b) + 0.05) / (Math.min(a, b) + 0.05);
}
function checkNavHover(tab, nav, state) {
  if (!tab) return check(false, `${nav} has a ${state} tab to hover`);
  const width = nav === '#rail' ? 1280 : 390;
  for (const forced of [false, true]) {
    const mode = forced ? 'forced colors' : 'normal colors';
    const rest = navColors(tab, width, forced, false), hover = navColors(tab, width, forced, true);
    if (state === 'disabled') {
      check(hover.bg === 'transparent' && hover.bg === rest.bg, `${nav} disabled Science has no hover background in ${mode}`);
    } else if (state === 'selected') {
      const legible = forced ? hover.bg === 'Highlight' && hover.color === 'HighlightText' && hover.adjust === 'none'
        : tabContrast(hover.color, hover.bg) >= 4.5;
      check(hover.bg === rest.bg && hover.color === rest.color && legible,
        `${nav} selected tab keeps its readable colors on hover in ${mode} (${hover.color} on ${hover.bg})`);
    } else {
      check(hover.bg !== rest.bg && (forced || tabContrast(hover.color, hover.bg) >= 4.5),
        `${nav} unselected tab gets a readable hover background in ${mode}`);
    }
  }
}

const quietSky = { createSky: () => ({ readColors() {}, setLevel() {}, setData() {}, setShown() {}, resize() {} }) };

async function scienceAvailability() {
  const reason = 'Science is unavailable on macOS.';
  El.prototype.getContext = () => null;   // the Pool scene does not draw in the stand-in page
  try {
    for (const mac of [true, false]) {
      const p = domPage('#science', {
        GOOSE_SKY: quietSky,
        performance: { now: () => 0 }, devicePixelRatio: 1, setTimeout: () => 0,
        goose: {
          on() {},
          call: async (name) => {
            if (name === 'app.info') return { edition: 'mini', wallet: 'open', net: NET, address: to,
              ...(mac ? { science_disabled_reason: reason } : {}) };
            if (name === 'science.status') return mac ? { gpu: 'off', client: 'none', note: reason }
              : { gpu: 'on', client: 'bundled', boinc: 'connected', account: 'signed in', team_state: 'joined' };
            if (name === 'pool.stats') return { blocks: { day: 0 } };
            return {};
          },
        },
      });
      for (const f of SCRIPTS) if (f !== 'sky.js') p.run(f);
      await p.settle(5);
      const $ = (sel) => p.document.querySelector(sel), tab = () => p.document.body.dataset.tab;
      const follow = el => { p.click(el); const href = el.getAttribute('href'); if (href) p.go(href); };
      check(tab() === (mac ? 'wallet' : 'science'), `${mac ? 'Mac' : 'default'} handles a restored Science route`);

      for (const nav of ['#rail', '#tabbar']) {
        const entry = $(`${nav} [data-tab="science"]`);
        check(entry?.textContent === 'Science' && entry.getAttribute('aria-disabled') === (mac ? 'true' : null),
          `${nav} keeps Science visible with its platform state`);
        check(entry?.getAttribute('href') === (mac ? null : '#science') && entry.getAttribute('tabindex') === null,
          `${nav} contributes a Science Tab stop only when science is available`);
        p.go('wallet');
        if (entry) follow(entry);
        check(tab() === (mac ? 'wallet' : 'science'), `${nav} follows a Science click only when it is available`);
        checkNavHover(entry, nav, mac ? 'disabled' : 'selected');
        if (!mac) checkNavHover($(`${nav} [data-tab="wallet"]`), nav, 'unselected');
      }
      p.go('wallet');
      check(!!$('#rb-s [data-act="sci-toggle"]') === !mac && !!$('#rb-m [data-act="mine-toggle"]'),
        'the bottom bar offers the Science switch only when available and keeps the Mining switch');
      const pill = $('.rb-pill');
      check(mac ? !pill : !pill?.hidden && pill?.getAttribute('href') === '#science',
        'the Kessler pill links to Science only when available');
      if (pill) follow(pill);
      check(tab() === (mac ? 'wallet' : 'science'), 'the Kessler pill opens Science only when available');

      p.go('settings');
      await p.settle(5);
      check(!!$('.st-kes [data-act="sx-setup"]') === !mac, 'Settings offers Kessler setup only when science is available');
      const link = $('.st-kes [data-act="sx-golink"]');
      check(!!link === !mac, 'the Kessler setup jump appears only when science is available');
      const oldLink = p.document.createElement('button');
      oldLink.dataset.act = 'sx-golink';
      p.click(link || oldLink);
      check(tab() === (mac ? 'settings' : 'science'), 'a Kessler setup click opens Science only when available');

      p.go('pool');
      await p.settle(5);
      const poolLink = $('#pGpu a[href="#science"]');
      check(!!poolLink === !mac, 'the Pool tab links to Science only when available');
      if (poolLink) follow(poolLink);
      check(tab() === (mac ? 'pool' : 'science'), 'the Pool jump opens Science only when available');

      for (const hash of ['science', 'science/anything']) {
        p.go('settings');
        p.go(hash);
        check(tab() === (mac ? 'wallet' : 'science'), `${hash} opens only when science is available`);
      }
    }
  } finally {
    delete El.prototype.getContext;
  }
}

async function scienceMoves() {
  const allowed = 'goose1placeholder', refused = 'That other wallet address was refused.';
  const linkNote = 'A Kessler move is waiting.';
  const boot = (mac, link) => {
    const linked = link === 'linked' || link === 'move waiting';
    let status = { gpu: 'off', client: 'none', linked, link, user: link === 'none' ? null : '1234',
      allow_move_to: linked ? allowed : null, code: '[goose:example]', link_note: link === 'move waiting' ? linkNote : '' };
    const calls = [], events = {};
    const p = domPage(mac ? '#settings' : '#science', {
      GOOSE_SKY: quietSky, setTimeout: () => 0,
      goose: {
        on: (name, fn) => { events[name] = fn; },
        call: async (name, args) => {
          if (name === 'app.info') return { edition: 'mini', wallet: 'open', net: NET, address: to,
            ...(mac ? { science_disabled_reason: 'Science is unavailable on macOS.' } : {}) };
          if (name === 'science.status') return status;
          if (name === 'science.allow_move') {
            calls.push(args);
            if (args.to === 'goose1refused') throw new Error(refused);
            status = { ...status, allow_move_to: args.to };
            return status;
          }
          return {};
        },
      },
    });
    for (const f of SCRIPTS) if (f !== 'sky.js') p.run(f);
    return { p, calls, events, $: sel => p.document.querySelector(sel) };
  };

  for (const link of ['linked', 'move waiting']) {
    const { p, calls, events, $ } = boot(true, link);
    await p.settle(5);
    const form = $('[data-form="sci-allow"]'), card = $('#sci-link'), msg = () => $('#lk-allow-s')?.textContent;
    check(p.document.body.dataset.tab === 'settings' && !!form, `Mac ${link}: Allow a move is reachable in Settings`);
    check(link === 'move waiting' ? card?.getAttribute('role') === 'alert' && card.textContent.includes(linkNote)
      : card?.textContent.includes('Kessler@Home user 1234 pays this wallet'), `Mac ${link}: Settings shows the link status`);
    check(msg()?.includes(allowed) && $('#lk-clear')?.hidden === false, `Mac ${link}: shows the previously allowed address and Clear`);
    check(!$('#rb-s [data-act="sci-toggle"]') && !$('.st-kes') && !$('[data-form="sci-link"]'), `Mac ${link}: Settings offers neither Science start nor linking`);
    if (!form) continue;

    if (link === 'linked') {
      const field = $('#lk-to');
      field.focus(); p.type(field, to);
      events.science_move({ user: '1234' });
      check(card.getAttribute('role') === 'alert' && $('#lk-to')?.value === to && p.document.activeElement === $('#lk-to'),
        'Mac Settings paints a move event immediately and preserves the typed address and focus');
      await p.settle(5);
    }
    p.type($('#lk-to'), ' ' + to.toUpperCase() + ' ');
    p.submit($('[data-form="sci-allow"]'));
    await p.settle(5);
    check(calls.at(-1)?.to === to, `Mac ${link}: Allow sends science.allow_move with the address`);
    check(msg()?.includes(to) && $('#lk-to').value === '' && !$('#lk-clear').hidden, `Mac ${link}: Allow repaints from the reply`);

    p.type($('#lk-to'), 'goose1refused');
    p.submit($('[data-form="sci-allow"]'));
    await p.settle(5);
    check(msg() === refused && $('#lk-allow-s').classList.contains('bad'), `Mac ${link}: shows the command refusal`);

    p.click($('#lk-clear'));
    await p.settle(5);
    check(calls.at(-1)?.to === null, `Mac ${link}: Clear sends science.allow_move with null`);
    check($('#lk-clear').hidden && !msg().includes(to) && msg() !== refused, `Mac ${link}: Clear repaints from the reply`);
  }
  for (const link of ['none', 'waiting for the code']) {
    const { p, $ } = boot(true, link);
    await p.settle(5);
    check(!$('[data-form="sci-allow"]') && !$('[data-form="sci-link"]') && !$('[data-act="lk-stop"]') && !$('[data-act="lk-copy"]'),
      `Mac ${link}: Settings offers no move or linking controls`);
  }

  const { p, $ } = boot(false, 'linked');
  await p.settle(5);
  check(!!$('[data-form="sci-allow"]'), 'without the platform flag, Science shows Allow a move');
  p.go('settings');
  await p.settle(5);
  check(!$('#sci-link') && !$('[data-form="sci-allow"]'), 'without the platform flag, Settings has no move controls');
}

async function mockPoolAndPayout() {
  const demo = (search) => {
    let time = 0;
    const p = domPage('', { Date: class extends Date { static now() { return time; } }, performance: { now: () => time },
      setTimeout: (fn) => queueMicrotask(fn) });
    p.window.location.search = search;
    p.run('dev', 'mock.js');
    return { p, mock: p.window.gooseMock, call: p.window.goose.call, advance: (ms) => { time += ms; } };
  };
  for (const [query, expected] of [['edition=mini', 'light'], ['edition=full', 'node'], ['edition=full&mining=off', null], ['mode=alone', null]]) {
    const { mock, call, advance } = demo('?' + query);
    mock.poolDown(true);
    advance(59999);
    check((await call('pool.health')).warning === null, `mock ${query} stays clear below 60 seconds`);
    advance(1);
    check((await call('pool.health')).warning === expected, `mock ${query} gives ${expected} at 60 seconds`);
    const chainFailed = await call('chain.status').then(() => false, () => true);
    check(chainFailed === (expected === 'light'), `mock ${query} only loses the light chain status`);
    mock.poolDown(false);
    check((await call('pool.health')).warning === null && (await call('chain.status')).height > 0,
      `mock ${query} recovers on restore`);
  }
  const solo = demo('?edition=mini&mode=alone');
  solo.mock.poolDown(true); solo.advance(60000);
  await solo.call('settings.set', { own_node: true });
  check((await solo.call('pool.health')).warning === null, 'switching from light to solo clears the mock warning');
  const locked = demo('?wallet=locked');
  locked.mock.poolDown(true); locked.advance(60000);
  check((await locked.call('pool.health')).warning === null, 'the locked mock wallet has no pool warning');

  const { p, mock, call } = demo('');
  const status = await call('faucet.status'), recent = status.recent_claims[0];
  const tx = await call('chain.tx', { id: recent.txid });
  check(tx.status === 'mined' && tx.kind === 'send' && tx.to === mock.addresses[0] && tx.to === recent.address_masked &&
    tx.amount_goose === recent.amount_goose && tx.time === recent.ts && tx.block === recent.txid &&
    tx.height === parseInt(recent.txid.slice(0, 8), 16) && tx.confirmations === mock.state.height - tx.height + 1,
    'a seeded recent faucet payout has a mined transaction with its full fictional recipient');
  check(status.daily_pool.cap_goose === '50.00' && status.daily_pool.used_goose === '3.45',
    'the mock faucet keeps its cap and usage');

  p.run('base.js'); p.run('faucet-scene.js'); p.run('faucet.js');
  p.window.GOOSE_FAUCET_SCENE.mount = () => new Proxy({}, { get: () => () => {} });
  const $ = (sel) => p.document.querySelector(sel), F = p.window.GOOSE_FAUCET;
  const px = { $, call, S: { tab: 'faucet', info: await call('app.info'), settings: { faucet_seen: true } },
    esc: String, num: String, ago: String, head: () => '', every() {}, onLeave() {} };
  $('#root').innerHTML = F.view(px); F.wire(px);
  await p.settle(5);
  $('[data-gftab="payouts"]').on.click.forEach((fn) => fn());
  check($('.gf-pay-addr')?.textContent === recent.address_masked,
    'the mock faucet payout feed renders the fictional address');
}

const finalPaymentCodes = ['E_TX_AMOUNT', 'E_TX_FEE', 'E_TX_ADDR', 'E_TX_KEY', 'E_TX_SIG'];
async function paymentReview(status, { back = false, returnDuringSigning = false, reconciled = false, unconfirmed = false } = {}) {
  const events = {}, sent = [], id = 'a'.repeat(64);
  let items = [], quotes = 0, intent, finish, unlocked = true;
  const signing = new Promise(resolve => { finish = resolve; });
  const p = domPage('', {
    goose: {
      on: (event, fn) => { events[event] = fn; },
      call: async (name, args) => {
        if (name === 'app.info') return { edition: 'mini', wallet: unlocked ? 'open' : 'locked', net: NET, address: 'goose1sender' };
        if (name === 'wallet.check_address') return { address: args.to, own: false };
        if (name === 'wallet.quote') {
          intent = (++quotes).toString(16).padStart(32, '0');
          return { amount_goose: args.amount, fee_goose: '0.01', total_goose: '0.51', enough: true, intent_id: intent };
        }
        if (name === 'wallet.activity') return { items };
        if (name === 'wallet.send') {
          sent.push(args.intent_id);
          if (returnDuringSigning) await signing;
          const warnings = reconciled || unconfirmed ? ['The node did not answer. The send is saved and offered again every minute; do not send it again.'] : [];
          return { id, amount_goose: '0.5', status, warnings };
        }
        return {};
      },
    },
  });
  for (const f of SCRIPTS) if (f !== 'raid.js') p.run(f);
  const $ = (sel) => p.document.querySelector(sel);
  await p.settle();
  p.click($('[data-act="send"]'));
  await p.settle();
  p.type($('#s-to'), to);
  p.type($('#s-amt'), '0.5');
  await new Promise(resolve => setTimeout(resolve, 400));
  p.submit($('form[data-form="send-review"]'));
  if (back) {
    p.click($('[data-act="send-back"]'));
    await new Promise(resolve => setTimeout(resolve, 400));
    check(Boolean($('form[data-form="send-review"]')) && sent.length === 0, 'returning to the draft leaves it unsent');
    p.submit($('form[data-form="send-review"]'));
  }
  const reviewed = intent;
  const confirm = () => {
    const button = $('#s-now');
    if (button) p.document.on.click.forEach(fn => fn({ target: button, detail: 0, preventDefault() {} }));
  };
  check(Boolean($('#s-now')), 'the send review opens');
  confirm();
  await p.settle();
  const title = () => $('#sheet-body')?.querySelector('h2')?.textContent;
  const message = () => $('#sheet-body')?.querySelector('.donetxt')?.textContent;
  if (returnDuringSigning) {
    check($('[data-act="send-back"]')?.disabled, 'Back is disabled while signing');
    p.click($('[data-act="send-back"]'));
    confirm();
    await p.settle();
    const form = $('form[data-form="send-review"]');
    if (form) { p.submit(form); confirm(); await p.settle(); }
    check(sent.length === 1 && $('#s-now-l')?.textContent === 'Signing…', 'the current review stays open while signing');
    finish();
    await p.settle();
    check(title() === 'Sent' && message()?.includes('Activity shows the block.'), 'the completed review shows the normal receipt');
  } else if (finalPaymentCodes.some(code => status === `refused (${code})`)) {
    check(title() === 'A send was refused' && message() === 'The chain will never take it.', 'the receipt explains a final result');
    items = [{ kind: 'sent', id: 'b'.repeat(64), status: 'in block 41', height: 41, amount_goose: '0.5', other: to }];
    events.block({ height: 41 });
    await p.settle();
    check(title() === 'A send was refused', 'another Activity record leaves the result as it was');
  } else {
    if (reconciled) {
      check(Boolean($('#sheet-body .warn')), 'the original receipt explains the missing reply');
      items = [
        { kind: 'sent', id: 'b'.repeat(64), status: 'in block 41', height: 41, amount_goose: '0.5', other: to },
        { kind: 'sent', id, status: 'refused (nonce_used_elsewhere)', amount_goose: '0.5', other: to },
      ];
      events.block({ height: 41 });
      await p.settle();
      check(title() === 'Waiting for confirmation' && message() === 'Check with the person you paid before you pay again.', 'the receipt explains the current result');
      check(!$('#sheet-body .warn'), 'the receipt clears the previous warning');
    } else if (status === 'refused (nonce_used_elsewhere)') {
      check(title() === 'Waiting for confirmation' && message() === 'Check with the person you paid before you pay again.', 'the receipt explains the nonce result');
    } else {
      check(title() === 'Waiting for confirmation' && message()?.includes('It can still appear in a block.'), 'the receipt explains a pending result');
    }
    items = [{ kind: 'sent', id, status: 'in block 42', height: 42, amount_goose: '0.5', other: to }];
    events.block({ height: 42 });
    await p.settle();
    confirm();
    await p.settle();
    check(title() === 'Paid' && message()?.includes('arrived in block 42.'), 'the send review shows the paid receipt');
  }
  check(sent.length === 1 && sent[0] === reviewed, `one send was confirmed (${sent.length} calls)`);
  unlocked = false;
  await events.locked({ why: 'idle' });
  await p.settle();
  check(!title() && Boolean($('form[data-form="unlock"]')), 'locking dismisses the payment receipt');
}

for (const [status, actions] of [
  ...['E_TX_FUNDS', 'E_TX_NONCE', 'nonce_used_elsewhere', ...finalPaymentCodes].map(code => [`refused (${code})`, {}]),
  ['on its way', { back: true, returnDuringSigning: true }],
  ['on its way', { reconciled: true }],
  ['on its way', { unconfirmed: true }],
]) await paymentReview(status, actions);
await poolWarning();
await scienceAvailability();
await scienceMoves();
await mockPoolAndPayout();
console.log(`wallet screens: ${ok} checks passed, ${bad} failed`);
process.exit(bad ? 1 : 0);
