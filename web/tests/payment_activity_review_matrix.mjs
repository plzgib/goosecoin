import { isDeepStrictEqual } from 'node:util';
import { Scenario, accepted, busy, mined, paymentMatrixNode, record, refused, txid, unknown } from './payment_activity_matrix.mjs';

function count(trace, kind) {
  return trace.filter(entry => entry.kind === kind).length;
}

function events(result, name, id) {
  return result.value.filter(([event, row]) => event === name && row.id === id).length;
}

async function draft(scenario, historical) {
  if (historical) {
    await scenario.call('wallet.quote', scenario.data);
    scenario.confirm = { ...scenario.data };
  } else {
    await scenario.quote();
  }
}

async function submit(scenario, answer, historical) {
  if (!historical) return scenario.send(answer);
  scenario.node.offer = answer;
  const result = await scenario.call('wallet.send', scenario.confirm);
  scenario.id = result.id ?? (await scenario.activity()).find(row => row.kind === 'sent')?.id;
  scenario.originalBytes = scenario.node.trace.filter(row => row.kind === 'post').at(-1)?.bytes;
  if (!scenario.id || !scenario.originalBytes) throw new Error('No original payment was saved or posted');
  return result;
}

async function wrongOffer(scenario, retry, historical) {
  await scenario.open();
  await draft(scenario, historical);
  const reply = refused('E_TX_FEE');
  reply.body.id = txid(999);
  const receipt = await submit(scenario, retry ? busy : reply, historical);
  if (scenario.id === reply.body.id) throw new Error('Loopback returned the original ID in the differing-ID probe');
  if (retry) {
    scenario.node.offer = reply;
    await scenario.request('reoffer');
    await scenario.tick();
  }
  const before = await scenario.status();
  scenario.node.tip = 201;
  scenario.node.nonce = 1;
  scenario.node.lookup = id => mined(id, 201, 201);
  const result = await scenario.scope(() => scenario.tick());
  const after = await scenario.status();
  // Before confirmations carried an intent ID, an equivalent direct RPC was a new send.
  const replay = historical ? null : (await scenario.call('wallet.send', scenario.confirm)).status;
  const posted = scenario.node.trace.filter(row => row.kind === 'post');
  return {
    before, gets: result.lookups.length, after, replay, posts: posted.length,
    exactBytes: posted.every(row => row.bytes === scenario.originalBytes),
    warned: Array.isArray(receipt.warnings) && receipt.warnings.length > 0,
  };
}

async function legacyEcho(scenario, echo) {
  await scenario.open();
  await scenario.quote();
  const reply = refused('E_TX_FEE');
  if (echo === null) reply.body.id = null;
  await scenario.send(reply);
  return { status: await scenario.status(), posts: count(scenario.node.trace, 'post') };
}

async function lookupReply(scenario, answer, historical, nonce = 1) {
  await scenario.open();
  await draft(scenario, historical);
  await submit(scenario, busy, historical);
  scenario.node.tip = 201;
  scenario.node.nonce = nonce;
  scenario.node.lookup = answer;
  const result = await scenario.scope(() => scenario.tick());
  return { gets: result.lookups.length, status: await scenario.status(), landed: events(result, 'landed', scenario.id) };
}

async function partialFinalTip(scenario, historical, failedFirst = false) {
  await scenario.open();
  const other = txid(1);
  scenario.id = txid(0);
  scenario.node.nonce = 1;
  // The old tracker queued newer Activity rows first.
  const ids = historical || failedFirst ? [other, scenario.id] : [scenario.id, other];
  const firstTime = Math.floor(Date.now() / 1000) - 60;
  await scenario.seed(ids.map((id, index) => record(id, 'refused (E_TX_FUNDS)', { time: String(firstTime + index) })));
  await scenario.tick();
  scenario.node.tip = 320;
  const failed = failedFirst ? { status: 503, body: { ok: false, error: 'bad_request' } } : busy;
  scenario.node.lookup = id => id === scenario.id ? mined(id, 319, 320) : failed;
  const result = await scenario.scope(() => scenario.tick());
  return {
    targetGets: result.lookups.length,
    batchGets: count(result.trace, 'lookup'),
    failedFirst: result.trace.find(row => row.kind === 'lookup')?.id === other,
    status: await scenario.status(),
    landed: events(result, 'landed', scenario.id),
  };
}

