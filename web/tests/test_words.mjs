// The screens' joined messages in every language pack: the real engine (ui/lang/i18n.js) with each pack, on messages
// as the screens put them together from sentences and numbers. Each must come out whole in the pack's words.
import { readFileSync } from 'node:fs';
import { join } from 'node:path';
import vm from 'node:vm';
import { page, SCRIPTS, UI } from './dom.mjs';

const LANG = join(UI, 'lang');
let ok = 0, bad = 0;
const check = (cond, what) => { if (cond) ok++; else { bad++; console.error('FAIL', what); } };

const REFUSED = 'The GOOSE stays in your wallet. ', CHECK = 'Check with the person you paid before you pay again.';
const PROVISIONAL = 'Payment status may still change. ';
const WHY = ['not enough GOOSE for the amount and the fee', 'the amount must be more than zero', 'the fee is below the smallest fee', 'the chain does not take a send to this address',
  'its number does not fit: another send used it, or an earlier one has not landed', 'the node did not accept its signature'];
const SAID = [
  'wrong password, or the key file was changed', 'word 5 is not on the list', 'the words do not check out: one is wrong or out of order',
  'is on its way. It lands in the next block. The goose honks when it does, and Activity shows the block.',
  'Paid', 'arrived in block 11.', 'Waiting for confirmation', 'The chain will never take it.', 'Step 3 of 3',
  'Landed in block 12,345', 'In block', '1 peer', '1 peer, catching up', '8 peers, catching up', 'Of circulating', 'Kind of lines', 'The explorer server is 1,200 blocks ahead of the node.',
  'The explorer server has not reached this block yet, so this is not shown.', '3 sends landed', '1.5 GOOSE reached goose1qqqq…zzzz', '3 sends were refused',
  PROVISIONAL + 'Some could still land until your next send uses their numbers.', PROVISIONAL + CHECK, 'They did not land. ' + REFUSED + CHECK,
  PROVISIONAL + 'It could still land until your next send uses its number.',
  ...WHY.map(w => (w === WHY[0] || w === WHY[4] ? PROVISIONAL + 'It could still land until your next send uses its number.' : '1.5 GOOSE did not land. ' + REFUSED + 'The chain will never take it.') + ' Reason: ' + w + '.'),
  PROVISIONAL + CHECK + ' Reason: another send used its number.',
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
// Mine also has short labels, accessibility text and lower-case readouts that the shared scan misses.
const mine = ui.match(/\/\* =+ MINE:[^]*?(?=\/\* =+ POOL:)/)[0].replace(/^\s*(?:\/\*[^]*?\*\/|\/\/.*)$/gm, '');
const mineLabels = [...mine.matchAll(/>\s*([A-Za-z][^<>{}\n]*)(?=<\/?[a-z])|(?:aria-label|title|alt)="([^"]+)"|(?<!\w)'((?:[A-Za-z]|\d+ [A-Za-z])(?:\\'|[A-Za-z0-9 ,.:;’“”()@%/·…!?-])*)'/g)]
  .map(m => (m[1] || m[2] || m[3]).trim().replace(/\\'/g, "'"))
  .filter(s => (/^[A-Z][A-Za-z]| [A-Za-z]/.test(s) || s === 'today') && !/^(mut bad|pool not answering|waiting for the chain)$/.test(s));
const minePlaceholders = [...mine.matchAll(/\bplaceholder="([^"]+)"/g)].map(([, s]) => s);
const hashUnits = [...ui.match(/\bconst hashParts = [^\n]+/)[0].matchAll(/'([A-Za-z]+\/s)'/g)].map(([, s]) => s);
const MINE_LATIN = new Set([
  'GOOSE', // coin ticker
  'H/s', 'kH/s', 'MH/s', // hash-rate units
  'https://pool.example.org', // example pool URL
]);
const base = readFileSync(join(UI, 'base.js'), 'utf8');
// On Sunday just after midnight, all seven preceding afternoons take clock's weekday branch.
const blockClocks = vm.runInNewContext(base + `
  Array.from({ length: 7 }, (_, day) => GOOSE_BASE.clock(new Date(2026, 0, 4 + day, 14, 20).getTime() / 1000));
`, { Date: class extends Date {
  constructor(...parts) { super(...(parts.length ? parts : [2026, 0, 11])); }
} });
check(blockClocks.join(', ') === 'Sun 14:20, Mon 14:20, Tue 14:20, Wed 14:20, Thu 14:20, Fri 14:20, Sat 14:20',
  'the Mine block tape samples all seven weekday readouts');
const copyFeedback = await Promise.all([['Win32', true], ['Win32', false], ['MacIntel', false]].map(async ([platform, ok]) => {
  const button = { textContent: 'Copy' }, clipboard = ok ? { async writeText() {} } : undefined;
  await vm.runInNewContext(base + '\nGOOSE_BASE.copyText("example", button);', { button, navigator: { platform, clipboard }, setTimeout: () => 0 });
  return button.textContent;
}));
const months = ui.match(/\bMONTHS = \[([^\]]+)\]/)[1].match(/[A-Z][a-z]+/g);
const mineReadouts = [
  ['Goose pool payout +0.0220', 'Goose pool payout {*}'], ['Science vault release +0.0220', 'Science vault release +{*}'],
  ['GOOSE · block 7', 'GOOSE · {*}'], ...months,
  ...months.map(month => [`GOOSE since 7 ${month} 2026`, 'GOOSE since # {*} #']),
  ['7 ever', '{*} ever'], ['today · 7 all time', 'today · {*} all time'], "7.5% of the pool's", '20% over 7 days',
  ...['.', ', from your node.', ', reported by the pool.'].map(s => 'What mining and the goose pool paid this wallet' + s),
  'Stopped.', 'Mining.', 'Starting.', '7 s ago', '7 min ago', '7 h ago', '7 d ago',
  '2 of 4', ['2 of 4 CPU threads · last 10 minutes', '{*} of {*} CPU threads · last # minutes'],
  ['2 of 4 CPU threads. The bar below has the same switch.', '{*} of {*} CPU threads. The bar below has the same switch.'],
  ['2 payouts reached you', '{*} payouts reached you'], 'block 7', ['30 s', '# s'],
  ...blockClocks.map(s => [s, s.slice(0, 3) + ' #']),
  'average of the last 7 blocks · aim 30 s', 'average of the last few blocks · aim 30 s',
  ...['alone for the next block', 'for the RandomX pool'].map(s => [`Your CPU is hashing ${s}, and the goose is raiding the campus.`, 'Your CPU is hashing {*}, and the goose is raiding the campus.']),
];
// rbPaint capitalizes the science bridge's diagnostic, which has an entry under its source spelling.
const runBarBoinc = [
  "BOINC's own tool (boinccmd) was not found on this PC", "BOINC's own tool (boinccmd) would not start",
  'BOINC did not answer', 'BOINC did not answer in time', 'BOINC is not running',
  'BOINC would not let this account control it (on Linux: add yourself to the boinc group)',
  'BOINC was not found on this PC', 'BOINC would not let this account control it',
  'stopped: science is off', 'the wallet is closing', 'the science client is not running',
  'the science client closed its control port', 'the science client did not answer', 'the science client did not answer in time',
  "the science client's answer is too long", "the program on the science port refused the wallet's password",
  'the science client refused the request', 'the science client did not answer, so the wallet stopped it',
  "the science client refused the wallet's password, so the wallet stopped it",
  'the science client closed right after it started (is its port {*} in use?)',
  'the science client or its guard (setpriv --pdeathsig) ended right after it started (is its port {*} in use?)',
  'science cannot use the proxy in Settings: its address has characters BOINC may not take',
].map(key => [key[0].toUpperCase() + key.slice(1).replace('{*}', '31416'), key]);
const runBarLaunchErrors = [
  ...['BOINC would not start', "cannot make the science client's password", "cannot write the science client's password",
    'cannot make the science folder', 'cannot protect the science folder'].map(key => [key[0].toUpperCase() + key.slice(1) + ': example error', key + ': {*}']),
  ['Cannot write cc_config.xml: example error', 'cannot write {*}: {*}'],
  ['Boinc cannot be read', '{*} cannot be read'],
  ['Boinc is not the BOINC file this wallet was made for', '{*} is not the BOINC file this wallet was made for'],
  ['/example/bin/boinc is not a program this wallet will run (it must be a plain file owned by root that nobody else can change)',
    '{*} is not a program this wallet will run (it must be a plain file owned by root that nobody else can change)'],
];
const longBoinc = [...runBarBoinc, ...runBarLaunchErrors].filter(([message]) => message.length > 90);
const mineFeedback = [
  'Mining is on too.',
  ['Mining could not start (the pool\'s address does not read).', 'Mining could not start ({*}).'],
  'Your science is paid only in blocks this wallet helps mine, and one CPU thread is enough.',
  'Your science is paid only in blocks this wallet helps mine, so start mining on the Mine tab.',
  'Mining stays on while GPU science is on: your science is paid only in blocks this wallet helps mine (one CPU thread is enough).',
  'Switch science off or pause it first.',
  ['the node did not answer: example error', 'the node did not answer: {*}'],
  ['the goose pool did not answer: example error', 'the goose pool did not answer: {*}'],
  "the pool's address does not read",
];
// Shared header, run bar and notifications visible on Mine.
const mineShared = [
  'Report', 'Report a bug', 'Block …', ['Block 7', 'Block #'],
  'Testnet · block …', ['Testnet · block 7', 'Testnet · block #'],
  'Your node is not running', 'Testnet · Your node is not running',
  'catching up, block …', ['catching up, block 7', 'catching up, block #'],
  'Testnet · catching up, block …', ['Testnet · catching up, block 7', 'Testnet · catching up, block #'],
  'Chain from the goose pool', ['1 peer, your node', '1 peer, your node'], ['0 peers, your node', '# peers, your node'],
  ['2 peers, your node', '# peers, your node'],
  'Mining and science', 'Mining', 'Science', 'CPU threads for mining', 'threads',
  'GPU work for science, in percent of the time', 'GPU', 'Resume',
  'Off', 'Stopped', 'Starting', 'Pool not answering', 'Waiting for the chain',
  ['2 of 4 CPU threads', '{*} of {*} CPU threads'], ['60 percent of the time', '# percent of the time'],
  'No BOINC found', 'Running', 'No task right now', 'Paused',
  ...['14:20', ...blockClocks].map(time => [`Paused until ${time}`, 'Paused until {*}']),
  ...runBarBoinc, ...runBarLaunchErrors,
  'Not connected to Kessler: this science may not be paid', 'Kessler not linked',
  ui.match(/const DIAL_KEPT = '([^']+)'/)[1],
  'Mining turned on', 'Mining did not start', ...mineFeedback,
  'That did not work', 'Try again in a moment.',
  'You found a block', ['You found 2 blocks', 'You found {*} blocks'], 'The reward is on its way to your wallet.',
  'This PC found a block for the pool', ['This PC found 2 blocks for the pool', 'This PC found {*} blocks for the pool'],
  'If a block stays in the chain, the pool’s miners share its reward.', ['+0.0220 GOOSE', '{*} GOOSE'],
  'Received', ['Received, 2 times', '{*}, {*} times'],
  'RandomX pool payout', 'Goose pool payout', 'Science vault release',
  ['2 RandomX pool payouts', '{*} RandomX pool payouts'], ['2 goose pool payouts', '{*} goose pool payouts'],
  ['2 science vault releases', '{*} science vault releases'],
];
const pages = readFileSync(join(ROOT, 'node', 'crates', 'goose-node', 'src', 'mine', 'rx.rs'), 'utf8').match(/pub fn huge_pages\([^]*?^}/m)[0];
const pageLabel = mine.match(/put\('m-hp', [^`]*`([^`]+)\$\{m\.huge_pages\}`\)/)[1];
const minePages = [...pages.matchAll(/\(\s*"([^"]+)",\s*"([^"]+)"/g)]
  .flatMap(([, state, advice]) => [pageLabel + state, advice]);
const MINE_TEXTS = new Map([...mineLabels, ...minePlaceholders, ...hashUnits, ...copyFeedback, ...mineReadouts, ...minePages, ...mineShared]
  .map(s => typeof s === 'string' ? [s] : s));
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
const DRAWN_KEYS = new Map([['+1 share', '+{*} share{*}'], ['+2 shares', '+{*} share{*}'], ['+1,234 credit', '+{*} credit']]);
const PICTURES = ['mascot.js', 'raid.js', 'sky.js'].map(f => readFileSync(join(LANG, '..', f), 'utf8')).join('\n');
const PLAY = `{
  const raid = GOOSE_RAID.createRaid(canvas), sky = GOOSE_SKY.createSky(canvas), run = n => { while (n--) tick(); };
  raid.setData({ ein: { running: true, progress: 0.5 }, hash: { on: true, rate: 1 } }); sky.setData({ running: true, progress: 0 });
  raid.setShown(true); sky.setShown(true); sky.setData({ progress: 0.05 });
  run(1); raid.setData({ vault: { held: 2, note: 'reported by the pool' } }); run(1);
  raid.setData({ vault: { total: 3, held: 2, note: 'released after its hold' }, unit: 'GOOSE' }); run(1);
  raid.shares(1); run(150); raid.shares(2); run(150);
  sky.taskDone(null); run(20); sky.taskDone(1234); raid.taskDone(); run(20);
  raid.setData({ ein: { running: true, progress: 0 } }); sky.setData({ progress: 0 }); raid.block(); run(400);
}`;
function drawn(w) {
  const texts = new Set(), requested = new Set(), next = []; let now = 0;
  const i18n = w.GOOSE_I18N, translate = i18n.t;
  const pen = { fillText: s => texts.add(s), measureText: () => ({ width: 50 }), createImageData: () => ({ data: [] }) };
  const g = new Proxy(pen, { get: (o, k) => o[k] || (() => {}), set: () => true });
  w.canvas = { clientWidth: 1340, clientHeight: 700, getContext: () => g };
  Object.assign(w, { performance: { now: () => now }, requestAnimationFrame: f => next.push(f), cancelAnimationFrame() {}, IntersectionObserver: class { observe() {} } });
  w.tick = () => { now += 33; for (const f of next.splice(0)) f(now); };
  w.document.createElement = () => ({ getContext: () => g });
  i18n.t = s => { requested.add(s); return translate(s); };
  vm.runInContext(PICTURES + PLAY, w);
  i18n.t = translate;
  return { texts, requested };
}
// Follow a science update through the Mine run bar and deliver its text mutation to the real language watcher.
let boinc = 'connected', onSchedule, onMutation;
const minePage = page('#mine', {
  goose: {
    on(event, handler) { if (event === 'schedule') onSchedule = handler; },
    async call(method) {
      if (method === 'app.info') return { edition: 'full', wallet: 'open' };
      if (method === 'science.status') return { gpu: 'on', client: 'bundled', boinc };
      if (method === 'pool.stats') return { blocks: { day: 0, all: 0 }, shares: { day: 0 }, list: [] };
      return {};
    },
  },
  setTimeout: () => 0, performance: { now: () => 0 },
  MutationObserver: class {
    constructor(handler) { onMutation = handler; }
    observe() {}
  },
});
minePage.document.createTreeWalker = () => ({ nextNode: () => null });
minePage.run('lang', 'i18n.js');
for (const file of SCRIPTS) {
  if (file === 'app.js') vm.runInContext('GOOSE_RAID.createRaid = () => new Proxy({}, { get: () => () => [0, 0] })', minePage.window);
  minePage.run(file);
}
await minePage.settle(1);
async function renderedBoinc(message) {
  boinc = message;
  onSchedule();
  await minePage.settle(1);
  const status = minePage.document.querySelector('[data-b="rb-sv"]');
  const node = {
    nodeType: 3, parentElement: status,
    get data() { return status.textContent; },
    set data(text) { status.textContent = text; },
  };
  onMutation([{ type: 'childList', addedNodes: [node] }]);
  return status.textContent;
}
check(TEXTS.length > 400 && REFUSALS.length > 0, 'the texts of the screens and of the shared web code');
const packs = readFileSync(join(LANG, 'index.js'), 'utf8').match(/(?<=GOOSE_I18N\.have\(')[^']+/g);
check(packs.length >= 10, 'the list of packs');
for (const code of packs) {
  // a page with nothing on it: the engine only needs somewhere to hang its watcher
  const el = { classList: { add() {}, remove() {} }, nodeType: 1, closest: () => null, matches: () => false, getAttribute: () => null };
  const w = { document: { currentScript: null, documentElement: el, body: el, createTreeWalker: () => ({ nextNode: () => null }) }, setTimeout: () => 0, MutationObserver: class { observe() {} }, NodeFilter: {} };
  w.window = w; vm.createContext(w);
  let registration = [];
  w.GOOSE_I18N = { pack: (...args) => { registration = args; } };
  vm.runInContext(readFileSync(join(LANG, code + '.js'), 'utf8'), w);
  const [declared, pack] = registration;
  check(declared === code && pack?.t, `${code}: pack registered as ${declared}`);
  if (declared !== code || !pack?.t) continue;
  vm.runInContext(readFileSync(join(LANG, 'i18n.js'), 'utf8'), w);
  const i18n = w.GOOSE_I18N;
  i18n.pack(declared, pack);
  await i18n.use(code);
  const word = s => i18n.word(s), full = s => s[0].toUpperCase() + s.slice(1).replace(/[^.!?]$/, '$&.');
  // Only the named template can stand in for a Mine readout. An unrelated fallback may leave words untranslated.
  const mineWord = (s, key = Object.hasOwn(pack.t, s) ? s : s.replace(/\d[\d,]*(?:[.:]\d+)*/g, '#')) => {
    const own = Object.hasOwn(pack.t, key) && !!pack.t[key].trim();
    if (MINE_LATIN.has(s)) check(i18n.t(s) === s, `${code}: expected unchanged Mine text: ${s}`);
    else check(own && word(s) != null, `${code}: no usable pack entry for: ${key}`);
  };
  for (const [s, key] of MINE_TEXTS) mineWord(s, key);
  const runBarLanguage = minePage.window.GOOSE_I18N;
  runBarLanguage.pack(declared, pack);
  await runBarLanguage.use(code);
  for (const [message, key] of longBoinc) {
    const expected = i18n.t(message);
    const shown = await renderedBoinc(message);
    check(expected !== message && shown === expected, `${code}: Mine run bar did not render the translation for: ${key} -> ${shown}`);
  }
  for (const unit of hashUnits) {
    const speed = `42 ${unit}`;
    check((word(speed) ?? speed) === speed, `${code}: expected unchanged run-bar hash rate: ${speed}`);
  }
  for (const s of new Set([...TEXTS, ...REFUSALS])) if (!MINE_TEXTS.has(s)) check(word(s) != null, `${code}: no words for: ${s}`);
  for (const s of new Set(said)) {
    const as = ['7', 'Xq'].flatMap(a => ['7', 'Xq'].map(b => { let k = 0; return s.replace(/\{\w*\}/g, () => k++ % 2 ? b : a); }));
    check((/^[A-Z]/.test(s) || as.some(t => word(t) != null)) && as.some(t => word(full(t)) != null), `${code}: no words for: ${s}`);
  }
  for (const s of SAID) { const v = w.GOOSE_I18N.word(s); check(v != null && !/\b(the|your|was|did|its)\b/i.test(v), `${code}: ${s} -> ${v}`); }
  const { texts, requested } = drawn(w);
  for (const s of requested) mineWord(s, DRAWN_KEYS.get(s));
  for (const s of DRAWN) check(texts.has(i18n.t(s)), `${code}: the pictures do not draw "${s}" in the pack's words`);
  // never half: one sentence without words (a name, a node's own text) leaves the whole message as it was written
  check(w.GOOSE_I18N.word('Zq xv. Try again in a moment.') == null && w.GOOSE_I18N.word('Try again in a moment.') != null, `${code}: a message is never half translated`);
  // only whole sentences are taken apart, and only a line that is a whole sentence answers for one: a name someone chose stays as written
  for (const [s, kept] of [['To · Pool. Send', 'Pool. Send'], ['GOOSE zq xv. Try again in a moment.', 'Try again in a moment.']])
    check((w.GOOSE_I18N.word(s) || s).endsWith(kept), `${code}: ${s} -> ${w.GOOSE_I18N.word(s)}`);
}
check(said.length > 300, 'the messages of the wallet program');
console.log(`web wallet words: ${ok} checks passed, ${bad} failed`);
process.exit(bad ? 1 : 0);
