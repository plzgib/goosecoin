import { createServer } from 'node:http';
import { once } from 'node:events';
import { observeReceiptCopy, observeRefusalCopy } from './payment_activity_screen_matrix.mjs';

const to = 'goose1nl3adz5gqklxa0fs4gxp9paysq5u3uvylflcfval6zg3709vwllqw9v9fl';
const txid = n => n.toString(16).padStart(64, '0');
const now = () => Math.floor(Date.now() / 1000);
const accepted = { body: { ok: true, status: 'accepted' } };
const incomplete = { body: { ok: true } };
const refused = code => ({ body: { ok: false, status: 'rejected', code } });
const busy = { status: 503, body: { ok: false, error: 'busy' } };
const disconnected = { disconnect: true };
const unknown = id => ({ body: { ok: true, id, status: 'unknown' } });
const mined = (id, height, tip) => ({
  body: { ok: true, id, status: 'mined', height: String(height), confirmations: String(tip - height + 1) },
});

const offerEvents = new Map([
  ['POST accepted or already known', accepted],
  ['Incomplete or malformed HTTP 200', incomplete],
  ['HTTP 200 refusal, unknown code', refused('E_TX_BUSY')],
  ['HTTP 200 refusal, E_TX_FUNDS', refused('E_TX_FUNDS')],
  ['HTTP 200 refusal, final code (AMOUNT, FEE, ADDR, KEY, SIG)', refused('E_TX_FEE')],
  ['E_TX_NONCE and an earlier payment holds its place', refused('E_TX_NONCE')],
  ['E_TX_NONCE with no earlier payment on initial offer', refused('E_TX_NONCE')],
  ['E_TX_NONCE on reoffer with fresh nonce and exact absence proving gap or use elsewhere', refused('E_TX_NONCE')],
  ['E_TX_NONCE on reoffer with inconclusive nonce or lookup', refused('E_TX_NONCE')],
  ['HTTP 503 or other 5xx', busy],
  ['Timeout or network failure', disconnected],
]);

const trackerEvents = new Set([
  'Due reoffer',
  'New eligible tip',
  'Lookup says unknown or waiting, or is incomplete',
  'Exact ID seen in a block, nonce consumed',
  'Exact ID seen without consumed nonce, or a different ID appears',
  'Lookup deadline expires',
  'Confirmed block removed under the tracker reorg rule',
  'Payment-invoice deadline prevents a new offer',
]);

function record(id, status, extra = {}) {
  return { kind: 'sent', id, amount: '10000000', fee: '100', nonce: '0', time: String(now()), status, ...extra };
}

function check(condition, message) {
  if (!condition) throw new Error(message);
}

function newNodeState() {
  return { chain: null, tip: 200, nonce: 0, offer: accepted, lookup: unknown, trace: [], pause: null };
}

function replyHttp(res, answer) {
  if (answer.disconnect) {
    res.destroy();
    return;
  }
  res.writeHead(answer.status || 200, { 'Content-Type': 'application/json', Connection: 'close' });
  res.end(JSON.stringify(answer.body));
}

export async function paymentMatrixNode() {
  let state = newNodeState();
  const node = createServer(async (req, res) => {
    try {
      const url = new URL(req.url, 'http://127.0.0.1');
      const id = url.searchParams.get('id');
      const isOffer = req.method === 'POST' && url.pathname === '/api/tx';
      let answer;
      if (isOffer) {
        let data = '';
        for await (const chunk of req) data += chunk;
        state.trace.push({ kind: 'post', bytes: JSON.parse(data).tx });
        answer = state.offer;
      } else if (url.pathname === '/api/status') {
        state.trace.push({ kind: 'status' });
        answer = { body: { ok: true, chain_id: state.chain, height: String(state.tip), time: String(now()) } };
      } else if (url.pathname.startsWith('/api/account')) {
        state.trace.push({ kind: 'account' });
        answer = { body: { ok: true, balance: '500000000', nonce: String(state.nonce) } };
      } else if (url.pathname === '/api/quote') {
        state.trace.push({ kind: 'quote' });
        answer = { body: { ok: true, enough: true } };
      } else if (url.pathname === '/api/tx' && id) {
        state.trace.push({ kind: 'lookup', id });
        answer = state.lookup(id);
      } else {
        answer = { status: 404, body: { ok: false, code: 'not_found' } };
      }
      if (state.pause?.matches(url, isOffer)) {
        const pause = state.pause;
        state.pause = null;
        pause.arrived = true;
        pause.notify();
        answer = await pause.response;
      }
      if (!res.destroyed) replyHttp(res, answer);
    } catch {
      if (!res.destroyed) res.destroy();
    }
  });
  node.listen(0, '127.0.0.1');
  await once(node, 'listening');
  return {
    url: `http://127.0.0.1:${node.address().port}`,
    start() { state = newNodeState(); return state; },
    async close() { node.close(); node.closeAllConnections(); await once(node, 'close'); },
  };
}

