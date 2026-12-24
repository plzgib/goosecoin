// The screens' joined messages in every language pack: the real engine (ui/lang/i18n.js) with each pack, on messages
// as the screens put them together from sentences and numbers. Each must come out whole in the pack's words.
import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import vm from 'node:vm';
import { SCRIPTS, UI } from './dom.mjs';

const LANG = join(UI, 'lang');
let ok = 0, bad = 0;
const check = (cond, what) => { if (cond) ok++; else { bad++; console.error('FAIL', what); } };

const REFUSED = 'The GOOSE stays in your wallet. ', CHECK = 'Check with the person you paid before you pay again.';
const WHY = ['not enough GOOSE for the amount and the fee', 'the amount must be more than zero', 'the fee is below the smallest fee', 'the chain does not take a send to this address',
  'its number does not fit: another send used it, or an earlier one has not landed', 'the node did not accept its signature'];
const SAID = [
  'wrong password, or the key file was changed', 'word 5 is not on the list', 'the words do not check out: one is wrong or out of order',
  'is on its way. It lands in the next block. The goose honks when it does, and Activity shows the block.',
  'Landed in block 12,345', 'In block', '1 peer', '1 peer, catching up', '8 peers, catching up', 'Of circulating', 'Kind of lines', 'The explorer server is 1,200 blocks ahead of the node.',
  'The explorer server has not reached this block yet, so this is not shown.', '3 sends landed', '1.5 GOOSE reached goose1qqqq…zzzz', '3 sends were refused',
  'They did not land. ' + REFUSED + 'Some could still land until your next send uses their numbers.', 'They did not land. ' + REFUSED + CHECK,
  'It did not land. ' + REFUSED + 'It could still land until your next send uses its number.',
  ...WHY.map(w => '1.5 GOOSE did not land. ' + REFUSED + (w === WHY[0] || w === WHY[4] ? 'It could still land until your next send uses its number.' : 'The chain will never take it.') + ' Reason: ' + w + '.'),
  '1.5 GOOSE did not land. ' + REFUSED + CHECK + ' Reason: another send used its number.',
  'The node refused an earlier send, but it may have arrived after all, or may still arrive. Check with the person you paid, or on another node, before you send again.',
  'Open and mine by itself each time the wallet starts', 'Science carries on. Mining stops when the wallet locks after 15 minutes. To stop everything, choose Quit from the goose icon’s menu.',
  'Mining and science carry on. To stop everything, choose Quit from the goose icon’s menu.',
  'The node stopped: disk is full. The wallet started it again.', 'Anna. Science stays off until you turn it on.',
  'Why: settings.json is damaged. That file is not lost: it stays in the wallet’s folder, under a name with “damaged” in it once you press the button. If another program is only holding the file, quit the wallet, close that program and open the wallet again: your old settings are then back.',
  'Someone who knows your Kessler@Home password asked to move your science pay to another wallet. This wallet cannot cancel it while it is locked. Open it now and keep it open until this warning is gone, then change your Kessler password. A move that is not cancelled is made about 7 days after it was asked for.',
  'Paste the account key from your Kessler@Home account page. It looks like 570_ followed by 32 letters and digits. The wallet uses it once to sign in, then drops it: it is never saved and never logged.',
  'It is damaged, or another file took its place. The wallet still holds your key, but only until it quits. Make sure you have your 24 words on paper, move that file away, then put yours back. If you put this file there yourself, quit the wallet and open it again to use it.',
  'The node cannot start: another wallet or node is using this folder; close it first. The wallet starts it again by itself, after a pause.', 'This proof is not good: the signature does not match the message.',
  'The wallet could not link by itself: your Kessler@Home name holds another wallet\'s code. If it is an old one (a Goose3 test wallet\'s), enter your Kessler user ID 5 in the link card and this wallet puts goose:ab in its place. If it is your wallet on another PC, leave it: that wallet is paid for this account. Link your Kessler@Home account: put goose:ab in your Kessler user name, in place of any old [goose:...] code, then enter your Kessler user ID here.',
];
// What the screens say whole (the text between two tags, or a sentence in quotes, with nothing put into it) and what the
// shared web code answers when it refuses (the web wallet's own sentences are tested in its repository): every pack has words for each, so a new sentence cannot stay English unnoticed.
const ROOT = join(LANG, '..', '..', '..', '..', '..'), P = '[A-Z][A-Za-z0-9 ,.:;’“”()@%/…!?-]*';
const ui = SCRIPTS.map(f => readFileSync(join(UI, f), 'utf8')).join('\n');
const TEXTS = [...ui.matchAll(new RegExp(`>(${P})<|(['"\`])(${P}[.!?…])\\2`, 'g'))].map(m => m[1] || m[3]).filter(s => / [A-Za-z]{2}/.test(s));
const REFUSALS = [...readFileSync(join(ROOT, 'web', 'src', 'node.js'), 'utf8').matchAll(/fail\((['"])((?:(?!\1)[^`$\\])+)\1[,)]/g)].map(m => m[2]);
// What the wallet program answers and says of itself: a number and a name where it puts something in, as it is written and as
// some screens show it (a capital first, a full stop last).
const RUST = join(LANG, '..', '..', 'src'), KEYS = join(RUST, '..', '..', 'goose-wallet', 'src');
const files = [...['account', 'backend', 'contacts', 'explorer', 'full', 'kessler', 'science', 'store', 'update'].map(f => join(RUST, f + '.rs')), ...['keyfile', 'message', 'node', 'send', 'words'].map(f => join(KEYS, f + '.rs'))];
// English on purpose: for whoever changes a file or the program by hand, or for the log (and one that is always part of the last
// message of SAID)
const KEPT = /^(not (a|the) |no (folder|program path)|Argon2 settings:|sealed secret|the secret could not be sealed|the new signature does not check|an empty password protects|a key file's name cannot|the key file needs|.* is not an address like|24 words are needed$|mining moved |your Kessler@Home name holds another wallet's code)/;
const said = files.flatMap(f => [...readFileSync(f, 'utf8').replace(/^#\[cfg\(test\)\][^]*?^}/gm, '').matchAll(/(?:Err|ok_or|ok_or_else|map_err|Some|push|=>|warnings|note = |let \w+ =)[\s(|_e]*(?:format!\(\s*)?"((?:\\[^]|[^"\\])*)"/g)])
  .map(m => m[1].replace(/\\\n\s*/g, '').replace(/\\"/g, '"')
    .replace('{SAFE}', 'Your GOOSE is safe: it is on the chain, not in this file.').replace(/{why}$|^{}(?=The )/, '')).filter(s => /^[A-Za-z{].* [a-z]+ .*[a-z]/.test(s) && !KEPT.test(s));
// What the Mine and Science pictures draw while a task goes on and ends, shares count and a block is found: no text on the page,
// so the pictures ask the engine themselves. They are run here for a while on a canvas that only notes what is written on it.
const DRAWN = ['fresh task', 'task finished', 'Task finished', 'task 5%', '+1 share', '+2 shares', '+1,234 credit', 'HONK!'];
const PICTURES = ['mascot.js', 'raid.js', 'sky.js'].map(f => readFileSync(join(LANG, '..', f), 'utf8')).join('\n');
const PLAY = `{
  const raid = GOOSE_RAID.createRaid(canvas), sky = GOOSE_SKY.createSky(canvas), run = n => { while (n--) tick(); };
  raid.setData({ ein: { running: true, progress: 0.5 }, hash: { on: true, rate: 1 } }); sky.setData({ running: true, progress: 0 });
  raid.setShown(true); sky.setShown(true); sky.setData({ progress: 0.05 });
  raid.shares(1); run(150); raid.shares(2); run(150);
  sky.taskDone(null); run(20); sky.taskDone(1234); raid.taskDone(); run(20);
  raid.setData({ ein: { running: true, progress: 0 } }); sky.setData({ progress: 0 }); raid.block(); run(400);
}`;
function drawn(w) {
  const texts = new Set(), next = []; let now = 0;
  const pen = { fillText: s => texts.add(s), measureText: () => ({ width: 50 }), createImageData: () => ({ data: [] }) };
  const g = new Proxy(pen, { get: (o, k) => o[k] || (() => {}), set: () => true });
  w.canvas = { clientWidth: 1340, clientHeight: 700, getContext: () => g };
  Object.assign(w, { performance: { now: () => now }, requestAnimationFrame: f => next.push(f), cancelAnimationFrame() {}, IntersectionObserver: class { observe() {} } });
  w.tick = () => { now += 33; for (const f of next.splice(0)) f(now); };
  w.document.createElement = () => ({ getContext: () => g });
  vm.runInContext(PICTURES + PLAY, w);
  return texts;
}
check(TEXTS.length > 400 && REFUSALS.length > 0, 'the texts of the screens and of the shared web code');
const packs = readFileSync(join(LANG, 'index.js'), 'utf8').match(/(?<=GOOSE_I18N\.have\(')[^']+/g);
check(packs.length >= 10, 'the list of packs');
for (const code of packs) {
  // a page with nothing on it: the engine only needs somewhere to hang its watcher
  const el = { classList: { add() {}, remove() {} }, nodeType: 1, closest: () => null, matches: () => false, getAttribute: () => null };
  const w = { document: { currentScript: null, documentElement: el, body: el, createTreeWalker: () => ({ nextNode: () => null }) }, setTimeout: () => 0, MutationObserver: class { observe() {} }, NodeFilter: {} };
  w.window = w; vm.createContext(w);
  for (const f of ['i18n.js', code + '.js']) vm.runInContext(readFileSync(join(LANG, f), 'utf8'), w);
  w.GOOSE_I18N.use(code);
  for (const s of new Set([...TEXTS, ...REFUSALS])) check(w.GOOSE_I18N.word(s) != null, `${code}: no words for: ${s}`);
  const word = s => w.GOOSE_I18N.word(s), full = s => s[0].toUpperCase() + s.slice(1).replace(/[^.!?]$/, '$&.');
  for (const s of new Set(said)) {
    const as = ['7', 'Xq'].flatMap(a => ['7', 'Xq'].map(b => { let k = 0; return s.replace(/\{\w*\}/g, () => k++ % 2 ? b : a); }));
    check((/^[A-Z]/.test(s) || as.some(t => word(t) != null)) && as.some(t => word(full(t)) != null), `${code}: no words for: ${s}`);
  }
  for (const s of SAID) { const v = w.GOOSE_I18N.word(s); check(v != null && !/\b(the|your|was|did|its)\b/i.test(v), `${code}: ${s} -> ${v}`); }
  const seen = drawn(w);
  for (const s of DRAWN) check(word(s) != null && seen.has(w.GOOSE_I18N.t(s)), `${code}: the pictures do not draw "${s}" in the pack's words`);
  // never half: one sentence without words (a name, a node's own text) leaves the whole message as it was written
  check(w.GOOSE_I18N.word('Zq xv. Try again in a moment.') == null && w.GOOSE_I18N.word('Try again in a moment.') != null, `${code}: a message is never half translated`);
  // only whole sentences are taken apart, and only a line that is a whole sentence answers for one: a name someone chose stays as written
  for (const [s, kept] of [['To · Pool. Send', 'Pool. Send'], ['GOOSE zq xv. Try again in a moment.', 'Try again in a moment.']])
    check((w.GOOSE_I18N.word(s) || s).endsWith(kept), `${code}: ${s} -> ${w.GOOSE_I18N.word(s)}`);
}
check(said.length > 300, 'the messages of the wallet program');
console.log(`web wallet words: ${ok} checks passed, ${bad} failed`);
process.exit(bad ? 1 : 0);
