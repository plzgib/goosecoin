// The wallet's own screens (ui/app.js, with every script of ui/index.html), which the desktop wallet and the web wallet share, run
// over a page made of stand-ins and a made-up window.goose: an amount typed with a comma, the 24 words at the idle lock, no
// toast for an old payment.   sh web/tests/run.sh
import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import vm from 'node:vm';
import * as W from '../src/wallet-core.js';
import { SCRIPTS, UI } from './dom.mjs';

const NET = 'goosecoin-3-test', PW = 'correct horse battery';
let ok = 0, bad = 0;
const check = (cond, what) => { if (cond) ok++; else { bad++; console.error('FAIL', what); } };
const settle = () => new Promise((r) => setTimeout(r, 25));   // lets everything already started finish
const to = W.keysFromSecret(new Uint8Array(32).fill(9)).address;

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
check(said.includes('Check with the person you paid before you pay again.') && !said.includes('never'), `the refusal does not say too much (${said})`);
state = 'locked';
await click('lock');
check(el('#root').innerHTML.includes('data-form="unlock"') && toasts() === 0, `"Lock now" takes the toasts, with their amounts and addresses, off the screen (${toasts()} left)`);

console.log(`wallet screens: ${ok} checks passed, ${bad} failed`);
process.exit(bad ? 1 : 0);
