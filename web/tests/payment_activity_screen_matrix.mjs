import { SCRIPTS, page } from './dom.mjs';
import { paymentMatrixNode, pausePaymentRequest } from './payment_activity_matrix.mjs';

const recipient = 'goose1nl3adz5gqklxa0fs4gxp9paysq5u3uvylflcfval6zg3709vwllqw9v9fl';
const paymentId = 'a'.repeat(64);
const amount = '0.5';
const signingStates = new Set(['S', 'I']);
const status = {
  I: 'on its way', B: 'on its way', U: 'on its way', P: 'refused (E_TX_FUNDS)',
  X: 'refused (E_TX_FUNDS)', F: 'refused (E_TX_FEE)', Y: 'in block 42', L: 'legacy settlement',
};
const receipt = {
  B: ['Sent', 'is on its way'],
  U: ['Waiting for confirmation', 'It can still appear in a block.'],
  P: ['Waiting for confirmation', 'It can still appear in a block.'],
  X: ['Waiting for confirmation', 'It can still appear in a block.'],
  F: ['A send was refused', 'The chain will never take it.'],
  Y: ['Paid', 'arrived in block 42.'],
  L: ['Sent', 'is legacy settlement'],
};
const activityCopy = {
  I: 'on its way', B: 'on its way', U: 'on its way', P: 'not enough GOOSE',
  X: 'not enough GOOSE', F: 'below the smallest fee', Y: 'in block 42', L: 'legacy settlement',
};
const row = (state, id = paymentId) => ({
  kind: 'sent', id, status: status[state],
  amount_goose: amount, other: recipient, height: state === 'Y' ? 42 : null,
});

function browser({ address = 'goose1sender', items = [], unlocked = true } = {}) {
  const calls = [], events = new Map();
  let sequence = 0, pending = null, quoteError = '';
  const screen = page('', {
    setTimeout: (fn, ms, ...args) => ms <= 400 ? setImmediate(fn, ...args) : null,
    clearTimeout: id => { if (id) clearImmediate(id); },
    goose: {
      on: (event, fn) => events.set(event, fn),
      call: async (method, args = {}) => {
        calls.push({ method, args });
        if (method === 'app.info') return { edition: 'mini', net: 'goosecoin-3-test', wallet: unlocked ? 'open' : 'locked', address };
        if (method === 'wallet.unlock') { unlocked = true; return {}; }
        if (method === 'wallet.check_address') return { address: args.to, own: false };
        if (method === 'wallet.activity') return { items };
        if (method === 'wallet.quote') {
          if (quoteError) throw new Error(quoteError);
          return {
            amount_goose: args.amount, fee_goose: '0.01', total_goose: '0.51', enough: true,
            intent_id: (++sequence).toString(16).padStart(32, '0'),
          };
        }
        if (method === 'wallet.send') return new Promise((resolve, reject) => { pending = { resolve, reject }; });
        return {};
      },
    },
  });
  const $ = selector => screen.document.querySelector(selector);
  const settle = () => screen.settle(12);
  const click = selector => { const item = $(selector); if (item) screen.click(item); };
  const type = (selector, value) => screen.type($(selector), value);
  const tapConfirm = () => {
    const button = $('#s-now');
    if (button) screen.document.on.click.forEach(fn => fn({ target: button, detail: 0, preventDefault() {} }));
  };
  const submit = selector => { const form = $(selector); if (form) screen.submit(form); };
  const sendCalls = () => calls.filter(call => call.method === 'wallet.send');
  const quoteCalls = () => calls.filter(call => call.method === 'wallet.quote');
  const hasSheet = () => Boolean($('.sheet'));
  const phase = () => {
    if ($('form[data-form="unlock"]')) return 'locked';
    const title = $('#sheet-body .sent')?.textContent;
    if (title) return title;
    if ($('#s-now')) return $('#s-now-l')?.textContent.startsWith('Signing') ? 'signing' : 'review';
    return $('#s-amt') ? 'draft' : hasSheet() ? 'sheet' : 'closed';
  };
  const activityText = () => $('#w-feed')?.textContent ?? '';
  const publish = async newItems => {
    items = newItems;
    events.get('block')({ height: 42, time: 1 });
    await settle();
  };
  const finish = async ({ state, error, result } = {}) => {
    if (!pending) throw new Error('Confirmation RPC did not start');
    const operation = pending;
    pending = null;
    if (error) operation.reject(new Error(error));
    else if (result) {
      items = [{ ...row('B', result.id), amount_goose: result.amount_goose, status: result.status }];
      operation.resolve(result);
    } else {
      items = [row(state)];
      operation.resolve({
        id: paymentId, amount_goose: amount, status: status[state],
        warnings: state === 'U' ? ['The node did not answer. The send is saved and offered again every minute; do not send it again.'] : [],
      });
    }
    await settle();
  };
  const beginDraft = async () => {
    click('[data-act="send"]');
    await settle();
    if (!$('#s-to') || !$('#s-amt')) throw new Error('Send did not open');
    screen.type($('#s-to'), recipient);
    screen.type($('#s-amt'), amount);
    await settle();
    if ($('#s-review').disabled) throw new Error('Valid quote did not enable Review');
  };
  const review = () => submit('form[data-form="send-review"]');
  const start = async () => { tapConfirm(); await settle(); };
  const lock = async () => {
    unlocked = false;
    await events.get('locked')({ why: 'idle' });
    await settle();
  };
  const emit = async (event, payload) => { await events.get(event)(payload); await settle(); };
  const unlock = async () => { submit('form[data-form="unlock"]'); await settle(); };
  for (const script of SCRIPTS) if (script !== 'raid.js') screen.run(script);
  return {
    $, beginDraft, review, start, tapConfirm, click, type, finish, lock, unlock, settle, emit, phase, hasSheet,
    activityText, publish, calls, sendCalls, quoteCalls, failQuote: message => { quoteError = message; },
    items: () => items,
    setItems: newItems => { items = newItems; },
  };
}

