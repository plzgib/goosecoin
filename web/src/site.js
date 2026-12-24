// The website's explorer page: the Explorer's screens of both wallets (ui/explorer.js, built into screens.js) with no wallet
// around them. It draws in #goose-ex, reads the one node of net.js and keeps nothing. `python3 web/build.py --explorer`
// puts it, and all it loads, into one folder.
/* global GOOSE_BASE, GOOSE_EXPLORER */
import * as C from './core.js';
import { explorer, explorerRead, status } from './node.js';
import NET from './net.js';

const { $ } = GOOSE_BASE, HOST = new URL(NET.node).host, TITLE = document.title, STATUS_MS = 30000;
const COMMANDS = {
  'chain.blocks': explorer.blocks, 'chain.block': explorer.block, 'chain.tx': explorer.tx, 'chain.address': explorer.address,
  'chain.stats': explorer.stats, 'explorer.read': explorerRead,
  // the signature code is large: only checking a proof loads it
  'message.verify': async ({ proof }) => {
    const M = await import('./message.js').catch(() => { throw new Error('the checker did not load, so nothing was checked. Try again'); });
    return M.verifyMessage(proof);
  },
};

let now = null, down = false, timers = [];   // now: the node's last status; timers: those of the page on show
const X = GOOSE_EXPLORER({ ...GOOSE_BASE, head: () => '', saves: true,
  // node.js speaks for the wallet too
  call: async (name, args = {}) => { try { return await COMMANDS[name](args); } catch (e) { throw new Error(e.message.replace("this wallet's", 'the one this page is for')); } },
  every: (fn, ms) => { timers.push(setInterval(() => { if (!document.hidden) fn(); }, ms)); },
  tip: () => now && now.height, me: () => null, book: () => '', devShare: () => false, top: () => scrollTo({ top: 0, behavior: 'instant' }),
  source: () => ({ secs: 30, from: 'A public node', sub: HOST,
    line: down ? 'The node does not answer just now. This page asks again every 30 seconds.' : `Every block of the chain, as the public node ${HOST} reports it.` }) });

// The links this page had before: #/block/Q, #/send/ID and #/address/A, where A could be the 64 hex digits of an address
function fromOld(hash) {
  const m = /^#\/(block|send|address)\/(\w+)/.exec(hash); if (!m) return null;
  const q = m[2].toLowerCase();
  return `#explorer/${m[1] === 'send' ? 'tx' : m[1]}/${m[1] === 'address' && /^[0-9a-f]{64}$/.test(q) ? C.encodeAddress(C.unhex(q)) : q}`;
}
const script = (src) => new Promise((resolve, reject) => {
  const s = document.createElement('script');
  s.src = new URL(src, import.meta.url).href; s.onload = resolve; s.onerror = reject; document.head.append(s);
});
async function show(first) {
  const old = fromOld(location.hash); if (old) history.replaceState(null, '', old);
  const hash = location.hash, [tab, ...path] = hash.slice(1).split('/');
  if (path[0] === 'address' && !window.GOOSE_QR) { await script('./qr.js').catch(() => {}); if (hash !== location.hash) return; }   // without it, the page has no QR code
  timers.forEach(clearInterval); timers = [];
  $('#goose-ex').innerHTML = X.view(tab === 'explorer' ? path : []); X.wire(first === true);
  const h = $('#ex-b-h, #ex-x-h, #ex-a-h, #ex-bl-h, #ex-m-h'); document.title = h ? `${h.textContent} · ${TITLE}` : TITLE;
}
async function look() {
  const was = down;
  try { now = await status(); down = false; } catch { down = true; }
  if (was && !down) X.acts['ex-again'](); else X.tick();   // the node is back: what could not be read is read again
}

document.addEventListener('click', (e) => {
  const t = e.target.closest('[data-act]'), fn = t && !t.disabled && X.acts[t.dataset.act];
  if (!fn || (e.target.closest('a') && (e.ctrlKey || e.metaKey || e.shiftKey))) return;   // a link opened in another tab
  e.preventDefault(); fn(t, e);
});
document.addEventListener('submit', (e) => { const fn = X.forms[e.target.dataset.form]; if (fn) { e.preventDefault(); fn(e.target); } });
document.addEventListener('input', (e) => { const fn = X.inputs[e.target.id]; if (fn) fn(e.target); });
document.addEventListener('visibilitychange', () => { if (!document.hidden) look(); });
addEventListener('hashchange', show);
setInterval(() => { if (!document.hidden) look(); }, STATUS_MS);
show(true).then(look);
