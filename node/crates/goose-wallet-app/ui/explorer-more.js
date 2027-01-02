/* explorer-more.js: what the Explorer (explorer.js) adds where there is an explorer server: a node that keeps an index
   of its chain (goosenode --explorer), read through explorer.read (UI-CONTRACT.md). A node alone can only say what an
   address holds now and which blocks have its sends.
     #explorer                    the overview gets the chain's totals, its sends of 14 days and the newest sends (without a
                                  server: the few totals the node itself counts, by chain.stats)
     #explorer/blocks, /block/Q   the lists of blocks and a block's page get rewards, fees and what each miner got
     #explorer/sends, /sends/C   every send, 25 a page      #explorer/waiting   those no block holds yet
     #explorer/top               the 100 addresses that hold the most
     #explorer/charts            eight charts of daily numbers
     #explorer/address/A/KIND/C   one address: totals, its balance over time, every line of its history, or one kind of
                                  them (all, in, out, mined, science); C is where a page starts, as the server gave it
   The server is one more voice, not the truth. What an address holds and what a block or a send says stay the node's, and
   every page names where its numbers come from and how far the server has read. A server that is down, far behind or
   ahead, or whose numbers don't add up is not shown: the page says so and shows what the node alone can tell.
   explorer.js hands in the page's helpers (x) and its own (ui). Every number that comes in goes through big() or int(),
   every address through end(), every id through exId(); a wrong one shows as "?" or not at all, never as HTML. */