function assert(observation, message) {
  if (!observation) throw new Error(message);
}

function receiptCopy(ui, expected) {
  const state = /^[BUPFY](?= |$)/.exec(expected)?.[0];
  const observed = {
    receiptTitle: ui.phase(),
    receiptText: ui.$('.donetxt')?.textContent ?? '',
  };
  if (!state) return { observed, pass: false };
  const [title, message] = receipt[state];
  const wanted = expected.includes('nonce_used_elsewhere') ? 'Check with the person you paid'
    : state === 'Y' ? 'arrived in block ' : message;
  return {
    observed,
    pass: observed.receiptTitle === title && observed.receiptText.includes(wanted),
  };
}

export async function observeReceiptCopy({ receipt: result, expected }) {
  const ui = await inState('I');
  await ui.finish({ result });
  return receiptCopy(ui, expected);
}

export async function observeRefusalCopy({ event, row: item, expected }) {
  const toastClass = /\b(provisional|final) toast\b/.exec(expected)?.[1];
  if (!event || !item || event.id !== item.id) {
    return { observed: { toastText: null }, pass: !toastClass && !event };
  }
  const ui = await inState('I');
  await ui.finish({ result: { id: item.id, status: 'on its way', amount_goose: item.amount_goose } });
  ui.setItems([item]);
  await ui.emit('refused', event);
  const { observed, pass } = receiptCopy(ui, expected);
  const toastText = ui.$('#toasts .toast')?.textContent ?? '';
  const provisional = toastText.includes('Payment status may still change.');
  const didNotLand = toastText.includes('did not land.');
  const staysInWallet = toastText.includes('stays in your wallet.');
  const willNeverLand = toastText.includes('The chain will never take it.');
  const continuation = expected.includes('nonce_used_elsewhere') ? 'Check with the person you paid' : 'It could still land';
  const toastMatches = toastClass === 'provisional' ? provisional && !didNotLand && !staysInWallet
    && !willNeverLand && toastText.includes(continuation)
    : toastClass === 'final' ? didNotLand && staysInWallet && willNeverLand && !provisional
      && !toastText.includes('It could still land') : !toastText;
  return { observed: { ...observed, toastText }, pass: pass && toastMatches };
}

async function inState(state) {
  const ui = browser();
  await ui.settle();
  await ui.beginDraft();
  if (state === 'D') {
    assert(ui.phase() === 'draft' && ui.sendCalls().length === 0, 'Draft opened without confirming');
    return ui;
  }
  ui.review();
  assert(ui.phase() === 'review', 'The quote did not open the confirm screen');
  if (state === 'Q') return ui;
  await ui.start();
  assert(ui.phase() === 'signing' && ui.sendCalls().length === 1, 'One confirmation did not enter signing');
  if (signingStates.has(state)) {
    if (state === 'I') {
      await ui.publish([row('I')]);
      assert(ui.activityText().includes(activityCopy.I), 'Saved pending Activity entry was not shown while awaiting the reply');
    }
    return ui;
  }
  await ui.finish({ state });
  const [title, message] = receipt[state];
  assert(ui.phase() === title && ui.$('.donetxt')?.textContent.includes(message), `Missing receipt copy for ${state}`);
  return ui;
}