export function pausePaymentRequest(state, match) {
  let notify, resume;
  const arrived = new Promise(resolve => { notify = resolve; });
  const response = new Promise(resolve => { resume = resolve; });
  const pause = {
    matches: match === 'post' ? (_, isOffer) => isOffer : url => url.pathname.startsWith('/api/account'),
    notify,
    response,
    arrived: false,
    used: false,
    async wait() {
      let timer;
      try {
        await Promise.race([
          arrived,
          new Promise((_, reject) => { timer = setTimeout(() => reject(new Error(`wallet did not reach its ${match} request`)), 6000); }),
        ]);
      } finally {
        clearTimeout(timer);
      }
    },
    release(answer) { this.used = true; resume(answer); },
  };
  state.pause = pause;
  return pause;
}

class Scenario {
  constructor(bridge, router) {
    this.bridge = bridge;
    this.router = router;
    this.node = router.start();
    this.id = null;
    this.originalBytes = null;
    this.data = { to, amount: '0.1' };
    this.paidHeight = 201;
  }

  request(op, fields = {}) { return this.bridge(op, fields); }
  call(method, args = {}) { return this.request('call', { method, args }); }
  tick() { return this.request('tick'); }
  seed(activity) { return this.request('seed', { activity }); }

  async open() {
    const made = await this.request('make', { url: this.router.url });
    this.opened = true;
    this.node.chain = made.chain;
    return made;
  }

  async activity() {
    const activity = await this.call('wallet.activity');
    check(Array.isArray(activity.items), 'wallet activity was unavailable');
    return activity.items;
  }

  async status() {
    const items = await this.activity();
    return this.id ? items.find(row => row.id === this.id)?.status : items.length ? 'unexpected Activity record' : undefined;
  }

  async quote() {
    const quote = await this.call('wallet.quote', this.data);
    check(quote.ok && quote.enough && quote.intent_id, 'a usable quote did not arrive');
    this.confirm = { ...this.data, intent_id: quote.intent_id };
  }

  expectStatus(status, expected) {
    check(status === expected, `expected ${expected ?? 'no Activity record'}, saw ${status ?? 'none'}`);
  }

  async send(answer) {
    this.node.offer = answer;
    const reply = await this.call('wallet.send', this.confirm);
    check(reply.ok && typeof reply.id === 'string', 'first submission returned no receipt');
    this.id = reply.id;
    this.originalBytes = this.node.trace.filter(row => row.kind === 'post').at(-1)?.bytes;
    check(typeof this.originalBytes === 'string', 'first submission did not post bytes');
    return reply;
  }

  async hold(stage) {
    this.pause = pausePaymentRequest(this.node, stage);
    await this.request('start_send', { args: this.confirm });
    this.signing = true;
    await this.pause.wait();
  }

  async release(answer) {
    this.pause.release(answer);
    const result = await this.request('join_send');
    this.signing = false;
    return result;
  }