async function prunedIntent(scenario, historical) {
  await scenario.open();
  const heights = new Map();
  scenario.node.lookup = id => heights.has(id) ? mined(id, heights.get(id), scenario.node.tip) : unknown(id);
  let firstId, old, priorMatch = null;
  for (let i = 0; i <= 200; i++) {
    await draft(scenario, historical);
    await submit(scenario, accepted, historical);
    if (i === 0) {
      firstId = scenario.id;
      old = scenario.confirm;
    }
    scenario.node.nonce++;
    scenario.node.tip++;
    heights.set(scenario.id, scenario.node.tip);
    await scenario.tick();
    if (await scenario.status() !== `in block ${scenario.node.tip}`) {
      throw new Error(`Payment ${i + 1} did not settle during the retention setup`);
    }
    if (i === 199 && !historical) priorMatch = (await scenario.call('wallet.send', old)).id === firstId;
  }
  const retained = (await scenario.activity()).some(row => row.id === firstId);
  const result = await scenario.scope(() => scenario.call('wallet.send', old));
  let reopenedOk = null;
  let reopenedPosts = null;
  if (!historical) {
    await scenario.request('reload');
    const reopened = await scenario.scope(() => scenario.call('wallet.send', old));
    reopenedOk = reopened.value.ok;
    reopenedPosts = reopened.posts.length;
  }
  return { priorMatch, retained, replayOk: result.value.ok, postDelta: result.posts.length, reopenedOk, reopenedPosts };
}

async function retainedIntent(scenario) {
  await scenario.open();
  await scenario.quote();
  await scenario.send(accepted);
  const result = await scenario.scope(() => scenario.call('wallet.send', { ...scenario.confirm, amount: '0.2' }));
  return { same: result.value.id === scenario.id, postDelta: result.posts.length };
}

async function unboundIntent(scenario, reopen) {
  await scenario.open();
  await scenario.quote();
  if (reopen) await scenario.request('reload');
  const args = reopen ? scenario.confirm : { ...scenario.confirm, amount: '0.2' };
  const result = await scenario.scope(() => scenario.call('wallet.send', args));
  return { ok: result.value.ok, postDelta: result.posts.length };
}

async function legacyIntent(scenario) {
  await scenario.open();
  const result = await scenario.call('wallet.send', scenario.data);
  return { ok: result.ok, posts: count(scenario.node.trace, 'post') };
}

async function duplicateTxIntents(scenario) {
  await scenario.open();
  await scenario.quote();
  const firstIntent = scenario.confirm;
  const first = await scenario.send(refused('E_TX_FEE'));
  await scenario.quote();
  const secondIntent = scenario.confirm;
  const second = await scenario.send(accepted);
  const replay = await scenario.scope(async () => [
    await scenario.call('wallet.send', firstIntent),
    await scenario.call('wallet.send', secondIntent),
  ]);
  return {
    same: first.id === second.id,
    separateQuotes: firstIntent.intent_id !== secondIntent.intent_id,
    posted: count(scenario.node.trace, 'post'),
    rows: (await scenario.activity()).filter(row => row.kind === 'sent').length,
    bothReplayed: replay.value.every(reply => reply.ok && reply.id === first.id && reply.status === second.status),
    replayPosts: replay.posts.length,
  };
}

async function openQueue(scenario) {
  await scenario.open();
  const rows = Array.from({ length: 17 }, (_, index) => record(txid(index), 'refused (E_TX_FUNDS)'));
  await scenario.seed(rows);
}

function inspected(result) {
  return result.trace.filter(row => row.kind === 'lookup').map(row => row.id);
}

async function queueSameTipReopen(scenario) {
  await openQueue(scenario);
  const first = inspected(await scenario.scope(() => scenario.tick()));
  await scenario.request('reload');
  const second = inspected(await scenario.scope(() => scenario.tick()));
  return { first: first.length, second: second.length, covers17: new Set([...first, ...second]).size === 17 };
}

async function queueArrival(scenario) {
  await openQueue(scenario);
  const first = inspected(await scenario.scope(() => scenario.tick()));
  await scenario.quote();
  await scenario.send(refused('E_TX_FUNDS'));
  scenario.node.tip += 3;
  const second = inspected(await scenario.scope(() => scenario.tick()));
  return {
    first: first.length, second: second.length, oldTailFirst: second[0] === txid(16),
    posted: count(scenario.node.trace, 'post'),
  };
}

async function blockWrite(scenario, action) {
  await scenario.request('review_block_activity_write');
  try { return await action(); }
  finally { await scenario.request('review_unblock_activity_write'); }
}

async function persistenceNotice(scenario) {
  return Boolean((await scenario.call('wallet.activity')).notice);
}

