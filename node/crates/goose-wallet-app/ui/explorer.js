/* explorer.js: the Explorer tab: the chain's blocks and sends, read through chain.blocks, chain.block, chain.tx and
   chain.address.
     #explorer            the overview: the height, a few numbers, the newest blocks
     #explorer/blocks     every block, 20 a page, newest first
     #explorer/blocks/N   the page whose top block is N
     #explorer/block/Q    one block, by its height or its id: its record and the sends in it
     #explorer/tx/ID      one send, by its id: in a block, waiting at the node, or not known to it
     #explorer/address/A  one address: what it holds and its newest sends; /address/A/N: its sends in the blocks under N
   What an explorer server adds to these pages, and the pages it has of its own, are in explorer-more.js.
   The overview and the first page follow the tip. The wallet asks its node for each block of a list, so a new
   block is read alone and put on top: a page is not read again just because the chain moved (it is, every five
   minutes, and so is a block's own page, so a block the chain dropped does not stay). Back leads up the trail (EX.trail),
   and every note offers a way on. Every word that comes from the node or the pool goes through esc(), every
   height and time through int(), and an id is 64 hex digits or it is nothing.
   app.js hands in its helpers (x) once: nothing here talks to window.goose by itself or knows the wallet. What is the
   wallet's own comes only from x: x.me() (the open wallet's address, or null), x.book(a) (the name the person gave an
   address, or ''; it is only shown, never sent), x.tip() (the chain's height, or null), x.devShare() (true where the
   network pays a dev wallet), x.source() (where the chain is read: { line, from, sub, secs }) and x.top() (scrolls to
   the top of the page) and x.saves (true where a page can hand the person a file). */