  async setup(state, event) {
    await this.open();
    if (state === 'D') return;
    if (state === 'L') {
      this.id = txid(17);
      await this.seed([record(this.id, 'legacy pending review')]);
      this.expectStatus(await this.status(), 'legacy pending review');
      return;
    }
    if (event === 'E_TX_NONCE and an earlier payment holds its place' && 'IBU'.includes(state)) {
      this.predecessor = txid(18);
      await this.seed([record(this.predecessor, 'on its way', { amount: '1' })]);
    }
    await this.quote();
    if (state === 'Q') {
      this.expectStatus(await this.status(), undefined);
      return;
    }
    if (state === 'S' || state === 'I') {
      await this.hold(state === 'S' ? 'preflight' : 'post');
      const rows = await this.activity();
      if (state === 'I') {
        this.id = rows.find(row => row.id !== this.predecessor)?.id;
        this.originalBytes = this.node.trace.filter(row => row.kind === 'post').at(-1)?.bytes;
        check(this.id && this.originalBytes, 'the outstanding offer had no saved Activity record');
        this.expectStatus(await this.status(), 'on its way');
      } else {
        check(!rows.length && !this.node.trace.some(row => row.kind === 'post'), 'signing preflight already saved or posted');
      }
      return;
    }
    const initial = state === 'U' ? busy : state === 'P' || state === 'X' ? refused('E_TX_FUNDS')
      : state === 'F' ? refused('E_TX_FEE') : accepted;
    const reply = await this.send(initial);
    const status = state === 'P' || state === 'X' ? 'refused (E_TX_FUNDS)'
      : state === 'F' ? 'refused (E_TX_FEE)' : 'on its way';
    this.expectStatus(reply.status, status);
    this.expectStatus(await this.status(), status);
    if (state === 'B' || state === 'U') {
      check((reply.warnings || []).some(s => s.includes('The node did not answer')) === (state === 'U'), 'first-offer receipt class differed');
    }
    if (state === 'Y') {
      this.node.tip = this.paidHeight;
      this.node.nonce = 1;
      this.node.lookup = id => mined(id, this.paidHeight, this.node.tip);
      await this.tick();
      this.expectStatus(await this.status(), 'in block 201');
    }
    if (state === 'X') {
      await this.tick();
      this.node.tip += 121;
      const before = this.node.trace.length;
      await this.tick();
      check(!this.node.trace.slice(before).some(row => row.kind === 'lookup'), 'the fixture never reached expired status');
    }
  }

  async scope(action) {
    const before = this.node.trace.length;
    const value = await action();
    const trace = this.node.trace.slice(before);
    return {
      value, trace, posts: trace.filter(row => row.kind === 'post'),
      lookups: trace.filter(row => row.kind === 'lookup' && row.id === this.id),
      accounts: trace.filter(row => row.kind === 'account'),
    };
  }

  async close() {
    if (this.signing) {
      if (!this.pause.used) {
        const answer = this.id ? accepted : { status: 503, body: { ok: false, error: 'ending fixture' } };
        await this.release(answer);
      } else {
        await this.request('join_send');
      }
    }
    if (this.opened) await this.request('reset');
  }
}

function wantedStatus(expected, initial, height) {
  if (expected === '.') return initial;
  const [, state, effects] = /^([DQSIBUPXFYL])(?: (.+))?$/.exec(expected) || [];
  switch (state) {
    case 'Y':
      return effects === 'landed event' || effects === 'with current block' || !initial?.startsWith('in block ')
        ? `in block ${height}` : initial;
    case 'F':
    case 'P': {
      const code = effects?.split(' ').find(word => /^(E_TX_[A-Z]+|nonce_used_elsewhere|invoice_expired)$/.test(word));
      check(code, `no refusal code in the table cell "${expected}"`);
      return `refused (${code})`;
    }
    case 'B':
    case 'U':
    case 'I': return 'on its way';
    case 'X': return initial;
    case 'D':
    case 'Q':
    case 'S': return undefined;
    case 'L': return 'legacy pending review';
    default: throw new Error(`Invalid table cell "${expected}"`);
  }
}

function effects(result, scenario) {
  return {
    posts: result.posts.length,
    targetLookups: result.lookups.length,
    accountReads: result.accounts.length,
    repeatsBytes: result.posts.every(post => post.bytes === scenario.originalBytes),
  };
}

function eventCount(events, name, id) {
  return Array.isArray(events) ? events.filter(([event, row]) => event === name && row.id === id).length : 0;
}

