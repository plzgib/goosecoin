/* lang/i18n.js: the wallet in other languages (issue #115). English is written in the screens themselves; a language
   pack (lang/<code>.js) maps each piece of English to its words, and this file swaps the text on screen as it is drawn.
   Nothing here reaches the network or the keys. The chosen language is the `language` setting (settings.json).

   A pack:  GOOSE_I18N.pack('zh-CN', { name: '简体中文', dir: 'ltr', t: { 'Send': '发送', '# min ago': '{1} 分钟前' } })
   Keys are the English as it shows, spaces squeezed. In a key, # stands for a number (12, 4,100, 0.25, 14:20) and {*}
   for any other text; in its words {1}, {2}, ... are those, in order, so a language can move them around.
   Never translated: recovery words, addresses, amounts, anything typed, names from people (contacts, Kessler, pool),
   signed messages and proofs, the report preview, and anything under translate="no". */
'use strict';
(() => {
  const NUM = '\\d[\\d,]*(?:[.:]\\d+)*';
  const reNum = new RegExp(NUM, 'g');
  const LIST = [['en', 'English']];   // [code, the language's own name]: filled in by lang/index.js
  const SKIP = 'script,style,textarea,input,select[data-noi18n],[translate="no"],[contenteditable],.words,.addr,.st-addr,.gwn,.sx-gl-n,.lb-nm b,.said,.proofbox';   // names people chose (Kessler, teams) stay as written; so do signed messages and proofs
  const ATTRS = ['placeholder', 'title', 'aria-label', 'alt'];
  const I = { miss: window.GOOSE_I18N_DEBUG ? new Set() : null, code: 'en', exact: null, numed: null, wild: [], done: new WeakMap(), obs: null, dir: 'ltr' };

  const squeeze = s => s.replace(/\s+/g, ' ').trim();
  const esc = s => s.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
  const fill = (out, vals) => out.replace(/\{(\d)\}/g, (m, n) => vals[n - 1] != null ? vals[n - 1] : m);

  function load(t) {
    I.exact = new Map(); I.numed = new Map(); I.wild = [];
    for (const [k, v] of Object.entries(t)) {
      if (!v || /^\{\*\}[A-Za-z]/.test(k)) continue;   // "{*}Send": an icon before a word, never text
      // "{*} of {*}": too few words of its own to know it is that line; it would garble others
      if (/^\{\*\}.*\{\*\}$/.test(k) && k.replace(/\{\*\}|#|[^A-Za-z]/g, '').length < 6) continue;
      if (k.includes('{*}')) {
        // the literal words of a key, so most text can skip its pattern with a cheap includes()
        const parts = k.split(/\{\*\}|#/).map(s => s.trim()).filter(Boolean).sort((a, b) => b.length - a.length);
        // a {*} right after a letter may be an English plural ending ("miner{*}": "s" or nothing): when it is,
        // a language with no plural endings drops it
        const bits = k.split(/(\{\*\}|#)/), plural = [];
        const re = new RegExp('^' + bits.map((p, i) => {
          if (p === '#') { plural.push(false); return '(' + NUM + ')'; }
          if (p !== '{*}') return esc(p);
          plural.push(i > 0 && /[A-Za-z]$/.test(bits[i - 1])); return '(.*?)';
        }).join('') + '$');
        I.wild.push({ re, out: v, hint: parts[0] || '', plural, whole: /[.!?]$/.test(k) });
      } else if (k.includes('#')) I.numed.set(k, v);
      else I.exact.set(k, v);
    }
    I.wild.sort((a, b) => b.re.source.length - a.re.source.length);   // the longest pattern first: a short one never wins over it
  }
  // the words of the line that is just this text, whatever its numbers, or null
  function line(k) {
    const nums = k.match(reNum), v = I.exact.get(k), n = v == null && nums ? I.numed.get(k.replace(reNum, '#')) : null;
    return v != null ? v : n != null ? fill(n, nums) : null;
  }
  // the wallet's own message as a screen shows it, with a capital first or a full stop last that its line does not have
  function own(k, look) {
    if (/^\S+ \S+ ./.test(k)) for (const x of [k[0].toLowerCase() + k.slice(1), k.replace(/\.$/, '')]) {
      const v = x !== k && look(x);
      if (v) return (x[0] === k[0] ? v : v[0].toUpperCase() + v.slice(1)) + (x.length < k.length ? I.exact.get('Try again in a moment.').slice(-1) : '');
    }
    return null;
  }
  // the words for one piece of English, or null
  function word(s, part) {
    const k = squeeze(s);
    if (!k || !/[A-Za-z]/.test(k)) return null;
    const v = line(k) || own(k, x => line(x) || own(x, line));
    if (v != null) return v;
    // a message of whole sentences: each in its own words, by a line that is a whole sentence itself; when one has none,
    // the text goes on as one piece (never half)
    const parts = part ? [] : k.replace(/([.!?]) /g, '$1\n').split('\n');
    if (parts.length > 1 && parts.every(p => /[.!?]$/.test(p))) {
      const out = parts.map(p => word(p, true));
      if (!out.includes(null)) return out.join(' ').replace(/([。！？]) /g, '$1');
    }
    for (const w of I.wild) {
      if ((part && !w.whole) || (w.hint && !k.includes(w.hint))) continue;
      const m = w.re.exec(k);
      if (m) return fill(w.out, m.slice(1).map((x, i) => w.plural[i] && /^(e?s)?$/.test(x) ? '' : (x && word(x)) || x));
    }
    return own(k, x => word(x, part));
  }
  const skipped = el => !el || (el.closest && !!el.closest(SKIP));
  // a box to type in keeps what is typed, but its hint (placeholder) and its label for screen readers are words
  const HINTED = el => /^(INPUT|TEXTAREA)$/.test(el.tagName) && !el.closest('[translate="no"],.words,.addr');

  // right to left: a number with a Latin unit or words ("68 °C", "1 h", "3.06 M") or a sign ("+3.18", "12 / 23") would show back to front ("C° 68"),
  // so each such stretch with no right-to-left letters in it is set apart, left to right (Unicode isolate marks)
  const ltrBits = s => s.replace(/[^\u0590-\u0669\u066D-\u08FF\uFB1D-\uFDFF\uFE70-\uFEFF\u2066-\u2069]+/g, m => {
    // "+3.18", "12 / 23", the start of a key ("570_") and a path ("/home/you") too
    if (!(/\d/.test(m) && /[A-Za-z°%_\u066A]/.test(m)) && !/^[+\-\u2212]\s*\d|\d\s+\S+\s+\d|^\/\w/.test(m.trim())) return m;
    // an address or an id: never touched (it may be copied). The 8 decimals of an amount are not an id
    if (/goose1|[0-9a-f]{8}/i.test(m.replace(/\d+\.\d+|\d+(?= GOOSE)/g, ''))) return m;
    // only from its first to its last letter, digit, sign, slash, ° or %: a "·" or full stop beside it stays where it was
    const i = m.search(/[\w/°%+\-\u2212\u066A-\u066C]/), j = m.length - [...m].reverse().join('').search(/[\w/°%+\-\u2212\u066A-\u066C]/);
    return m.slice(0, i) + '\u2066' + m.slice(i, j) + '\u2069' + m.slice(j);
  });
  // text that is copied or checked as it shows (ids, keys) never gets the marks
  const KEEP = '.mono-wrap,pre,code';
  function doText(n) {
    const s = n.data, d = I.done.get(n);
    if (d === s) return;   // our own words
    let v = word(s);
    if (v == null) {
      if (I.miss && /[A-Za-z]{2}/.test(s)) I.miss.add(squeeze(s));
      if (I.dir !== 'rtl' || /[\u2066-\u2069]/.test(s) || (n.parentElement && n.parentElement.closest(KEEP))) return;
      const o = ltrBits(s); if (o !== s) { I.done.set(n, o); n.data = o; }
      return;
    }
    if (I.dir === 'rtl' && !(n.parentElement && n.parentElement.closest(KEEP))) v = ltrBits(v);
    const lead = /^\s*/.exec(s)[0], tail = /\s*$/.exec(s)[0], out = lead + v + tail;
    I.done.set(n, out);
    if (n.data !== out) n.data = out;
  }
  function doAttrs(el) {
    for (const a of ATTRS) {
      const s = el.getAttribute(a);
      if (!s) continue;
      const v = word(s);
      if (v != null && v !== s) el.setAttribute(a, v);
    }
  }
  function walk(node) {
    if (I.code === 'en') return;
    if (node.nodeType === 3) { if (!skipped(node.parentElement)) doText(node); return; }
    if (node.nodeType !== 1) return;
    if (skipped(node)) { if (HINTED(node)) doAttrs(node); return; }
    doAttrs(node);
    const tw = document.createTreeWalker(node, NodeFilter.SHOW_ELEMENT | NodeFilter.SHOW_TEXT, {
      acceptNode: x => { if (x.nodeType !== 1 || !x.matches(SKIP)) return NodeFilter.FILTER_ACCEPT; if (HINTED(x)) doAttrs(x); return NodeFilter.FILTER_REJECT; },
    });
    for (let x = tw.nextNode(); x; x = tw.nextNode()) x.nodeType === 3 ? doText(x) : doAttrs(x);
  }
  function watch() {
    if (I.obs) return;
    I.obs = new MutationObserver(list => {
      for (const m of list) {
        if (m.type === 'characterData') { if (!skipped(m.target.parentElement)) doText(m.target); }
        else if (m.type === 'attributes') { if (!skipped(m.target) || HINTED(m.target)) doAttrs(m.target); }
        else m.addedNodes.forEach(walk);
      }
    });
    I.obs.observe(document.body, { subtree: true, childList: true, characterData: true, attributes: true, attributeFilter: ATTRS });
  }
  // a font for the language on this PC? Two different letters drawn the same means both are the empty box.
  function glyphsMissing(sample) {
    if (!sample || sample.length < 2) return false;
    try {
      const c = document.createElement('canvas'); c.width = 40; c.height = 40;
      const g = c.getContext('2d'), font = getComputedStyle(document.body).fontFamily;
      const pic = ch => { g.clearRect(0, 0, 40, 40); g.font = '28px ' + font; g.fillText(ch, 4, 32); return g.getImageData(0, 0, 40, 40).data.join(','); };
      return pic(sample[0]) === pic(sample[1]);
    } catch (e) { return false; }
  }

  const BASE = (document.currentScript && document.currentScript.src || '').replace(/[^/]*$/, '');   // lang/, beside this file
  const PACKS = Object.create(null);
  window.GOOSE_I18N = {
    // the languages the wallet has, each in its own name: [[code, name], ...]
    list: () => LIST.slice(),
    have: (code, name) => { if (!LIST.some(l => l[0] === code)) LIST.push([code, name]); },
    pack: (code, p) => { PACKS[code] = p; },
    code: () => I.code,
    misses: () => (I.miss ? [...I.miss] : []),   // with window.GOOSE_I18N_DEBUG set first: the English that had no words
    dir: () => I.dir,
    word: s => (I.code === 'en' ? null : word(s)),
    // the words for a piece of English in the language on show, or the English itself: for what is drawn, not on the page
    t: s => { const v = I.code === 'en' ? null : word(s); return v == null ? s : I.dir === 'rtl' ? ltrBits(v) : v; },
    missing: () => I.code !== 'en' && !!PACKS[I.code] && glyphsMissing(PACKS[I.code].sample),
    fontHelp: () => (PACKS[I.code] && PACKS[I.code].font_help) || '',
    // show the screens in `code`: loads lang/<code>.js once, then swaps all text now and as it is drawn
    use(code) {
      return new Promise(done => {
        // the code's form, not the list: lang/index.js may not have run yet (a pack that is not there fails to load)
        const ok = /^[a-z]{2,3}(-[A-Za-z]{2,4})?$/.test(code);
        if (!ok || code === 'en') { done('en'); return; }
        const go = () => {
          const p = PACKS[code];
          if (!p) { done('en'); return; }
          load(p.t || {}); I.code = code; I.dir = p.dir === 'rtl' ? 'rtl' : 'ltr';
          document.documentElement.lang = code; document.documentElement.dir = I.dir;
          walk(document.body); watch(); done(code);
        };
        if (PACKS[code]) { go(); return; }
        const s = document.createElement('script'); s.src = BASE + code + '.js';
        s.onload = go; s.onerror = () => done('en');
        document.head.appendChild(s);
      });
    },
  };
  // at start: the saved language, before the first screen shows (at most 1.5 s of waiting, then English)
  const html = document.documentElement;
  html.classList.add('i18n-wait');
  const shown = () => html.classList.remove('i18n-wait');
  setTimeout(shown, 1500);
  // window.goose comes from the app, or on the web page from goose-web.js, which may run just after this file
  const goose = () => new Promise(done => { const t0 = Date.now(); (function look() { const G = window.goose;
    if (G && G.call) done(G); else if (Date.now() - t0 > 1500) done(null); else setTimeout(look, 10); })(); });
  // the screens wait for this before they draw (app.js boot), so every button already knows the language on show
  GOOSE_I18N.ready = Promise.race([
    goose().then(G => G ? G.call('settings.get', {}) : null).then(s => GOOSE_I18N.use(String((s && s.language) || 'en')), () => 'en'),
    new Promise(done => setTimeout(done, 1500)),
  ]).then(shown, shown);
})();