async function persistRefusal(scenario) {
  await scenario.open();
  await scenario.quote();
  await scenario.hold('post');
  const [item] = await scenario.activity();
  scenario.id = item.id;
  const transient = await blockWrite(scenario, async () => {
    await scenario.release(refused('E_TX_FUNDS'));
    return { notice: await persistenceNotice(scenario), memory: await scenario.status() };
  });
  await scenario.tick();
  await scenario.request('reload');
  return { ...transient, reopened: await scenario.status(), posts: count(scenario.node.trace, 'post') };
}

async function persistSettled(scenario, reopenFirst) {
  await scenario.setup('P', '');
  scenario.node.nonce = 1;
  scenario.node.tip = 201;
  scenario.node.lookup = id => mined(id, 201, 201);
  const transient = await blockWrite(scenario, async () => {
    await scenario.tick();
    return { notice: await persistenceNotice(scenario), memory: await scenario.status() };
  });
  if (!reopenFirst) await scenario.tick();
  await scenario.request('reload');
  const reopened = await scenario.status();
  if (!reopenFirst) return { ...transient, reopened };
  await scenario.tick();
  return { ...transient, reopened, recovered: await scenario.status() };
}

async function persistQueue(scenario) {
  await openQueue(scenario);
  const transient = await blockWrite(scenario, async () => {
    const first = inspected(await scenario.scope(() => scenario.tick()));
    return { notice: await persistenceNotice(scenario), first: first.length };
  });
  await scenario.tick();
  await scenario.request('reload');
  scenario.node.tip++;
  const second = inspected(await scenario.scope(() => scenario.tick()));
  return { ...transient, second: second.length, oldTailFirst: second[0] === txid(16) };
}

async function paidDeepNoReoffer(scenario) {
  await scenario.open();
  await scenario.quote();
  await scenario.send(accepted);
  scenario.node.nonce = 1;
  scenario.node.tip = 20000;
  scenario.node.lookup = id => mined(id, 201, scenario.node.tip);
  await scenario.tick();
  if (await scenario.status() !== 'in block 201') throw new Error('Fixture did not establish a deep receipt');
  scenario.node.nonce = 0;
  scenario.node.tip++;
  scenario.node.lookup = unknown;
  await scenario.request('reoffer');
  const result = await scenario.scope(() => scenario.tick());
  return { status: await scenario.status(), lookups: result.lookups.length, posts: result.posts.length };
}

async function latePostAfterReorg(scenario) {
  await scenario.setup('I', '');
  scenario.node.nonce = 1;
  scenario.node.tip = 201;
  scenario.node.lookup = id => mined(id, 201, 201);
  await scenario.tick();
  const first = await scenario.status();
  scenario.node.nonce = 0;
  scenario.node.tip++;
  scenario.node.lookup = unknown;
  await scenario.tick();
  const reorg = await scenario.status();
  const reply = await scenario.release(refused('E_TX_FEE'));
  return {
    first, reorg, receipt: reply.status, after: await scenario.status(), same: reply.id === scenario.id,
    posts: count(scenario.node.trace, 'post'),
  };
}

async function rejectedMinedThenSettled(s, historical, alter) {
  await s.open();
  s.node.tip = 3000;
  await draft(s, historical);
  await submit(s, busy, historical);
  s.node.tip++;
  s.node.nonce = 1;
  s.node.lookup = id => {
    const reply = mined(id, 3001, s.node.tip);
    Object.assign(reply.body, alter);
    return reply;
  };
  const invalid = await s.scope(() => s.tick());
  const before = await s.status();
  await s.request('reload');
  s.node.lookup = id => mined(id, 3001, s.node.tip);
  s.node.tip++;
  const corrected = await s.scope(() => s.tick());
  return {
    before, invalidLanded: events(invalid, 'landed', s.id), after: await s.status(),
    correctionGets: corrected.lookups.length, posts: count(s.node.trace, 'post'),
  };
}

async function timeoutLastTip(s, historical) {
  await s.open();
  s.id = txid(2);
  const other = txid(1);
  const records = [record(other, 'refused (E_TX_FUNDS)', { time: '1' }),
    record(s.id, 'refused (E_TX_FUNDS)', { time: '2' })];
  await s.seed(historical ? records.reverse() : records);
  await s.tick();
  s.node.tip = 320;
  s.node.nonce = 1;
  s.node.lookup = id => id === s.id ? mined(id, 319, s.node.tip) : busy;
  let release;
  const response = new Promise(resolve => { release = resolve; });
  s.node.pause = { matches: url => url.searchParams.get('id') === other, notify() {}, response };
  const start = Date.now();
  let lastTip;
  try { lastTip = await s.scope(() => s.tick()); }
  finally { release(busy); }
  const timedOut = Date.now() - start >= 4000;
  const first = lastTip.trace.find(entry => entry.kind === 'lookup')?.id === other;
  const before = await s.status();
  await s.request('reload');
  s.node.tip++;
  const next = await s.scope(() => s.tick());
  const after = await s.status();
  s.node.tip++;
  const later = await s.scope(() => s.tick());
  const spentRetryGets = later.trace.filter(row => row.kind === 'lookup' && row.id === other).length;
  return { timedOut, failedFirst: first, before, nextGets: next.lookups.length, after, spentRetryGets };
}