async function observeOffer(s, cell, initial) {
  const { state, event } = cell;
  const reply = offerEvents.get(event);
  const proof = event.includes('fresh nonce');
  const inconclusive = event.includes('inconclusive');
  const firstOnly = event.includes('no earlier payment on initial');
  const earlier = event.includes('an earlier payment');
  const wanted = wantedStatus(cell.expected, initial, s.node.tip);

  if (state === 'I' && !proof && !inconclusive) {
    const result = await s.scope(() => s.release(reply));
    const receipt = result.value;
    const warnings = receipt.warnings || [];
    const warningClass = wanted.startsWith('refused') ? 'did not take this send'
      : earlier ? 'earlier send has not reached'
      : cell.expected.startsWith('U') ? 'The node did not answer' : null;
    const copy = await observeReceiptCopy({ receipt, expected: cell.expected });
    const observed = { status: await s.status(), receipt: receipt.status, warnings: warnings.length, ...effects(result, s), ...copy.observed };
    return { observed, pass: receipt.ok && receipt.id === s.id && receipt.status === wanted &&
      observed.status === wanted && observed.posts === 0 && observed.targetLookups === 0 &&
      copy.pass && (warningClass ? warnings.some(value => value.includes(warningClass)) : warnings.length === 0) };
  }

  await s.tick();
  s.node.offer = reply;
  const reoffer = 'BU'.includes(state) && !firstOnly;
  if (reoffer) {
    await s.request('reoffer');
    if (proof || inconclusive) s.node.nonce = 1;
    if (inconclusive) s.node.lookup = id => ({ body: { ok: true, id, status: 'waiting' } });
  } else if (state !== 'I' && !'BU'.includes(state)) {
    await s.request('reoffer');
  }
  const result = await s.scope(() => s.tick());
  const status = await s.status();
  const observed = { status: status || null, ...effects(result, s), refusals: eventCount(result.value, 'refused', s.id) };
  const refusal = reoffer && wanted !== initial;
  const expectedLookups = reoffer && (proof || inconclusive) ? 2 : 0;
  const refusalEvent = result.value.find(([name, row]) => name === 'refused' && row.id === s.id)?.[1];
  const copy = refusalEvent || /\btoast\b/.test(cell.expected)
    ? await observeRefusalCopy({ event: refusalEvent, row: (await s.activity()).find(row => row.id === s.id), expected: cell.expected })
    : { pass: true };
  Object.assign(observed, copy.observed);
  return { observed, pass: status === wanted && observed.posts === Number(reoffer) &&
    observed.repeatsBytes && observed.targetLookups === expectedLookups && observed.refusals === Number(refusal) && copy.pass &&
    (!(reoffer && earlier) || observed.accountReads >= 2) };
}