function snapshot(ui) {
  return [ui.phase(), ui.$('.donetxt')?.textContent, ui.sendCalls().length, ui.quoteCalls().length];
}

function observedUnchanged(ui, before) {
  assert(snapshot(ui).every((value, index) => value === before[index]), 'The existing view or bridge calls changed');
}

async function exercise(eventIndex, state, expected) {
  const ui = await inState(state);
  const before = snapshot(ui);
  const activeSigning = signingStates.has(state);
  const sameSendCount = () => ui.sendCalls().length === before[2];
  const report = (observation, screen = ui) => {
    if (!expected) return observation;
    if (expected === '.') {
      observedUnchanged(screen, before);
      return observation;
    }
    const next = /^[DQSIBUPXFYL](?= |$)/.exec(expected)?.[0];
    if (eventIndex === 9) {
      assert(expected === 'same load' || expected.startsWith('legacy status'), 'The table did not expect an Activity load');
    } else if (expected.includes('gate')) {
      assert(screen.phase() === 'locked', `Expected the lock gate for ${expected}`);
    } else if (expected.includes('hide') || eventIndex === 6 || eventIndex === 8) {
      assert(screen.phase() === 'closed', `Expected the sheet to remain hidden for ${expected}`);
    } else {
      const phase = next === 'D' ? 'draft' : next === 'Q' ? 'review' : signingStates.has(next) ? 'signing' : receipt[next]?.[0];
      assert(phase && screen.phase() === phase, `Expected ${expected}, saw ${screen.phase()}`);
      if (receipt[next]) assert(screen.$('.donetxt')?.textContent.includes(receipt[next][1]), `Wrong receipt copy for ${expected}`);
    }
    return observation;
  };
  switch (eventIndex) {
    case 0: {
      if (state === 'D') {
        ui.review();
        assert(ui.phase() === 'review' && sameSendCount(), 'Review did not present the quote without confirming');
        assert(ui.$('#sheet-body')?.textContent.includes(recipient) && ui.$('#sheet-body')?.textContent.includes('0.01'), 'Review omitted the recipient or fee');
        return report('Review displayed the existing quote and sent no confirmation');
      }
      ui.review();
      observedUnchanged(ui, before);
      return report('No review form remained to submit another quote');
    }
    case 1: {
      ui.tapConfirm();
      await ui.settle();
      if (state === 'Q') {
        const sent = ui.sendCalls().at(-1)?.args;
        assert(ui.phase() === 'signing' && ui.sendCalls().length === 1 && sent.to === recipient && sent.amount === amount && sent.intent_id,
          'Confirm did not submit exactly the reviewed intent and enter signing');
        return report('One confirmation RPC for the reviewed intent');
      }
      observedUnchanged(ui, before);
      return report(activeSigning ? 'Confirm was disabled during signing' : 'No Confirm control or additional confirmation RPC');
    }
    case 2: {
      const back = ui.$('[data-act="send-back"]');
      if (activeSigning) assert(back?.disabled, 'Back was enabled during signing');
      ui.click('[data-act="send-back"]');
      await ui.settle();
      if (state === 'Q') {
        assert(ui.phase() === 'draft' && sameSendCount() && ui.$('#s-to')?.value === recipient && ui.$('#s-amt')?.value === amount,
          'Back did not return the amount and recipient to the draft');
        return report('Back restored the draft without confirming');
      }
      observedUnchanged(ui, before);
      return report(activeSigning ? 'Disabled Back left the in-flight confirmation in place' : 'No Back action changed the current view');
    }
    case 3: {
      ui.click('#sheet-body [data-act="close"]');
      if (ui.hasSheet()) ui.click('.sheet .x');
      assert(!ui.hasSheet() && sameSendCount(), 'Closing the sheet changed the confirmation count');
      if (activeSigning) await ui.finish({ state: 'B' });
      assert(!ui.hasSheet() && sameSendCount(), 'A reply to a closed sheet restored it');
      return report('Dismissal hid the sheet; any outstanding reply stayed hidden');
    }
    case 4: {
      const fresh = browser({ items: ui.items() });
      await fresh.settle();
      assert(fresh.phase() === 'closed' && fresh.sendCalls().length === 0, 'A fresh screen restored or confirmed the previous sheet');
      if (activityCopy[state]) assert(fresh.activityText().includes(activityCopy[state]), 'Saved Activity was absent after the fresh screen loaded');
      else assert(fresh.activityText().includes('Nothing yet'), 'An unsaved draft was restored to Activity');
      return report('Fresh screen hid the old sheet and displayed the available Activity', fresh);
    }
    case 5: {
      await ui.lock();
      assert(ui.phase() === 'locked' && !ui.hasSheet() && sameSendCount(), 'Lock did not hide the payment sheet');
      if (activeSigning) await ui.finish({ state: 'B' });
      assert(ui.phase() === 'locked' && !ui.hasSheet() && sameSendCount(), 'An outstanding reply escaped the lock screen');
      return report('Lock gate hid the sheet and did not issue another confirmation');
    }
    case 6: {
      if (activeSigning) {
        await ui.unlock();
        observedUnchanged(ui, before);
        return report('The open signing view had no Unlock control');
      }
      await ui.lock();
      assert(ui.phase() === 'locked', 'Could not establish the lock gate before Unlock');
      const unlocks = ui.calls.filter(call => call.method === 'wallet.unlock').length;
      await ui.unlock();
      assert(ui.phase() === 'closed' && sameSendCount() && ui.calls.filter(call => call.method === 'wallet.unlock').length === unlocks + 1,
        'Unlock revived the payment sheet or called Confirm');
      if (activityCopy[state]) assert(ui.activityText().includes(activityCopy[state]), 'Activity was missing after Unlock');
      return report('Unlock reopened the wallet view, kept the sheet closed, and displayed saved Activity');
    }
    case 7: {
      if (activeSigning) {
        ui.click('[data-act="send"]');
        await ui.settle();
        observedUnchanged(ui, before);
        return report('Opening Send while signing left the current intent unchanged');
      }
      const previousIntent = ui.sendCalls().at(-1)?.args.intent_id;
      ui.click('.sheet .x');
      await ui.beginDraft();
      ui.review();
      assert(ui.phase() === 'review' && sameSendCount() && ui.quoteCalls().length > before[3], 'Opening a fresh payment did not quote without confirming');
      const observation = report('A new review was available for the same amount and recipient');
      if (previousIntent) {
        await ui.start();
        const fresh = ui.sendCalls().at(-1)?.args;
        assert(ui.sendCalls().length === before[2] + 1 && fresh.intent_id !== previousIntent && fresh.to === recipient && fresh.amount === amount,
          'An explicitly confirmed fresh quote did not give the same details a separate intent');
      }
      return observation;
    }
    case 8: {
      if (activeSigning) await ui.finish({ state: 'B' });
      const other = browser({ address: 'goose1different', items: [] });
      await other.settle();
      assert(other.phase() === 'closed' && other.sendCalls().length === 0 && other.activityText().includes('Nothing yet'),
        'The other wallet displayed the prior wallet’s payment');
      assert(other.$('[data-act="copy-addr"]')?.getAttribute('title') === 'goose1different', 'Wallet identity did not change');
      return report('A fresh view for another wallet used its Activity and had no original sheet', other);
    }
    case 9: {
      const history = ['B', 'P', 'F', 'Y', 'L'];
      const fresh = browser({ items: history.map((key, index) => row(key, (index + 1).toString(16).repeat(64))) });
      await fresh.settle();
      const visible = fresh.activityText();
      assert(fresh.phase() === 'closed' && fresh.sendCalls().length === 0 && history.every(key => visible.includes(activityCopy[key])),
        'Legacy Activity copy was missing or reopened a confirmation');
      return report('A fresh wallet screen displayed all five legacy receipt classes', fresh);
    }
    case 10: {
      if (state === 'S') {
        await ui.publish([row('I')]);
        assert(ui.phase() === 'signing' && sameSendCount() && ui.activityText().includes(activityCopy.I), 'Saved Activity disrupted or completed an outstanding reply');
        return report('While Signing remained visible, saved pending Activity became visible');
      }
      await ui.publish(ui.items());
      observedUnchanged(ui, before);
      return report('An Activity refresh left the existing authorization or receipt unchanged');
    }
    case 11: {
      const error = 'Fixture could not save the payment';
      if (state === 'D') {
        ui.failQuote(error);
        ui.type('#s-amt', '0.6');
        await ui.settle();
        ui.review();
        assert(ui.phase() === 'draft' && sameSendCount() && ui.$('#s-amt-msg')?.textContent.includes(error),
          'Quote failure did not leave an unsent draft and show the error');
        return report('Quote failure kept the draft unsent');
      }
      if (state === 'Q') await ui.start();
      if (state === 'Q' || state === 'S') {
        await ui.finish({ error });
        assert(ui.phase() === 'review' && ui.$('#s-err')?.textContent.includes(error) && ui.sendCalls().length === 1,
          'A failed confirmation did not return to the quote with the error');
        return report('Confirmation failure left the quote and showed the local error');
      }
      ui.tapConfirm();
      await ui.settle();
      observedUnchanged(ui, before);
      return report('No new confirmation was armed before a local failure could apply');
    }
    default:
      throw new Error(`Unexpected user event index ${eventIndex}`);
  }
}

