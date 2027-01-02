/* board.js: the Leaderboard tab. Team 79 (GOOSECOIN) on Kessler@Home's team leaderboard and its climb to number 1,
   as one picture: "the skein", a V of geese flying up a paper sky where height is the team's place. Display only.
   Everything comes through the wallet (UI-CONTRACT.md): pool.team is the goose pool's read-only answer, read from
   Kessler@Home's public team statistics about once an hour; the wallet never asks the statistics site itself.
   Team names are other people's text: always escaped, always cut short. What the pool does not serve is a dash.
   Projections are "at today's pace": every team keeps its recent credit a day. Never a date, never a promise.
   app.js hands in its helpers (x) when it draws the tab: nothing here talks to window.goose by itself. */
'use strict';
const GOOSE_BOARD = (() => {
  const B = { x: null, t: null, at: 0, err: false, shown: null, flew: false, fly: null, tok: 0, shape: '', chartW: 0, chartH: 0 };
  const MON = ['Jan', 'Feb', 'Mar', 'Apr', 'May', 'Jun', 'Jul', 'Aug', 'Sep', 'Oct', 'Nov', 'Dec'];
  const dayText = d => { const t = new Date(d * 86400000); return t.getUTCDate() + ' ' + MON[t.getUTCMonth()]; };
  const big = n => n == null ? '–' : n >= 1e9 ? (n / 1e9).toFixed(2) + ' B' : n >= 1e6 ? (n / 1e6).toFixed(n >= 1e8 ? 0 : n >= 1e7 ? 1 : 2) + ' M' : n >= 1e4 ? Math.round(n / 1e3) + ' k' : B.x.num(n);
  const cut = (s, n = 26) => { const a = [...String(s == null ? '' : s).replace(/\s+/g, ' ').trim()]; return a.length > n ? a.slice(0, n - 1).join('') + '…' : a.join(''); };
  // a team's name as text to show; the pool sends null when nothing was left of it after cleaning
  const tn = (r, n) => cut(r && r.name, n) || 'a team with no name';
  // how long "at today's pace" takes: words, never a date; past a year it is not worth a number
  const span = d => d < 1 ? 'under a day' : d < 14 ? `${Math.ceil(d)} day${Math.ceil(d) === 1 ? '' : 's'}` : d < 60 ? `about ${Math.round(d / 7)} weeks` : d < 365 ? `about ${Math.round(d / 30.4)} months` : 'over a year';

  /* ---------- the numbers ---------- */
  // the shown rows of the ladder: the top ten, then the team's neighbours (the pool may list more: every team
  // above, for the projections); a gap row where places are skipped
  function rows(t) {
    const L = Array.isArray(t.ladder) ? t.ladder.filter(r => r && r.rank > 0 && (r.rank <= 10 || Math.abs(r.rank - t.rank) <= 2)).sort((a, b) => a.rank - b.rank) : [];
    const out = []; let last = 0;
    for (const r of L) { if (r.rank > last + 1 && last) out.push({ gap: r.rank - last - 1 }); out.push(r); last = r.rank; }
    return out;
  }
  // days until the team passes r, at today's pace; null when r is not ahead or keeps up
  const pass = (t, r) => { const ours = t.recent_credit, gap = r.credit - t.credit, gain = ours - r.recent_credit; return r.us || gap <= 0 || !(gain > 0) ? null : gap / gain; };
  // the place each day ahead at today's pace: one less for each team above passed by then
  // the teams above, when the pool listed every one of them (teams on the same credit share a place, so they are
  // counted, not their places); null when some are missing: then nothing above can be projected
  const allAbove = t => { const a = (t.ladder || []).filter(r => !r.us && r.rank < t.rank); return a.length === t.rank - 1 ? a : null; };
  function ahead(t, days) {
    const A = allAbove(t); if (!A) return null;
    const above = A.map(r => pass(t, r));
    return Array.from({ length: days + 1 }, (_, d) => Math.max(1, t.rank - above.filter(p => p != null && p <= d).length));
  }
  // days to number 1 at today's pace: every team above must be passed, so the slowest pass; null if any keeps up
  const toTop = t => { const A = allAbove(t); if (!A || !A.length) return null; const p = A.map(r => pass(t, r)); return p.some(d => d == null) ? null : Math.max(...p); };

  function view(x) {
    B.x = x; B.flew = false; B.shown = null; B.fly = null; B.tok++; B.shape = ''; B.chartW = B.chartH = 0;
    return x.head('Leaderboard', 'Team 79 on Kessler@Home, and its climb to number 1.', '<a class="pill plink" href="#pool">Pool</a>') + `<div class="page lbview">
      <div class="lb-top">
        <section class="lb-hero" aria-labelledby="lbRank"><div class="lb-sky" id="lbSky"></div>
          <div class="lb-say"><p class="eyebrow">Kessler@Home · team 79</p>
            <h2 class="lb-num" id="lbRank"><span class="h">#</span><span id="lbN">–</span></h2><p class="lb-of" id="lbOf">&nbsp;</p>
            <p class="lb-line" id="lbLine"></p></div></section>
        <section class="card lb-ladder" aria-labelledby="lbLadK"><div class="k" id="lbLadK"><span>THE LEADERBOARD</span><span>CREDIT A DAY · TOTAL</span></div><ol class="lb-rows" id="lbRows"></ol></section>
      </div>
      <div class="lb-bot">
        <section class="card lb-chart" aria-labelledby="lbChK"><div class="k" id="lbChK"><span>THE CLIMB · PLACE EACH DAY</span><span class="lb-key"><span><i class="a"></i>so far</span><span id="lbKeyB"><i class="b"></i>at today's pace</span></span></div><div class="lb-fig" id="lbFig"></div></section>
        <div class="lb-stats" id="lbStats"></div>
      </div>
      <p class="lb-foot" id="lbFoot"></p></div>`;
  }

  function paint() {
    const x = B.x, t = B.t, $ = x.$, set = (id, h) => { const e = $(id); if (e && e.dataset.h !== h) { e.dataset.h = h; e.innerHTML = h; } };
    if (!$('.lbview')) return;
    const ok = t && t.ready, lad = ok && Array.isArray(t.ladder) && t.ladder.length > 0;
    $('.lb-top').classList.toggle('solo', !lad); $('#lbRank').classList.toggle('none', !ok); $('.lb-hero').classList.toggle('wait', !ok); $('.lb-key').hidden = !ok || !(t.history && t.history.length > 2);
    if (!ok) {
      set('#lbOf', B.err ? 'The goose pool is not answering.' : 'The goose pool has not read the leaderboard yet.');
      set('#lbLine', 'It reads Kessler@Home\'s public team list about once an hour.');
      set('#lbRows', `<li class="lb-note">The leaderboard shows here once the goose pool has read it.</li>`);
      set('#lbStats', ''); set('#lbFoot', ''); sky(null); chart(null); return;
    }
    const H = Array.isArray(t.history) ? t.history.filter(d => d.rank > 0) : [], from = H.length ? H[0] : null;
    const up = from ? from.rank - t.rank : 0, days = from ? Math.max(1, (H[H.length - 1].day - from.day)) : 0, dd = `${x.num(days)} day${days === 1 ? '' : 's'}`;
    const one = t.rank === 1;
    $('#lbRank').classList.toggle('first', one);
    set('#lbOf', `of ${x.num(t.teams)} teams`);
    set('#lbLine', one ? `<b>Number 1.</b> First of ${x.num(t.teams)} teams by total credit.`
      : [up > 0 ? `<b>Up ${x.num(up)} place${up === 1 ? '' : 's'}</b> in ${dd}` : up < 0 ? `Down ${x.num(-up)} place${up === -1 ? '' : 's'} in ${dd}` : H.length > 1 ? `<b>Holding</b> over ${dd}` : '',
        t.rank_recent === 1 ? 'the <b>fastest team</b> on the board right now' : t.rank_recent > 0 ? `<b>#${x.num(t.rank_recent)}</b> by pace right now` : ''].filter(Boolean).join(', ').replace(/^./, c => c.toUpperCase()) + '.');
    // the ladder
    const R = rows(t), top = Math.max(1, ...R.filter(r => !r.gap).map(r => r.recent_credit || 0)), MED = ['g', 's', 'b'];
    set('#lbRows', R.length ? R.map(r => r.gap ? `<li class="lb-gap" aria-label="${x.num(r.gap)} more teams"><span></span><i>${x.num(r.gap)} more team${r.gap === 1 ? '' : 's'}</i><span></span></li>`
      : (() => { const p = pass(t, r), soon = p != null && p < 31 && r.rank === t.rank - 1;   // only the team next up: the chart shows the rest
        return `<li class="lb-row${r.us ? ' us' : ''}"><span class="lb-rk${r.rank <= 3 ? ' m ' + MED[r.rank - 1] : ''}">${x.num(r.rank)}</span>
          <span class="lb-nm">${r.us ? ART.head(20) : ''}<b dir="auto">${x.esc(r.us ? 'GOOSECOIN' : tn(r))}</b>${soon ? `<em title="At today's pace">pass in ${x.esc(p < 1 ? '<1 day' : span(p))}</em>` : ''}</span>
          <span class="lb-pace" aria-label="${x.esc(big(r.recent_credit))} credit a day"><i style="width:${Math.max(2, Math.round(100 * (r.recent_credit || 0) / top))}%"></i></span>
          <span class="lb-cr">${big(r.credit)}</span></li>`; })()).join('')
      : `<li class="lb-note">This goose pool does not list the other teams yet. Team 79 is <b>#${x.num(t.rank)}</b>.</li>`);
    // the four numbers
    const L = t.ladder || [], next = L.find(r => r.rank === t.rank - 1), first = L.find(r => r.rank === 1), st = (k, v, d, c = '') => `<div class="card lb-st ${c}"><div class="k">${k}</div><div class="sv">${v}</div><div class="sd">${d}</div></div>`;
    const pN = next && pass(t, next), p1 = one ? null : toTop(t), whole = !!allAbove(t);
    const second = L.find(r => r.rank === 2), gain2 = second ? t.recent_credit - second.recent_credit : null;
    set('#lbStats', (one ? st('NUMBER 1', 'Top spot', `first of ${x.num(t.teams)} teams by total credit`, 'gold') + st('THE LEAD', second ? big(t.credit - second.credit) : '–', second ? `credit ahead of <b dir="auto">${x.esc(tn(second, 22))}</b>, ${gain2 >= 0 ? 'and growing' : 'and they are catching up'}` : 'the pool does not list the team below')
        : st('NEXT TEAM UP', next ? (pN != null ? x.esc(span(pN)) : '–') : '–', next ? (pN != null ? `to pass <b dir="auto">${x.esc(tn(next, 22))}</b>, at today's pace` : `<b dir="auto">${x.esc(tn(next, 22))}</b> keeps up at today's pace`) : t.gap_ahead != null ? `${big(t.gap_ahead)} credit to the next team up` : 'the pool does not list the team above')
        + st('NUMBER 1', p1 != null ? x.esc(span(p1)) : '–', p1 != null ? 'to the top, passing every team above, at today\'s pace' : whole ? 'a team above keeps up at today\'s pace' : 'the pool does not list every team above'))
      + st('CREDIT A DAY', big(t.recent_credit), t.rank_recent === 1 ? `fastest of ${x.num(t.teams)} teams` : t.rank_recent > 0 ? `#${x.num(t.rank_recent)} by pace of ${x.num(t.teams)} teams` : 'recent average')
      + st('TOTAL CREDIT', big(t.credit), t.created ? 'since the team began, ' + dayText(Math.floor(t.created / 86400)) : 'all time'));
    const age = t.updated ? Math.max(0, Math.round((Date.now() / 1000 - t.updated) / 60)) : null;
    set('#lbFoot', `From Kessler@Home's public team statistics, read by the goose pool about once an hour${age != null ? ` (last read ${age < 1 ? 'just now' : age < 90 ? age + ' min ago' : Math.round(age / 60) + ' h ago'})` : ''}. "At today's pace" assumes every team keeps its recent credit a day: a guide, not a promise.`);
    const key = JSON.stringify([t.rank, t.teams, H.length, L.length, t.updated]);
    if (B.shown !== key) { B.shown = key; sky(t); chart(t); }
  }

  /* ---------- the sky: height is the place. log scale, so the top places get the room; #1 is the sun ---------- */
  const alt = (rank, teams) => Math.min(1, Math.log(Math.max(1, rank)) / Math.log(Math.max(2, teams)));   // 0 at #1, 1 at the last place
  // one goose in flight, facing right, wings up; paper-cut: white, a shaded far wing, the orange beak, no teeth
  const GOOSE = `<g class="lb-g"><path class="w2" d="M-2-3C-6-12-9-19-16-25C-8-22 0-15 5-5Z" fill="#E6DCC8"/>
    <path d="M-17 0C-22-3-24-4-26-6C-24-1-22 1-18 3Z" fill="#FFFDF7"/><ellipse cx="-1" cy="0" rx="17" ry="7.4" fill="#FFFDF7"/><path d="M-15 3C-6 8 8 8 15 2C9 5-6 6-15 3Z" fill="#E6DCC8"/>
    <path d="M13-2C18-4 22-6 27-7" fill="none" stroke="#FFFDF7" stroke-width="5.4" stroke-linecap="round"/><circle cx="28.5" cy="-7.6" r="4.6" fill="#FFFDF7"/>
    <path d="M32-9L39.5-7.2L32-5.4Z" fill="#F08A24"/><circle cx="29.6" cy="-8.8" r="1.05" fill="#2B2A3A"/><path d="M-3 6L-9 8.5M1 6.5L-4 9.4" stroke="#F08A24" stroke-width="2" stroke-linecap="round"/>
    <path class="w1" d="M-6-4C-10-14-12-24-20-31C-8-28 2-17 8-5Z" fill="#FFFDF7"/></g>`;
  function sky(t) {
    const host = B.x.$('#lbSky'); if (!host) return;
    B.shape = Math.round(host.clientWidth / 20) + ':' + Math.round(host.clientHeight / 20);   // the box this drawing was made for
    // the drawing takes the shape of its box (never cropped): 520 tall, as wide as the box's shape says
    const Hh = 520, W = Math.round(Math.min(1900, Math.max(400, Hh * (host.clientWidth || 640) / (host.clientHeight || 520)))), k = W / 640, ph = matchMedia('(max-width:760px)').matches, top = 46, base = 418, y = r => top + (base - top) * alt(r, t ? t.teams : 100);
    const teams = t ? t.teams : 100, rank = t ? t.rank : null, H = t && Array.isArray(t.history) ? t.history.filter(d => d.rank > 0) : [];
    // the words stand on the left; the flight takes the right: the trail from x0, the flock at fx
    const x0 = W * (ph ? 0.1 : 0.4), fx = W * (ph ? 0.68 : 0.74), fy = rank ? y(rank) : y(teams);
    // bands of paper, one per stretch of the board: the top three, the top ten, the top quarter, everyone else
    const marks = (ph ? [1, 10, 50] : [1, 3, 10, 25, 50]).filter(r => r < teams).concat(ph ? [] : [teams]);
    const bandC = ['#F3E6D2', 'var(--paper2)', '#E8D7BB', '#E2CDAD'];   // paper to line, in four even steps
    let bands = '', prev = 0; [3, 10, 25, teams].forEach((r, i) => { if (r <= prev) return; const y0 = prev ? y(prev + 0.5) : 0, y1 = r >= teams ? base : y(r + 0.5); if (y1 > y0) bands += `<rect x="0" y="${y0.toFixed(1)}" width="${W}" height="${(y1 - y0).toFixed(1)}" fill="${bandC[i]}"/>`; prev = r; });
    const rule = marks.map(r => `<g transform="translate(${W - 14} ${y(r).toFixed(1)})"><path d="M0 0H-12" stroke="var(--line-d)" stroke-width="2"/><text x="-18" y="4" text-anchor="end">#${r}</text></g>`).join('');
    // the place clouds sit at a band's edge, two paper layers each
    const cloud = (cx, cy, s) => `<g transform="translate(${cx} ${cy}) scale(${s})"><path d="M-46 10H46C46 0 38-6 28-5C26-17 14-24 2-20C-6-30-24-28-28-14C-40-14-48-4-46 10Z" fill="var(--line)" transform="translate(4 4)"/><path d="M-46 10H46C46 0 38-6 28-5C26-17 14-24 2-20C-6-30-24-28-28-14C-40-14-48-4-46 10Z" fill="#FFFDF7"/></g>`;
    // the other teams of the ladder: small paper kites at their own height, on the right
    // the teams above on the ladder: small paper kites at their own height, spread over the right of the sky; the
    // ones just above the flock fly ahead of it, never under it
    // the sun is number 1; kites for the next four places, and for the team just above when it is further down
    const up = t && Array.isArray(t.ladder) ? t.ladder.filter(r => !r.us && r.rank > 1 && r.rank < (rank || 0) && (r.rank <= 5 || r.rank === rank - 1)).sort((a, b) => a.rank - b.rank) : [];
    let near = 0;
    const kites = up.map((r, i) => {
      const ky = y(r.rank); let kx = r.rank === rank - 1 && r.rank > 5 ? fx + 78 : W * 0.6 + W * 0.26 * (i / 3);
      if (Math.abs(ky - fy) < 50 && kx > fx - 120 && kx < fx + 60) kx = Math.min(W - 70, fx + 66 + 26 * near++);
      return `<g transform="translate(${kx.toFixed(1)} ${ky.toFixed(1)})"><path d="M0 0C-6 14-2 26-10 38" fill="none" stroke="var(--line-d)" stroke-width="1.4" stroke-dasharray="3 4"/><path d="M0-11L8 0L0 11L-8 0Z" fill="${r.rank <= 3 ? ['var(--yolk)', 'var(--line-d)', 'var(--clay-l)'][r.rank - 1] : 'var(--white)'}" stroke="#2B2A3A" stroke-width="1.6" stroke-linejoin="round"/>${ph ? '' : `<text y="-15" text-anchor="middle">${r.rank}</text>`}</g>`; }).join('');
    // the trail: the place each day, from the left edge to where the flock is now
    const n = H.length, pts = H.map((d, i) => [x0 + (fx - x0) * (n > 1 ? i / (n - 1) : 1), y(d.rank)]);
    const trail = pts.length > 1 ? `<path class="lb-trail" d="M${pts.map(p => p[0].toFixed(1) + ' ' + p[1].toFixed(1)).join('L')}" fill="none" stroke="#2B2A3A" stroke-width="3" stroke-linecap="round" stroke-linejoin="round" stroke-dasharray="0.1 9"/>` : '';
    const one = rank === 1, sunY = one ? 70 : 0;
    // the flock: a V of five, the leader in front; under the leader's height is the team's place
    const V = [[0, 0, 1.3], [-42, 20, 1], [-42, -20, 1], [-80, 38, 0.82], [-80, -38, 0.82]].map(([dx, dy, s], i) => `<g transform="translate(${dx} ${dy}) scale(${s})" style="--d:${(i * 0.17).toFixed(2)}s">${GOOSE}</g>`).join('');
    host.innerHTML = `<svg viewBox="0 0 ${W} ${Hh}" preserveAspectRatio="xMidYMax slice" role="img" aria-label="${rank ? `A flock of geese flying up a paper sky. Their height is team 79's place: number ${rank} of ${teams}.${one ? ' They fly across the sun at the top.' : ' The sun at the top is number 1.'}` : 'A flock of geese waiting at the foot of a paper sky.'}">
      <rect width="${W}" height="${Hh}" fill="#E2CDAD"/>${bands}
      <g class="lb-sun"><circle cx="${W * 0.5 + 5}" cy="${sunY + 5}" r="56" fill="var(--yolk-d)"/><circle cx="${W * 0.5}" cy="${sunY}" r="56" fill="var(--yolk)"/>${one ? '' : `<text class="lb-one" x="${W * 0.5}" y="30" text-anchor="middle">#1</text>`}</g>
      ${cloud(110 * k, 150, 0.8)}${cloud(520 * k, 250, 0.62)}${cloud(330 * k, 110, 0.55)}
      <g class="lb-rule">${rule}</g><g class="lb-kites">${kites}</g>
      <path d="M0 ${base + 14}C${90 * k} ${base - 4} ${170 * k} ${base + 6} ${260 * k} ${base - 8}C${360 * k} ${base - 22} ${470 * k} ${base + 4} ${W} ${base - 10}V${Hh}H0Z" fill="#D9C6A8"/>
      <path d="M0 ${base + 44}C${120 * k} ${base + 24} ${240 * k} ${base + 40} ${360 * k} ${base + 26}C${460 * k} ${base + 16} ${560 * k} ${base + 34} ${W} ${base + 24}V${Hh}H0Z" fill="#CDB995"/>
      ${trail}<g class="lb-flock" transform="translate(${fx.toFixed(1)} ${fy.toFixed(1)})"><g class="lb-tilt">${V}</g></g></svg>`;
    // the flight in: once per visit, from the first day's place to today's, the number counting with it
    const flock = host.querySelector('.lb-flock'), tr = host.querySelector('.lb-trail'), N = B.x.$('#lbN');
    if (!rank) { N.textContent = '–'; return; }
    const from = H.length > 1 ? H[0].rank : rank;
    // a redraw during the flight (the window resized, the ladder came) carries the same flight on: one loop at a time
    const tok = ++B.tok;
    if (B.x.RM || from === rank || (B.flew && !B.fly)) { N.textContent = B.x.num(rank); B.flew = true; return; }
    if (!B.fly) B.fly = { t0: performance.now() };
    B.flew = true;
    const len = tr ? tr.getTotalLength() : 0, ease = k => 1 - Math.pow(1 - k, 3), t0 = B.fly.t0, dur = 1300;
    const step = now => {
      if (tok !== B.tok) return;
      const k = Math.min(1, (now - t0) / dur), e = ease(k);
      if (tr && len) { const p = tr.getPointAtLength(len * e); flock.setAttribute('transform', `translate(${p.x.toFixed(1)} ${p.y.toFixed(1)})`); tr.style.strokeDashoffset = '0'; tr.style.clipPath = `inset(0 ${(100 - 100 * (p.x / W)).toFixed(1)}% 0 0)`; }
      N.textContent = B.x.num(Math.round(from + (rank - from) * e));
      if (k < 1) requestAnimationFrame(step); else { B.fly = null; if (tr) tr.style.clipPath = ''; }
    };
    requestAnimationFrame(step);
  }

  /* ---------- the climb: the place each day (up is better, steps because places are whole), then at today's pace ---------- */
  const chartHeight = host => Math.max(170, Math.min(300, host.clientHeight));
  function chart(t) {
    const host = B.x.$('#lbFig'); if (!host) return;
    const H = t && Array.isArray(t.history) ? t.history.filter(d => d.rank > 0) : [];
    if (H.length < 3) { host.innerHTML = `<p class="lb-note">${t && H.length ? `Tracking since ${dayText(H[0].day)}: the line grows here, one point a day.` : 'The line of the team\'s place grows here, one point a day.'}</p>`; return; }
    B.chartW = host.clientWidth;
    B.chartH = chartHeight(host);
    const W = Math.max(280, B.chartW || 520), Hh = B.chartH, L = 38, Rp = 14, T = 14, Bm = 24;
    const P = H.length >= 7 && t.rank > 1 ? ahead(t, Math.min(30, Math.max(7, Math.round(H.length * 0.6)))) : null;
    const nAll = H.length - 1 + (P ? P.length - 1 : 0), lo = 1, hi = Math.max(...H.map(d => d.rank));
    const yv = r => T + (Hh - T - Bm) * (Math.log(r) / Math.log(Math.max(2, hi)));   // log: the last places up to #1 get the room
    const xv = i => L + (W - L - Rp) * (i / Math.max(1, nAll));
    const steps = (arr, i0) => arr.map((r, i) => (i ? `H${xv(i0 + i).toFixed(1)}V` : `M${xv(i0).toFixed(1)} `) + yv(r).toFixed(1)).join('');
    const ticks = [1, 3, 10, 25, 50, 100, 250].filter(r => r <= hi && r >= lo && (r === hi || yv(hi) - yv(r) > 16)).concat(hi > 1 && ![1, 3, 10, 25, 50, 100, 250].includes(hi) ? [hi] : []);
    const today = H.length - 1, last = H[today];
    const pEnd = P ? P[P.length - 1] : null, kb = B.x.$('#lbKeyB'); if (kb) kb.hidden = !P;   // the key names only lines drawn
    host.innerHTML = `<svg viewBox="0 0 ${W} ${Hh}" width="100%" height="${Hh}" role="img" aria-label="Team 79's place each day from ${dayText(H[0].day)}: from number ${H[0].rank} to number ${last.rank}.${P ? ` At today's pace, number ${pEnd} in ${P.length - 1} days.` : ''}">
      ${ticks.map(r => `<g><path d="M${L} ${yv(r).toFixed(1)}H${W - Rp}" stroke="var(--line)" stroke-width="${r === 1 ? 2 : 1}"${r === 1 ? '' : ' stroke-dasharray="2 5"'}/><text x="${L - 8}" y="${(yv(r) + 4).toFixed(1)}" text-anchor="end"${r === 1 ? ' class="one"' : ''}>#${r}</text></g>`).join('')}
      ${P ? `<path d="${steps(P, today)}" fill="none" stroke="var(--clay)" stroke-width="2.5" stroke-dasharray="5 5" stroke-linejoin="round"/>` : ''}
      <path d="${steps(H.map(d => d.rank), 0)}" fill="none" stroke="var(--ink)" stroke-width="2.5" stroke-linejoin="round" stroke-linecap="round"/>
      ${P && pEnd < last.rank ? `<text x="${W - Rp}" y="${(yv(pEnd) - 9).toFixed(1)}" text-anchor="end" class="pj">#${pEnd}</text>` : ''}
      <circle cx="${xv(today).toFixed(1)}" cy="${yv(last.rank).toFixed(1)}" r="6.5" fill="var(--yolk)" stroke="var(--ink)" stroke-width="2.5"/>
      <text x="${xv(today).toFixed(1)}" y="${(yv(last.rank) - 13).toFixed(1)}" text-anchor="middle" class="tn">#${last.rank}</text>
      <text x="${L}" y="${Hh - 6}" class="d">${dayText(H[0].day)}</text><text x="${xv(today).toFixed(1)}" y="${Hh - 6}" text-anchor="${P ? 'middle' : 'end'}" class="d now">today</text>
      ${P ? `<text x="${W - Rp}" y="${Hh - 6}" text-anchor="end" class="d">+${P.length - 1} days</text>` : ''}</svg>`;
  }

  /* ---------- asking: the team's place every 5 minutes (it changes about once an hour) ---------- */
  async function pull() {
    const now = Date.now();
    if (now - B.at > (B.t && B.t.ready ? 300000 : 20000)) { B.at = now; try { B.t = await B.x.call('pool.team'); B.err = false; } catch (e) { B.err = true; } }
    paint();
  }
  function wire(x) {
    B.x = x; paint(); pull();
    // Redraw the chart from the space set aside for it and the sky from its own box.
    const ro = new ResizeObserver(() => { if (!B.t || !B.t.ready) return; const f = x.$('#lbFig'), h = x.$('#lbSky');
      if (f?.querySelector('svg') && (Math.abs(f.clientWidth - B.chartW) > 2 || chartHeight(f) !== B.chartH)) chart(B.t);
      if (h && Math.round(h.clientWidth / 20) + ':' + Math.round(h.clientHeight / 20) !== B.shape) sky(B.t); });
    ro.observe(x.$('#lbFig')); ro.observe(x.$('.lb-hero'));
    x.every(() => pull(), 15000);
    x.onLeave(() => ro.disconnect());
  }
  return { view, wire };
})();