'use strict';
const GOOSE_EXPLORER_MORE = (x, ui) => {
  const { $, call, esc, put, num, int, fmt, toBase, fromBase, ago, clock } = x, { setHTML, exAddr, exEnd, exFold, exId, exKv, exNote, exPage, exStat, exWhy, EX_NEWEST, EX_OWN, TINY } = ui;
  const LATE = 10;   // blocks: a server further from the page's node than this is not shown
  const KINDS = new Map([['all', 'All'], ['in', 'Received'], ['out', 'Sent'], ['mined', 'Mined'], ['science', 'Science']]);
  const PAGES = new Map([['sends', 'All sends'], ['waiting', 'Waiting sends'], ['top', 'Top holders'], ['charts', 'Charts']]), owns = r => PAGES.has(r.page);
  const AGAIN = '<button class="btn sm" data-act="ex-again">Try again</button>', OLD = 'this page of the list is too old: open its first page', MISSING = 'the explorer server has no such block', UNREAD = 'the explorer server’s answer does not read';
  const OFF = { off: true };
  // The checked tip survives page changes. The last attempt also counts when the server is down.
  const S = { r: {}, b: null, state: '', overview: null, check: '', got: {}, why: '', seq: 0, done: -1, busy: false, tip: null, dataTip: null, tried: null, statsSeq: -1 };

  const big = v => /^\d{1,30}$/.test(v) ? BigInt(v) : null, goose = v => (v = big(v)) == null ? '?' : fmt(fromBase(v), 2, 8), count = v => big(v) == null ? '?' : num(v);
  const rows = l => (Array.isArray(l) ? l : []).filter(r => r && typeof r === 'object'), end = a => exEnd(exAddr(a)), cursor = t => /^\d{1,19}$/.test(t) ? t : null;
  const day = t => int(t) > 0 && int(t) < 1e11 ? GOOSE_CHART.day(int(t)) : '?';
  const some = (n, one) => `${count(n)} ${one}${String(n) === '1' ? '' : 's'}`;
  const DRUMSTICK = '<svg class="ex-drumstick" viewBox="0 0 16 16" width="14" height="14" aria-hidden="true" focusable="false"><ellipse cx="11.3" cy="4.5" rx="3.7" ry="3.15" transform="rotate(-38 11.3 4.5)" fill="currentColor"/><path d="M8.7 7.1 L5.15 10.85" stroke="currentColor" stroke-width="1.35" stroke-linecap="round" fill="none"/><circle cx="3.35" cy="12.55" r="1.45" fill="currentColor"/><circle cx="5.35" cy="13.35" r="1.25" fill="currentColor"/></svg>';
  const burnStat = (amount, sub) => `<div class="ex-stat ex-burn"><p class="eyebrow">Burned${DRUMSTICK}</p><b>${amount}</b><span>${sub}</span></div>`;
  const block = (h, text = num(h)) => `<a href="#explorer/block/${int(h)}">${text}</a>`;
  const height = d => {
    const h = d && d.height;
    return typeof h === 'string' && /^\d+$/.test(h) && Number.isSafeInteger(Number(h)) ? Number(h) : null;
  };
  const behind = (d, tip = x.tip()) => tip == null || height(d) == null ? 0 : tip - height(d);
  const readTo = d => `which has read every block up to ${count(height(d))}`;
  // the words for a server too far from the node, or ''
  const apart = (d, tip) => { const n = behind(d, tip); return n > LATE ? `The explorer server is ${some(n, 'block')} behind the chain.` : n < -LATE ? `The explorer server is ${some(-n, 'block')} ahead of the node.` : ''; };
  const blocked = () => S.state === 'on' ? apart(S.overview, S.tip) || S.check : '';
  const on = () => S.state === 'on' && !blocked();
  const retry = () => S.state === 'failed' || blocked();
  const dataApart = d => apart(d, S.dataTip);
  const staleDays = () => Math.abs(behind(S.got.days)) >= LATE || dataApart(S.got.days);

  const route = p => PAGES.has(p[0]) ? { page: p[0], before: p[0] === 'sends' ? cursor(p[1]) : null } : null, hash = r => 'explorer/' + r.page + (r.before ? '/' + r.before : '');

  /* ---- reading ---- */
  // the calls a page needs; brief: not the daily numbers again, which hardly move with one block
  function needs(r, brief) {
    const all = r.page === 'home' ? [['sends'], ['days']] : r.page === 'blocks' ? [['blocks', r.top == null ? {} : { before: r.top + 1 }]] : r.page === 'block' ? S.b && S.b.miner != null ? [['block', { height: S.b.height }]] : []
      : owns(r) ? [[r.page === 'charts' ? 'days' : r.page, r.before ? { before: r.before } : {}]] : r.page === 'address' ? [['address', { addr: r.q }], ['waiting', { addr: r.q }], ['days', { addr: r.q }], ...r.top == null ? [['history', { addr: r.q, kind: r.kind, ...(r.before && { before: r.before }) }]] : []] : [];
    return all.filter(n => !brief || n[0] !== 'days' || !S.got.days || staleDays());
  }
  const read = async (what, args) => { const d = await call('explorer.read', { what, ...args }); if (!d || typeof d !== 'object') throw new Error(UNREAD); return d; };
  async function checkOverview(d, tip) {
    const far = apart(d, tip), remote = height(d), unread = 'The block could not be read.';
    if (far) return far;
    if (tip == null || remote == null) return unread;
    const at = Math.min(tip, remote), seq = S.seq;
    // whether the node and the server have the same block at a height: null when one of them could not say
    const same = async h => {
      const [node, server] = await Promise.all([call('chain.block', { height: h }), h === remote ? d : read('block', { height: h })]);
      const mine = exId(node?.id), theirs = exId(server?.id);
      return !mine || !theirs || node.height !== h || height(server) !== h ? null : mine === theirs;
    };
    try {
      const newest = await same(at);
      if (newest == null || seq !== S.seq) return unread;
      // Two miners can find the same height: for a block or so two good nodes then hold different newest blocks. Further down
      // they agree, or the server is on another chain.
      if (!newest && !(at > LATE && await same(at - LATE))) return 'The explorer server’s newest block is not the node’s.';
    } catch { return unread; }
    const [mined, burned, circulating] = [d.mined, d.burned, d.circulating].map(v => typeof v === 'string' ? big(v) : null);
    // The node subtracts the burn account balance, capped at the total mined.
    return mined == null || burned == null || circulating !== mined - (burned < mined ? burned : mined)
      ? 'The explorer server’s totals don’t fit what the node says.' : '';
  }
  async function load(r, brief, b = S.b, probe = false) {
    if (r.q === null) return false; S.b = b;
    const seq = ++S.seq, tip = x.tip();
    let probing = S.state !== 'on' || r.page === 'home' || tip !== S.tip || probe;
    S.busy = true; S.tried = tip;
    try {
      if (probing) {
        const overview = await read('overview');
        if (seq !== S.seq) return false;
        const check = overview.off ? '' : await checkOverview(overview, tip);
        if (seq !== S.seq) return false;
        S.tip = tip;
        S.overview = overview.off ? null : overview;
        S.check = check;
        S.state = overview.off ? 'off' : 'on';
        probing = false;
      }
      const want = on() ? needs(r, brief) : [];
      const data = await Promise.all(want.map(async n => {
        const reply = await read(...n);
        if (reply.off) throw OFF;
        return reply;
      }));
      if (seq !== S.seq) return false;
      S.why = '';
      if (data.length) S.dataTip = x.tip();
      want.forEach(([what], i) => { S.got[what] = data[i]; });
    } catch (e) {
      if (seq !== S.seq) return false;
      S.why = e === OFF ? '' : exWhy(e);
      if (e === OFF || probing || (S.why !== OLD && S.why !== MISSING)) {
        S.state = e === OFF ? 'off' : 'failed'; S.overview = null;
      }
    }
    if (!on() || S.why) S.got = { stats: S.got.stats, why: S.got.why };
    S.busy = false; S.done = seq;
    ui.paint(); return on() && !S.why;
  }
  // The chain moved: a page that shows its newest part is read again. `again`: some seconds passed, and it is read again
  // when the server had not come to the newest block yet
  function follow(again) {
    const r = S.r;
    if (S.busy || r.page === 'address' || (r.page === 'block' && !S.b)) return;
    const live = r.page === 'block' ? S.b.miner != null && !S.got.block : ['home', 'blocks', 'sends', 'waiting', 'top'].includes(r.page) && r.top == null && !r.before;
    const gap = behind(r.page === 'home' ? S.overview : S.got[needs(r)[0]?.[0]]), moved = x.tip() !== S.tried;
    if ((moved && (retry() || (r.page === 'charts' && staleDays()))) ||
      (live && (S.state === 'on' || r.page === 'home') && (moved || (again && !blocked() && gap > 0 && gap <= LATE)))) load(r, true, S.b, !!again);
  }
  // another page is on show; one more page of the same address keeps its totals
  function enter(r) {
    const { address, waiting, days } = S.got; S.got = r.page === 'address' && S.r.page === 'address' && r.q === S.r.q && address ? { address, waiting, days } : {};
    S.r = r; S.b = null; S.why = ''; S.seq++; S.busy = false;
  }

  /* ---- the overview ---- */
  // whole days only: today is not over, and the chain's first day (there while the server gives fewer than 400) began in the middle
  const whole = days => days.slice(days.length < 400 ? 1 : 0, -1);
  const perSec = d => big(d.hashes) == null ? null : big(d.hashes) / 86400n;
  const rate = h => { if (h == null) return '?'; const n = Number(h), i = [1e3, 1e6, 1e9, 1e12].filter(p => n >= p).length; return `${(n / 1000 ** i).toFixed(i ? 2 : 0)} <small>${['H/s', 'kH/s', 'MH/s', 'GH/s', 'TH/s'][i]}</small>`; };
  // one send: when, who to whom, how much; `list`: a page of its own, with the block and the fee
  const send = (t, list) => { const id = exId(String(t.id)), to = 'explorer/tx/' + id, h = int(t.height);
    return `<tr${id ? ` class="click" data-act="ex-open" data-to="${to}"` : ''}>${list && h ? `<td class="wide">${block(h)}</td>` : ''}${h ? `<td class="ex-age" data-ago="${int(t.time)}" title="${esc(clock(t.time))}">${esc(ago(t.time))}</td>` : ''}
      <td class="ex-end"><span>${end(t.from)}</span> <i role="img" aria-label="to">→</i> <span>${end(t.to)}</span></td><td class="r">${id ? `<a href="#${to}"><b>${goose(t.amount)}</b></a>` : `<b>${goose(t.amount)}</b>`}</td>${list ? `<td class="fee">${goose(t.fee)}</td>` : ''}</tr>`; };
  const sends = (l, list, blocks = true) => `<table class="ex-t ex-m"><thead><tr>${list && blocks ? '<th scope="col" class="wide">Block</th>' : ''}${blocks ? '<th scope="col">Age</th>' : ''}<th scope="col">From and to</th><th scope="col" class="r">Amount</th>${list ? '<th scope="col" class="fee">Fee</th>' : ''}</tr></thead><tbody>${l.map(t => send(t, list)).join('')}</tbody></table>`;
  async function homeStats() {
    const seq = S.seq;
    if (S.done !== seq || S.statsSeq === seq) return;
    S.statsSeq = seq;
    try {
      const stats = await call('chain.stats');
      if (seq !== S.seq) return;
      S.got.stats = stats; S.got.why = '';
    } catch (e) {
      if (seq !== S.seq) return;
      S.got.why = exWhy(e);
    }
    ui.paint();
  }
  // paints what the server adds to the overview and gives the eight numbers, or '' to leave the page as a node alone shows it;
  // newest: the first of the eight, all: not the numbers alone
  function home(newest, all) {
    const d = S.overview, days = rows(S.got.days && S.got.days.days), list = rows(S.got.sends && S.got.sends.sends).slice(0, 8), src = $('#ex-m-src');
    const why = blocked() || (S.why ? `The explorer server could not be read (${S.why}).` : '');
    const ok = on() && !why, box = $('#ex-m-days'), out = $('#ex-m-sends');
    if (why || S.state === 'off') homeStats();
    $('.ex-bar').classList.toggle('lead', ok); $('#ex-two').classList.toggle('ex-two', ok); box.hidden = !ok || !days.length; out.hidden = !ok;
    const note = S.got.why ? `The chain’s totals could not be read just now (${esc(S.got.why)}).`
      : S.got.stats && !S.got.stats.today?.complete ? S.got.stats.today ? 'Today’s totals are short: the node could not read every block of the day.' : 'The node gave no totals for today, or they don’t add up.' : '';
    setHTML(src, ok ? `The totals and the sends come from the explorer server, ${readTo(d)}. The blocks come from the node.`
      : why ? `<b>${esc(why)}</b> So only what the node itself can tell is here.` + (note ? ` <span>${note}</span>` : '') : note);
    if (!ok) { setHTML(box, ''); setHTML(out, ''); return ''; }
    if (all && days.length) draw(box, GOOSE_CHART.bars(x, { title: 'Sends a day, the last 14 days (UTC)', days: days.slice(-14), key: 'sends' }) + '<p class="mut">The last bar is today so far.</p>');
    if (all) setHTML(out, '<h3 id="ex-m-sh">Newest sends<a class="link" href="#explorer/sends">See all <span>→</span></a></h3>' + (list.length ? sends(list) : '<p class="ex-wait">No send is in a block yet.</p>'));
    const full = whole(days).pop(), cut = (v, n) => big(v) == null ? '?' : fmt(fromBase(big(v)), n, n) + ' <small>GOOSE</small>';
    return newest + exStat('Hash rate', full ? rate(perSec(full)) : '–', full ? 'average of ' + day(full.day).replace(/<.*?>/g, '') : 'after the first whole day') + exStat('Sends', count(d.sends), 'since the first block')
      + exStat('Circulating', cut(d.circulating, 0), `of ${big(d.max_supply) == null ? '?' : num(big(d.max_supply) / 100000000n)} that can ever be`)
      + exStat('Fees paid', cut(d.fees, 2), 'by all sends') + burnStat(cut(d.burned, 2), `gone for good, ${big(d.fees_burned) == null ? '?' : fmt(fromBase(big(d.fees_burned)), 2, 2)} of it from fees`)
      + exStat('Fees to the goose pool', cut(d.fees_to_pool, 2), 'it pays them out for GPU science') + exStat('Holders', count(d.holders), `of ${count(d.addresses)} addresses ever used`);
  }

  // the same without a server: what the node itself counts, or '' while it is not known
  function chain() {
    const s = S.got.stats, t = s && s.today, cut = (v, n) => esc(fmt(v, n, n)) + ' <small>GOOSE</small>', utc = 'since 00:00 UTC'; if (!s) return '';
    return exStat('Hash rate', s.hashrate == null ? '–' : rate(big(s.hashrate)), 'by how hard the newest block was to find') + exStat('Mined', cut(s.mined_goose, 2), `of ${count(s.max_goose)} that can ever be`) + exStat('Next reward', cut(s.next_reward_goose, 4), 'for the next block')
      + (s.burned_goose == null ? '' : burnStat(cut(s.burned_goose, 2), 'gone for good'))
      + (t ? exStat('Sends today', count(t.sends), utc) + exStat('Sent today', cut(t.sent_goose, 2), utc) + exStat('Fees today', cut(t.fees_goose, 2), utc) + exStat('Burned today', cut(t.burned_goose, 2), utc) : '');
  }

  /* ---- the lists ---- */
  // the columns an explorer server adds to the list of blocks, for the block the node gave and its number of sends (null: the heads); '' without one
  function row(b, n) {
    const l = S.r.page === 'blocks' ? rows(S.got.blocks && S.got.blocks.blocks) : [], d = b && l.find(o => o.id === b.id), v = f => d ? f(d) : '<span class="ex-faint">–</span>';
    if (!on() || !l.length || dataApart(S.got.blocks)) return '';
    if (!b) return '<th scope="col" class="r wide">Miners paid</th><th scope="col" class="r wide">Sends</th><th scope="col" class="r">Reward</th><th scope="col" class="r fee">Fees</th>';
    return `<td class="r wide">${v(d => count(d.paid))}</td><td class="r wide">${n}</td><td class="r">${v(d => goose(d.reward))}</td><td class="r fee">${v(d => goose(d.fees))}</td>`;
  }
  // a page of the server's own
  const view = r => owns(r) ? `<section class="card key" aria-labelledby="ex-m-h"><div class="ex-head"><h2 id="ex-m-h" tabindex="-1">${PAGES.get(r.page)}</h2><div class="btns" id="ex-m-pg"></div></div><div id="ex-m-kinds"></div>
        <p class="mut" id="ex-m-src"></p><div id="ex-m-list"></div></section>` : '';
  // paints it; false when the page on show is not one
  function paint() {
    const r = S.r, box = $('#ex-m-list'), src = $('#ex-m-src'), d = S.got[r.page === 'charts' ? 'days' : r.page];
    if (r.page === 'blocks' && src) setHTML(src, row(null) ? `Miners paid, reward and fees come from the explorer server, ${readTo(S.got.blocks)}.`
      : esc(blocked() || dataApart(S.got.blocks)) || (S.why ? `The explorer server could not be read (${esc(S.why)}).` : ''));
    if (!owns(r) || !box) return false;
    const why = blocked() || dataApart(d);
    if (!d || why) {
      for (const el of [src, $('#ex-m-kinds'), $('#ex-m-pg')]) setHTML(el, '');
      setHTML(box, S.state === 'off' ? exNote('This page needs an explorer server.', 'There is none to ask yet. Blocks, sends and addresses can be looked up without one.', EX_NEWEST)
        : why ? exNote(esc(why), '', AGAIN) : S.why ? exNote('The explorer server could not be read.', esc(S.why),
          S.why === OLD && r.page === 'sends' && r.before ? exPage('explorer/sends', '‹ Newest', 'The newest sends') + AGAIN : AGAIN) : '<p class="ex-wait">Reading…</p>');
      return true;
    }
    if (r.page === 'charts') { setHTML(src, `From the explorer server, ${readTo(d)}. A day is a UTC day. The last bar is today so far; the two lines leave out today and the chain’s first day, which are not whole days.`); draw(box, charts(rows(d.days))); return true; }
    const l = rows(d[r.page === 'waiting' ? 'sends' : r.page]);
    setHTML(src, r.page === 'waiting' ? 'Sends that the explorer server’s node knows and no block holds yet, the highest fee first. Another node may know others.'
      : `${r.page === 'top' ? '<span>Locked coins are counted, the burn address is left out. An address is not a person: one person can have many, and one address can hold the coins of many.</span> ' : ''}From the explorer server, ${readTo(d)}.`);
    if (r.page !== 'top') { setHTML($('#ex-m-kinds'), seg([['explorer/sends', 'In a block'], ['explorer/waiting', 'Waiting']], 'explorer/' + r.page)); const next = cursor(d.next);
      if (r.page === 'sends') setHTML($('#ex-m-pg'), exPage(r.before && 'explorer/sends', '‹ Newest', 'The newest sends') + exPage(next && 'explorer/sends/' + next, 'Older ›', 'Older sends')); }
    setHTML(box, !l.length ? exNote('Nothing here.', r.page === 'waiting' ? 'No send waits for a block.' : 'No block holds one.', '') : r.page === 'top' ? top(l) : sends(l, true, r.page === 'sends'));
    return true;
  }
  const top = l => `<table class="ex-t ex-m ex-top"><thead><tr><th scope="col">Rank</th><th scope="col">Address</th><th scope="col" class="r">Holds</th><th scope="col" class="r fee">Locked part</th><th scope="col" class="r">Of circulating</th></tr></thead><tbody>${l.map((t, i) => { const a = exAddr(t.addr), own = EX_OWN.get(t.name), b = big(t.balance), k = big(t.locked);
    return `<tr class="click" data-act="ex-open" data-to="explorer/address/${esc(a)}"><th scope="row">${i + 1}</th><td class="ex-end">${end(a)}${own ? ` <span class="chip">${own[0]}</span>` : ''}</td><td class="r"><b>${b == null || k == null ? '?' : goose(b + k)}</b></td><td class="r fee">${goose(k)}</td><td class="r">${/^\d{1,3}\.\d{4}$/.test(t.share) ? t.share + '%' : '?'}</td></tr>`; }).join('')}</tbody></table>`;

  // eight charts, each with a line of words; one whose days say nothing yet says that instead
  function charts(days) {
    const full = whole(days), late = 'This shows after the chain’s first whole day.', G = { goose: true }, tenths = d => big(d.blocks) ? (864000n + big(d.blocks) / 2n) / big(d.blocks) : null;
    const chart = (kind, title, key, o, l = days, none = 'Nothing yet.') => !l.length || l.every(d => big(d[key]) === 0n) ? `<figure class="chart"><figcaption><b>${title}</b></figcaption><p>${none}</p></figure>` : GOOSE_CHART[kind](x, { title, key, days: l, ...o });
    const bars = (title, key, o, none) => chart('bars', title, key, o, days, none), line = (title, f, o) => chart('line', title, 'v', o, full.map(d => ({ day: d.day, v: f(d) })), late);
    return '<div class="ex-charts">' + [
      [bars('Sends a day', 'sends', {}, 'No send is in a block yet.'), ''],
      [bars('GOOSE moved a day', 'sent', G, 'No send is in a block yet.'), 'By sends, without their fees.'],
      [bars('Fees a day', 'fees', G, 'No fee was paid yet.') + bars('Burned a day', 'burned', G, 'Nothing was burned yet.'), '30% of every fee is burned, and all that is sent to the burn address.'],
      [bars('Active addresses a day', 'active', {}) + bars('New addresses a day', 'new', {}), 'Active: it sent or got a send that day. New: it was seen for the first time.'],
      [line('Hash rate, average of the day', perSec, { unit: 'H/s' }), 'Of all miners together, worked out from how hard the day’s blocks were to find.'],
      [line('Block time, average of the day', tenths, { dec: 1, unit: 's' }), `The rules aim for ${x.source().secs} s.`],
      [bars('GOOSE mined a day', 'mined', G), 'The whole reward of the day’s blocks: what went to the miners, the goose pool and the science vault.'],
      [bars('Science pay granted a day', 'science', G, 'No science was paid yet.'), 'From the goose pool and the science vault, for GPU science. It starts locked.'],
    ].map(([html, words]) => `<div>${html}${words ? `<p class="mut">${words}</p>` : ''}</div>`).join('') + '</div>';
  }

  /* ---- one block ---- */
  // paints where the reward and the fees of the node's block went; gives what each miner got, by address, or null
  function reward(b) {
    const card = $('#ex-b-rw'), d = S.got.block, head = '<h3 id="ex-b-rh">Where the reward went</h3>';
    const why = blocked();
    if (why) { card.hidden = false; setHTML(card, head + `<p class="mut">${esc(why)}</p>` + AGAIN); return null; }
    const other = d && d.id !== b.id ? 'The explorer server has another block at this height' : d || !S.why ? '' : S.why === MISSING ? 'The explorer server has not reached this block yet' : `The explorer server could not be read (${S.why})`;
    if (other) setHTML(card, head + `<p class="mut">${esc(other)}, so this is not shown.</p>` + AGAIN);
    card.hidden = !d && !other; if (card.hidden) setHTML(card, '');
    if (!d || other) return null;
    const n = Object.fromEntries(['reward', 'to_pool', 'to_vault', 'fees', 'fees_burned', 'fees_to_pool', 'granted_pool', 'granted_vault'].map(k => [k, big(d[k])])), l = rows(d.miners), all = l.reduce((s, m) => s == null || big(m.amount) == null ? null : s + big(m.amount), 0n);
    const ok = all != null && !Object.values(n).includes(null), dev = ok && n.reward - all - n.to_pool - n.to_vault, fee = ok && n.fees - n.fees_burned - n.fees_to_pool;
    const line = (k, v, more) => exKv(k, `<b>${goose(v)}</b> GOOSE${more ? ` <span class="ex-faint">${more}</span>` : ''}`);
    // the dev wallet's part is what is left, and only where the network has one: anything else does not add up
    if (!ok || dev < 0n || fee < 0n || (!x.devShare() && (dev || fee))) return setHTML(card, head + exNote('The explorer server’s numbers for this block don’t add up.', 'So they are not shown.', '')), null;
    setHTML(card, head + `<p class="mut">From the explorer server. A block’s reward is new coins; its fees were paid by its sends.</p><div class="ex-kvs"><div>${line('The whole reward', n.reward)}${line('To the miners', all, some(l.length, 'miner') + ' paid')}${line('To the goose pool', n.to_pool, 'for GPU science')}${line('To the science vault', n.to_vault, 'for GPU science, later')}${dev ? line('To the dev wallet', dev) : ''}</div>
      <div>${line('Fees of its sends', n.fees)}${line('Fees burned', n.fees_burned)}${line('Fees to the goose pool', n.fees_to_pool, 'for GPU science')}${fee ? line('Fees to the dev wallet', fee) : ''}${n.granted_pool || n.granted_vault ? line('Science paid out by the goose pool', n.granted_pool, 'starts locked') + line('Science paid out by the vault', n.granted_vault, 'starts locked') : ''}</div></div>`);
    const got = new Map(l.map(m => [m.addr, m.amount]));
    return a => got.has(a) ? goose(got.get(a)) : '–';
  }

  /* ---- one address ---- */
  // why the server's word on this address cannot stand beside what the node says it holds (a): '' when it can, null while it is not known
  function doubt(a) {
    const d = S.got.address, n = d && Object.fromEntries(['balance', 'received', 'sent', 'fees', 'mined', 'unlocked'].map(k => [k, big(d[k])]));
    const why = blocked();
    if (why) return why;
    if (S.why && !d) return `The explorer server could not be read (${S.why}).`;
    if (!d || !a) return null;
    return dataApart(d) || (Object.values(n).includes(null) || (d.name == null && n.received + n.mined + n.unlocked - n.sent - n.fees !== n.balance) || (int(d.height) === a.height && n.balance !== toBase(a.balance))
      ? 'The explorer server’s totals don’t fit what the node says.' : '');
  }
  const serves = a => doubt(a) === '';
  // chain: one of the chain's own accounts, whose income is no sends: the history says what it is
  function totals(d, chain) {
    const v = (amount, more) => `<b>${goose(amount)}</b> GOOSE${more ? ` <span class="ex-faint">${more}</span>` : ''}`, at = e => e && typeof e === 'object' ? `${day(e.time)} UTC, ${block(e.height, 'block ' + num(e.height))}` : '–';
    const f = d.first_from && typeof d.first_from === 'object' ? d.first_from : {}, id = exId(String(f.id)), science = big(d.science_pool) == null || big(d.science_vault) == null ? null : big(d.science_pool) + big(d.science_vault);
    return `<div class="ex-kvs">${[...chain ? [] : [exKv('Received', v(d.received, 'in ' + some(d.sends_in, 'send'))), exKv('Sent', v(d.sent, 'in ' + some(d.sends_out, 'send'))), exKv('Mined', v(d.mined, 'in ' + some(d.blocks_mined, 'block'))), exKv('Fees paid', v(d.fees)),
      exKv('Earned from science', v(science, `${goose(d.unlocked)} unlocked so far`)), exKv('First coins came from', f.kind === 'send' ? (id ? `<a href="#explorer/tx/${id}">a send</a> from ` : '') + end(f.addr) : f.kind === 'mined' ? 'mining' : f.kind === 'science' ? 'science' : '–')],
      exKv('First seen', at(d.first)), exKv('Last active', at(d.last))].join('')}</div>`;
  }
  // a line of the history: [its label and colour, its sign, its words]. A grant has no sign: it starts locked and moves no balance until it unlocks
  const LINE = { mined: ['mined', '', '+'], pool: ['science', '', '', 'from the goose pool, starts locked'], vault: ['science', '', '', 'from the science vault, starts locked'], unlocked: ['unlocked', ' m', '+', 'science pay unlocked that day'],
    in: ['in', ' m', '+'], out: ['out', '', '−'], reward: ['rewards', '', '+', 'its part of the rewards of that day'], fees: ['fees', '', '+', 'its part of the fees of that day'], paid: ['paid out', '', '−', 'paid to people that day'] };
  function line(t, twins) {
    const k = Object.hasOwn(LINE, t.kind) ? LINE[t.kind] : ['?', '', '', ''], h = int(t.height), moves = t.kind === 'in' || t.kind === 'out', id = moves ? exId(String(t.id)) : '', other = moves && exAddr(t.kind === 'in' ? t.from : t.to);
    const to = id ? 'explorer/tx/' + id : !moves && h && !t.day ? 'explorer/block/' + h : '', sum = `<b><bdi dir="ltr">${k[2]}${goose(t.amount)}</bdi></b>`;
    return `<tr${to ? ` class="click" data-act="ex-open" data-to="${to}"` : ''}><td><span class="chip${k[1]}">${k[0]}</span></td>
      <td class="ex-age">${t.waits ? '<span class="chip y">waiting</span>' : t.day ? day(t.day) : `<a href="#explorer/block/${h}" data-ago="${int(t.time)}" title="${esc(clock(t.time))}">${esc(ago(t.time))}</a>`}</td>
      <td class="ex-end">${moves ? `<span>${t.kind === 'in' ? 'from' : 'to'}</span> ${end(other)}${twins.has(other) ? ' <span class="chip c">look-alike</span>' : ''}` : t.kind !== 'mined' ? k[3] : t.day ? some(t.blocks, 'block') : block(h, 'block ' + num(h))}</td>
      <td class="r">${id ? `<a href="#${to}">${sum}</a>` : sum}</td><td class="fee">${t.kind === 'out' ? goose(t.fee) : ''}</td></tr>`;
  }
  const seg = (l, on) => `<nav class="ex-seg" aria-label="Kind of lines">${l.map(([to, name]) => `<a href="#${to}"${to === on ? ' class="on" aria-current="page"' : ''}>${name}</a>`).join('')}</nav>`;
  // a chart that is being read (the keyboard is on it, or its table is open) is left as it is
  const draw = (el, html) => { if (el.contains(document.activeElement) || $('details[open]', el) || el.dataset.h === html) return; setHTML(el, html); GOOSE_CHART.wire(el); };
  // the addresses that begin (after goose1) and end like another one here and are not the same: someone may have made one to be mistaken for the other
  function alike(all) {
    const by = new Map(); for (const a of new Set(all)) { const k = a && a.slice(6, 16) + a.slice(-6); by.set(k, [...by.get(k) || [], a]); }
    return new Set([...by.values()].filter(l => l.length > 1).flat());
  }
  // the lines on show as a CSV file, made here: amount_goose less fee_goose is what moved the balance, and a grant, which only
  // starts locked, has a column of its own. A cell that a spreadsheet would take for a formula starts with a ' instead
  function save() {
    const l = rows(S.got.history && S.got.history.lines), amount = v => big(v) == null ? '' : fromBase(big(v)), cell = v => /^-?\d+(\.\d+)?$/.test(v) ? v : `"${/^[=+\-@\t\r]/.test(v) ? "'" : ''}${v.replace(/"/g, '""')}"`;
    const when = t => { const s = int(t.day || t.time); return s > 0 && s < 1e11 ? new Date(s * 1000).toISOString().slice(0, t.day ? 10 : 19).replace('T', ' ') : ''; };
    const lines = l.map(t => [t, amount(t.amount), (LINE[t.kind] || '')[2]]).map(([t, sum, sign]) => [when(t), String(t.kind), sign ? (sign === '−' ? '-' : '') + sum : '', t.kind === 'out' ? amount(t.fee) : '', sign ? '' : sum, t.from, t.to, t.day ? '' : t.height, t.id].map(v => cell(String(v ?? ''))).join(','));
    const url = URL.createObjectURL(new Blob([['time_utc,kind,amount_goose,fee_goose,locked_goose,from,to,block,send_id', ...lines, ''].join('\r\n')], { type: 'text/csv' }));
    const a = Object.assign(document.createElement('a'), { href: url, download: `goosecoin-${S.r.q.slice(6, 14)}-${S.r.kind}.csv` });
    document.body.append(a); a.click(); a.remove(); setTimeout(() => URL.revokeObjectURL(url), 30000);
  }
  // paints what the server adds to an address; a: what the node says it holds (null: nothing to add to). True when the list is painted too
  function address(a, chain) {
    const r = S.r, d = S.got, ok = !!a && serves(a), base = 'explorer/address/' + r.q, bal = $('#ex-m-bal'), days = ok ? rows(d.days && d.days.days) : [], mine = ok && r.top == null;
    setHTML($('#ex-m-tot'), ok ? totals(d.address, chain) : ''); bal.hidden = !days.length;
    if (bal.hidden) setHTML(bal, '');
    // both read up to one block: the last day ends with what the address holds, or one of the two is wrong
    if (days.length && d.days.height === d.address.height && days.at(-1).balance !== d.address.balance) setHTML(bal, exNote('The explorer server’s daily balances don’t fit its totals.', 'So they are not shown.', ''));
    else if (days.length) draw(bal, GOOSE_CHART.line(x, { title: 'Balance at the end of each day (UTC)', days, key: 'balance', goose: true }));
    setHTML($('#ex-m-kinds'), mine ? seg([...KINDS].filter(k => !chain || k[0] === 'all' || k[0] === 'in').map(([k, name]) => [base + (k === 'all' ? '' : '/' + k), name]), base + (r.kind === 'all' ? '' : '/' + r.kind)) : '');
    if (!mine) return false;
    const lines = rows(d.history && d.history.lines), next = d.history && cursor(d.history.next), is = k => r.kind === 'all' || r.kind === k;
    const seen = new Set(lines.map(t => t.id)), waits = r.before || !d.history ? [] : due().filter(t => !seen.has(t.id)).map(t => ({ ...t, kind: t.from === r.q ? 'out' : 'in', waits: true })).filter(t => is(t.kind));
    const tiny = lines.filter(t => t.kind === 'in' && big(t.amount) != null && big(t.amount) < TINY), show = lines.filter(t => !tiny.includes(t));
    const twins = alike([r.q, ...lines.concat(waits).flatMap(t => [t.from, t.to]).filter(a => typeof a === 'string').map(exAddr)]), row = t => line(t, twins);
    put('ex-a-sh', 'History');
    setHTML($('#ex-a-pg'), exPage(r.before && base + (r.kind === 'all' ? '' : '/' + r.kind), '‹ Newest', 'The newest lines') + exPage(next && `${base}/${r.kind}/${next}`, 'Older ›', 'Older lines')
      + (x.saves && lines.length ? '<button class="btn sm" data-act="ex-csv" aria-label="Save these lines as a CSV file">Save as CSV</button>' : ''));
    setHTML($('#ex-a-how'), `The totals and these lines come from the explorer server, ${readTo(d.address)}. What the address holds is the node’s word.`);
    setHTML($('#ex-a-sends'), (!d.history ? '<p class="ex-wait">Reading its history…</p>'
      : !lines.length && !waits.length ? exNote('Nothing here.', 'No block holds a line of this kind for this address.', '')
      : (twins.size ? exNote('Some addresses here look alike.', 'They begin and end the same, but they are not the same. One may be made to be mistaken for the other: compare every letter before you send.', '') : '') + `<table class="ex-t ex-h"><thead><tr><th scope="col">What</th><th scope="col">When</th><th scope="col">Details</th><th scope="col" class="r">Amount</th><th scope="col">Fee</th></tr></thead><tbody>${waits.concat(show).map(row).join('')}${exFold(tiny, 5, row)}</tbody></table>`));
    return true;
  }
  // the words over the list of sends a node alone gives, when there is a server that should have given more
  const instead = a => { const why = doubt(a); return why ? `<b>${esc(why)}</b> <span>So only what the node itself can list is here.</span> ${AGAIN} ` : ''; };
  // the sends of this address that wait for a block, and whether there is a new block they may be in
  const due = () => on() ? rows(S.got.waiting && S.got.waiting.sends).filter(t => [t.from, t.to].includes(S.r.q)) : [];
  const waits = unused => !S.busy && x.tip() !== S.tried && (unused || retry() || apart(S.got.address) || due().length > 0);

  return { route, hash, owns, view, paint, load, follow, enter, home, chain, row, reward,
    on, serves, address, save, instead, due, waits,
    kind: k => KINDS.has(k) ? k : 'all', cursor };
};