const historicalCases = new Set([
  'post-wrong-first', 'post-wrong-retry', 'lookup-partial-final-tip',
  'lookup-false-ok', 'lookup-zero-confirmations', 'replay-pruned',
  'lookup-genesis', 'lookup-timeout-last-tip',
]);

const probes = new Map([
  ['post-wrong-first', (s, historical) => wrongOffer(s, false, historical)],
  ['post-wrong-retry', (s, historical) => wrongOffer(s, true, historical)],
  ['post-missing-echo', s => legacyEcho(s, undefined)],
  ['post-null-echo', s => legacyEcho(s, null)],
  ['lookup-false-ok', (s, historical) => lookupReply(s, id => {
    const reply = mined(id, 201, 201);
    reply.body.ok = false;
    return reply;
  }, historical)],
  ['lookup-zero-confirmations', (s, historical) => lookupReply(s, id => {
    const reply = mined(id, 201, 201);
    reply.body.confirmations = '0';
    return reply;
  }, historical)],
  ['lookup-wrong-id', s => lookupReply(s, () => mined(txid(999), 201, 201), false)],
  ['lookup-bad-height', s => lookupReply(s, id => {
    const reply = mined(id, 201, 201);
    reply.body.height = 'not a height';
    return reply;
  }, false)],
  ['lookup-unavailable', s => lookupReply(s, () => busy, false)],
  ['lookup-absent', s => lookupReply(s, unknown, false, 0)],
  ['lookup-partial-final-tip', partialFinalTip],
  ['lookup-partial-failure-first', s => partialFinalTip(s, false, true)],
  ['replay-pruned', prunedIntent],
  ['replay-retained-changed', retainedIntent],
  ['quote-changed', s => unboundIntent(s, false)],
  ['quote-stale', s => unboundIntent(s, true)],
  ['legacy-no-intent', legacyIntent],
  ['duplicate-tx-intents', duplicateTxIntents],
  ['queue-same-tip-reopen', queueSameTipReopen],
  ['queue-new-arrival-skipped-height', queueArrival],
  ['persist-refusal', persistRefusal],
  ['persist-settled', s => persistSettled(s, false)],
  ['persist-crash-before-retry', s => persistSettled(s, true)],
  ['persist-queue-position', persistQueue],
  ['paid-deep-no-reoffer', paidDeepNoReoffer],
  ['late-post-after-reorg', latePostAfterReorg],
  ['lookup-genesis', (s, h) => rejectedMinedThenSettled(s, h, { height: '0', confirmations: '3002' })],
  ['lookup-before-send', s => rejectedMinedThenSettled(s, false, { height: '2999', confirmations: '3' })],
  ['lookup-impossible-depth', s => rejectedMinedThenSettled(s, false, { confirmations: '18446744073709551615' })],
  ['lookup-inconsistent-depth', s => rejectedMinedThenSettled(s, false, { height: '3000', confirmations: '1' })],
  ['lookup-invalid-block', s => rejectedMinedThenSettled(s, false, { block: 'invalid' })],
  ['lookup-timeout-last-tip', timeoutLastTip],
]);

export async function reviewMatrix({ bridge, cases, historical = false, requireAll = true }) {
  if (requireAll) {
    const present = new Set(cases.map(entry => entry.case));
    const missing = [...probes.keys()].filter(name => !present.has(name));
    if (missing.length) throw new Error(`Missing review observations: ${missing.join(', ')}`);
  }
  const router = await paymentMatrixNode();
  const results = [];
  try {
    for (const { case: name, expected } of cases) {
      if (historical && !historicalCases.has(name)) continue;
      const probe = probes.get(name);
      if (!probe) throw new Error(`No production observation probe for ${name}`);
      const scenario = new Scenario(bridge, router);
      try {
        const observed = await probe(scenario, historical);
        results.push({ case: name, expected, observed, pass: isDeepStrictEqual(observed, expected) });
      } catch (error) {
        results.push({ case: name, expected, observed: { fixtureError: error.message }, pass: false });
      } finally {
        await scenario.close();
      }
    }
  } finally {
    await router.close();
  }
  return results;
}
