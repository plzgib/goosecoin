// Amounts, units and addresses in a right-to-left language (Arabic, Urdu) read left to right: the wallet's own language
// engine and its style sheet, which this page and the desktop app share.
//
//   sh web/tests/run.sh
import { readFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { runInNewContext } from 'node:vm';

const UI = join(dirname(fileURLToPath(import.meta.url)), '..', '..', 'node', 'crates', 'goose-wallet-app', 'ui');
const read = (...p) => readFileSync(join(UI, ...p), 'utf8');
let ok = 0, bad = 0;
const check = (cond, what) => { if (cond) ok++; else { bad++; console.error('FAIL', what); } };

// ---- the engine: one piece of text on a page in a right-to-left pack without words
const ENGINE = read('lang', 'i18n.js');
function engine(text, t = {}) {
  const body = { nodeType: 3, data: text, parentElement: { closest: () => null } };
  const classList = { add() {}, remove() {} };
  const box = { document: { body, documentElement: { classList } }, setTimeout() {}, MutationObserver: class { observe() {} } };
  box.window = box;
  runInNewContext(ENGINE, box);
  box.GOOSE_I18N.pack('ar', { dir: 'rtl', t });
  box.GOOSE_I18N.use('ar');
  return box;
}
const shown = (text) => engine(text).document.body.data;
const ltr = (s) => `\u2066${s}\u2069`;
for (const s of ['0.01 GOOSE', '1234.51 GOOSE', '1001.62345678 GOOSE', '0.00000001 GOOSE', '12345678 GOOSE', '12345678.12345678 GOOSE', '80 °C', '570_', '/home/you/goose'])
  check(shown(s) === ltr(s), `"${s}" is set apart, left to right: ${JSON.stringify(shown(s))}`);
// an address or an id is copied as it shows: no marks in it
for (const s of ['goose1yw79tm58yzu496uyrkmyl6ypr2e5eet7z7cyncnmzjk5dhmczx4qtgwfcu', '62345678ab', 'a1b2c3d4e5f60718', '12345678 90abcdef'])
  check(shown(s) === s, `"${s}" is not touched: ${JSON.stringify(shown(s))}`);

// what the pictures draw is no text on the page: the engine hands out its words with the marks in them
check(engine('', { 'task #%': 'المهمة {1}٪' }).GOOSE_I18N.t('task 45%') === `المهمة ${ltr('45٪')}`, 'a drawn number is set apart too');

// ---- the style sheet: a number drawn in parts is a flex row, which the marks in its text cannot turn round
const rule = /\n\[dir="rtl"\] :is\((.*)\)\{direction:ltr;unicode-bidi:isolate\}/.exec(read('app.css'));
const kept = rule ? rule[1].split(',') : [];
for (const sel of ['.addr', '.amt', '.amount', '.sending', '.lb-num', '.poolview .lr:not(.gw) .ad', '.st-dial.gpu .st-num'])
  check(kept.includes(sel), `${sel} stays left to right`);
// the CPU dial ("12 of 23") is words around a number: it turns round with the language
check(!kept.includes('.st-num'), 'the CPU dial turns round');
// a slider's colour fills from the left in every language, so its low end and its minus button are on the left too
check(/linear-gradient\(90deg,var\(--c/.test(read('app.css')), 'a slider fills from the left');
check(read('app.css').includes('\n[dir="rtl"] :is(.stepper,input[type=range]){direction:ltr}'), 'the sliders and their buttons stay left to right');
// the big amount on the Send review is one of those rows
check(/<div class="sending"><span class="i">/.test(read('app.js')), 'the Send review draws its amount in .sending');

console.log(`rtl: ${ok} ok, ${bad} failed`);
process.exit(bad ? 1 : 0);
