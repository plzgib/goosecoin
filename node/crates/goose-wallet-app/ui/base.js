/* base.js: the small helpers of every screen: looking up elements, escaping text, and numbers, amounts and times in words.
   The wallet's app.js and the website's explorer page both take them from here. */
'use strict';
const GOOSE_BASE = (() => {
  const $ = (s, r = document) => r.querySelector(s), $$ = (s, r = document) => [...r.querySelectorAll(s)];
  const esc = s => String(s == null ? '' : s).replace(/[&<>"']/g, c => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[c]));
  const put = (key, text) => $$(`[data-b="${key}"]`).forEach(e => { if (e.textContent !== String(text)) e.textContent = text; });
  const UNIT = 100000000n;
  const toBase = s => { const m = /^(\d+)(?:\.(\d{1,8}))?$/.exec(String(s == null ? '0' : s).trim()); return m ? BigInt(m[1]) * UNIT + BigInt((m[2] || '').padEnd(8, '0')) : 0n; };
  const fromBase = b => { const f = (b % UNIT).toString().padStart(8, '0').replace(/0+$/, ''); return (b / UNIT) + (f ? '.' + f : ''); };
  const grp = i => String(i).replace(/\B(?=(\d{3})+(?!\d))/g, ',');
  // GOOSE text for the eye: grouped, at least `min` decimals, cut (never rounded up) at `max`
  // Anything that is not plain digits comes out as "?", so text from a pool or node can never ride in as an amount.
  const fmt = (s, min = 2, max = 4) => { const m = /^[-+−]?(\d+)(?:\.(\d+))?$/.exec(String(s == null ? '0' : s).trim()); if (!m) return '?'; const f = (m[2] || '').slice(0, max).replace(/0+$/, '').padEnd(min, '0'); return grp(m[1]) + (f ? '.' + f : ''); };
  const int = x => { const n = Math.floor(Number(x)); return Number.isFinite(n) ? n : 0; };
  const num = x => grp(Math.round(Number(x) || 0));
  const ago = t => { const s = Math.max(0, Math.floor(Date.now() / 1000 - int(t))); return s < 60 ? s + ' s ago' : s < 3600 ? Math.floor(s / 60) + ' min ago' : s < 86400 ? Math.floor(s / 3600) + ' h ago' : Math.floor(s / 86400) + ' d ago'; };
  const clock = t => { const d = new Date(int(t) * 1000), now = new Date(), hm = String(d.getHours()).padStart(2, '0') + ':' + String(d.getMinutes()).padStart(2, '0'); return d.toDateString() === now.toDateString() ? hm : Math.abs(now - d) >= 7 * 864e5 ? d.toLocaleString() : ['Sun', 'Mon', 'Tue', 'Wed', 'Thu', 'Fri', 'Sat'][d.getDay()] + ' ' + hm; };
  // who works for the science team now (pool.science), one rule for the Pool and the Science tab. last_seen is the start
  // of a UTC day, so "72 hours" is: seen today or in the 3 UTC days before, by the pool's own clock. No last_seen: not known, not active.
  // part: the pool counts more workers than it lists (the fastest 100), so the active ones are only those it lists
  const ACTIVE_DAYS = 3;
  function gpuTeam(g) {
    const all = g && Array.isArray(g.workers) ? g.workers : [], day = Math.floor((g && int(g.time) > 0 ? int(g.time) : Date.now() / 1000) / 86400);
    const days = w => int(w.last_seen) > 0 ? Math.max(0, day - Math.floor(int(w.last_seen) / 86400)) : null;   // 0 is the pool's "no time"
    return { all, day, days, active: all.filter(w => days(w) != null && days(w) <= ACTIVE_DAYS), part: !!g && int(g.count) > all.length };
  }
  // the heading over them: how many there are, and out of how many when the pool lists only part of the team (then a 0 says so too)
  const gpuHead = W => '<span><span>Active workers, last 3 days</span>' + (W.active.length || (W.part && W.all.length) ? ` · <bdi>${num(W.active.length)}${W.part ? ` of the fastest ${num(W.all.length)}` : ''}</bdi>` : '') + '</span>';
  async function copyText(text, btn) {
    let ok = false;
    try { await navigator.clipboard.writeText(text); ok = true; }
    catch (e) { try { const ta = document.createElement('textarea'); ta.value = text; ta.setAttribute('readonly', ''); ta.style.cssText = 'position:fixed;top:0;left:0;opacity:0'; document.body.append(ta); ta.select(); ok = document.execCommand('copy'); ta.remove(); } catch (e2) {} }
    if (btn) { const was = btn.textContent; btn.textContent = ok ? 'Copied' : 'Select it, then press ' + (/Mac|iPhone|iPad/.test(navigator.platform || navigator.userAgent || '') ? '⌘C' : 'Ctrl+C'); setTimeout(() => { btn.textContent = was; }, 1600); }
  }
  return { $, $$, esc, put, toBase, fromBase, grp, fmt, int, num, ago, clock, gpuTeam, gpuHead, copyText };
})();
