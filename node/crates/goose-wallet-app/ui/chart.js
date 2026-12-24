/* chart.js: one small chart of daily numbers, as HTML with inline SVG. No library, no network.
   GOOSE_CHART.bars(x, o) for amounts of a day (a day not in the data is 0), GOOSE_CHART.line(x, o) for a level such as
   a balance (a day not in the data keeps the value of the day before). o: title (plain text), days (the server's rows,
   oldest first, each with `day`, its UTC start in seconds), key (the field to draw: whole numbers as decimal text),
   goose (true: base units, shown as GOOSE) or unit (a word after each value) and dec (how many of its digits are decimals). x hands in esc. The newest 400 days show. Rows that do not read draw nothing
   and say so. Then GOOSE_CHART.wire(el), el being any element around the charts, lets the pointer and the arrow keys
   pick a day. The scale and every value come from the whole numbers; only where a mark sits is rounded. */
'use strict';
const GOOSE_CHART = (() => {
  const DAY = 86400, KEEP = 400, MON = ['Jan', 'Feb', 'Mar', 'Apr', 'May', 'Jun', 'Jul', 'Aug', 'Sep', 'Oct', 'Nov', 'Dec'];
  // a UTC day in words, from its seconds
  const day = s => { const d = new Date(s * 1000); return `<span>${d.getUTCDate()} ${MON[d.getUTCMonth()]}</span> ${d.getUTCFullYear()}`; };
  // v / 10^e as text, exact and grouped
  const dec = (v, e) => { const s = String(v).padStart(e + 1, '0'), at = s.length - e, f = s.slice(at).replace(/0+$/, ''); return s.slice(0, at).replace(/\B(?=(\d{3})+$)/g, ',') + (f ? '.' + f : ''); };

  // every day from the first to the last, or null when a row does not read
  function read(o, level) {
    const out = [];
    if (!Array.isArray(o.days)) return null;
    for (const r of o.days) {
      const at = String(r?.day), v = String(r?.[o.key]), last = out[out.length - 1];
      if (!/^\d{1,11}$/.test(at) || at % DAY || !/^\d{1,30}$/.test(v) || (last && at <= last.at)) return null;
      if (last) for (let t = Math.max(last.at + DAY, at - KEEP * DAY); t < at; t += DAY) out.push({ at: t, v: level ? last.v : 0n });
      out.push({ at: Number(at), v: BigInt(v) });
    }
    return out.slice(-KEEP);
  }
  // 3 or 4 round ticks from 0: the smallest step of 1, 2 or 5 times a power of ten that needs at most 3 of itself
  function ticks(max) {
    for (let p = 1n; ; p *= 10n) for (const step of [p, 2n * p, 5n * p]) if (max <= 3n * step) return (max > 2n * step ? [0n, 1n, 2n, 3n] : [0n, 1n, 2n]).map(i => i * step);
  }

  function draw(kind, x, o) {
    const title = x.esc(o.title), rows = read(o, kind === 'line'), n = rows && rows.length;
    if (!n) return `<figure class="chart"><figcaption><b>${title}</b></figcaption><p>${rows ? 'Nothing to draw yet.' : 'These numbers cannot be read, so nothing is drawn.'}</p></figure>`;
    const e = o.goose ? 8 : o.dec || 0, unit = o.goose ? ' GOOSE' : o.unit ? ' ' + o.unit : '', val = r => dec(r.v, e) + unit;
    const T = ticks(rows.reduce((m, r) => r.v > m ? r.v : m, 0n) || 10n ** BigInt(e)), top = T[T.length - 1];
    const [z, big] = [[12, 'T'], [9, 'B'], [6, 'M'], [3, 'k']].find(([z]) => top >= 10n ** BigInt(e + (z === 3 ? 4 : z))) || [0, ''];
    const Y = v => 100 - Number(v * 100000n / top) / 1000, mid = i => (i + 0.5) / n * 100, last = rows[n - 1];
    const w = Math.min(0.8, 0.026 * n);   // of a day's room: a few days make thin bars, not blocks
    const marks = kind === 'bars' ? rows.map((r, i) => r.v ? `M${(i + (1 - w) / 2).toFixed(3)} 100V${Y(r.v)}h${w.toFixed(3)}V100z` : '').join('') : 'M' + rows.map((r, i) => `${i + 0.5} ${Y(r.v)}`).join('L');
    return `<figure class="chart chart-${kind}"><figcaption><b>${title}</b><span class="chart-now"><b>${val(last)}</b> <span>${day(last.at)}</span></span></figcaption>
      <div class="chart-b" dir="ltr"><div class="chart-y" aria-hidden="true">${T.map(t => `<span>${dec(t, e + z)}${t ? big : ''}</span>`).join('')}</div>
      <div class="chart-p" tabindex="0" role="slider" aria-readonly="true" aria-label="${title}" aria-valuemin="1" aria-valuemax="${n}" aria-valuenow="${n}" aria-valuetext="${val(last)}, ${day(last.at).replace(/<.*?>/g, '')}">
        <svg viewBox="0 0 ${n} 100" preserveAspectRatio="none" aria-hidden="true"><path class="chart-g" d="${T.map(t => `M0 ${Y(t)}H${n}`).join('')}"/><path class="chart-v" d="${marks}"/></svg>
        ${kind === 'line' ? `<i class="chart-o" style="left:${mid(n - 1)}%;top:${Y(last.v)}%"></i>` : ''}<i class="chart-x" hidden></i></div>
      <div class="chart-d" aria-hidden="true">${[...new Set([0, n >> 1, n - 1])].map(i => `<span style="left:${mid(i)}%;transform:translateX(-${mid(i)}%)">${day(rows[i].at)}</span>`).join('')}</div></div>
      <details><summary>Show as table</summary><table><thead><tr><th>Day</th><th>${title}</th></tr></thead><tbody>${rows.map(r => `<tr><td>${day(r.at)}</td><td><bdi dir="ltr">${val(r)}</bdi></td></tr>`).reverse().join('')}</tbody></table></details></figure>`;
  }

  // the day under the pointer or picked with the arrow keys, in the words of its table row; the newest one otherwise
  function wire(el) {
    for (const p of el.querySelectorAll('.chart-p')) {
      const fig = p.closest('.chart'), rows = [...fig.querySelectorAll('tbody tr')].reverse(), n = rows.length, line = p.querySelector('.chart-x'), [b, d] = fig.querySelector('.chart-now').children;
      let at = n - 1;
      const show = (i, on = true) => {
        at = Math.min(n - 1, Math.max(0, i)); line.hidden = !on; line.style.left = (at + 0.5) / n * 100 + '%';
        [d.textContent, b.textContent] = [...rows[at].cells].map(c => c.textContent);
        p.setAttribute('aria-valuenow', at + 1); p.setAttribute('aria-valuetext', b.textContent + ', ' + d.textContent);
      };
      const point = e => { const r = p.getBoundingClientRect(); show(Math.floor((e.clientX - r.left) / r.width * n)); }, rest = () => show(n - 1, false);
      p.addEventListener('pointermove', point); p.addEventListener('pointerdown', point);
      p.addEventListener('pointerleave', e => { if (e.pointerType === 'mouse') rest(); }); p.addEventListener('blur', rest); p.addEventListener('focus', () => show(at));
      p.addEventListener('keydown', e => { const to = { ArrowLeft: at - 1, ArrowRight: at + 1, Home: 0, End: n - 1 }[e.key]; if (to != null) { e.preventDefault(); show(to); } });
    }
  }
  return { bars: (x, o) => draw('bars', x, o), line: (x, o) => draw('line', x, o), wire, day };
})();