'use strict';
const GOOSE_EXPLORER = x => {
  const { $, $$, call, esc, put, num, int, fmt, toBase, fromBase, ago, clock, head, every, copyText } = x;
  const EX_PAGE = 20, EX_HOME = 10, HEX64 = /^[0-9a-f]{64}$/, ADDR = /^goose1[02-9ac-hj-np-z]{58}$/;
  // d: the list on show, next: the height the answer gives for the page under it; b: the block on show, miss: the chain has no such block
  const EX = { r: { page: 'home', top: null }, key: '', seq: 0, d: null, next: null, b: null, miss: false, x: null, fseq: 0, err: '', busy: false, trail: [], a: null, tiny: false };   // x: the send on show; a: the address (its sends null while they are read), tiny: its folded line is open
  const exId = i => HEX64.test(i) ? i : '';
  const exTidy = t => String(t == null ? '' : t).trim().toLowerCase().replace(/^#/, '').replace(/[,\s]/g, '');
  const exQ = t => { t = exTidy(t); return /^\d{1,12}$/.test(t) ? int(t) : HEX64.test(t) ? t : null; };   // a height, an id, or neither
  const exRoute = p => more.route(p) || (p[0] === 'blocks' ? { page: 'blocks', top: /^\d{1,12}$/.test(p[1] || '') ? int(p[1]) : null } : p[0] === 'block' ? { page: 'block', q: exQ(p[1]) } : p[0] === 'tx' ? { page: 'tx', q: exId(String(p[1] || '').toLowerCase()) || null }
    : p[0] === 'address' ? { page: 'address', q: ADDR.test(p[1]) ? p[1] : null, top: /^[1-9]\d{0,11}$/.test(p[2] || '') ? int(p[2]) : null, kind: more.kind(p[2]), before: more.cursor(p[3]) } : { page: 'home', top: null });
  const exHash = r => r.page === 'blocks' ? 'explorer/blocks' + (r.top != null ? '/' + r.top : '') : r.page === 'block' ? 'explorer/block/' + (r.q == null ? '-' : r.q) : r.page === 'tx' ? 'explorer/tx/' + (r.q || '-')
    : r.page === 'address' ? 'explorer/address/' + (r.q || '-') + (r.top != null ? '/' + r.top : r.kind !== 'all' || r.before ? '/' + r.kind + (r.before ? '/' + r.before : '') : '') : r.page === 'home' ? 'explorer' : more.hash(r);
  const EX_UP = { blocks: 'explorer', block: 'explorer/blocks', tx: 'explorer', address: 'explorer' };   // where Back leads when the person came from nowhere in this tab
  const EX_DEEP = { home: 0, blocks: 1, block: 2, tx: 3, address: 3 };
  const exDeep = p => EX_DEEP[p.page] ?? 1;   // an explorer server's own pages stand beside the list of blocks
  // The trail of pages behind this one: the overview, a list page, a block, then sends and addresses, which lead to each
  // other. A page that is on the trail already is gone back to, so Back never leads round in a circle. Any other takes the
  // place of the deeper pages and of one of its own kind, so Back leads up and never walks through pager steps (Older,
  // the block after); only another address comes after the one before it.
  function exEnter(r) {
    const t = EX.trail, hash = exHash(r), at = t.findIndex(p => p.hash === hash);
    if (at >= 0) t.length = at;
    for (let p; (p = t[t.length - 1]) && (exDeep(p) > exDeep(r) || (p.page === r.page && (r.page !== 'address' || p.q === r.q)));) t.pop();
    t.push({ page: r.page, q: r.q, hash });
    return t.length > 1 ? t[t.length - 2].hash : EX_UP[r.page] || 'explorer';
  }
  const exLive = () => (EX.r.page === 'home' || EX.r.page === 'blocks') && EX.r.top == null, exSize = () => EX.r.page === 'home' ? EX_HOME : EX_PAGE;
  const exAddr = a => typeof a === 'string' && a ? a.slice(0, 90) : null;
  const exList = d => (d && Array.isArray(d.blocks) ? d.blocks : []).filter(b => b && typeof b === 'object').map(b => ({ id: exId(b.id), height: int(b.height), time: int(b.time), miner: exAddr(b.miner), txs: int(b.tx_count) }));
  const exBlock = b => ({ id: exId(b.id), height: int(b.height), time: int(b.time), miner: exAddr(b.miner), prev: exId(b.prev), conf: int(b.confirmations), size: int(b.size_bytes),
    split: (Array.isArray(b.split) ? b.split : []).filter(m => m && typeof m === 'object').map(m => ({ address: exAddr(m.address), weight: int(m.weight) })).sort((m, n) => n.weight - m.weight),
    txs: (Array.isArray(b.txs) ? b.txs : []).filter(t => t && typeof t === 'object').map(exTx) });
  const exTx = t => ({ id: exId(t.id), send: t.kind === 'send', from: exAddr(t.from), to: exAddr(t.to), amount: t.amount_goose, fee: t.fee_goose, height: int(t.height), time: int(t.time), conf: int(t.confirmations), place: int(t.place), of: int(t.tx_count),
    status: t.status === 'mined' || t.status === 'waiting' ? t.status : 'unknown' });
  const exHeld = d => ({ q: d.address, name: d.name, balance: d.balance_goose, locked: d.locked_goose, made: int(d.sends_made), height: int(d.height), history: d.history !== false, sends: (Array.isArray(d.sends) ? d.sends : []).filter(t => t && typeof t === 'object').map(exTx), next: exNext(d) });
  const exWhy = e => e && e.message ? String(e.message).slice(0, 300) : 'The node did not answer.';
  // the pages of the tab; those of an explorer server only once one has answered
  function exNav() {
    const p = EX.r.page, on = more.on(), seg = (to, name, on, here = on) => `<a href="#${to}"${on ? ' class="on"' : ''}${here ? ' aria-current="page"' : ''}>${name}</a>`;
    return seg('explorer', 'Overview', p === 'home') + seg('explorer/blocks', 'Blocks', p === 'blocks' || p === 'block' || (p === 'tx' && !on), p === 'blocks')
      + (on ? seg('explorer/sends', 'Sends', ['sends', 'waiting', 'tx'].includes(p), p === 'sends') + seg('explorer/top', 'Holders', p === 'top') + seg('explorer/charts', 'Charts', p === 'charts') : '');
  }
  function view(path) {
    const r = EX.r = exRoute(path), back = exEnter(r);
    return head('Explorer', 'He has read every block. Look through them yourself.') + `<div class="page ex">
      <div class="ex-bar"><nav class="ex-nav" aria-label="Explorer pages">${r.page === 'home' ? '' : `<a class="btn sm" href="#${back}">${ART.glyph('back')}Back</a>`}
        <div class="ex-seg" id="ex-seg">${exNav()}</div></nav>
        <form class="ex-find" data-form="ex-find" role="search" novalidate><input class="field" id="ex-q" type="search" autocomplete="off" autocapitalize="none" spellcheck="false" placeholder="Address, block or send id" aria-label="Find an address, a block by its height or its id, or a send by its id" aria-describedby="ex-q-msg"><button class="btn sm">Find</button></form>
        <p class="hint bad" id="ex-q-msg" role="status"></p></div>
      ${more.view(r) || (r.page === 'address' ? `<section class="card key" aria-labelledby="ex-a-h"><div class="ex-a-top"><div><p class="eyebrow" id="ex-a-k">Address</p>
          <h2 class="mono" id="ex-a-h" tabindex="-1"${r.q ? ` translate="no">${r.q}` : '>Address'}</h2>${r.q ? `<p>${exCopy(r.q)}</p>
          <p class="st-sub">Anyone can look up any address, so the coins here don’t show who owns them.</p><div id="ex-a-proof"></div>` : ''}</div>${r.q && window.GOOSE_QR && window.GOOSE_QR.svg(r.q, 'QR code of this address') || ''}</div>
        <div id="ex-a-bal"></div><div id="ex-m-tot"></div></section>
      <section class="card" id="ex-m-bal" hidden></section>
      <section class="card" id="ex-a-sc" aria-labelledby="ex-a-sh" hidden><div class="ex-head"><h3 id="ex-a-sh" data-b="ex-a-sh">Newest sends</h3><div class="btns" id="ex-a-pg"></div></div><div id="ex-m-kinds"></div>
        <p class="mut" id="ex-a-how"></p><div id="ex-a-sends"></div></section>`
      : r.page === 'tx' ? `<section class="card key" aria-labelledby="ex-x-h"><p class="eyebrow" id="ex-x-k">Send</p><h2 class="ex-big ex-amt" id="ex-x-h" tabindex="-1">Send</h2>
        <p class="st-sub" id="ex-x-sub"></p><div id="ex-x-rec"></div></section>`
      : r.page === 'block' ? `<section class="card key" aria-labelledby="ex-b-h"><div class="ex-head"><h2 class="ex-big" id="ex-b-h" data-b="ex-b-t" tabindex="-1">${typeof r.q === 'number' ? 'Block ' + num(r.q) : 'Block'}</h2><div class="btns" id="ex-b-nav"></div></div>
        <p class="st-sub" id="ex-b-sub"></p><div id="ex-b-rec"></div></section>
      <section class="card" id="ex-b-rw" aria-labelledby="ex-b-rh" hidden></section>
      <section class="card" id="ex-b-sc" aria-labelledby="ex-b-sh" hidden><h3 id="ex-b-sh" data-b="ex-b-sh">Sends in this block</h3><div id="ex-b-sends"></div></section>
      <section class="card" id="ex-b-pc" aria-labelledby="ex-b-ph" hidden><h3 id="ex-b-ph">How the miners’ part was shared</h3>
        <p class="mut">The miners get 20% of a block’s reward${x.devShare() ? ', after 1% for the dev wallet' : ''}. The block itself says who shares it.</p><div id="ex-b-split"></div></section>`
      : r.page === 'home' ? `<section class="card key ex-hero" aria-labelledby="ex-h">
        <div class="ex-hero-top"><div class="ex-hero-txt"><p class="eyebrow">The chain now</p><h2 class="ex-big" id="ex-h" data-b="ex-tip" tabindex="-1">Block …</h2><p class="st-sub" data-b="ex-src"></p></div>${ART.explorerScene()}</div>
        <div class="ex-stats" id="ex-stats"></div><p class="mut" id="ex-m-src"></p></section>
      <section class="card" id="ex-m-days" hidden></section>
      <div id="ex-two"><section class="card" aria-labelledby="ex-new-h"><h3 id="ex-new-h">Newest blocks<a class="link" href="#explorer/blocks">See all <span>→</span></a></h3><div id="ex-list"></div></section><section class="card" id="ex-m-sends" aria-labelledby="ex-m-sh" hidden></section></div>`
      : `<section class="card key" aria-labelledby="ex-bl-h"><div class="ex-head"><h2 id="ex-bl-h" data-b="ex-range" tabindex="-1">Blocks</h2><div class="btns" id="ex-pg1"></div></div><p class="mut" data-b="ex-of"></p><p class="mut" id="ex-m-src"></p>
        <div id="ex-list"></div><div class="btns ex-pg2" id="ex-pg2" hidden></div></section>`)}</div>`;
  }
  // drawn again only when something other than an age changed (exAges keeps those), so the keyboard and a selection stay where they are
  const setHTML = (el, h) => { const k = h.replace(/(data-ago="\d+"[^>]*>)[^<]*/g, '$1'); if (el && el.dataset.h !== k) { el.dataset.h = k; el.innerHTML = h; } };
  const exPage = (to, label, aria) => to ? `<a class="btn sm" href="#${to}" aria-label="${aria}">${label}</a>` : `<button class="btn sm" aria-label="${aria}" disabled>${label}</button>`;   // a step to another page, or none
  const exTo = (a, text) => ADDR.test(a) ? `<a class="mono" href="#explorer/address/${a}" title="${a}">${text}</a>` : `<span class="mono">${text}</span>`;
  const exShort = a => esc(a.length > 24 ? a.slice(0, 12) + '…' + a.slice(-8) : a);   // long enough that a look-alike shows
  const exWho = m => m == null ? '<span class="ex-faint">the chain’s own rules</span>' : exEnd(m);
  const exRow = b => { const n = b.txs ? num(b.txs) : '<span class="ex-faint">0</span>'; return `<tr class="click" data-act="ex-open" data-to="explorer/block/${b.height}"><th scope="row"><a href="#explorer/block/${b.height}">${num(b.height)}</a></th><td class="ex-age" data-ago="${b.time}" title="${esc(clock(b.time))}">${esc(ago(b.time))}</td><td>${exWho(b.miner)}</td>
    ${more.row(b, n) || `<td class="r">${n}</td><td class="mono ex-id" title="${b.id}">${b.id ? b.id.slice(0, 10) + '…' + b.id.slice(-6) : ''}</td>`}</tr>`; };
  function exHead() {
    const h = x.tip();
    put('ex-tip', h == null ? 'Block …' : 'Block ' + num(h)); put('ex-src', x.source().line);
  }
  const exStat = (k, v, sub) => `<div class="ex-stat"><p class="eyebrow">${k}</p><b>${v}</b><span>${sub}</span></div>`;
  function exStats(all) {
    const bs = EX.d || [], n = bs.length, src = x.source(), avg = n > 1 ? (bs[0].time - bs[n - 1].time) / (n - 1) : 0;
    const newest = exStat('Newest block', n ? esc(ago(bs[0].time)) : '…', n ? 'at ' + esc(clock(bs[0].time)) : '&nbsp;');
    setHTML($('#ex-stats'), more.home(newest, all) || newest
      + exStat('Average block', avg > 0 ? avg.toFixed(1) + '<small>s</small>' : '…', `the rules aim for ${src.secs} s`)
      + exStat('Sends', n ? num(bs.reduce((a, b) => a + b.txs, 0)) : '…', n ? `in the newest ${n} blocks` : '&nbsp;')
      + exStat('Read from', src.from, src.sub) + more.chain());
  }
  function exPager() {
    const bs = EX.d || [], tip = x.tip(), hi = bs.length ? bs[0].height : null, lo = bs.length ? bs[bs.length - 1].height : null;
    const newer = !exLive() && hi != null && tip != null && hi < tip, older = bs.length > 0 && EX.next != null && EX.next > 0;
    const h = exPage(newer && (hi + EX_PAGE < tip ? 'explorer/blocks/' + (hi + EX_PAGE) : 'explorer/blocks'), '‹ Newer', 'Newer blocks') + exPage(older && 'explorer/blocks/' + (EX.next - 1), 'Older ›', 'Older blocks');
    // a pager button that has the keyboard keeps it when the buttons are drawn again (a new block moves "Older")
    // (found by its place, not its label: the label may be in another language by then)
    const f = document.activeElement, box = f && f.closest('#ex-pg1,#ex-pg2'), at = box ? $$('a, button', box).indexOf(f) : -1;
    setHTML($('#ex-pg1'), h); setHTML($('#ex-pg2'), h); const p2 = $('#ex-pg2'); if (p2) p2.hidden = bs.length < 10;
    const back = at >= 0 && !f.isConnected && $$('a, button', $('#' + box.id))[at]; if (back) back.focus({ preventScroll: true });
    put('ex-range', bs.length ? `Blocks ${num(lo)} to ${num(hi)}` : 'Blocks');
    put('ex-of', tip == null ? '' : `of ${num(tip + 1)}, newest first${exLive() ? ', following the tip' : ''}`);
  }
  /* ---- one block ---- */
  const exNote = (title, words, btn) => `<div class="ex-note"><p><b>${title}</b> ${words}</p>${btn}</div>`, EX_NEWEST = '<a class="btn sm" href="#explorer/blocks">Newest blocks</a>';
  const exCopy = text => `<button class="link" data-act="ex-copy" data-copy="${esc(text)}">Copy</button>`;
  const exKv = (k, v, long = '') => `<div class="kv${long}"><span>${k}</span><span class="v">${v}</span></div>`;   // long: a value that takes a line of its own on a phone
  const exEnd = a => a == null ? '<span class="ex-faint">–</span>' : `${a === x.me() ? '<span class="chip m">you</span> ' : ''}${exTo(a, exShort(a))}`;
  function exBlockPaint() {
    const rec = $('#ex-b-rec'); if (!rec) return;
    const b = EX.b, q = EX.r.q, tip = x.tip(), sub = $('#ex-b-sub'), nav = $('#ex-b-nav'), sc = $('#ex-b-sc'), pc = $('#ex-b-pc');
    if (!b) { setHTML(sub, ''); setHTML(nav, ''); sc.hidden = pc.hidden = $('#ex-b-rw').hidden = true;
      return setHTML(rec, q == null ? exNote('That is not a block.', 'A block is found by its height (a number) or by its id (64 letters and digits).', EX_NEWEST)
        : EX.miss ? (typeof q === 'number' ? exNote(`There is no block ${num(q)} yet.`, tip != null ? `The chain is at block ${num(tip)}.` : 'The chain has not reached that height.', EX_NEWEST) : exNote('No block has this id.', 'Check the id, or find the block by its height. A send has an id of the same shape.', `<a class="btn sm" href="#explorer/tx/${q}">Look for a send with this id</a>`))
        : EX.err ? exNote('The block could not be read.', esc(EX.err), '<button class="btn sm" data-act="ex-again">Try again</button>') : '<p class="ex-wait">Reading the block…</p>'); }
    const conf = Math.max(b.conf, tip != null ? tip - b.height + 1 : 0), sends = b.txs.filter(t => t.send).length, own = b.txs.length - sends;
    put('ex-b-t', 'Block ' + num(b.height));
    setHTML(nav, exPage(b.height > 0 && 'explorer/block/' + (b.height - 1), '‹ Before', 'The block before') + exPage(conf > 1 && 'explorer/block/' + (b.height + 1), 'After ›', 'The block after'));
    setHTML(sub, `Found <span data-ago="${b.time}">${esc(ago(b.time))}</span>, with ${conf === 1 ? 'no block on top of it yet' : num(conf - 1) + (conf === 2 ? ' block' : ' blocks') + ' on top of it'}.`);
    setHTML(rec, exKv('Found by', b.miner == null ? 'the chain’s own rules: the first block is not mined' : exFull(b.miner), ' long')
      + exKv('Time', esc(new Date(b.time * 1000).toLocaleString()))
      + exKv('Confirmations', num(conf)) + exKv('Sends', num(sends) + (own ? ` <span class="ex-faint">and ${num(own)} of the chain’s own entries</span>` : '')) + exKv('Size', num(b.size) + ' bytes')
      + exKv('Block id', b.id ? `<span class="mono">${b.id}</span> ${exCopy(b.id)}` : '–', ' long')
      + exKv('The block before', b.prev && b.height > 0 ? `<a class="mono" href="#explorer/block/${b.height - 1}">${b.prev}</a>` : '<span class="ex-faint">none: this is the first block</span>', ' long'));
    sc.hidden = !b.txs.length; put('ex-b-sh', sends === b.txs.length ? (sends === 1 ? '1 send in this block' : num(sends) + ' sends in this block') : 'In this block');
    setHTML($('#ex-b-sends'), `<table class="ex-t"><thead><tr><th scope="col">From</th><th scope="col">To</th><th scope="col" class="r">Amount</th><th scope="col">Fee</th></tr></thead><tbody>${b.txs.map(t => t.send
      ? `<tr${t.id ? ` class="click" data-act="ex-open" data-to="explorer/tx/${t.id}"` : ''} title="${t.id}"><td>${exEnd(t.from)}</td><td>${exEnd(t.to)}</td><td class="r">${t.id ? `<a href="#explorer/tx/${t.id}" aria-label="Open this send of ${esc(fmt(t.amount, 2, 8))} GOOSE"><b>${esc(fmt(t.amount, 2, 8))}</b></a>` : `<b>${esc(fmt(t.amount, 2, 8))}</b>`}</td><td>${esc(fmt(t.fee, 2, 8))}</td></tr>`
      : `<tr title="${t.id}"><td colspan="4" class="ex-faint">An entry of the chain’s own (the keys of the science fetchers). It moves no GOOSE.</td></tr>`).join('')}</tbody></table>`);
    const part = b.split.length ? b.split : [{ address: b.miner, weight: 1 }], all = part.reduce((n, m) => n + m.weight, 0), pct = m => { const p = m.weight / all * 100; return p > 0 && p < 0.01 ? '&lt;0.01%' : p.toFixed(2) + '%'; };
    const paid = more.reward(b), rows = l => `<table class="ex-t ex-m"><thead><tr><th scope="col">Miner</th>${paid ? '<th scope="col" class="r">Amount</th>' : ''}<th scope="col">Part</th></tr></thead><tbody>${l.map(m => `<tr><td>${exEnd(m.address)}</td>${paid ? `<td class="r">${paid(m.address)}</td>` : ''}<td>${pct(m)}</td></tr>`).join('')}</tbody></table>`;
    pc.hidden = b.miner == null || !(all > 0);   // the first block has no miner and pays no one
    setHTML($('#ex-b-split'), rows(part.slice(0, 25)) + (part.length > 25 ? `<details><summary>Show ${num(part.length - 25)} more</summary>${rows(part.slice(25))}</details>` : ''));
  }
  async function exPullBlock(probe) {
    const q = EX.r.q, seq = ++EX.seq; if (q == null) return exBlockPaint();
    EX.busy = true;
    try { const b = await call('chain.block', typeof q === 'number' ? { height: q } : { id: q }); if (seq !== EX.seq) return; if (!b || typeof b !== 'object') throw 0; EX.b = exBlock(b); EX.miss = false; EX.err = ''; }
    catch (e) { if (seq !== EX.seq) return; EX.miss = /^No such block/.test(exWhy(e)); EX.err = EX.miss ? '' : exWhy(e); if (EX.miss) EX.b = null; }   // a block read before stays on show unless the chain dropped it
    EX.busy = false; exBlockPaint(); more.load(EX.r, false, EX.b, probe);
  }
  /* ---- one address ---- */
  const EX_OWN = new Map([['burn', ['The burn address', 'GOOSE sent here is gone for good: no one can spend it.']], ['pool', ['The goose pool', 'An account of the chain’s own: no one holds a key to it, and the chain’s rules pay it out for GPU science.']],
    ['vault', ['The science vault', 'An account of the chain’s own: no one holds a key to it, and the chain’s rules pay it out over time for GPU science.']], ['dev', ['The dev wallet', 'On this network it gets a share of every reward and fee.']]]);
  const TINY = toBase('0.001');
  // the tiny sends in, as one line that opens
  const exFold = (tiny, cols, row) => tiny.length ? `<tr class="ex-fold"><td colspan="${cols}">${tiny.length === 1 ? '1 tiny send in, under 0.001 GOOSE.' : num(tiny.length) + ' tiny sends in, each under 0.001 GOOSE.'} Some are only made to put a look-alike address in this list. <button class="link" data-act="ex-tiny" aria-expanded="${EX.tiny}">${EX.tiny ? 'Hide' : 'Show'}</button></td></tr>${EX.tiny ? tiny.map(row).join('') : ''}` : '';
  // an address that holds nothing and never sent anything never had anything: it could not have lost it
  const exUnused = a => !EX_OWN.has(a.name) && !a.made && toBase(a.balance) + toBase(a.locked) === 0n;
  function exAddrPaint() {
    const bal = $('#ex-a-bal'); if (!bal) return;
    const a = EX.a, { q, top } = EX.r, sc = $('#ex-a-sc'), again = '<button class="btn sm" data-act="ex-again">Try again</button>', says = h => { sc.hidden = true; if (q) more.address(null); setHTML(bal, h); };
    if (q == null) return says(exNote('That is not an address.', 'An address is goose1 and 58 more letters and digits.', EX_NEWEST));
    const own = EX_OWN.get(a && a.name), named = x.book(q);
    setHTML($('#ex-a-k'), (own ? own[0] : 'Address') + (q === x.me() ? ' <span class="chip m">you</span>' : '') + (named ? ` <span class="chip" translate="no">${esc(named)}</span>` : ''));
    if (!a) return says(EX.err ? exNote('The address could not be read.', esc(EX.err), again) : '<p class="ex-wait">Reading the address…</p>');
    if (exUnused(a) && !more.due().length) return says(exNote('This address has never been used.', 'Nothing has come in or gone out. If you expected GOOSE here, check the address letter by letter.', EX_NEWEST) + more.instead(a));
    const goose = v => esc(fmt(v, 2, 8)) + ' <small>GOOSE</small>', chains = !!own && a.name !== 'dev';
    setHTML(bal, (own ? `<p class="st-sub">${own[1]}</p>` : '') + `<div class="ex-stats">${chains ? exStat('It holds', goose(a.balance), a.name === 'burn' ? 'burned for good' : 'moved only by the chain’s rules')
      : exStat('Can be spent', goose(a.balance), 'by whoever holds its key') + exStat('Locked', goose(a.locked), 'science pay that unlocks bit by bit') + exStat('Sends made', num(a.made), 'counted by the chain')}${exStat('Read at', 'Block ' + num(a.height), x.source().from)}</div>`);
    sc.hidden = false; if (more.address(a, chains)) return;
    setHTML($('#ex-a-how'), more.instead(a) + 'Only sends are listed. Mining and science payouts aren’t listed yet, so these lines don’t add up to the balance.'); put('ex-a-sh', top == null ? 'Newest sends' : 'Sends before block ' + num(top));
    const to = 'explorer/address/' + q;
    setHTML($('#ex-a-pg'), exPage((top != null || EX.r.before) && to, '‹ Newest', 'The newest sends') + exPage(a.sends && a.next != null && `${to}/${a.next}`, 'Older ›', 'Older sends'));
    const tiny = (a.sends || []).filter(t => t.to === q && toBase(t.amount) < TINY), rows = (a.sends || []).filter(t => !tiny.includes(t)), side = v => `<td${v === q ? ' class="self"' : ''}>${v === q ? `<span class="mono">${exShort(v)}</span>` : exEnd(v)}</td>`;
    const row = t => `<tr class="click" data-act="ex-open" data-to="explorer/tx/${t.id}"><td>${t.to === q ? '<span class="chip m">in</span>' : '<span class="chip">out</span>'}</td><td><a href="#explorer/block/${t.height}">${num(t.height)}</a></td><td class="ex-age" data-ago="${t.time}" title="${esc(clock(t.time))}">${esc(ago(t.time))}</td>
      ${side(t.from)}${side(t.to)}<td class="r"><a href="#explorer/tx/${t.id}"><b>${esc(fmt(t.amount, 2, 8))}</b></a></td><td class="fee">${t.from === q ? esc(fmt(t.fee, 2, 8)) : ''}</td></tr>`;
    setHTML($('#ex-a-sends'), (EX.err ? exNote('The sends could not be read.', esc(EX.err), again) : '') + (!a.sends ? EX.err ? '' : '<p class="ex-wait">Reading its sends…</p>'
      : !a.history ? exNote('This history needs a newer server.', 'The node that was asked is older than version 1.0.6 and cannot list the sends of an address. The balance above is right.', '')
      : !a.sends.length ? exNote(top == null ? 'No sends.' : 'No older sends.', 'No block holds a send from or to this address.', '')
      : `<table class="ex-t"><thead><tr><th scope="col">Way</th><th scope="col">Block</th><th scope="col">Age</th><th scope="col">From</th><th scope="col">To</th><th scope="col" class="r">Amount</th><th scope="col">Fee</th></tr></thead><tbody>${rows.map(row).join('')}${exFold(tiny, 7, row)}</tbody></table>`));
  }
  async function exPullAddr(probe, reuse) {
    const r = EX.r, { q, top } = r, seq = ++EX.seq; if (q == null) return exAddrPaint();
    EX.busy = true;
    let local, complete = false, served = false;
    // the sends can take 25 block reads. What the address holds takes none ("before 1" lists nothing), so it shows first
    const holds = (refresh = false) => call('chain.address', { addr: q, before: 1 }).then(d => { if (seq === EX.seq && (!complete || refresh)) { const { sends = null, next = null } = EX.a || {}; EX.a = { ...exHeld(d), sends, next }; exAddrPaint(); } }).catch(() => {});
    const held = !EX.a || reuse || more.on() ? holds() : null;
    const cached = reuse && EX.a?.sends && !EX.err;
    const sends = () => {
      if (seq !== EX.seq || local || (cached && !more.on())) return local;
      local = call('chain.address', top == null ? { addr: q } : { addr: q, before: top }).then(d => {
        if (seq !== EX.seq || served) return;
        complete = true; EX.a = exHeld(d); EX.err = ''; exAddrPaint();
      }, e => { if (seq === EX.seq && !served) { EX.err = exWhy(e); exAddrPaint(); } });
      return local;
    };
    const loading = more.load(r, false, undefined, probe);
    if (top != null) await sends();
    else {
      // Give a quick server the chance to supply history without making the node scan for sends.
      const timer = cached ? null : setTimeout(sends, 150);
      const ready = await loading;
      clearTimeout(timer);
      if (ready && seq === EX.seq) {
        await (held || holds());
        // A block may have landed between the two replies. Read the balance once more before doubting the server.
        if (seq === EX.seq && !more.serves(EX.a)) await holds(true);
        served = seq === EX.seq && more.serves(EX.a);
      }
      if (!served) await sends();
    }
    if (seq !== EX.seq) return;
    if (served) EX.err = '';
    EX.busy = false; exAddrPaint();
  }
  /* ---- one send ---- */
  const exFull = a => a == null ? '–' : `${a === x.me() ? '<span class="chip m">you</span> ' : ''}${exTo(a, esc(a))} ${exCopy(a)}`;
  function exTxPaint() {
    const rec = $('#ex-x-rec'); if (!rec) return;
    const t = EX.x, id = EX.r.q, tip = x.tip(), sub = $('#ex-x-sub'), again = '<button class="btn sm" data-act="ex-again">Look again</button>';
    const top = (kind, title, words) => { setHTML($('#ex-x-k'), kind); setHTML($('#ex-x-h'), title); setHTML(sub, words); };
    if (id == null) { top('Send', 'Send', ''); return setHTML(rec, exNote('That is not the id of a send.', 'The id of a send is 64 letters and digits (0 to 9, a to f).', EX_NEWEST)); }
    const idRow = exKv('Send id', `<span class="mono">${id}</span> ${exCopy(id)}`, ' long');
    if (!t) { top('Send', 'Send', ''); return setHTML(rec, EX.err ? exNote('The send could not be read.', esc(EX.err), again) : '<p class="ex-wait">Looking for the send…</p>'); }
    if (t.status === 'unknown') { top('Send', 'No send with this id', 'It is in no block, and it is not waiting at the node that was asked. A send made a moment ago can take a few seconds to show: this page looks again at every new block.');
      return setHTML(rec, idRow + `<div class="btns ex-acts">${again}<a class="btn sm" href="#explorer/block/${id}">Try it as a block id</a></div>`); }
    if (t.status === 'waiting') { top('Send', 'On its way', '<span class="chip y">waiting</span> The node has this send, and no block holds it yet. It usually lands in the next block: this page looks again at every new one.');
      return setHTML(rec, idRow); }
    const conf = Math.max(t.conf, tip != null ? tip - t.height + 1 : 0), me = x.me(), mine = !me ? '' : t.from === me ? 'From your wallet' : t.to === me ? 'To your wallet' : '';
    const block = `<a href="#explorer/block/${t.height}">${num(t.height)}</a>`, [ai, af] = esc(fmt(t.amount, 2, 8)).split('.');
    top((t.send ? 'Send' : 'Chain entry') + (mine ? ` <span class="chip m">${mine}</span>` : ''), t.send ? `${ai}${af ? `<span class="f">.${af}</span>` : ''} <small>GOOSE</small>` : 'An entry of the chain’s own',
      `<span class="chip m">in a block</span> In block ${block}, <span data-ago="${t.time}">${esc(ago(t.time))}</span>, with ${conf <= 1 ? 'no block on top of it yet' : num(conf - 1) + (conf === 2 ? ' block' : ' blocks') + ' on top of it'}.`);
    // the rules' own sum (03 §3.1), rounding included; only from numbers that add up exactly
    const sure = [t.amount, t.fee].every(v => /^\d+(\.\d{1,8})?$/.test(String(v).trim())), fee = toBase(t.fee), third = fee * 3n / 10n, goose = b => esc(fmt(fromBase(b), 2, 8)) + ' GOOSE';
    setHTML(rec, (t.send ? exKv('From', exFull(t.from), ' long') + exKv('To', exFull(t.to), ' long') + exKv('Amount', esc(fmt(t.amount, 2, 8)) + ' GOOSE') + exKv('Network fee', esc(fmt(t.fee, 2, 8)) + ' GOOSE')
        + (sure ? exKv('Fee burned (30%)', goose(third)) + (x.devShare() ? exKv('Fee to the dev wallet (30%)', goose(third)) + exKv('Fee to the goose pool (40%)', goose(fee - 2n * third)) : exKv('Fee to the goose pool (70%)', goose(fee - third)))
          + exKv('Total from the sender', goose(toBase(t.amount) + fee)) : '')
      : exKv('What it is', 'The keys of the science fetchers, set by the chain’s rules. It moves no GOOSE.'))
      + exKv('Block', block) + (t.place && t.of ? exKv('Place in the block', `${num(t.place)} of ${num(t.of)}`) : '') + exKv('Confirmations', num(conf)) + exKv('Time', t.time ? esc(new Date(t.time * 1000).toLocaleString()) : '–') + idRow);
  }
  async function exPullTx() {
    const id = EX.r.q, seq = ++EX.seq; if (id == null) return exTxPaint();
    EX.busy = true; EX.xTip = x.tip();   // the tip this answer is for: a send not in a block yet is asked for again when it moves
    try { const t = await call('chain.tx', { id }); if (seq !== EX.seq) return; if (!t || typeof t !== 'object') throw 0; EX.x = exTx(t); EX.err = ''; }
    catch (e) { if (seq !== EX.seq) return; if (!EX.x) EX.err = exWhy(e); }   // a send already on show stays as it is
    EX.busy = false; exTxPaint();
  }
  const acts = { 'ex-tiny': () => { EX.tiny = !EX.tiny; exAddrPaint(); $('[data-act="ex-tiny"]').focus(); }, 'ex-copy': t => copyText(t.dataset.copy || '', t), 'ex-again': () => { EX.err = ''; exPaint(); exPull(true); }, 'ex-csv': () => more.save() };
  acts['ex-open'] = (t, e) => { if (!e.target.closest('a, button') && String(getSelection()) === '') location.hash = t.dataset.to; else if (e.target.closest('a')) location.hash = e.target.closest('a').getAttribute('href').slice(1); };
  const forms = { 'ex-find': () => { const f = $('#ex-q'), t = exTidy(f.value), q = exQ(t), m = $('#ex-q-msg'), addr = t.startsWith('goose');
    if (q == null && !ADDR.test(t)) { m.className = 'hint bad'; m.textContent = !t ? '' : addr ? 'An address is goose1 and 58 more letters and digits.' : 'Type an address (goose1…), a block height, like 1200, or the id of a block or a send (64 letters and digits).'; return f.focus(); }
    m.textContent = ''; if (addr) { f.value = ''; location.hash = 'explorer/address/' + t; return; }
    if (typeof q === 'number') { f.value = ''; location.hash = 'explorer/block/' + q; return; }
    // 64 hex digits: a send or a block. The send is asked for first; anything else is tried as a block, whose page says so if there is none.
    const seq = ++EX.fseq, go = to => { if (seq !== EX.fseq || !f.isConnected) return; f.value = ''; m.textContent = ''; location.hash = to; };
    m.className = 'hint'; m.textContent = 'Looking…';
    call('chain.tx', { id: q }).then(t => go((exTx(t).status === 'unknown' ? 'explorer/block/' : 'explorer/tx/') + q)).catch(() => go('explorer/block/' + q)); } };
  const inputs = { 'ex-q': () => { const m = $('#ex-q-msg'); EX.fseq++; m.textContent = ''; m.className = 'hint bad'; } };

  function exPaint() {
    const seg = $('#ex-seg'), f = document.activeElement, href = seg && seg.contains(f) && f.getAttribute('href');
    setHTML(seg, exNav());
    if (href && !f.isConnected) ($$('a', seg).find(a => a.getAttribute('href') === href) || $('a[aria-current], a.on', seg) || $('a', seg))?.focus({ preventScroll: true });
    if (more.paint()) return;
    if (EX.r.page === 'block') return exBlockPaint(); if (EX.r.page === 'tx') return exTxPaint(); if (EX.r.page === 'address') return exAddrPaint();
    const box = $('#ex-list'); if (!box) return;
    const r = EX.r, bs = EX.d, tip = x.tip();
    setHTML(box, !bs ? (EX.err ? exNote('The blocks could not be read.', esc(EX.err), '<button class="btn sm" data-act="ex-again">Try again</button>') : '<p class="ex-wait">Reading the blocks…</p>')
      : !bs.length ? exNote('No blocks here.', r.top != null && tip != null && r.top > tip ? `The chain has not reached block ${num(r.top)} yet.` : 'The node has none for this page.', EX_NEWEST)
      : (EX.err ? `<p class="mut bad">The newest block could not be read just now: ${esc(EX.err)}</p>` : '') + `<table class="ex-t"><thead><tr><th scope="col">Block</th><th scope="col">Age</th><th scope="col">Found by</th>${more.row(null) || '<th scope="col" class="r">Sends</th><th scope="col" class="ex-id">Block id</th>'}</tr></thead><tbody>${bs.map(exRow).join('')}</tbody></table>`);
    exHead(); if (r.page === 'home') exStats(true); else exPager();
  }
  const exNext = d => d && d.next_before != null && int(d.next_before) > 0 ? int(d.next_before) : null;
  async function exPull(probe = false) {
    if (EX.r.page === 'block') return exPullBlock(probe); if (EX.r.page === 'address') return exPullAddr(probe);
    more.load(EX.r, false, undefined, probe); if (EX.r.page === 'tx') return exPullTx(); if (more.owns(EX.r)) return;
    const seq = ++EX.seq, a = { count: exSize() }; if (EX.r.top != null) a.before = EX.r.top + 1;
    EX.busy = true;
    try { const d = await call('chain.blocks', a); if (seq !== EX.seq) return; EX.d = exList(d); EX.next = exNext(d); EX.err = ''; }
    catch (e) { if (seq !== EX.seq) return; EX.err = exWhy(e); }   // a list already on show stays, under a note
    EX.busy = false; exPaint();
  }
  // The chain moved while a page that follows the tip is on show: only the blocks that are missing are read, from
  // the tip the wallet knows down to the block on top of the list. That block comes back too: when it is no longer
  // the same one (the chain dropped it), or a height is missing, the whole page is read again.
  async function exFollow() {
    if (!exLive() || EX.busy) return;
    const bs = EX.d, tip = x.tip(); if (!bs || !bs.length) return exPull();
    const top = bs[0], miss = tip - top.height; if (!(miss > 0)) return; if (miss >= exSize()) return exPull();
    const seq = ++EX.seq; EX.busy = true;
    try { const d = exList(await call('chain.blocks', { count: miss + 1, before: tip + 1 })); if (seq !== EX.seq) return;
      const fits = d.length === miss + 1 && d.every((b, i) => b.height === tip - i) && d[miss].id === top.id && !!top.id;
      if (!fits) { EX.busy = false; return exPull(); }
      const all = d.slice(0, miss).concat(bs); EX.d = all.slice(0, exSize()); if (all.length > exSize()) EX.next = EX.d[EX.d.length - 1].height; EX.err = ''; }
    catch (e) { if (seq !== EX.seq) return; EX.err = exWhy(e); }
    EX.busy = false; exPaint();
  }
  // the chain moved, or its status came in. A block the chain had not reached is asked for again once it has.
  // A send that is not in a block yet, and an address that was never used, are asked for again at every new block.
  function tick() { const r = EX.r, tip = x.tip(); exPaint(); more.follow();
    if (r.page === 'block' && EX.miss && !EX.busy && typeof r.q === 'number' && tip >= r.q) exPullBlock();
    else if (r.page === 'tx' && EX.x && EX.x.status !== 'mined' && !EX.busy && tip !== EX.xTip) { EX.xTip = tip; exPullTx(); }
    else if (r.page === 'address') {
      const unused = EX.a && exUnused(EX.a) && tip > EX.a.height;
      if (!EX.busy && more.waits(unused)) exPullAddr(false, !unused && !more.on());
    }
    else exFollow(); }
  const exAges = () => { $$('[data-ago]').forEach(e => { const t = ago(e.dataset.ago); if (e.textContent !== t) e.textContent = t; }); if (EX.r.page === 'home') exStats(); };
  function wire(came) {
    const key = exHash(EX.r), moved = key !== EX.key, have = EX.r.page === 'block' ? EX.b : EX.r.page === 'tx' ? EX.x : EX.r.page === 'address' ? EX.a && EX.a.sends : EX.d;
    if (moved) { EX.key = key; EX.a = EX.a && EX.r.page === 'address' && EX.a.q === EX.r.q ? { ...EX.a, sends: null } : null; EX.tiny = false;   // another page of the same address: what it holds stays on show
      EX.d = EX.b = EX.x = null; EX.next = null; EX.miss = false; EX.err = ''; EX.seq++; EX.busy = false; more.enter(EX.r); }
    const proof = $('#ex-a-proof'); if (proof && EX.r.q) { proof.innerHTML = GOOSE_PROOF.view(x, EX.r.q); GOOSE_PROOF.wire(x, proof, EX.r.q); }
    exPaint();
    // another page of this tab: the top of the page, and its heading gets the keyboard (and is read out)
    if (moved && !came) { x.top(); const h = $('#ex-h, #ex-bl-h, #ex-b-h, #ex-x-h, #ex-a-h, #ex-m-h'); if (h) h.focus({ preventScroll: true }); }
    if (moved || !have) exPull(); else exFollow();
    every(() => { exAges(); exFollow(); more.follow(true); }, 10000); every(() => { if (!EX.busy && (exLive() || more.owns(EX.r) || EX.b || EX.x || EX.a)) exPull(true); }, 300000);
  }
  const more = GOOSE_EXPLORER_MORE(x, { setHTML, paint: exPaint, exAddr, exEnd, exFold, exId, exKv, exNote, exPage, exStat, exWhy, EX_NEWEST, EX_OWN, TINY });   // what an explorer server adds
  return { view, wire, tick, paint: exPaint, acts, forms, inputs };
};