async function observeTracker(s, cell, initial) {
  const { state, event } = cell;
  const watched = 'IBUPY'.includes(state);
  const due = 'BU'.includes(state);
  const expiry = event === 'Lookup deadline expires';
  const retry = event === 'Due reoffer';
  const invoice = event === 'Payment-invoice deadline prevents a new offer';
  const reorg = event === 'Confirmed block removed under the tracker reorg rule';
  const noProof = event === 'Exact ID seen without consumed nonce, or a different ID appears';
  const found = event === 'Exact ID seen in a block, nonce consumed';
  const unclear = event === 'Lookup says unknown or waiting, or is incomplete';

  if (invoice && due) {
    await s.seed([record(s.id, initial, { raw: s.originalBytes, faucet_invoice_expires_at: '1' })]);
  }
  if (retry || expiry) await s.tick();
  if (retry || (invoice && due)) await s.request('reoffer');
  if (expiry && state === 'P') s.node.tip += 121;
  if (!retry && !expiry) s.node.tip++;
  if (state === 'Y') s.node.lookup = id => mined(id, s.paidHeight, s.node.tip);
  if (reorg && state === 'Y') {
    s.node.nonce = 0;
    s.node.lookup = unknown;
  }
  if (unclear) {
    // A missing lookup must leave a paid record indeterminate. The reorg row tests exact absence separately.
    s.node.lookup = state === 'Y' ? () => busy : id => ({ body: { ok: true, id, status: 'waiting' } });
  }
  if (found) {
    s.node.nonce = 1;
    s.node.lookup = id => mined(id, s.node.tip, s.node.tip);
  }
  if (noProof) {
    s.node.nonce = 1;
    s.node.lookup = () => mined(txid(999), s.node.tip, s.node.tip);
  }
  const result = await s.scope(() => s.tick());
  const status = await s.status();
  const wanted = wantedStatus(cell.expected, initial, s.node.tip);
  let expectedLookups = watched && !retry && !expiry ? 1 : 0;
  if (invoice && due) expectedLookups = 2;
  const observed = { status: status || null, ...effects(result, s), landed: eventCount(result.value, 'landed', s.id) };
  let pass = status === wanted && observed.posts === Number(retry && cell.expected.includes('exact POST')) && observed.repeatsBytes &&
    observed.targetLookups === expectedLookups;
  if (unclear) {
    observed.additionalLookups = observed.targetLookups - Number(watched);
    pass &&= observed.additionalLookups === Number(/\blookup\b/.test(cell.expected));
  }
  if (retry && state === 'I') {
    await s.release(busy);
    const later = await s.scope(() => s.tick());
    observed.postsAfterReply = later.posts.length;
    observed.sameBytesAfterReply = later.posts.every(post => post.bytes === s.originalBytes);
    pass &&= observed.postsAfterReply === 1 && observed.sameBytesAfterReply;
  }
  if (found) pass &&= observed.landed === Number(cell.expected.includes('landed event'));
  if (noProof && state !== 'Y' && watched) {
    s.node.tip++;
    s.node.nonce = 0;
    s.node.lookup = id => mined(id, s.node.tip, s.node.tip);
    const noNonce = await s.scope(() => s.tick());
    observed.withoutNonce = await s.status();
    observed.withoutNonceLookups = noNonce.lookups.length;
    pass &&= observed.withoutNonce === initial && observed.withoutNonceLookups === 1 && noNonce.posts.length === 0;
  }
  if (found && state === 'I') {
    const late = await s.release(refused('E_TX_FUNDS'));
    observed.lateReceipt = late.status;
    observed.afterLateReply = await s.status();
    pass &&= late.status === wanted && observed.afterLateReply === wanted;
  }
  return { observed, pass };
}

async function searchAfterReopen(s) {
  await s.open();
  const last = txid(16);
  await s.seed(Array.from({ length: 17 }, (_, index) => record(txid(index), 'refused (E_TX_FUNDS)')));
  s.node.tip = 201;
  const first = await s.scope(() => s.tick());
  await s.request('reload');
  s.id = last;
  s.node.tip = 202;
  s.node.nonce = 1;
  s.node.lookup = id => id === last ? mined(id, 201, 202) : unknown(id);
  const next = await s.scope(() => s.tick());
  const inspected = trace => trace.filter(row => row.kind === 'lookup').map(row => row.id);
  const a = inspected(first.trace), b = inspected(next.trace);
  const status = await s.status();
  return { observed: { first: a.length, second: b.length, unique: new Set([...a, ...b]).size, status },
    pass: a.length === 16 && b.length <= 16 && b[0] === last && !a.includes(last) && status === 'in block 201' &&
      new Set([...a, ...b]).size === 17 && first.posts.length + next.posts.length === 0 };
}

async function expiryAfterReopen(s) {
  await s.setup('X', 'Lookup deadline expires');
  await s.request('reload');
  s.node.nonce = 1;
  s.node.lookup = id => mined(id, 200, s.node.tip);
  const result = await s.scope(() => s.tick());
  const status = await s.status();
  return { observed: { status, ...effects(result, s) },
    pass: status === 'refused (E_TX_FUNDS)' && result.lookups.length === 0 && result.posts.length === 0 };
}

