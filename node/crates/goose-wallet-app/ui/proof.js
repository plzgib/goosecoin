/* proof.js: "Ask for proof" on an address page (docs/SIGNED-MESSAGES.md). An address page shows coins, not who owns
   them: the other person signs one line in their own wallet, and this panel checks the answer on this device.
   The page puts GOOSE_PROOF.view(x, address) in its HTML and then calls GOOSE_PROOF.wire(x, el, address), el being any
   element around it. x hands in esc, copyText(text, button) and call('message.verify', {proof}): the wallet's own, or on
   a website one that loads its checker first; no open wallet is needed. The line and the answer live only in the open
   panel: drawing the page again drops them, so don't redraw it on a timer. Nothing is stored or sent.
   Never word a good proof as safe to pay: it is no promise. */
'use strict';
const GOOSE_PROOF = (() => {
  // what a signed line may not hold, and other characters nobody can see
  const HIDDEN = /[\p{Cc}\p{Cs}\u2028\u2029\u200b\u200e\u200f\u061c\ufeff\u202a-\u202e\u2060-\u2069]/u;
  const OFF = 'autocomplete="off" autocapitalize="none" autocorrect="off" spellcheck="false"';
  const field = (id, label, max) => `<label class="lab" for="${id}">${label}</label><input class="field" id="${id}" maxlength="${max}" ${OFF}>`;

  const view = (x, address) => `<details class="proof-ask"><summary class="btn">Ask for proof</summary>
    <p>This page shows coins, not who owns them. Before a deal, ask the other person to sign one line with this address.</p>
    <div class="addr">${x.esc(address)}</div>
    <form id="pf-ask" novalidate>${field('pf-me', 'Your account name where you make the deal', 64)}${field('pf-them', 'Their account name there', 64)}${field('pf-deal', 'What the deal is', 200)}
      <label class="lab" for="pf-hold">The line holds for</label><select class="field" id="pf-hold"><option value="10">10 minutes</option><option value="60" selected>1 hour</option><option value="1440">1 day</option></select>
      <p class="err" id="pf-err" role="alert"></p><button class="btn ink">Make the line</button></form>
    <form id="pf-made" novalidate hidden><p class="said" id="pf-line" translate="no"></p><button class="btn" type="button" id="pf-copy">Copy the line</button>
      <ol><li>Send them this line.</li><li>They sign it in their wallet: Settings, "Sign a message".</li><li>Paste their whole answer here.</li></ol>
      <label class="lab" for="pf-proof">Their answer</label><textarea class="field proof-in" id="pf-proof" rows="5" placeholder="-----BEGIN GOOSECOIN SIGNED MESSAGE-----" ${OFF}></textarea>
      <button class="btn ink">Check the answer</button><div id="pf-out" role="status"></div></form>
    <p class="hint warn">A proof is not a promise. Someone in the middle can pass your line on to the real owner, and the coins can move a minute later. Never pay first because of a proof.</p>
    <p>A second way: ask for an odd amount that you pick, sent from this address to yours within minutes. That is not a promise either.</p></details>`;

  // one line with a fresh code and its end, a whole minute in UTC; throws in words
  function makeLine(address, said, minutes) {
    const [me, them, deal] = said.map(s => s.trim().replace(/"/g, "'"));
    if (!me || !them || !deal) throw new Error('Fill in both names and the deal.');
    if (HIDDEN.test(me + them + deal)) throw new Error('A name or the deal holds a hidden character. Type it instead of pasting it.');
    const ends = (Math.ceil(Date.now() / 60000) + minutes) * 60000;
    const code = Array.from(crypto.getRandomValues(new Uint8Array(8)), b => b.toString(16).padStart(2, '0')).join('');
    const text = `GOOSECOIN address proof for "${me}": "${them}" holds ${address}. Deal: "${deal}". Code ${code}, until ${new Date(ends).toISOString().slice(0, 16).replace('T', ' ')} UTC`;
    if (new TextEncoder().encode(text).length > 1024) throw new Error('This is too long to sign. Make the names or the deal shorter.');
    return { text, ends };
  }

  // the answer in words, as HTML
  async function answer(x, address, line, proof) {
    const say = (words, more = '') => `<p><b>${words}</b></p>${more}`;
    let r;
    try { if (proof.length > 65536) throw new Error('this is too long to be a signed message'); r = await x.call('message.verify', { proof }); }
    catch (e) { return say('Not good: ' + x.esc(e && e.message || 'try again in a moment')); }
    if (r.address !== address) return say('A different address signed it.', `<div class="addr">${x.esc(r.address)}</div>`);
    if (r.message !== line.text) return say('They signed another line.');
    return say(Date.now() >= line.ends ? 'Too late: the time is over.' : 'This address signed your line.');
  }

  function wire(x, el, address) {
    const $ = id => el.querySelector('#pf-' + id), ask = $('ask'), made = $('made'), proof = $('proof'), out = $('out');
    let line = null;
    const drop = () => { line = null; made.hidden = true; proof.value = out.innerHTML = $('err').textContent = ''; };
    ask.addEventListener('input', drop);
    ask.addEventListener('submit', e => { e.preventDefault(); drop();
      try { line = makeLine(address, ['me', 'them', 'deal'].map(id => $(id).value), Number($('hold').value)); } catch (err) { $('err').textContent = err.message; return; }
      $('line').textContent = line.text; made.hidden = false; $('copy').focus(); });
    $('copy').addEventListener('click', () => x.copyText(line.text, $('copy')));
    proof.addEventListener('input', () => { out.innerHTML = ''; });
    made.addEventListener('submit', async e => { e.preventDefault();
      const was = line, text = proof.value; if (!text.trim()) return;
      out.textContent = 'Checking…';
      const html = await answer(x, address, was, text);
      if (line === was && proof.value === text) out.innerHTML = html; });   // the line or the answer changed meanwhile: not about these
  }
  return { view, wire };
})();
