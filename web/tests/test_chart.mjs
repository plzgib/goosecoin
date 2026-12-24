// The chart of daily numbers (ui/chart.js): its scale, its days, its table and its keys, with a small page stand-in.
//
//   sh web/tests/run.sh
import { readFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { runInNewContext } from 'node:vm';

const UI = join(dirname(fileURLToPath(import.meta.url)), '..', '..', 'node', 'crates', 'goose-wallet-app', 'ui');
const CHART = runInNewContext(readFileSync(join(UI, 'chart.js'), 'utf8') + ';GOOSE_CHART');
const x = { esc: (s) => String(s).replace(/[&<>"']/g, (c) => `&#${c.charCodeAt(0)};`) };
let ok = 0, bad = 0;
const check = (cond, what) => { if (cond) ok++; else { bad++; console.error('FAIL', what); } };
const same = (got, want, what) => check(JSON.stringify(got) === JSON.stringify(want), `${what}: ${JSON.stringify(got)}, not ${JSON.stringify(want)}`);

const D0 = Date.UTC(2026, 11, 30) / 1000, DAY = 86400;
const days = (...v) => v.map((s, i) => ({ day: String(D0 + i * DAY), v: String(s) }));
const all = (re, s) => [...s.matchAll(re)].map((m) => m[1]);
const text = (s) => s.replace(/<[^>]*>/g, '');
const axis = (h) => all(/<span>([^<]*)<\/span>/g, /chart-y".*?<\/div>/s.exec(h)[0]);
const mark = (h) => /class="chart-v" d="([^"]*)"/.exec(h)[1];
const table = (h) => all(/<tr>(<td>.*?)<\/tr>/g, h).map((r) => all(/<td>(.*?)<\/td>/g, r).map(text));
const bars = (rows, more) => CHART.bars(x, { title: 'T', key: 'v', days: rows, ...more });
const line = (rows, more) => CHART.line(x, { title: 'T', key: 'v', days: rows, ...more });

// ---- the scale: 3 or 4 round ticks from 0, the highest at or over the highest value
for (const [max, want] of [[1, ['0', '1', '2']], [2, ['0', '1', '2']], [3, ['0', '1', '2', '3']], [4, ['0', '2', '4']], [7, ['0', '5', '10']], [11, ['0', '5', '10', '15']],
  [6000, ['0', '2,000', '4,000', '6,000']], [9999, ['0', '5k', '10k']], [30000, ['0', '10k', '20k', '30k']], [900000, ['0', '0.5M', '1M']],
  ['8640000000000', ['0', '5T', '10T']], ['25000000000000000', ['0', '10,000T', '20,000T', '30,000T']]]) same(axis(bars(days(max))), want, `ticks to ${max}`);
same(axis(bars(days('150000000'), { goose: true })), ['0', '0.5', '1', '1.5'], 'ticks in GOOSE');
same(axis(bars(days('2100000000000000'), { goose: true })), ['0', '10M', '20M', '30M'], 'ticks in millions of GOOSE');
same(axis(bars(days('1'), { goose: true })), ['0', '0.00000001', '0.00000002'], 'the smallest amount');
const tenths = line(days('298', '305'), { dec: 1, unit: 's' }); same(axis(tenths), ['0', '20', '40'], 'ticks of a number with a decimal');
check(tenths.includes('<b>30.5 s</b>'), 'a value with a decimal and its unit');
for (let i = 1n; i < 10n ** 24n; i = i * 7n / 3n + 1n) { const n = axis(bars(days(i))).length; if (n !== 3 && n !== 4) check(false, `${n} ticks to ${i}`); }

// ---- the marks and the values
same(mark(line(days(0, 5, 10))), 'M0.5 100L1.5 50L2.5 0', 'a line over its scale');
same(all(/V([\d.]+)h/g, mark(bars(days(10, 0, 5)))), ['0', '50'], 'a bar for each day that is not 0');
check(!/NaN|undefined|Infinity/.test(bars(days(0, 0, 0)) + line(days(0, 0), { goose: true })), 'all zeros draw');
same(axis(bars(days(0, 0), { goose: true })), ['0', '0.5', '1'], 'the scale of all zeros');
same(mark(line(days(0, 0))), 'M0.5 100L1.5 100', 'a line at 0');
const one = line(days('123456789'), { goose: true });
same(table(one), [['30 Dec 2026', '1.23456789 GOOSE']], 'one day');
check(all(/<span style="left:([\d.]+)%/g, one).join() === '50' && one.includes('class="chart-o"'), 'one day: one date and a dot in the middle');
same(table(bars(days('2099999999999999', '123456789012345678901234567890'), { goose: true })),
  [['31 Dec 2026', '1,234,567,890,123,456,789,012.3456789 GOOSE'], ['30 Dec 2026', '20,999,999.99999999 GOOSE']], 'large amounts are exact, the newest first');

// ---- days that are not in the data
const gap = [{ day: D0, v: '5' }, { day: D0 + 3 * DAY, v: '7' }];
same(table(bars(gap)).map((r) => r[1]), ['7', '0', '0', '5'], 'bars: nothing on those days');
same(table(line(gap)).map((r) => r[1]), ['7', '5', '5', '5'], 'a line keeps its level');
const far = table(line([{ day: 0, v: '5' }, { day: D0, v: '7' }, { day: D0 + DAY, v: '8' }]));
check(far.length === 400 && far[2][1] === '5' && far[2][0] === '29 Dec 2026', 'the newest 400 days, over any gap');

// ---- nothing to draw, or rows that do not read
check(/Nothing to draw yet/.test(bars([])) && !/<svg/.test(bars([])), 'empty');
for (const [rows, what] of [[undefined, 'no rows'], [[null], 'null'], [days('-1'), 'below 0'], [days('1.5'), 'a fraction'], [days('1e3'), 'an exponent'], [days('<b>'), 'markup'], [days('9'.repeat(31)), 'too long'],
  [[{ day: D0 }], 'no value'], [[{ day: D0 + 1, v: '1' }], 'not the start of a day'], [[{ day: 'x', v: '1' }], 'no day'], [days(1, 2).reverse(), 'out of order'], [[days(1)[0], days(1)[0]], 'twice the same day']]) {
  const h = bars(rows); check(/cannot be read/.test(h) && !/<svg/.test(h), `${what}: said in words`);
}
check(!bars(days(1), { title: '<img src=x> "q"' }).includes('<img') && !/aria-label="[^"]*"q/.test(bars(days(1), { title: '"q"' })), 'the title is escaped');
check(/aria-label="T" .*aria-valuetext="1, 30 Dec 2026"/.test(bars(days(1))), 'the plot has a name and a value');

// ---- the pointer and the keys
const h = bars(days(10, 20, 30)), rows = table(h).map((r) => ({ cells: r.map((t) => ({ textContent: t })) })), at = {}, on = {}, now = [{}, {}], hair = { style: {} };
const fig = { querySelectorAll: () => rows, querySelector: () => ({ children: now }) };
CHART.wire({ querySelectorAll: () => [{ closest: () => fig, querySelector: () => hair, addEventListener: (n, f) => { on[n] = f; }, setAttribute: (n, v) => { at[n] = v; }, getBoundingClientRect: () => ({ left: 100, width: 300 }) }] });
const says = (want, what) => same([now[0].textContent, now[1].textContent, hair.hidden, at['aria-valuetext']], [...want, want[0] + ', ' + want[1]], what);
on.pointermove({ clientX: 150 }); says(['10', '30 Dec 2026', false], 'the pointer on the first day');
on.pointermove({ clientX: 401 }); says(['30', '1 Jan 2027', false], 'the pointer past the end');
const key = (k) => on.keydown({ key: k, preventDefault() {} });
key('ArrowLeft'); says(['20', '31 Dec 2026', false], 'left'); check(hair.style.left === '50%' && at['aria-valuenow'] === 2, 'the hairline is on that day');
key('Home'); key('ArrowLeft'); says(['10', '30 Dec 2026', false], 'the first day is the end');
key('a'); says(['10', '30 Dec 2026', false], 'any other key does nothing');
on.pointerleave({ pointerType: 'touch' }); says(['10', '30 Dec 2026', false], 'a lifted finger keeps its day');
on.blur(); says(['30', '1 Jan 2027', true], 'and back to the newest day');

console.log(`chart: ${ok} ok, ${bad} failed`);
process.exit(bad ? 1 : 0);
