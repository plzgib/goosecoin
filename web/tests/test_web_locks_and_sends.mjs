// Behavioral regression tests for web/src/goose-web.js:
//   1. Mutating keyfile/send operations (wallet.create AND wallet.send) fail closed without Web Locks.
//   2. Real Web Locks mutual exclusion serializes overlapping sends/keyfile operations (sends -> keyfile order).
//   3. Cross-tab keyfile replacement locks the open tab via `storage` event AND via `still()` pre-event guard.
//   4. Send deduplication preserves confirmed "in block" status over stale duplicates.
//   5. A lagging node below a send's confirmed height does not revert it to "on its way".
//
//   sh web/tests/run.sh
import { cpSync, mkdtempSync, rmSync, symlinkSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { argon2id } from '@noble/hashes/argon2.js';

const HERE = dirname(fileURLToPath(import.meta.url));
const WEB = join(HERE, '..');
const NET = 'goosecoin-3-test';
const KEY = (k) => `goose-web/${NET}/${k}`;

let ok = 0, bad = 0;
const check = (cond, what) => { if (cond) ok++; else { bad++; console.error('FAIL', what); } };

// Minimal browser harness with a REAL per-name async mutex for navigator.locks.
const lsData = new Map();
const evListeners = new Map();
let mockTipHeight = 120;
let mockTxHandler = () => ({ status: 'unknown' });
let locksEnabled = false;
const lockTails = new Map();
const lockActive = new Map();
const lockMaxConcurrent = new Map();
const lockTrace = [];
let sendSaveEvents = [];
let txPostEvents = [];

function lockRequest(name, fn) {
  const prev = lockTails.get(name) || Promise.resolve();
  let release;
  const mine = new Promise((r) => { release = r; });
  lockTails.set(name, prev.then(() => mine));
  return prev.then(async () => {
    const cur = (lockActive.get(name) || 0) + 1;
    lockActive.set(name, cur);
    lockMaxConcurrent.set(name, Math.max(lockMaxConcurrent.get(name) || 0, cur));
    lockTrace.push(`enter:${name}`);
    try {
      return await fn({});
    } finally {
      lockTrace.push(`exit:${name}`);
      lockActive.set(name, (lockActive.get(name) || 1) - 1);
      release();
    }
  });
}

globalThis.window = globalThis;
globalThis.top = globalThis;
globalThis.self = globalThis;
globalThis.document = { documentElement: { classList: { add() {} } } };
globalThis.localStorage = {
  getItem: (k) => (lsData.has(k) ? lsData.get(k) : null),
  setItem: (k, v) => {
    if (k === KEY('sends')) {
      const snap = {
        sendsLock: lockActive.get(KEY('sends')) || 0,
        keyfileLock: lockActive.get(KEY('keyfile')) || 0,
      };
      sendSaveEvents.push(snap);
      lockTrace.push('save:sends');
    }
    lsData.set(k, String(v));
  },
  removeItem: (k) => { lsData.delete(k); },
};
globalThis.addEventListener = (ev, fn) => {
  if (!evListeners.has(ev)) evListeners.set(ev, []);
  evListeners.get(ev).push(fn);
};
globalThis.setInterval = () => 0;
globalThis.Worker = class MockKdfWorker {
  postMessage(data) {
    queueMicrotask(() => {
      try {
        const key = argon2id(data.pw, data.salt, { m: data.m, t: data.t, p: data.p, dkLen: 32 });
        if (this.onmessage) this.onmessage({ data: { key } });
      } catch (err) {
        if (this.onmessage) this.onmessage({ data: { error: String(err) } });
      }
    });
  }
  terminate() {}
};
Object.defineProperty(globalThis, 'navigator', {
  configurable: true,
  value: {
    get locks() {
      if (!locksEnabled) return undefined;
      return { request: lockRequest };
    },
  },
});
globalThis.fetch = async (url, opts) => {
  const s = String(url);
  if (opts && opts.method === 'POST' && s.endsWith('/api/tx')) {
    txPostEvents.push({
      sendsLock: lockActive.get(KEY('sends')) || 0,
      keyfileLock: lockActive.get(KEY('keyfile')) || 0,
    });
    lockTrace.push('post:/api/tx');
    return { ok: true, status: 200, headers: new Headers({ 'content-length': '2' }), body: null, text: async () => '{}' };
  }
  let body = {};
  if (s.endsWith('/api/status')) {
    body = { height: String(mockTipHeight), time: '1800000000', ready: true, net_id: NET, chain_id: '11'.repeat(32) };
  } else if (s.includes('/api/quote')) {
    body = { enough: true };
  } else if (s.includes('/api/account')) {
    body = { balance: '5000000000', nonce: '5', held: [], vesting: [] };
  } else if (s.includes('/api/tx?id=')) {
    body = mockTxHandler(s);
  }
  const raw = JSON.stringify(body);
  return {
    ok: true,
    status: 200,
    headers: new Headers({ 'content-length': String(new TextEncoder().encode(raw).length) }),
    body: null,
    text: async () => raw,
  };
};

// Stage an ephemeral module-typed directory containing generated net.js alongside real web/src/* files.
const stage = mkdtempSync(join(tmpdir(), 'goose-web-locks-test-'));
try {
  writeFileSync(join(stage, 'package.json'), '{"type":"module"}\n');
  for (const f of ['goose-web.js', 'wallet-core.js', 'reads.js']) {
    cpSync(join(WEB, 'src', f), join(stage, f));
  }
  writeFileSync(
    join(stage, 'net.js'),
    `export default ${JSON.stringify({
      net: NET,
      chainId: '11'.repeat(32),
      node: 'http://127.0.0.1:9',
      minFee: '1000',
      genesisTime: 1700000000,
      version: '1.0.1',
    })};\n`
  );
  try {
    symlinkSync(join(WEB, 'vendor'), join(stage, 'node_modules'), 'junction');
  } catch {
    cpSync(join(WEB, 'vendor'), join(stage, 'node_modules'), { recursive: true });
  }

  const W = await import(pathToFileURL(join(stage, 'wallet-core.js')).href);
  await import(pathToFileURL(join(stage, 'goose-web.js')).href);
  const G = globalThis.window.goose;
  const lockedEvents = [];
  G.on('locked', (ev) => lockedEvents.push(ev));

  // 1. Without Web Locks: read-only app.info works, mutating wallet.create refuses with Web Locks error.
  locksEnabled = false;
  const info0 = await G.call('app.info');
  check(info0.wallet === 'none', 'app.info succeeds without Web Locks');
  let errNoLocks = '';
  try {
    await G.call('wallet.create', { password: 'test-password-1234', passphrase: null });
  } catch (e) {
    errNoLocks = e.message;
  }
  check(errNoLocks.includes('Web Locks'), `wallet.create refused without Web Locks (${errNoLocks})`);

  // 2. Unlock a sealed keyfile, then disable Web Locks and verify wallet.send ALSO refuses fail-closed.
  const pw = 'test-password-1234';
  const k1 = W.keysFromSecret(new Uint8Array(32).fill(7));
  const kf1 = W.sealKeyfile(k1, NET, pw);
  const k2 = W.keysFromSecret(new Uint8Array(32).fill(8));
  const kf2 = W.sealKeyfile(k2, NET, pw);
  lsData.set(KEY('keyfile'), kf1);
  locksEnabled = true;
  const unlocked = await G.call('wallet.unlock', { password: pw });
  check(unlocked.address === k1.address, 'wallet unlocks with matching keyfile');
  check((await G.call('app.info')).wallet === 'open', 'wallet reports open after unlock');

  locksEnabled = false;
  let sendNoLocksErr = '';
  try {
    await G.call('wallet.send', { to: k2.address, amount: '1', fee: '0.00001' });
  } catch (e) {
    sendNoLocksErr = e.message;
  }
  check(sendNoLocksErr.includes('Web Locks'), `wallet.send refused without Web Locks (${sendNoLocksErr})`);

  // 3. With real mutual-exclusion locks enabled, hold keyfile lock externally across wallet.send startup:
  //    wallet.send must wait behind the holder without persisting or broadcasting any tx, then acquire
  //    nested sends -> keyfile locks, persist sends + POST /api/tx while BOTH locks are held, and exit
  //    keyfile before exiting sends.
  locksEnabled = true;
  lockTrace.length = 0;
  lockMaxConcurrent.clear();
  sendSaveEvents = [];
  txPostEvents = [];
  mockTxHandler = () => ({ status: 'waiting' });
  let releaseExternalKeyfileLock;
  const externalHolder = lockRequest(KEY('keyfile'), async () => {
    lockTrace.push('external:hold');
    await new Promise((r) => { releaseExternalKeyfileLock = r; });
    lockTrace.push('external:release');
  });
  const sendPromise = G.call('wallet.send', { to: k2.address, amount: '1', fee: '0.00001' });
  await new Promise((r) => setTimeout(r, 40));
  // While external holder owns keyfile lock, wallet.send must NOT enter keyfile lock, save sends, or POST /api/tx.
  const keyfileEntersBeforeRelease = lockTrace.filter((x) => x === `enter:${KEY('keyfile')}`).length;
  check(keyfileEntersBeforeRelease === 1, `wallet.send waited behind external keyfile lock (enters=${keyfileEntersBeforeRelease})`);
  check(sendSaveEvents.length === 0, `no tx persisted while external holder owns keyfile lock (saves=${sendSaveEvents.length})`);
  check(txPostEvents.length === 0, `no tx broadcast while external holder owns keyfile lock (posts=${txPostEvents.length})`);
  releaseExternalKeyfileLock();
  await externalHolder;
  const sentRes = await sendPromise;
  check(Boolean(sentRes && sentRes.id), 'wallet.send completed after external keyfile lock released');
  check((lockMaxConcurrent.get(KEY('sends')) || 0) === 1, 'sends lock enforced strict mutual exclusion (max=1)');
  check((lockMaxConcurrent.get(KEY('keyfile')) || 0) === 1, 'keyfile lock enforced strict mutual exclusion (max=1)');
  check(
    sendSaveEvents.length >= 1 && sendSaveEvents[0].sendsLock === 1 && sendSaveEvents[0].keyfileLock === 1,
    `initial tx save ran inside BOTH sends and keyfile locks (${JSON.stringify(sendSaveEvents[0])})`
  );
  check(
    txPostEvents.length === 1 && txPostEvents[0].sendsLock === 1 && txPostEvents[0].keyfileLock === 1,
    `POST /api/tx broadcast ran inside BOTH sends and keyfile locks (${JSON.stringify(txPostEvents[0])})`
  );
  const idxSendsEnter = lockTrace.indexOf(`enter:${KEY('sends')}`);
  const idxExtRel = lockTrace.indexOf('external:release');
  const idxKfEnter = lockTrace.indexOf(`enter:${KEY('keyfile')}`, idxExtRel);
  const idxSave = lockTrace.indexOf('save:sends', idxKfEnter);
  const idxPost = lockTrace.indexOf('post:/api/tx', idxSave);
  const idxKfExit = lockTrace.indexOf(`exit:${KEY('keyfile')}`, idxPost);
  const idxSendsExit = lockTrace.indexOf(`exit:${KEY('sends')}`, idxKfExit);
  check(
    idxSendsEnter >= 0 && idxKfEnter > idxSendsEnter && idxKfEnter > idxExtRel
      && idxSave > idxKfEnter && idxPost > idxSave && idxKfExit > idxPost && idxSendsExit > idxKfExit,
    `nested critical-section order enter:sends < enter:keyfile < save < post < exit:keyfile < exit:sends (${JSON.stringify(lockTrace)})`
  );

  // 4. Cross-tab storage event locks the open tab immediately.
  lsData.set(KEY('keyfile'), kf2);
  for (const fn of evListeners.get('storage') || []) fn({ key: KEY('keyfile') });
  check((await G.call('app.info')).wallet === 'locked', 'storage keyfile change immediately locks tab');
  check(lockedEvents.some((e) => e && e.why === 'changed'), 'locked event carries why=changed');

  // 5. Re-unlock k2, then mutate keyfile in localStorage WITHOUT firing storage event: still() must catch it.
  lockedEvents.length = 0;
  await G.call('wallet.unlock', { password: pw });
  check((await G.call('app.info')).wallet === 'open', 're-unlocked second wallet');
  lsData.set(KEY('keyfile'), kf1);
  let stillErr = null;
  try {
    await G.call('wallet.send', { to: k1.address, amount: '1', fee: '0.00001' });
  } catch (e) {
    stillErr = e;
  }
  check(stillErr && stillErr.code === 'locked', `still() catches keyfile swap pre-event (${stillErr && stillErr.code})`);
  check((await G.call('app.info')).wallet === 'locked', 'tab is locked after still() detects swap');
  check(lockedEvents.some((e) => e && e.why === 'changed'), 'still() emits locked why=changed');

  // 6. Send deduplication preserves confirmed "in block" status over a stale non-confirmed duplicate,
  //    and a lagging node (tip < confirmed height) does not revert a confirmed send.
  lsData.set(KEY('keyfile'), kf1);
  const txid = 'aa'.repeat(32);
  lsData.set(KEY('sends'), JSON.stringify([
    { id: txid, status: 'in block 100', height: 100, nonce: '1', amount: '100000000', fee: '1000', to: k2.address, time: 1800000000 },
    { id: txid, status: 'on its way', height: null, nonce: '1', amount: '100000000', fee: '1000', to: k2.address, time: 1800000005 },
  ]));
  mockTipHeight = 80; // lagging node behind confirmed height 100
  let txLookups = 0;
  mockTxHandler = () => { txLookups++; return { status: 'unknown' }; };
  await G.call('wallet.unlock', { password: pw });
  await new Promise((r) => setTimeout(r, 50));
  const act = await G.call('wallet.activity');
  const matching = (act.items || []).filter((x) => x.id === txid);
  check(matching.length === 1, `duplicate txid deduplicated to 1 entry (got ${matching.length})`);
  check(matching[0] && matching[0].status === 'in block 100', `confirmed status preserved over stale duplicate (got ${matching[0] && matching[0].status})`);
  check(txLookups === 0, `lagging node (h=80 < 100) did not probe/revert confirmed send (lookups=${txLookups})`);

  // Negative control: when the node catches up past height 100 (h=105), tick() DOES probe /api/tx.
  mockTipHeight = 105;
  mockTxHandler = () => { txLookups++; return { status: 'mined', height: '100' }; };
  await G.call('wallet.unlock', { password: pw });
  await new Promise((r) => setTimeout(r, 50));
  check(txLookups >= 1, `caught-up node (h=105 >= 100) probes /api/tx cleanly (lookups=${txLookups})`);
} finally {
  rmSync(stage, { recursive: true, force: true });
}

console.log(`web wallet locks & sends: ${ok} checks passed, ${bad} failed`);
process.exit(bad ? 1 : 0);