export async function screenMatrix({ cells }) {
  const results = [];
  for (const cell of cells) {
    const { eventIndex, state } = cell;
    try {
      results.push({ ...cell, pass: true, observed: await exercise(eventIndex, state, cell.expected) });
    } catch (error) {
      results.push({ ...cell, pass: false, observed: error.message });
    }
  }
  return results;
}

const accepted = { body: { ok: true, status: 'accepted' } };
const refused = code => ({ body: { ok: false, status: 'rejected', code } });
const account = { body: { ok: true, balance: '500000000', nonce: '0' } };

function savedRow(id, state, fields = {}) {
  return {
    kind: 'sent', id, amount: '50000000', fee: '100', nonce: '0',
    time: String(Math.floor(Date.now() / 1000)), status: status[state], ...fields,
  };
}

export async function screenBackendChecks({ bridge }) {
  const router = await paymentMatrixNode();
  const results = [];
  let sequence = 0;
  async function probe(name, fields, exercise) {
    const traffic = router.start();
    const profiles = [];
    const postCount = () => traffic.trace.filter(entry => entry.kind === 'post').length;
    const lookupCount = () => traffic.trace.filter(entry => entry.kind === 'lookup').length;
    const open = async () => {
      const fixture = `screen-${++sequence}`;
      const request = (op, args = {}) => bridge(op, { ...args, fixture });
      const info = await request('make', { url: router.url });
      profiles.push(request);
      traffic.chain = info.chain;
      const call = (method, args = {}) => request('call', { method, args });
      const quote = async () => {
        const draft = { to: recipient, amount };
        const offer = await call('wallet.quote', draft);
        assert(offer.ok && offer.enough && offer.intent_id, 'Wallet did not offer an intent for the quote');
        return { ...draft, intent_id: offer.intent_id };
      };
      const activity = async () => {
        const answer = await call('wallet.activity');
        assert(Array.isArray(answer.items), 'Activity was unavailable from the open wallet');
        return answer.items;
      };
      return { info, request, call, quote, activity };
    };
    try {
      const observed = await exercise({ open, traffic, postCount, lookupCount });
      results.push({ name, ...fields, pass: true, observed });
    } catch (error) {
      results.push({ name, ...fields, pass: false, observed: error.message });
    } finally {
      for (const request of profiles.reverse()) await request('reset');
    }
  }
  try {
    const checkScreen = async (name, exercise) => {
      try { results.push({ name, pass: true, observed: await exercise() }); }
      catch (error) { results.push({ name, pass: false, observed: error.message }); }
    };
    await checkScreen('Nonce reconciliation stays provisional in the receipt and toast', async () => {
      const ui = await inState('U');
      const provisional = { ...row('P'), status: 'refused (nonce_used_elsewhere)' };
      await ui.publish([provisional]);
      await ui.emit('refused', { id: paymentId, code: 'nonce_used_elsewhere' });
      const text = ui.$('#toasts .toast')?.textContent ?? '';
      assert(ui.phase() === 'Waiting for confirmation' && ui.$('.donetxt')?.textContent.includes('Check with the person you paid'),
        'The updated receipt did not explain the provisional nonce result');
      assert(text.includes('Payment status may still change.') && !/did not land|stays in your wallet/.test(text),
        'The refusal toast treated an unresolved payment as final');
      return 'Receipt and toast both kept the nonce change provisional';
    });
    await checkScreen('The Paid receipt follows only its own Activity record', async () => {
      const ui = await inState('P');
      const another = row('Y', 'b'.repeat(64));
      await ui.publish([another, row('P')]);
      assert(ui.phase() === 'Waiting for confirmation', 'A different Activity ID changed the receipt');
      await ui.publish([another, row('Y')]);
      assert(ui.phase() === 'Paid' && ui.$('.donetxt')?.textContent.includes('arrived in block 42.') && ui.sendCalls().length === 1,
        'The matching Activity ID did not update the existing receipt to Paid');
      return 'Only the matching transaction changed the receipt to Paid';
    });
    for (const state of ['B', 'U', 'P', 'X', 'F', 'Y', 'L']) {
      await probe(`Saved ${state} receipt through lock and reopen`, { eventIndices: [1, 4, 5, 6], state }, async ({ open, traffic, postCount, lookupCount }) => {
        const wallet = await open();
        const intent = await wallet.quote();
        let id;
        if (state === 'L') {
          id = paymentId;
          const send_intents = [wallet.info.address_hex + intent.intent_id];
          await wallet.request('seed', { activity: [savedRow(id, state, { send_intents })] });
        } else {
          traffic.offer = state === 'U' ? { body: { ok: true } } : 'PX'.includes(state) ? refused('E_TX_FUNDS')
            : state === 'F' ? refused('E_TX_FEE') : accepted;
          const first = await wallet.call('wallet.send', intent);
          assert(first.ok && first.id && postCount() === 1, 'Initial confirmation did not create one receipt');
          id = first.id;
          if (state === 'Y') {
            traffic.tip = 201;
            traffic.nonce = 1;
            traffic.lookup = id => ({ body: { ok: true, id, status: 'mined', height: '201', confirmations: '1' } });
            await wallet.request('tick');
          }
          if (state === 'X') {
            await wallet.request('tick');
            traffic.tip += 121;
            const lookups = lookupCount();
            await wallet.request('tick');
            assert(lookupCount() === lookups, 'The receipt was still being checked after its deadline');
          }
        }
        const expectedStatus = state === 'Y' ? 'in block 201' : status[state];
        assert((await wallet.activity()).some(item => item.id === id && item.status === expectedStatus), 'The source receipt had the wrong Activity status');
        const posts = postCount(), lookups = lookupCount();
        const compare = async () => {
          const result = await wallet.call('wallet.send', intent);
          assert(result.ok && result.id === id && result.status === expectedStatus, 'Confirming the saved intent returned another receipt');
          assert(postCount() === posts && lookupCount() === lookups, 'Reusing a saved intent contacted the node for a payment');
        };
        await compare();
        assert((await wallet.call('wallet.lock')).ok, 'Wallet could not lock');
        assert((await wallet.call('wallet.send', intent)).ok === false, 'A locked wallet accepted a confirmation');
        await wallet.request('tick');
        assert(postCount() === posts && lookupCount() === lookups, 'The locked wallet offered or looked up the payment');
        assert((await wallet.call('wallet.unlock')).ok, 'Wallet could not unlock');
        await compare();
        await wallet.request('reload');
        assert((await wallet.activity()).some(item => item.id === id && item.status === expectedStatus), 'Reload lost the saved receipt');
        await compare();
        if (state === 'X') {
          traffic.tip++;
          await wallet.request('tick');
          assert(lookupCount() === lookups, 'Reload reopened the expired lookup window');
        }
        return 'One saved ID and status survived Confirm, Lock, Unlock, and Reload without another offer';
      });
    }
    await probe('Distinct intents with matching recipient and amount', { eventIndices: [7], state: 'B' }, async ({ open, traffic, postCount }) => {
      const wallet = await open();
      const first = await wallet.quote();
      const sentFirst = await wallet.call('wallet.send', first);
      const second = await wallet.quote();
      const sentSecond = await wallet.call('wallet.send', second);
      const bytes = traffic.trace.filter(entry => entry.kind === 'post').map(entry => entry.bytes);
      assert(first.to === second.to && first.amount === second.amount && first.intent_id !== second.intent_id
        && sentFirst.ok && sentSecond.ok && sentFirst.id !== sentSecond.id && postCount() === 2 && bytes[0] !== bytes[1],
      'Distinct reviewed intents did not produce distinct payments');
      return 'Two reviewed intents with identical details posted distinct signed bytes';
    });
    await probe('Sender scope with historical Activity from another wallet', { eventIndices: [8], state: 'B' }, async ({ open, traffic, postCount }) => {
      const first = await open();
      const intent = await first.quote();
      const original = await first.call('wallet.send', intent);
      assert(original.ok && original.id && postCount() === 1, 'Source wallet did not send its payment');
      const bytes = traffic.trace.find(entry => entry.kind === 'post').bytes;
      const other = await open();
      assert(first.info.address_hex && other.info.address_hex && other.info.address_hex !== first.info.address_hex, 'The two fixtures did not open separate wallets');
      await other.request('seed', { activity: [savedRow(original.id, 'B', {
        send_intents: [first.info.address_hex + intent.intent_id], raw: bytes,
      })] });
      const rejected = await other.call('wallet.send', intent);
      assert(!rejected.ok && postCount() === 1, 'Another wallet accepted the first sender’s quote');
      const sent = await other.call('wallet.send', await other.quote());
      assert(sent.ok && sent.id !== original.id && postCount() === 2 && traffic.trace.filter(entry => entry.kind === 'post')[1].bytes !== bytes,
        'The second wallet did not produce a distinct payment from its own quote');
      return 'Each wallet required a quote from its own sender';
    });
    await probe('Legacy Activity load', { eventIndices: [9] }, async ({ open, postCount, lookupCount }) => {
      const wallet = await open();
      const states = ['B', 'P', 'F', 'Y', 'L'];
      const old = states.map((state, index) => savedRow((index + 1).toString(16).repeat(64), state));
      await wallet.request('seed', { activity: old });
      await wallet.request('reload');
      const saved = await wallet.activity();
      assert(saved.length === old.length && old.every(item => saved.some(got => got.id === item.id && got.status === item.status)),
        'The legacy Activity record count or saved statuses changed on open');
      assert(postCount() === 0 && lookupCount() === 0, 'Opening old Activity contacted the node for a payment');
      return 'Opening legacy Activity restored five saved status classes without payment traffic';
    });
    await probe('Save precedes first POST and repeated Confirm joins the same intent', { eventIndices: [1, 10], state: 'S' }, async ({ open, traffic, postCount }) => {
      const wallet = await open();
      const intent = await wallet.quote();
      const preflight = pausePaymentRequest(traffic, 'preflight');
      let post;
      let repeated = false;
      let originalFinished = false;
      let repeatFinished = false;
      await wallet.request('start_send', { args: intent });
      try {
        await preflight.wait();
        assert((await wallet.activity()).length === 0 && postCount() === 0, 'Preflight wrote Activity or sent a POST before approval');
        post = pausePaymentRequest(traffic, 'post');
        preflight.release(account);
        await post.wait();
        const saved = (await wallet.activity())[0];
        assert(saved?.id && saved.status === 'on its way' && postCount() === 1, 'The outgoing POST did not have a saved record');
        await wallet.request('start_send', { args: intent, job: 'repeat' });
        repeated = true;
        post.release(accepted);
        const reply = await wallet.request('join_send');
        originalFinished = true;
        const retry = await wallet.request('join_send', { job: 'repeat' });
        repeatFinished = true;
        assert(reply.ok && retry.ok && reply.id === saved.id && retry.id === saved.id && postCount() === 1,
          'Concurrent Confirm did not reuse the one record');
        return 'Activity was saved before the first POST, and a concurrent confirmation reused it';
      } finally {
        if (!preflight.used) preflight.release(account);
        if (post && !post.used) post.release(accepted);
        if (!originalFinished) await wallet.request('join_send');
        if (repeated && !repeatFinished) await wallet.request('join_send', { job: 'repeat' });
      }
    });
    await probe('Local save failure remains inside the quote', { eventIndices: [11], state: 'Q' }, async ({ open, postCount, lookupCount }) => {
      const wallet = await open();
      const intent = await wallet.quote();
      await wallet.request('block_activity_save');
      const refused = await wallet.call('wallet.send', intent);
      assert(refused.ok === false && postCount() === 0 && lookupCount() === 0 && (await wallet.activity()).length === 0,
        'A failed Activity write left a record or contacted the node for a payment');
      return 'A blocked Activity save rolled back the attempted payment and made no POST';
    });
  } finally {
    await router.close();
  }
  return results;
}
