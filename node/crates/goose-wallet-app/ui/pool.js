/* pool.js: the Pool tab. The whole goose pool on one page: mining on the left, science on the right, under one
   scene of the goose in his floaty. Everything comes through the wallet (UI-CONTRACT.md): pool.stats and pool.team
   are the pool's own read-only numbers, science.status is this PC's GPU. The tab only shows: science is switched
   on and off on the Science tab, by the person's own click. What the pool does not serve is a dash.
   app.js hands in its helpers (x) when it draws the tab: nothing here talks to window.goose by itself. */
'use strict';
const GOOSE_POOL = (() => {
  const P = { x: null, stats: null, team: null, gpus: null, err: false, at: 0, teamAt: 0, gpuAt: 0, gpuErr: false, found: null, sci: null, scene: null };
  // each block's reward, as the chain's rules split it (spec/03, 4.1): 1% dev when the network has the dev share
  // (the pool says so in dev_share; goosecoin-main has none), then 20% miners, 30% goose pool, 50% science vault
  const SPLIT_DEV = [['Miners', 0.198, 'var(--clay)'], ['Goose pool', 0.297, 'var(--mint)'], ['Science vault', 0.495, 'var(--yolk)'], ['Dev', 0.01, 'var(--ink-l)']];
  const SPLIT_NO_DEV = [['Miners', 0.2, 'var(--clay)'], ['Goose pool', 0.3, 'var(--mint)'], ['Science vault', 0.5, 'var(--yolk)']];
  // the pool's dev_share says; with no answer (no pool yet, solo, an older pool) the wallet's own network decides:
  // goosecoin-main and its rehearsal net have no dev share
  const splitFor = s => {
    const net = (P.x && P.x.S && P.x.S.info && P.x.S.info.net) || '';
    const dev = s && typeof s.dev_share === 'boolean' ? s.dev_share : !/^goosecoin-main/.test(net);
    return dev ? SPLIT_DEV : SPLIT_NO_DEV;
  };
  const MON = ['Jan', 'Feb', 'Mar', 'Apr', 'May', 'Jun', 'Jul', 'Aug', 'Sep', 'Oct', 'Nov', 'Dec'];
  const dayText = s => { const d = new Date(s * 1000); return d.getUTCDate() + ' ' + MON[d.getUTCMonth()]; };
  const big = n => n >= 1e6 ? (n / 1e6).toFixed(2) + ' M' : n >= 1e4 ? Math.round(n / 1e3) + ' k' : P.x.num(n);
  const pct = f => Math.round(Math.min(1, Math.max(0, Number(f) || 0)) * 100) + '%';
  const hue = a => ['var(--clay)', 'var(--mint-d)', 'var(--yolk-d)', 'var(--ink-l)', 'var(--mint)', 'var(--clay-d)'][[...String(a)].reduce((s, c) => (s * 31 + c.charCodeAt(0)) % 997, 7) % 6];
  const st = (k, v, d, c = '') => `<div class="sc ${c}"><div class="k">${k}</div><div class="sv">${v}</div><div class="sd">${d}</div></div>`;
  const me = () => P.stats && P.stats.list.find(m => m.you);

  function view(x) {
    P.x = x;
    return x.head('Pool', 'The whole goose pool: mining and science, side by side.', '<a class="pill plink" href="#mine">This PC: Mine</a>') + `<div class="page poolview">
      <div class="psc"><canvas id="poolCanvas" role="img" aria-label="The goose floats in a striped ring in a swimming pool. Coins rain into the water when the goose pool finds a block, and a radar dish pings when your science task is done."></canvas>
        <div class="pst l" id="pMine"></div><div class="pst r" id="pSci"></div><div class="ptoast" id="pToast" role="status"></div></div>
      <div class="two"><div class="pcol"><h2 class="wfh">Mining <small>RandomX</small></h2>
        <div class="card strip h1" id="pStrip"></div>
        <div class="card c h2"><div class="k"><span>POOL SPEED, 24 H</span><span class="tap" id="pSpeedD"></span></div><div class="fig wide" id="pSpeed"></div></div>
        <div class="card c h3"><div class="k">EVERY BLOCK IS SPLIT LIKE THIS</div><div id="pSplit"></div></div>
        <div class="card c h4"><div class="k">RECENT POOL BLOCKS</div><div class="bls" id="pBlocks"></div><p class="sd bnote" id="pBlocksN"></p></div>
        <div class="card c h5"><div class="k"><span id="pMinersK">MINERS</span><span class="tap">tap a row</span></div><div class="lst" id="pMiners"></div></div>
      </div><div class="pcol"><h2 class="wfh sci">Science <small>Kessler@Home · team 79</small></h2>
        <div class="card c" id="pGpu"></div>
        <div class="card c team"><div id="pTeam"></div><div class="strip" id="pSciStrip"></div></div>
        <div class="card c h5 fill"><div class="k cap"><span id="pWorkersK">Active workers, last 3 days</span></div><div class="lr gw hd" id="pWorkersH" aria-hidden="true"></div><div class="lst" id="pWorkers"></div></div>
      </div></div></div>`;
  }

  /* ---------- the numbers ---------- */
  function paint() {
    const x = P.x, s = P.stats, t = P.team, G = P.gpus && P.gpus.ready && Array.isArray(P.gpus.workers) ? P.gpus : null, sci = x.S.sci, $ = x.$, set = (id, html) => { const e = $(id); if (e && e.dataset.h !== html) { e.dataset.h = html; e.innerHTML = html; } };
    if (!$('#pStrip')) return;
    const split = splitFor(s);
    set('#pSplit', `<div class="psplit">${split.map(r => `<div style="flex:${r[1]};background:${r[2]}">${r[1] > 0.15 ? Math.round(r[1] * 100) + '%' : ''}</div>`).join('')}</div><div class="legend">${split.map(r => `<i style="background:${r[2]}"></i><span>${r[0]}</span><b>${(r[1] * 100).toFixed(1)}%</b>`).join('')}</div>`);
    const hp = s ? x.hashParts(s.hashrate) : ['–', ''], m = me(), cut = s ? x.cut(s) : null, mine = x.S.mining || {}, myHp = x.hashParts(mine.on ? mine.hashrate : 0);
    set('#pMine', `<span class="k">MINING · RANDOMX</span><span class="pbig">${hp[0]}<small>${hp[1]}</small></span>` + (s ? `<span class="pt">${x.num(s.miners)} miner${s.miners === 1 ? '' : 's'} · ${x.num(s.blocks.day)} block${s.blocks.day === 1 ? '' : 's'} today</span><span class="ps">${P.err ? 'The goose pool is not answering: these are its last numbers.' : x.num(s.window_shares) + ' shares in the pay window'}</span>`
      : `<span class="pt">${P.err ? 'The goose pool is not answering. Trying again.' : 'Asking the goose pool…'}</span>`));
    const run = !!sci && sci.running, prog = run && sci.progress != null ? sci.progress : null;
    set('#pSci', `<span class="k">SCIENCE · KESSLER TEAM 79</span>` + (t && t.ready ? `<span class="pbig">#${x.num(t.rank)}<small>of ${x.num(t.teams)} teams</small></span><span class="pt">${big(t.recent_credit)} credit a day, lately</span>` : `<span class="pbig ghost">#–</span><span class="pt">The pool has not read the team's place yet</span>`)
      + (prog != null ? `<span class="pm g"><i style="width:${pct(prog)}"></i></span>` : '') + `<span class="ps">${run ? 'your GPU: task ' + (prog != null ? pct(prog) + ' done' : 'running') : 'your GPU: no science task now'}</span>`);
    set('#pStrip', !s ? st('RANDOMX POOL', '–', P.err ? 'not answering' : 'asking…') : st('MINERS ONLINE', x.num(s.miners), `${x.num(s.sessions)} connection${s.sessions === 1 ? '' : 's'}`) + st('BLOCKS TODAY', x.num(s.blocks.day), `${x.num(s.blocks_found)} all time`) + st('LUCK, 24 H', luck(s), 'found against expected')
      + st('PAY WINDOW', x.num(s.window_shares), 'newest shares') + st('YOU', `${myHp[0]}<small>${myHp[1]}</small>`, m && s.shares.day ? (m.shares.day / s.shares.day * 100).toFixed(1) + '% of today\'s shares' : 'no shares today', 'me')
      + st('NEXT CUT', cut != null ? cut : '–', 'GOOSE, your part of a block', 'me') + st('YOUR UPTIME', m ? pct(m.uptime.day) : '–', m ? pct(m.uptime.week) + ' over 7 days' : 'today', 'me') + paid(s));
    const rows = s ? s.list.filter(r => r.shares.day > 0).sort((a, b) => b.shares.day - a.shares.day).slice(0, 40) : [];
    set('#pMinersK', s ? `MINERS · ${x.num(s.miners)} ONLINE · ${x.num(s.miners_all_time)} EVER` : 'MINERS');
    set('#pMiners', rows.length ? rows.map(r => `<button class="lr${r.you ? ' me' : ''}" data-act="pool-miner" data-a="${x.esc(r.address)}"><i class="av" style="background:${hue(r.address)}"></i><span class="ad">${r.you ? 'You' : `<i>${x.esc(r.address.slice(0, 9))}</i><u>…${x.esc(r.address.slice(-4))}</u>`}</span><span>${x.num(r.shares.day)} sh</span><span class="sp">${speed(r)}</span><span class="ut">${pct(r.uptime.day)}</span><span class="blk">${x.num(r.blocks.day)} blk</span></button>`).join('')
      : `<p class="pnote">${s ? 'No shares yet today.' : P.err ? 'The goose pool is not answering.' : 'Asking the goose pool…'}</p>`);
    const gpuWord = !sci ? '–' : sci.gpu === 'on' ? 'On' : sci.gpu === 'paused' ? 'Paused' : 'Off';
    const W = x.gpuTeam(G), n = W.active.length, th = sci && sci.tasks_hour, td = sci && sci.tasks_day;
    set('#pSciStrip', (t && t.ready ? st('LATELY', big(t.recent_credit), `credit a day · #${x.num(t.rank_recent)} by pace`) : st('LATELY', '–', 'credit a day')) + gpuHour(G, W) + vault(s));
    set('#pTeam', teamCard(t));
    set('#pWorkersK', x.gpuHead(W));
    set('#pWorkersH', n ? '<span class="ad">worker</span><span>credit/h</span><span>total</span><span>seen</span>' : '');
    set('#pWorkers', n ? W.active.map(w => gpuRow(w, W)).join('') : `<p class="pnote">${W.all.length ? 'No active workers are listed for the last 3 days.' : G ? 'No GPUs are listed for the team yet.' : P.gpuErr ? 'The goose pool is not answering.' : P.gpus && P.gpus.missing ? 'This goose pool does not list them.' : 'The goose pool has not read the team\'s GPUs yet.'}</p>`);
    set('#pGpu', `<div class="k cap">This PC</div><div class="gn"><div><b>${run ? 'A Kessler task is running' : gpuWord === 'On' ? 'Waiting for a Kessler task' : 'GPU science is ' + gpuWord.toLowerCase() + ' on this PC'}</b><span class="sd">${sci && sci.temp_c != null ? x.num(sci.temp_c) + ' °C · ' : ''}${x.esc(sci && sci.note && sci.note !== sci.link_note ? sci.note : 'Science runs only while you keep it on.')}</span></div>${prog != null ? `<div class="pm g"><i style="width:${pct(prog)}"></i></div>` : ''}</div>
      <div class="strip">${st('YOUR GPU', prog != null ? pct(prog) : '–', run ? 'task done' : 'no task now', 'sci') + st('GPU effort', sci && sci.gpu_pct_live !== false ? x.num(sci.gpu_pct) + '%' : '–', '', 'sci cap')
      + st('RECENT FINISHED TASKS', th == null ? '–' : x.num(th), th == null || td == null ? '' : `in the last hour · ${x.num(td)} in the last 24 h, from the tasks BOINC still lists`, 'sci wide')}</div>
      ${mineLine(sci, W)}${x.scienceDisabledReason() ? '' : '<div class="sd"><a class="link" href="#science">Science tab</a>: the switch, the pause and the GPU dial live there.</div>'}`);
    const bl = s && Array.isArray(s.recent_blocks) ? s.recent_blocks.slice(0, 10) : [];
    set('#pBlocks', bl.length ? bl.map(blockRow).join('') : `<p class="pnote">${s ? 'No pool blocks recorded yet.' : P.err ? 'The goose pool is not answering.' : 'Asking the goose pool…'}</p>`);
    set('#pBlocksN', bl.length ? '% = effort, under 100 is lucky' : '');
    const sp = speedRows(s);
    set('#pSpeedD', sp.length > 1 && sp[0].r > 0 ? ((d, u) => `<span class="${u ? 'up' : 'dn'}">${u ? '▲' : '▼'} ${Math.abs(d) > 999 ? '>999' : Math.abs(d).toFixed(Math.abs(d) < 10 ? 1 : 0)}%</span>`)((sp[sp.length - 1].r / sp[0].r - 1) * 100, sp[sp.length - 1].r >= sp[0].r) : '–');
    drawSpeed(sp); drawRank(t);
  }
  // the team's GPUs (pool.science, 100 at most): the numbers are measured by the pool, a dash is "not known"
  // W is x.gpuTeam's answer: all (every worker the pool lists) and active (those seen in the last 3 days)
  const gpuHour = (G, W) => st('CREDIT / HOUR', G ? big(Math.round(W.active.reduce((n, w) => n + (Number(w.credit_hour) || 0), 0))) : '–', W.part && W.all.length ? `active, of the fastest ${P.x.num(W.all.length)}, recent average` : 'active workers, recent average', 'sci');
  const dayAgo = d => d == null ? '–' : d === 0 ? 'today' : d === 1 ? 'yesterday' : d + ' d ago';
  // The pool sends no ids, so this PC's own worker cannot be told apart. What is known is this wallet's Kessler name (its
  // link code taken out, as the pool does): when a worker with that name was last seen. Only once the list below no longer
  // shows one, so nobody is shown twice
  function mineLine(sci, W) {
    const x = P.x, name = String(sci && sci.account_name || '').replace(/\[goose(?![a-z0-9])[^\]]*(\]|$)/gi, ' ').replace(/\s+/g, ' ').trim().slice(0, 40);
    const mine = name ? W.all.filter(w => w.name === name).sort((a, b) => (b.last_seen || 0) - (a.last_seen || 0))[0] : null; if (!mine || W.active.includes(mine)) return '';
    const d = W.days(mine);
    return `<div class="sd"><span>Last seen on the team under your Kessler name:</span> <b class="gwn" dir="auto">${x.esc(name)}</b>${d > 1 ? ` · <bdi>${dayText(mine.last_seen)}</bdi>` : ''} · <bdi>${dayAgo(d)}</bdi></div>`;
  }
  // from every worker the pool lists, the hidden ones too: it is the pool's first day of records
  const firstDay = W => Math.min(...W.all.map(w => typeof w.first_seen === 'number' && w.first_seen > 0 ? w.first_seen : Infinity));
  function gpuRow(w, W) {
    const x = P.x, h = w.credit_hour, d = W.days(w);
    // the person's public Kessler@Home name (text, never an identity), then the GPU and how long the pool has seen it on the team
    // the pool's first day of records is the earliest first_seen: a worker first seen then was there before ("3+ days");
    // one last seen before the pool first saw it was never watched, so it says nothing about its time on the team
    const ok = typeof w.first_seen === 'number' && w.first_seen > 0 && !(typeof w.last_seen === 'number' && w.last_seen > 0 && w.last_seen < w.first_seen);
    const t = ok ? Math.max(0, W.day - Math.floor(w.first_seen / 86400)) : null, more = ok && w.first_seen <= firstDay(W) ? '+' : '';
    const sub = [w.name && w.gpu ? x.esc(w.gpu) : '', t == null || (more && t < 1) ? '' : t < 1 ? 'new on the team' : `${x.num(t)}${more} day${t === 1 && !more ? '' : 's'} on the team`].filter(Boolean).join(' · ');
    return `<div class="lr gw"><span class="ad"><i>${w.name ? `<b class="gwn">${x.esc(w.name)}</b>` : w.gpu ? x.esc(w.gpu) : '–'}</i>${sub ? `<small class="gws">${sub}</small>` : ''}</span><span>${typeof h !== 'number' ? '–' : h >= 100 ? x.num(h) : (Math.round(h * 10) / 10).toFixed(1)}</span><span>${big(Number(w.credit) || 0)}</span><span>${dayAgo(d)}</span></div>`;
  }
  // LUCK: blocks found against blocks expected in the last 24 hours; a dash until enough were expected to mean something
  function luck(s) { const l = s.luck_24h; return l && typeof l.expected === 'number' && l.expected >= 0.5 ? Math.round(l.blocks / l.expected * 100) + '%' : '–'; }
  // PAID TODAY: what the pool's blocks of this UTC day paid to miners; "0" when it answers and none were found
  function paid(s) { const p = s.paid_today, x = P.x; return st('PAID TODAY', p ? (p.miners > 0 ? x.goose(p.miners) : '0') : '–', 'GOOSE to miners' + (p && p.blocks > 0 ? ` · ${x.num(p.blocks)} block${p.blocks === 1 ? '' : 's'}` : '')); }
  // VAULT PAID: what the pool's last payout day set aside for the science vault; a dash when the pool does not say
  function vault(s) { const v = s && s.vault; return st('VAULT PAID', v ? (v.set_aside > 0 ? P.x.goose(v.set_aside) : '0') : '–', v && v.set_aside === 0 ? 'nothing set aside at the last payout day' : 'GOOSE set aside at the last payout day', 'sci'); }
  // one pool block: its height, who found it, its effort (1 is the work expected: under 100% is lucky) and when
  function blockRow(b) {
    const x = P.x, e = typeof b.effort === 'number' ? Math.round(b.effort * 100) : null, a = String(b.address || '');
    return `<div class="lr bl${b.you ? ' me' : ''}"><b class="hg">#${x.num(b.height)}</b><i class="av" style="background:${hue(a)}"></i><span class="ad">${b.you ? 'You' : `<i>${x.esc(a.slice(0, 9))}</i><u>…${x.esc(a.slice(-4))}</u>`}</span>`
      + `<span class="ef ${e == null ? '' : e < 100 ? 'lk' : e < 200 ? 'mid' : 'hot'}">${e == null ? '–' : e + '%'}</span><span class="when">${b.time ? x.ago(b.time) : '–'}</span></div>`;
  }
  // the pool's hourly rows as speeds (hashes a second), oldest first; an older pool sends none
  function speedRows(s) {
    return s && Array.isArray(s.hours) ? s.hours.filter(h => h && h.seconds > 0 && isFinite(h.work) && h.work >= 0).slice(-25).map(h => ({ t: h.t + h.seconds, r: h.work / h.seconds })) : [];
  }
  // the pool's speed hour by hour as an area (newest on the right, the dot is now)
  function drawSpeed(rows) {
    const a = P.x.$('#pSpeed'); if (!a) return;
    const W = a.clientWidth, H = a.clientHeight, key = rows.map(r => r.t + ':' + r.r.toFixed(1)).join() + '|' + W + '|' + H; if (a.dataset.k === key) return; a.dataset.k = key;
    a.classList.toggle('none', rows.length < 2);
    if (rows.length < 2) { a.innerHTML = '<p class="pnote">The chart fills as the pool works: one point an hour.</p>'; return; }
    if (W < 40) { a.innerHTML = ''; return; }
    const hi = Math.max(...rows.map(r => r.r)) || 1, unit = P.x.hashParts(hi)[1], div = unit === 'kH/s' ? 1e3 : unit === 'MH/s' ? 1e6 : 1, end = rows[rows.length - 1].t, top = 16, base = H - 20;
    const X = r => 6 + Math.min(1, Math.max(0, 1 - (end - r.t) / 86400)) * (W - 12), Y = r => base - r.r / hi * (base - top), pts = rows.map(r => X(r).toFixed(1) + ' ' + Y(r).toFixed(1)), l = rows[rows.length - 1];
    a.innerHTML = `<svg viewBox="0 0 ${W} ${H}" aria-hidden="true"><line x1="6" x2="${W - 6}" y1="${base}" y2="${base}" stroke="#E6DCC8" stroke-width="2"/><line x1="6" x2="${W - 6}" y1="${top}" y2="${top}" stroke="#E6DCC8" stroke-width="1" stroke-dasharray="3 4"/>`
      + `<path d="M${X(rows[0]).toFixed(1)} ${base} L${pts.join(' L')} L${X(l).toFixed(1)} ${base}Z" fill="#7FC8B2" fill-opacity=".45"/><path d="M${pts.join(' L')}" fill="none" stroke="#2F7F6C" stroke-width="2.5" stroke-linejoin="round"/>`
      + `<circle cx="${X(l).toFixed(1)}" cy="${Y(l).toFixed(1)}" r="5" fill="#E07A4F"/><text x="8" y="${top - 4}">${P.x.esc((hi / div).toFixed(hi / div < 10 ? 2 : 1))}</text><text x="8" y="${base - 4}">0</text>`
      + `<text x="6" y="${H - 4}">24 h ago</text><text x="${W - 6}" y="${H - 4}" text-anchor="end">now · ${P.x.esc(unit)}</text></svg>`;
  }
  function teamCard(t) {
    const x = P.x;
    if (!t || !t.ready) return `<div class="k">TEAM 79 · GOOSECOIN</div><p class="pnote">The goose pool has not read the team's place on Kessler@Home yet. It asks about once an hour; the wallet never asks the statistics site itself.</p>`;
    const h = t.history || [], f = t.first, last = h[h.length - 1], old = last && h.find(d => last.day - d.day <= 7), week = last && last.day - h[0].day >= 7;
    const move = n => n > 0 ? `<span class="up">▲ ${x.num(n)} place${n === 1 ? '' : 's'}</span>` : n < 0 ? `<span class="dn">▼ ${x.num(-n)} place${n === -1 ? '' : 's'}</span>` : 'same place';
    return `<div class="k">TEAM 79 · GOOSECOIN</div><div class="tm"><div><div class="tr">#${x.num(t.rank)}<small>of ${x.num(t.teams)} teams</small></div>
      <div class="sd">Ahead of <b>${x.num(Math.max(0, t.teams - t.rank))}</b> teams${t.created ? ', started ' + dayText(t.created) : ''}.</div>
      <div class="sd">${f && h.length > 1 ? `${move(f.rank - t.rank)} since ${dayText(f.day * 86400)}${week ? ` · ${move(old.rank - t.rank)} this week` : ''}` : 'The pool has just begun counting: places gained show from tomorrow.'}</div>
      <div class="sd"><b>${big(t.credit)}</b> total credit${t.rank === 1 ? ' · first place' : t.gap_ahead != null ? ` · the next team up is ${big(t.gap_ahead)} ahead` : ''}</div></div><div class="fig" id="pRank"></div></div>
      <div class="sd asof">Read by the goose pool ${x.ago(t.updated)}.</div>`;
  }
  // the team's place day by day (up is better), newest 14 samples
  function drawRank(t) {
    const a = P.x.$('#pRank'), hs = t && t.ready ? (t.history || []).slice(-14) : [], rk = hs.map(d => d.rank), days = hs.length ? hs[hs.length - 1].day - hs[0].day + 1 : 0; if (!a) return;
    const W = a.clientWidth, H = a.clientHeight, key = rk.join() + '|' + W + '|' + H; if (a.dataset.k === key) return; a.dataset.k = key;
    a.classList.toggle('none', rk.length < 2); if (rk.length < 2 || W < 40) { a.innerHTML = rk.length < 2 ? '<p class="pnote">A line of the team\'s place grows here, one point a day.</p>' : ''; return; }
    const lo = Math.min(...rk), hi = Math.max(...rk), X = i => 6 + i * (W - 12) / (rk.length - 1), Y = v => 8 + (hi === lo ? 0.5 : (v - lo) / (hi - lo)) * (H - 30);
    a.innerHTML = `<svg viewBox="0 0 ${W} ${H}" aria-hidden="true"><path d="${rk.map((v, i) => (i ? 'L' : 'M') + X(i).toFixed(1) + ' ' + Y(v).toFixed(1)).join('')}" fill="none" stroke="#2F7F6C" stroke-width="3" stroke-linejoin="round"/>${rk.map((v, i) => `<circle cx="${X(i).toFixed(1)}" cy="${Y(v).toFixed(1)}" r="${i === rk.length - 1 ? 5 : 2.5}" fill="${i === rk.length - 1 ? '#E07A4F' : '#2F7F6C'}"/>`).join('')}<text x="6" y="${H - 4}">place, ${days} days</text><text x="${W - 6}" y="${H - 4}" text-anchor="end">today #${rk[rk.length - 1]}</text></svg>`;
  }
  // a miner's speed now (the pool's estimate over the last 10 minutes); an older pool sends none
  function speed(r) { const h = r.hashrate; return typeof h === 'number' && isFinite(h) && h >= 0 ? P.x.hashParts(h).join(' ') : '–'; }
  function minerSheet(t) {
    const x = P.x, r = P.stats && P.stats.list.find(m => m.address === t.dataset.a); if (!r) return;
    const tri = (k, o, f = x.num) => `<span class="lab">${k}</span><div class="tri3"><div><span>today</span><b>${f(o.day)}</b></div><div><span>7 days</span><b>${f(o.week)}</b></div>${o.all != null ? `<div><span>all time</span><b>${f(o.all)}</b></div>` : ''}</div>`;
    x.openSheet(r.you ? 'You, in the goose pool' : 'A miner in the goose pool', `<div class="addr">${x.esc(r.address)}</div>${tri('Shares', r.shares)}${tri('Blocks found', r.blocks)}${tri('Time at work', r.uptime, pct)}<span class="lab">Speed now</span><div class="tri3"><div><span>over the last 10 minutes, an estimate</span><b>${speed(r)}</b></div></div><p class="hint">Last share ${r.last_share ? x.ago(r.last_share) : 'never'}. What each miner was paid is coming.</p>`);
  }

  /* ---------- asking: the pool's numbers every 15 s (and at each new block), the team's place every 5 minutes ---------- */
  async function pull(force) {
    const x = P.x, now = Date.now();
    if (force || now - P.at > 14000) { P.at = now;
      try { const s = await x.call('pool.stats'); s.list = Array.isArray(s.list) ? s.list : []; if (P.found != null && s.blocks_found > P.found && P.scene) P.scene.block(); P.found = s.blocks_found; P.stats = s; P.err = false; }
      catch (e) { P.err = true; } }
    if (now - P.teamAt > (P.team && P.team.ready ? 300000 : 20000)) { P.teamAt = now; try { P.team = await x.call('pool.team'); } catch (e) {} }
    if (now - P.gpuAt > (P.gpus && (P.gpus.ready || P.gpus.missing) ? 300000 : 20000)) { P.gpuAt = now; try { P.gpus = await x.call('pool.science'); P.gpuErr = false; } catch (e) { P.gpuErr = true; } }
    paint();
  }
  // a science task of this PC ended: it ran, and now none runs or a fresh one started
  function watchScience() {
    const sci = P.x.S.sci, now = sci && sci.running ? (sci.progress == null ? 0 : sci.progress) : null, was = P.sci; P.sci = now;
    if (was != null && was > 0.5 && (now == null || now < was - 0.3) && P.scene) P.scene.task();
  }
  function wire(x) {
    P.x = x; P.scene = scene(x.$('#poolCanvas'), x.$('#pToast'), x.RM); P.sci = null;
    paint(); pull(); x.pullScience();
    const ro = new ResizeObserver(() => { drawSpeed(speedRows(P.stats)); drawRank(P.team); P.scene.draw(); }); ro.observe(x.$('.poolview'));
    x.every(() => pull(), 5000); x.every(() => { x.pullScience(); }, 15000); x.every(() => { watchScience(); paint(); }, 3000);
    x.onLeave(() => { ro.disconnect(); P.scene.stop(); P.scene = null; });
  }

  /* ---------- the scene: he bobs in his floaty. A pool block: coins and notes rain and splash, he honks (his mouth
     opens to 0.28 at most: mascot.js shows teeth above 0.3, and here he has none). A finished science task: the dish
     pings, one piece of debris bursts, a satellite crosses. Under reduced motion it is one still picture. ---------- */
  function scene(cv, toast, still) {
    const g = cv.getContext('2d'), TAU = Math.PI * 2, t0 = performance.now();
    let raf = 0, last = t0, tick = 0, gap = [0, 0], coins = [], rip = [], sparks = [], sat = null, honkT = -9, zapT = -9, sayT = 0;
    const debris = Array.from({ length: 9 }, (_, i) => ({ x: 0.52 + i * 0.05 + Math.random() * 0.03, y: 0.08 + Math.random() * 0.28, r: 2 + Math.random() * 2.5, a: Math.random() * 6, v: 0.004 + Math.random() * 0.006, on: 1, back: 0 }));
    const COL = { ink: '#2B2A3A', white: '#FFFDF7', shade: '#E6DCC8', mint: '#7FC8B2', mintDk: '#2F7F6C', yolk: '#F4B728', clay: '#E07A4F', ground: 'rgba(0,0,0,0)' };
    const T = () => (performance.now() - t0) / 1000;
    const say = t => { toast.textContent = t; toast.classList.add('on'); clearTimeout(sayT); sayT = setTimeout(() => toast.classList.remove('on'), 2600); };
    const ell = (x, y, rx, ry, c, a0 = 0, a1 = TAU) => { g.fillStyle = c; g.beginPath(); g.ellipse(x, y, rx, ry, 0, a0, a1); g.fill(); };
    function block() { say('HONK! The goose pool found a block'); if (still) return; honkT = T(); const W = cv.clientWidth;
      for (let i = 0; i < 46; i++) coins.push({ x: W * 0.2 + Math.random() * W * 0.6, y: -20 - Math.random() * 220, vy: 120 + Math.random() * 120, vx: (Math.random() - 0.5) * 30, s: Math.random() * 6, r: 6 + Math.random() * 4, note: Math.random() < 0.18 }); }
    function task() { say('Your GPU finished a science task'); if (still) return; const now = T(), W = cv.clientWidth, H = cv.clientHeight, live = debris.filter(d => d.on), d = live[Math.floor(Math.random() * live.length)] || debris[0];
      zapT = now; d.on = 0; d.back = now + 6; sat = { x: -0.1 };
      for (let i = 0; i < 18; i++) { const a = Math.random() * TAU, v = 40 + Math.random() * 90; sparks.push({ x: d.x * W, y: d.y * H, vx: Math.cos(a) * v, vy: Math.sin(a) * v, l: 1, c: i % 3 ? '#7FC8B2' : '#F4B728' }); } }
    function draw() {
      const now = performance.now(), t = still ? 0 : (now - t0) / 1000, dt = Math.min(0.05, (now - last) / 1000); last = now;
      const dpr = devicePixelRatio || 1, W = cv.clientWidth, H = cv.clientHeight; if (!W || !H) return;
      if (cv.width !== Math.round(W * dpr) || cv.height !== Math.round(H * dpr)) { cv.width = Math.round(W * dpr); cv.height = Math.round(H * dpr); }
      g.setTransform(dpr, 0, 0, dpr, 0, 0); const ph = W < 520, wy = H * (ph ? 0.66 : 0.6), cx = W * 0.5;
      // where the two boxes end and begin, so the umbrella and the dish stand in the open between them
      if (!(tick++ % 60)) { const l = cv.parentNode.querySelector('.pst.l'), r = cv.parentNode.querySelector('.pst.r'); gap = [l ? l.offsetLeft + l.offsetWidth : 0, r ? r.offsetLeft : W]; }
      // sky and sun, the debris the science tracks, two paper hills
      g.fillStyle = '#F1E3CB'; g.fillRect(0, 0, W, H); ell(cx, H * 0.2, 46, 46, '#F7CF6A'); ell(cx, H * 0.2, 34, 34, '#F4B728');
      for (const d of debris) { if (!d.on && t > d.back) d.on = 1; if (!d.on) continue; d.a += d.v * dt * 60; g.save(); g.translate((d.x + 0.01 * Math.sin(d.a)) * W, (d.y + 0.006 * Math.cos(d.a)) * H); g.rotate(d.a); g.fillStyle = '#5E5A66'; g.fillRect(-d.r, -d.r * 0.6, d.r * 2, d.r * 1.2); g.fillStyle = '#7FC8B2'; g.fillRect(d.r, -d.r * 0.3, d.r * 1.3, d.r * 0.6); g.restore(); }
      for (const [c, up, amp, wl] of [['#E6D3B3', 58, 18, 120], ['#D9C6A8', 30, 10, 80]]) { g.fillStyle = c; g.beginPath(); g.moveTo(0, wy - up); for (let x = 0; x <= W + 30; x += 30) g.lineTo(x, wy - up - amp * Math.sin(x / wl + 1)); g.lineTo(W, wy); g.lineTo(0, wy); g.fill(); }
      // the deck, with an umbrella and the radar dish (wide windows only)
      const deck = wy - 14; g.fillStyle = '#FFFDF7'; g.fillRect(0, deck, W, 14); g.fillStyle = '#E6DCC8'; for (let x = 0; x < W; x += 28) g.fillRect(x, deck, 2, 14);
      if (!ph) { const ux = Math.max(W * 0.3, gap[0] + 58), dx = Math.min(W * 0.7, gap[1] - 34), zap = t - zapT, um = ux + 64 < cx - 36, dish = dx - 30 > cx + 76;
        if (um) { g.strokeStyle = '#2B2A3A'; g.lineWidth = 3; g.beginPath(); g.moveTo(ux, deck); g.lineTo(ux + 6, deck - 74); g.stroke(); }
        for (let k = 0; um && k < 6; k++) { g.fillStyle = k % 2 ? '#FFFDF7' : '#E07A4F'; g.beginPath(); g.moveTo(ux + 6, deck - 80); g.arc(ux + 6, deck - 74, 58, Math.PI + k * Math.PI / 6, Math.PI + (k + 1) * Math.PI / 6); g.closePath(); g.fill(); }
        if (dish) { g.fillStyle = '#44435A'; g.fillRect(dx - 4, deck - 40, 8, 40); g.save(); g.translate(dx, deck - 44); g.rotate(-0.6 + 0.15 * Math.sin(t * 0.7) + (zap < 0.6 ? 0.2 : 0)); ell(0, 0, 26, 12, '#FFFDF7', Math.PI, TAU); ell(0, 0, 26, 5, '#E6DCC8'); g.strokeStyle = '#2B2A3A'; g.lineWidth = 2; g.beginPath(); g.moveTo(0, 0); g.lineTo(0, -22); g.stroke(); ell(0, -24, 3.5, 3.5, '#E07A4F'); g.restore(); }
        if (dish && zap < 0.6) { g.strokeStyle = `rgba(47,127,108,${0.6 - zap})`; g.lineWidth = 3; for (let k = 1; k < 4; k++) { g.beginPath(); g.arc(dx, deck - 68, k * 18 + zap * 80, -2.6, -1.2); g.stroke(); } } }
      // the water, its wave lines and a lane rope
      g.fillStyle = '#8FD3C4'; g.fillRect(0, wy, W, H - wy); g.fillStyle = '#7CC6B6'; g.fillRect(0, wy + (H - wy) * 0.55, W, H);
      g.strokeStyle = 'rgba(255,253,247,.75)'; g.lineWidth = 2.5; for (let r = 0; r < 4; r++) { const y = wy + 12 + r * ((H - wy) / 4); g.beginPath(); for (let x = -20; x <= W + 20; x += 8) g.lineTo(x, y + 3 * Math.sin(x / 26 + t * (1.4 + r * 0.3) + r)); g.stroke(); }
      if (!ph) for (let k = 0; k * 14 < W + 14; k++) ell(k * 14 + (t * 8) % 14 - 14, wy + (H - wy) * 0.78 + 2 * Math.sin(k + t * 2), 5, 3, k % 2 ? '#E07A4F' : '#FFFDF7');
      rip = rip.filter(r => { r.a += dt; g.strokeStyle = `rgba(255,253,247,${Math.max(0, 0.9 - r.a)})`; g.lineWidth = 2; g.beginPath(); g.ellipse(r.x, r.y, 8 + r.a * 40, 3 + r.a * 12, 0, 0, TAU); g.stroke(); return r.a < 0.9; });
      // the goose in his floaty: the back of the ring, him (cut off at the water), then the striped front
      const bob = Math.sin(t * 1.8) * 4, gx = cx + (ph ? 0 : Math.sin(t * 0.25) * W * 0.05), S = ph ? 0.78 : 1, gy = wy + 40 * S + bob, hk = Math.max(0, 1 - (t - honkT) / 1.3), ry = wy + 6 + bob;
      ell(gx, ry, 62 * S, 20 * S, '#B9532B', Math.PI, TAU);
      g.save(); g.beginPath(); g.rect(0, 0, W, ry + 4); g.clip();
      GOOSE_MASCOT.drawMascot(g, gx, gy, { run: 0, T: t, stride: 0, face: 1, dir: 1, rear: 0, honk: hk, open: hk > 0 ? Math.min(0.28, hk * 0.6) : 0.15 * Math.max(0, Math.sin(t * 3)) ** 8, squat: 0, size: S, loot: -1 }, COL);
      g.restore();
      for (let k = 0; k < 8; k++) { g.fillStyle = k % 2 ? '#FFFDF7' : '#E07A4F'; g.beginPath(); g.ellipse(gx, ry, 64 * S, 22 * S, 0, k * Math.PI / 8, (k + 1) * Math.PI / 8); g.ellipse(gx, ry, 40 * S, 10 * S, 0, (k + 1) * Math.PI / 8, k * Math.PI / 8, true); g.closePath(); g.fill(); }
      g.strokeStyle = 'rgba(255,253,247,.8)'; g.lineWidth = 2; g.beginPath(); g.ellipse(gx, ry + 20 * S, 70 * S, 6, 0, 0.2, Math.PI - 0.2); g.stroke();
      if (sat) { sat.x += dt * 0.22; g.save(); g.translate(sat.x * W, H * 0.12 + Math.sin(sat.x * 6) * 10); g.rotate(0.2); g.fillStyle = '#2F7F6C'; g.fillRect(-22, -4, 14, 8); g.fillRect(8, -4, 14, 8); g.fillStyle = '#FFFDF7'; g.fillRect(-7, -6, 14, 12); g.fillStyle = '#E07A4F'; g.fillRect(-2, -9, 4, 3); g.restore(); if (sat.x > 1.15) sat = null; }
      sparks = sparks.filter(s => { s.l -= dt * 1.4; s.x += s.vx * dt; s.y += s.vy * dt; g.globalAlpha = Math.max(0, s.l); g.fillStyle = s.c; g.fillRect(s.x - 2, s.y - 2, 4, 4); g.globalAlpha = 1; return s.l > 0; });
      coins = coins.filter(c => { c.vy += 200 * dt; c.y += c.vy * dt; c.x += c.vx * dt; c.s += dt * 8; if (c.y > wy + 4) { rip.push({ x: c.x, y: wy + 8 + Math.random() * 20, a: 0 }); return false; }
        g.save(); g.translate(c.x, c.y); if (c.note) { g.rotate(Math.sin(c.s) * 0.5); g.fillStyle = '#7FC8B2'; g.fillRect(-12, -6, 24, 12); ell(0, 0, 3.5, 3.5, '#2F7F6C'); } else { const w = Math.abs(Math.cos(c.s)) * c.r + 1; ell(0, 0, w, c.r, '#C98A0C'); ell(0, 0, Math.max(0.5, w - 2), c.r - 2, '#F4B728'); } g.restore(); return true; });
    }
    const loop = () => { draw(); raf = requestAnimationFrame(loop); };
    if (still) draw(); else raf = requestAnimationFrame(loop);
    return { block, task, draw: () => { if (still) draw(); }, stop: () => { cancelAnimationFrame(raf); clearTimeout(sayT); } };
  }
  return { view, wire, minerSheet, block: () => { if (P.x && P.scene) pull(true); } };
})();