async function lateReopenAfterWindow(s) {
  await s.open();
  await s.quote();
  await s.send(refused('E_TX_FUNDS'));
  await s.tick();
  await s.request('reload');
  s.node.tip = 400;
  s.node.nonce = 1;
  s.node.lookup = id => mined(id, 201, 400);
  const result = await s.scope(() => s.tick());
  const status = await s.status();
  const totalPosts = s.node.trace.filter(row => row.kind === 'post').length;
  return { observed: { status, ...effects(result, s), totalPosts },
    pass: status === 'in block 201' && result.lookups.length === 1 && result.posts.length === 0 && totalPosts === 1 };
}

async function unclearThenSettled(s, reply) {
  await s.open();
  await s.quote();
  const offered = await s.send(reply);
  s.node.tip = 201;
  s.node.nonce = 1;
  s.node.lookup = id => mined(id, 201, s.node.tip);
  const result = await s.scope(() => s.tick());
  const status = await s.status();
  return { observed: { initial: offered.status, status, ...effects(result, s) },
    pass: offered.status === 'on its way' &&
      offered.warnings?.some(warning => warning.includes('The node did not answer')) &&
      status === 'in block 201' && result.lookups.length === 1 && result.posts.length === 0 };
}

async function nonceAfterUnavailable(s) {
  await s.setup('U', 'HTTP 503 or other 5xx');
  await s.request('reoffer');
  s.node.offer = refused('E_TX_NONCE');
  s.node.tip = 201;
  s.node.nonce = 1;
  const result = await s.scope(() => s.tick());
  const refusedStatus = await s.status();
  const refusal = result.value.find(([event, row]) => event === 'refused' && row.id === s.id);
  s.node.tip = 202;
  s.node.lookup = id => mined(id, 201, s.node.tip);
  const current = await s.scope(() => s.tick());
  const status = await s.status();
  return {
    observed: { intermediate: refusedStatus, status, ...effects(result, s), subsequentLookups: current.lookups.length },
    pass: refusedStatus === 'refused (nonce_used_elsewhere)' && refusal?.[1]?.code === 'nonce_used_elsewhere' &&
      result.posts.length === 1 && result.posts[0].bytes === s.originalBytes && result.lookups.length === 2 &&
      status === 'in block 201' && current.posts.length === 0 && current.lookups.length === 1,
  };
}

/**
 * Drive the backend side of the lifecycle matrix through the actual wallet RPCs.
 * An inapplicable offer is available to the loopback node while the wallet is ticked.
 * The absence of a request is the measured guard, so no orphan HTTP response is invented.
 */
export async function backendMatrix({ bridge, cells, includeSupplemental = true }) {
  const router = await paymentMatrixNode();
  const results = [], supplemental = [];
  try {
    for (const cell of cells) {
      const offer = offerEvents.has(cell.event);
      if (!offer && !trackerEvents.has(cell.event)) continue;
      const scenario = new Scenario(bridge, router);
      try {
        await scenario.setup(cell.state, cell.event);
        const initial = await scenario.status();
        const observed = offer ? await observeOffer(scenario, cell, initial) : await observeTracker(scenario, cell, initial);
        results.push({ ...cell, ...observed });
      } catch (error) {
        results.push({ ...cell, pass: false, observed: { fixtureError: error.message } });
      } finally {
        await scenario.close();
      }
    }
    for (const [name, exercise] of includeSupplemental ? [
      ['17 records across consecutive sessions', searchAfterReopen],
      ['expired record across sessions', expiryAfterReopen],
      ['reopen after window passed while closed settles mined refusal', lateReopenAfterWindow],
      ['incomplete reply settles on a later lookup', scenario => unclearThenSettled(scenario, incomplete)],
      ['unknown refusal settles on a later lookup', scenario => unclearThenSettled(scenario, refused('E_TX_BUSY'))],
      ['unavailable reply, same bytes, and provisional nonce refusal', nonceAfterUnavailable],
    ] : []) {
      const scenario = new Scenario(bridge, router);
      try { supplemental.push({ name, ...await exercise(scenario) }); }
      catch (error) { supplemental.push({ name, pass: false, observed: { fixtureError: error.message } }); }
      finally { await scenario.close(); }
    }
  } finally {
    await router.close();
  }
  return { results, supplemental };
}

export { Scenario, txid, mined, refused, busy, record, unknown, accepted };
