// "Ask for proof" (ui/proof.js): the panel's line signed and checked for real through web/src, with a small page
// stand-in (an element for each id in its HTML).
//
//   sh web/tests/run.sh
import { readFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { runInNewContext } from 'node:vm';
import * as W from '../src/wallet-core.js';

const UI = join(dirname(fileURLToPath(import.meta.url)), '..', '..', 'node', 'crates', 'goose-wallet-app', 'ui');
const read = (f) => readFileSync(join(UI, f), 'utf8');
let ok = 0, bad = 0;
const check = (cond, what) => { if (cond) ok++; else { bad++; console.error('FAIL', what); } };

let now = Date.UTC(2026, 11, 2, 14, 0, 30);
class Clock extends Date { constructor(...a) { super(...(a.length ? a : [now])); } static now() { return now; } }
const PROOF = runInNewContext(read('proof.js') + ';GOOSE_PROOF', { Date: Clock, crypto, TextEncoder });
const esc = (s) => String(s).replace(/[&<>"']/g, (c) => `&#${c.charCodeAt(0)};`);
const own = W.keysFromSecret(new Uint8Array(32).fill(1)), other = W.keysFromSecret(new Uint8Array(32).fill(2));

function panel(call) {
  const copied = [], x = { esc, copyText: (t) => copied.push(t), call: call || (async (name, a) => { check(name === 'message.verify', name); return W.verifyMessage(a.proof); }) };
  const html = PROOF.view(x, own.address), els = {};
  for (const [, id] of html.matchAll(/ id="([^"]+)"/g)) els['#' + id] = { value: '', innerHTML: '', textContent: '', hidden: false, on: {}, addEventListener(n, f) { this.on[n] = f; }, focus() {} };
  els['#pf-hold'].value = /value="(\d+)" selected/.exec(html)[1];
  PROOF.wire(x, { querySelector: (s) => els[s] }, own.address);
  const go = (id, ev) => els[id].on[ev]({ preventDefault() {} });
  return {
    els, html, copied, go,
    ask(me = 'alice', them = 'bob', deal = '500 GOOSE for a hat') {
      els['#pf-me'].value = me; els['#pf-them'].value = them; els['#pf-deal'].value = deal; go('#pf-ask', 'submit');
      return els['#pf-made'].hidden ? null : els['#pf-line'].textContent;
    },
    async paste(proof) { els['#pf-proof'].value = proof; await go('#pf-made', 'submit'); return els['#pf-out'].innerHTML; },
  };
}

const p = panel();
check(p.html.includes(own.address) && /not a promise/.test(p.html) && /odd amount/.test(p.html), 'the panel shows the address and its warnings');
check(!/safe to pay/i.test(read('proof.js').replace(/\/\*.*?\*\//s, '')), 'never "safe to pay"');
const line = p.ask();
check(new RegExp(`^GOOSECOIN address proof for "alice": "bob" holds ${own.address}\\. Deal: "500 GOOSE for a hat"\\. Code [0-9a-f]{16}, until 2026-12-02 15:01 UTC$`).test(line), `the line: ${line}`);
p.go('#pf-copy', 'click');
check(p.copied[0] === line, 'the line is copied as it is');
const proof = W.signMessage(own, line);
check(/This address signed your line/.test(await p.paste(proof)), 'a good proof');
check(/This address signed your line/.test(await p.paste('here you go:\n' + proof.replace(/\n/g, '\r\n') + '\nbye')), 'a good proof in a chat message');
check(/^<p><b>Not good: the signature does not match/.test(await p.paste(proof.replace('a hat', 'a cat'))), 'one letter changed');
check(/Not good: .*is not a field/.test(await p.paste(proof.replace('\nkey:', '\npay first\nkey:'))), 'a line too many inside the proof');
check(/Not good: the message is one line/.test(await p.paste(proof.replace(line, line + '\nand more'))), 'a second message line');
check(/A different address signed it/.test(await p.paste(W.signMessage(other, line))), 'another address');
check(/They signed another line/.test(await p.paste(W.signMessage(own, line.replace('bob', 'eve')))), 'another line');
check(/Not good: this is too long/.test(await p.paste('x'.repeat(65537))), 'an over-long answer');
now = Date.UTC(2026, 11, 2, 15, 0, 59);
check(/This address signed/.test(await p.paste(proof)), 'the last second');
now += 1000;
check(/Too late: the time is over/.test(await p.paste(proof)), 'past its end');
const again = p.ask();
check(again !== line && /They signed another line/.test(await p.paste(proof)), 'a new line has a new code: the old proof is no answer to it');

// editing the names, or a slow answer to a line that is gone
p.go('#pf-ask', 'input');
check(p.els['#pf-made'].hidden && p.els['#pf-out'].innerHTML === '', 'a change of the names drops the line and the answer');
let done; const slow = panel(() => new Promise((r) => { done = r; }));
const wait = slow.paste(W.signMessage(own, slow.ask()));
slow.ask('carol'); done({ address: own.address, message: 'x' }); await wait;
check(slow.els['#pf-out'].innerHTML === '', 'a late answer about an earlier line is not shown');

// names as people type them
const odd = p.ask(' <img src=x onerror=1> ', 'bo"b', 'سلام');
check(/for "<img src=x onerror=1>": "bo'b" holds .*Deal: "سلام"/.test(odd), 'markup and quotes in a name stay text');
check(/This address signed/.test(await p.paste(W.signMessage(own, odd))), 'and can be signed');
const evil = panel(async () => ({ address: '<b>x</b>', message: '' }));
evil.ask();
check(!(await evil.paste('x')).includes('<b>x'), 'the address in an answer is escaped');
check(!panel(async () => { throw new Error('<img>'); }).html.includes('<img>'), 'no markup in the panel');
const err = panel(async () => { throw new Error('<img>'); }); err.ask();
check(!(await err.paste('x')).includes('<img>'), 'the words of an error are escaped');
for (const c of ['\u202e', '\u2066', '\u200f', '\u200b', '\ufeff', '\n', '\u0007', '\ud800']) {
  check(p.ask('alice', `b${c}ob`) === null && /hidden character/.test(p.els['#pf-err'].textContent), `U+${c.charCodeAt(0).toString(16)} in a name is refused`);
}
check(p.ask('é'.repeat(64), '字'.repeat(64), '字'.repeat(200)) === null && /too long/.test(p.els['#pf-err'].textContent), 'too many bytes');
check(p.ask('alice', '  ') === null && /both names/.test(p.els['#pf-err'].textContent), 'a name is missing');
check(p.ask() && p.els['#pf-err'].textContent === '', 'and a good line clears the words');

check(read('app.js').includes('Sign only if this line names you and you know the deal.'), 'the Sign sheet says what to look for');

console.log(`proof: ${ok} ok, ${bad} failed`);
process.exit(bad ? 1 : 0);
