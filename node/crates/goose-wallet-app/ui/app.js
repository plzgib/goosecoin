/* app.js: the wallet screens. Everything they can do goes through window.goose (UI-CONTRACT.md):
   goose.call(name, args) and goose.on(event, fn). No network, no files, no keys in here.
   Secrets (password, passphrase, the 24 words) live in local variables only for as long as a screen
   needs them. They are never written to storage, the URL or the console. */
'use strict';
(() => {
  const A = ART, G = window.goose, K = A.K, RM = A.RM;
  const $ = (s, r = document) => r.querySelector(s), $$ = (s, r = document) => [...r.querySelectorAll(s)];
  const esc = s => String(s == null ? '' : s).replace(/[&<>"']/g, c => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[c]));
  const mq = matchMedia('(max-width:760px)');
  const root = $('#root');
  // Every error carries a code. "locked" sends the person to the unlock screen, "no_wallet" to setup.
  const coded = e => !!e && (e.code === 'locked' || e.code === 'no_wallet');
  const call = (name, args) => G.call(name, args || {}).catch(e => { onCode(e); throw e; });
  // The wallet itself says which screen that is: setup is never offered while it still holds a wallet.
  function onCode(e) {
    if (S.mode !== 'app' || !coded(e)) return;
    G.call('app.info').then(i => { if (S.mode !== 'app' || i.wallet === 'open') return; S.info = i; route(); }, () => {});
  }
  const put = (key, text) => $$(`[data-b="${key}"]`).forEach(e => { if (e.textContent !== String(text)) e.textContent = text; });

  /* ---------- numbers and words ---------- */
  const UNIT = 100000000n;
  const toBase = s => { const m = /^(\d+)(?:\.(\d{1,8}))?$/.exec(String(s == null ? '0' : s).trim()); return m ? BigInt(m[1]) * UNIT + BigInt((m[2] || '').padEnd(8, '0')) : 0n; };
  const fromBase = b => { const f = (b % UNIT).toString().padStart(8, '0').replace(/0+$/, ''); return (b / UNIT) + (f ? '.' + f : ''); };
  const grp = i => String(i).replace(/\B(?=(\d{3})+(?!\d))/g, ',');
  // GOOSE text for the eye: grouped, at least `min` decimals, cut (never rounded up) at `max`
  // Anything that is not plain digits comes out as "?", so text from a pool or node can never ride in as an amount.
  const fmt = (s, min = 2, max = 4) => { const m = /^[-+−]?(\d+)(?:\.(\d+))?$/.exec(String(s == null ? '0' : s).trim()); if (!m) return '?'; const f = (m[2] || '').slice(0, max).replace(/0+$/, '').padEnd(min, '0'); return grp(m[1]) + (f ? '.' + f : ''); };
  const int = x => { const n = Math.floor(Number(x)); return Number.isFinite(n) ? n : 0; };
  const num = x => grp(Math.round(Number(x) || 0));
  const shortA = a => { a = String(a || ''); return a.length > 20 ? a.slice(0, 10) + '…' + a.slice(-5) : a; };
  const ago = t => { const s = Math.max(0, Math.floor(Date.now() / 1000 - int(t))); return s < 60 ? s + ' s ago' : s < 3600 ? Math.floor(s / 60) + ' min ago' : s < 86400 ? Math.floor(s / 3600) + ' h ago' : Math.floor(s / 86400) + ' d ago'; };
  const clock = t => { const d = new Date(int(t) * 1000), now = new Date(), hm = String(d.getHours()).padStart(2, '0') + ':' + String(d.getMinutes()).padStart(2, '0'); return d.toDateString() === now.toDateString() ? hm : ['Sun', 'Mon', 'Tue', 'Wed', 'Thu', 'Fri', 'Sat'][d.getDay()] + ' ' + hm; };
  // a time still to come, in words: "today at 14:20", "tomorrow at 09:05", "on Thursday at 14:20", "on 12 December at 14:20"
  const DAYS = ['Sunday', 'Monday', 'Tuesday', 'Wednesday', 'Thursday', 'Friday', 'Saturday'], MONTHS = ['January', 'February', 'March', 'April', 'May', 'June', 'July', 'August', 'September', 'October', 'November', 'December'];
  const when = t => { const d = new Date(int(t) * 1000), n = new Date(); if (t == null || d <= n) return 'soon';
    const hm = String(d.getHours()).padStart(2, '0') + ':' + String(d.getMinutes()).padStart(2, '0'), days = Math.round((new Date(d.getFullYear(), d.getMonth(), d.getDate()) - new Date(n.getFullYear(), n.getMonth(), n.getDate())) / 86400000);
    return (days === 0 ? 'today' : days === 1 ? 'tomorrow' : days < 7 ? 'on ' + DAYS[d.getDay()] : `on ${d.getDate()} ${MONTHS[d.getMonth()]}`) + ' at ' + hm; };
  const hashParts = h => (h = Number(h), !(h > 0)) ? ['0', 'H/s'] : h < 1000 ? [h.toFixed(0), 'H/s'] : h < 1e6 ? [(h / 1e3).toFixed(2), 'kH/s'] : [(h / 1e6).toFixed(2), 'MH/s'];
  const wordList = w => String(w || '').trim().split(/\s+/).filter(Boolean);   // the words travel as one string

  /* ---------- state ---------- */
  const S = { info: null, bal: null, chain: null, mining: null, settings: null, sci: null, up: null, upKnown: null, items: [], tab: 'wallet', path: [], mode: null, started: false,
    tip: null, seen: null, pend: new Set(), landed: new Set(), refused: new Set(), thLock: 0, miningAt: 0, moved: null };
  // one app, two ways to run it: light ("mini", the goose pool reports the balance) or with its own node ("full").
  // The edition can change while the app is open (Settings, "Run my own node"), so it is read each time, never kept.
  const mini = () => !!S.info && S.info.edition === 'mini';
  // the rail's tag says only that this wallet hosts its own node ("NODE"); a light wallet shows no tag at all (the maintainer, 12-12)
  const edLabel = () => mini() ? '' : 'NODE', edWords = () => mini() ? 'light mode' : 'own node';
  const paintEd = () => $$('[data-b="edition"]').forEach(e => { const t = edLabel(); if (e.textContent !== t) e.textContent = t; e.hidden = !t; });
  const src = () => !S.bal ? '' : S.bal.source === 'your node' ? 'from your node' : String(S.bal.source || '');

  /* ---------- timers of the tab on show, toasts ---------- */
  const TM = { t: [], i: [], off: [] };
  const after = (fn, ms) => { TM.t.push(setTimeout(fn, ms)); };
  const every = (fn, ms) => { TM.i.push(setInterval(fn, ms)); };
  const onLeave = fn => { TM.off.push(fn); };   // runs once, when the tab on show is left or drawn again
  const clearTimers = () => { TM.t.forEach(clearTimeout); TM.i.forEach(clearInterval); const off = TM.off; TM.t = []; TM.i = []; TM.off = []; off.forEach(fn => fn()); };
  const debounce = (fn, ms) => { let t; const d = (...a) => { clearTimeout(t); t = setTimeout(() => fn(...a), ms); }; d.cancel = () => clearTimeout(t); return d; };
  // a button whose command is on its way: one in the bar stays enabled and keeps the keyboard (its clicks are ignored
  // until the answer), any other is disabled as before
  const hold = t => { if (!t) return; if (t.closest('#runbar')) { t.dataset.busy = '1'; t.setAttribute('aria-busy', 'true'); } else t.disabled = true; };
  const unhold = t => { if (!t) return; if (t.dataset.busy) { delete t.dataset.busy; t.removeAttribute('aria-busy'); } else if (t.isConnected) t.disabled = false; };
  // Toasts never pile up: three show at most (two on a phone), each goes away by itself, and one with the same key
  // as one that is showing takes its place ("3 goose pool payouts"). They stand at the bottom of the stage; on a phone
  // just above the tab bar, so they never cover the page header or the update bar. A sheet always lies above them.
  const TOASTS = [];
  const liveToast = key => TOASTS.find(t => t.key === key);
  function placeToasts() {
    const box = $('#toasts'); if (!box) return;
    box.style.top = '';   // the place comes from the style sheet (bottom of the stage, above the tab bar on a phone)
  }
  function dropToast(t, fade) { const i = TOASTS.indexOf(t); if (i < 0) return; TOASTS.splice(i, 1); clearTimeout(t.timer); if (!fade) return t.el.remove(); t.el.classList.add('out'); setTimeout(() => t.el.remove(), 350); }
  function toast(title, sub, ms = 6000, cls = '', key = '', tally = null) {
    let box = $('#toasts'); if (!box) { box = document.createElement('div'); box.id = 'toasts'; box.setAttribute('aria-live', 'polite'); document.body.append(box); }
    key = key || title + '\n' + (sub || '');   // the same words twice are one toast
    let t = liveToast(key);
    if (!t) { t = { key, el: document.createElement('div') }; t.el.className = 'toast' + (cls ? ' ' + cls : ''); TOASTS.push(t); box.append(t.el); while (TOASTS.length > (mq.matches ? 2 : 3)) dropToast(TOASTS[0]); }
    const html = `<b>${esc(title)}</b>${sub ? `<span>${esc(sub)}</span>` : ''}`; if (t.el.dataset.h !== html) { t.el.dataset.h = html; t.el.innerHTML = html; }
    clearTimeout(t.timer); Object.assign(t, tally); t.timer = setTimeout(() => dropToast(t, true), ms); placeToasts();
  }
  // payouts from mining, the goose pool and the science vault (a receipt with no sender and no send id is the block reward) only pop a toast when the person asked for it in Settings
  const mtoasts = () => !!(S.settings && S.settings.mining_toasts);
  const QUIET = new Set(['pool', 'vault', 'rpay']);
  // a receipt with no sender counts as the block reward only when the same block also paid the pool or the vault; otherwise it may be a real receipt and keeps its toast
  const isPay = (a, items) => a.kind === 'received' && !actGo(a) && !a.other && a.height != null && items.some(x => (x.kind === 'pool' || x.kind === 'vault') && x.height != null && int(x.height) === int(a.height));
  // GOOSE that came in: one toast for each kind. More of the same kind while it shows is counted into it.
  const MANY = new Map([['received', n => `Received ${n} times`], ['pool', n => `${n} goose pool payouts`], ['vault', n => `${n} science vault releases`]]);
  function gotToast(kind, n, base, one) {
    const t = liveToast('got ' + kind); if (t) { n += t.n; base += t.base; }
    toast(n === 1 ? one : MANY.has(kind) ? MANY.get(kind)(n) : `${one}, ${n} times`, '+' + fmt(fromBase(base)) + ' GOOSE', 6000, '', 'got ' + kind, { n, base });
  }
  // a block this wallet found: the mining news counts it and the activity brings its GOOSE. Both go into one toast.
  const MINED = { found: 0, got: 0, base: 0n, at: 0 };
  function minedToast(found, got, base) {
    if (!mtoasts()) return;
    if (Date.now() - MINED.at > 20000) Object.assign(MINED, { found: 0, got: 0, base: 0n });
    const was = Math.max(MINED.found, MINED.got); MINED.found += found; MINED.got += got; MINED.base += base; MINED.at = Date.now();
    const n = Math.max(MINED.found, MINED.got); if (n === was && !liveToast('mined')) return;   // this block was told already
    toast(n === 1 ? 'You found a block' : `You found ${n} blocks`, MINED.got ? '+' + fmt(fromBase(MINED.base)) + ' GOOSE' : 'The reward is on its way to your wallet.', 6000, '', 'mined');
  }
  const oops = e => { if (!coded(e)) toast('That did not work', e && e.message ? e.message : 'Try again in a moment.', 7000, 'calm'); };
  async function copyText(text, btn) {
    let ok = false;
    try { await navigator.clipboard.writeText(text); ok = true; }
    catch (e) { try { const ta = document.createElement('textarea'); ta.value = text; ta.setAttribute('readonly', ''); ta.style.cssText = 'position:fixed;top:0;left:0;opacity:0'; document.body.append(ta); ta.select(); ok = document.execCommand('copy'); ta.remove(); } catch (e2) {} }
    if (btn) { const was = btn.textContent; btn.textContent = ok ? 'Copied' : 'Select it, then press ' + (/Mac|iPhone|iPad/.test(navigator.platform || navigator.userAgent || '') ? '⌘C' : 'Ctrl+C'); setTimeout(() => { btn.textContent = was; }, 1600); }
  }

  /* ---------- shell: the rail of tabs and the stage. Every tab starts with the same slim top, one row: its name,
     its one line beside it (shown only where it fits whole), and the chain pills. ---------- */
  const TABS = [['wallet', 'Wallet'], ['mine', 'Mine'], ['science', 'Science'], ['pool', 'Pool'], ['leaderboard', 'Leaderboard', 'Board'], ['explorer', 'Explorer'], ['settings', 'Settings']];
  const V = Object.create(null), WIRE = Object.create(null);   // no inherited names: a tab is only what is listed here
  const testnet = () => !!S.info && /test|rehearsal/.test(S.info.net || '');
  const pills = (more = '') => `<div class="status">${more}<span class="pill" id="pill-chain"><i></i><span data-b="chain">Block …</span></span><span class="pill hide-ph" id="pill-src" style="--d:var(--clay)" hidden><i></i><span data-b="peers"></span></span></div>`;
  const head = (title, lede, more = '', end = '') => `<header class="top"><h1 class="title">${title}</h1><p class="lede">${lede}</p>${pills(more)}${end}</header>`;

  /* ---------- language (issue #115): lang/i18n.js swaps the words; the choice is the `language` setting ---------- */
  const I18N = window.GOOSE_I18N;
  const langName = c => ((I18N ? I18N.list() : []).find(l => l[0] === c) || [c, c])[1];
  // a globe and the language on show, in its own name: findable in any language
  const langBtn = (cls = 'btn sm') => !I18N || I18N.list().length < 2 ? '' : `<button type="button" class="${cls} lang-btn" data-act="lang" aria-label="Language" translate="no"><svg viewBox="0 0 24 24" aria-hidden="true"><circle cx="12" cy="12" r="9"/><path d="M3 12h18M12 3c2.6 2.8 2.6 15.2 0 18M12 3c-2.6 2.8-2.6 15.2 0 18"/></svg><span>${esc(langName(I18N.code()))}</span></button>`;
  // the wallet's own three links (app.info links). The address never goes into the page: only its name does,
  // and the click hands that exact address to app.open_link, which opens it in the person's own browser.
  const link = k => { const l = S.info && S.info.links; return l && typeof l[k] === 'string' && l[k] ? l[k] : null; };
  const linkBtn = (k, label, cls = 'btn sm') => link(k) ? `<button class="${cls}" data-act="link" data-link="${k}" title="Opens in your browser">${label}</button>` : '';

  // the bug button (issue #200): on every tab, in a corner. On a wide window it sits at the foot of the rail; on a
  // phone it floats in the top right corner, beside the tab's name. Both open the same report sheet, which names this tab.
  const bugBtn = w => `<button class="bug-${w}" type="button" data-act="report" data-from="tab" title="Report a bug" aria-label="Report a bug"><svg viewBox="0 0 24 24" aria-hidden="true" focusable="false">${A.ICON.bug}</svg><span>Report</span></button>`;
  function shell() {
    document.body.classList.add('in-app');
    const nav = TABS.map(([t, n, short]) => `<a class="nav" href="#${t}" data-tab="${t}"${short ? ` aria-label="${n}"` : ''}><svg viewBox="0 0 24 24" aria-hidden="true">${A.ICON[t]}</svg>${short ? `<span class="long">${n}</span><span class="short" aria-hidden="true">${short}</span>` : `<span>${n}</span>`}</a>`).join('');   // a long name has a short one for a narrow phone
    root.innerHTML = `<div class="app"><nav class="rail" id="rail" aria-label="Tabs"><div class="mark">${A.mark(46)}</div>${nav}
      <div class="rail-foot">${bugBtn('rail')}${testnet() ? '<span class="rtag">TESTNET</span>' : ''}<span class="rtag" data-b="edition"${edLabel() ? '' : ' hidden'}>${edLabel()}</span></div></nav>
      <main class="stage" id="stage"></main></div>
      <nav class="tabbar" id="tabbar" aria-label="Tabs">${nav}</nav>${bugBtn('fab')}`;
  }
  function show() {
    if (S.mode !== 'app') return;
    clearTimers();
    const [tab, ...path] = location.hash.slice(1).split('/'), id = V[tab] ? tab : 'wallet';   // "#explorer/blocks": a tab and a page of it
    const came = S.tab !== id;   // false when the same tab is only drawn again
    if (came && S.tab) S.prevTab = S.tab;   // a bug report (opened from Settings) names the tab the person came from
    S.tab = id; S.path = V[tab] ? path : []; closeSheet(); document.body.dataset.tab = id;
    const st = $('#stage'); st.innerHTML = V[id]();
    if (WIRE[id]) WIRE[id](came);
    paintChain(); upBar(); keyBar(); setBar(); placeToasts(); rbPaint();
    $$('[data-tab]').forEach(a => { const on = a.dataset.tab === id; a.classList.toggle('on', on); if (on) a.setAttribute('aria-current', 'page'); else a.removeAttribute('aria-current'); });
    if (came) { st.scrollTop = 0; st.classList.remove('in'); void st.offsetWidth; st.classList.add('in'); }
    if (mq.matches) scrollTo(0, 0);
  }
  // the newest block: chain.status and every block event keep it. The pill and the Mine tab both show this one.
  const tipHeight = () => S.chain ? S.chain.height : S.bal ? S.bal.height : null;
  function paintChain() {
    const c = S.chain, p = $('#pill-chain'); if (!p) return;
    const h = tipHeight(), t = testnet() ? 'Testnet · ' : '', n = h == null ? '…' : num(h);
    put('chain', nodeDown() ? t + 'Your node is not running' : c && !c.synced ? t + 'catching up, block ' + n : (t ? t + 'block ' : 'Block ') + n);
    p.style.setProperty('--d', c && !c.synced ? 'var(--yolk-d)' : 'var(--mint-d)'); p.classList.toggle('wait', !!c && !c.synced);
    put('peers', !c ? '' : c.peers == null ? 'Chain from the goose pool' : c.peers + (c.peers === 1 ? ' peer' : ' peers') + ', your node');
    const ps = $('#pill-src'); if (ps) ps.hidden = !c;
    paintNode();
  }
  // the wallet's own node is not running, or stopped and was started again (chain.status `trouble`): the Wallet tab and
  // Settings say why, and the sheet has the ways out. In light mode it is the switch to the own node that failed
  // (settings.get `node_trouble`)
  const nodeTrouble = () => (mini() ? S.settings && S.settings.node_trouble : S.chain && S.chain.trouble) || null;
  const nodeDown = () => !mini() && !!nodeTrouble() && !nodeTrouble().running;
  const nodeTitle = t => t.running ? 'Your own node had a problem' : 'Your own node is not running';
  const nodeWords = t => dot(cap(t.text)) + (t.running ? ' The wallet started it again.' : t.retry != null ? ' The wallet starts it again by itself, after a pause.' : '');
  function paintNode() { const b = $('#w-node'), t = mini() ? null : nodeTrouble(); if (!b) return;
    if (t) { put('w-node-h', nodeTitle(t)); put('w-node-t', nodeWords(t)); } if (b.hidden === !t) return; b.hidden = !t; paintWallet(); }

  /* ---------- sheets ---------- */
  let sheetWipe = null, sheetFrom = null;   // sheetFrom: what had the keyboard when the sheet opened. It gets it back.
  function openSheet(title, html, wipe) {
    const from = sheetFrom || document.activeElement;   // a sheet that follows a sheet goes back to where the first one was opened
    closeSheet(true); sheetWipe = wipe || null; sheetFrom = from;
    let sr = $('#sheet-root'); if (!sr) { sr = document.createElement('div'); sr.id = 'sheet-root'; document.body.append(sr); }
    sr.innerHTML = `<div class="veil" data-act="close"></div><div class="sheet" role="dialog" aria-modal="true" aria-label="${esc(title)}"><div class="sheethead"><h2>${esc(title)}</h2><button class="x" data-act="close" aria-label="Close">${A.glyph('x')}</button></div><div class="sheet-body" id="sheet-body">${html}</div></div>`;
    const f = $('.sheet [data-focus]') || $('.sheet input:not([type=checkbox]), .sheet textarea') || $('.sheet .x'); f.focus();
  }
  function closeSheet(keep) { if (sheetWipe) { const w = sheetWipe; sheetWipe = null; w(); }   // first, while its fields are still in the page
    const sr = $('#sheet-root'), was = !!sr && !!sr.firstChild, f = sheetFrom; if (sr) sr.innerHTML = ''; sheetFrom = null;
    if (keep !== true && was && f && f.isConnected && f !== document.body) f.focus({ preventScroll: true }); }
  // Tab stays inside an open sheet: after its last button comes its first, and the page behind is never reached
  function sheetTab(e) {
    const sh = $('.sheet'); if (!sh) return;
    const f = $$('button, [href], input, select, textarea, summary, [tabindex]:not([tabindex="-1"])', sh).filter(x => !x.disabled && x.getClientRects().length);
    const a = document.activeElement, i = f.indexOf(a); if (!f.length) return e.preventDefault();
    if (!sh.contains(a) || (e.shiftKey ? i === 0 : i === f.length - 1)) { e.preventDefault(); f[e.shiftKey ? f.length - 1 : 0].focus(); }
  }
  const sheetBody = html => { const b = $('#sheet-body'); if (b) b.innerHTML = html; return b; };

  /* ---------- pulling data ---------- */
  // what comes from the wallet is made into plain numbers once, here, before any screen uses it
  const tidyMining = m => Object.assign({}, m, { on: !!m.on, threads: int(m.threads), max_threads: Math.max(1, int(m.max_threads)), hashrate: Number(m.hashrate) || 0, shares: int(m.shares), blocks: int(m.blocks), state: String(m.state || '') });
  const tidySettings = s => Object.assign({}, s, { threads: int(s.threads), max_threads: Math.max(1, int(s.max_threads)), proxy: String(s.proxy || ''), start_mining: !!s.start_mining, open_alone: !!s.open_alone, mining_toasts: !!s.mining_toasts, idle_lock: !!s.idle_lock, idle_lock_minutes: Math.max(1, int(s.idle_lock_minutes) || 15), keep_in_tray: s.keep_in_tray !== false, own_node: !!s.own_node, classic_mining: !!s.classic_mining, unread: typeof s.unread === 'string' ? s.unread.slice(0, 300) : '' });
  const tidyScience = s => Object.assign({}, s, { temp_limit_c: int(s.temp_limit_c) || 80, gpu_pct: Math.max(30, Math.min(100, int(s.gpu_pct) || 100)), team: s.team == null ? 79 : int(s.team), paused_until: s.paused_until == null ? null : int(s.paused_until),
    temp_c: s.temp_c == null || !Number.isFinite(Number(s.temp_c)) ? null : Math.round(Number(s.temp_c)), boinc: String(s.boinc == null ? 'connected' : s.boinc).slice(0, 90), stop_unsure: s.stop_unsure === true,
    link: LINKS.includes(s.link) ? s.link : s.linked ? 'linked' : 'none', user: s.user == null || s.user === '' ? null : String(s.user).slice(0, 20),
    code: typeof s.code === 'string' && s.code ? s.code.slice(0, 80) : null, allow_move_to: typeof s.allow_move_to === 'string' && s.allow_move_to ? s.allow_move_to.slice(0, 90) : null, link_note: String(s.link_note == null ? '' : s.link_note).slice(0, 900), note: String(s.note == null ? '' : s.note).slice(0, 900),
    // progress: how far the running task is, 0 to 1, or null when the wallet does not know. client: whose BOINC it is.
    progress: s.progress == null || !Number.isFinite(Number(s.progress)) ? null : Math.max(0, Math.min(1, Number(s.progress))),
    client: ['bundled', 'installed', 'none'].includes(s.client) ? s.client : 'installed', account: ['none', 'working', 'signed in', 'failed'].includes(s.account) ? s.account : 'none',
    account_name: typeof s.account_name === 'string' && s.account_name ? s.account_name.slice(0, 60) : null, team_state: ['joined', 'not joined', 'unknown'].includes(s.team_state) ? s.team_state : 'unknown',
    setup_note: String(s.setup_note == null ? '' : s.setup_note).slice(0, 400), installed_account: s.installed_account === true });
  const LINKS = ['none', 'waiting for the code', 'linked', 'move waiting'];
  async function pullChain() { try { const c = await call('chain.status'); if (c.height != null) c.height = int(c.height); c.block_seconds = int(c.block_seconds) || 30; S.chain = c; if (c.tip_time != null) S.tip = int(c.tip_time); noteBlock(c.height, S.tip); paintChain(); if (S.tab === 'mine') mineUpd(); else if (S.tab === 'settings') setUpd(); else if (S.tab === 'explorer') exTick(); } catch (e) {} }
  let wPulling = false, wSeq = 0;
  async function pullWallet(force) {
    if ((wPulling && !force) || S.mode !== 'app') return; wPulling = true; const seq = ++wSeq;
    try { const [b, a] = await Promise.all([call('wallet.balance').catch(e => { if (coded(e)) throw e; return S.bal; }), call('wallet.activity')]);   // the list shows also while the chain cannot be asked
      if (seq !== wSeq) return; S.bal = b; S.actNote = typeof a.notice === 'string' ? a.notice.slice(0, 600) : ''; setItems(Array.isArray(a.items) ? a.items.filter(x => x && typeof x === 'object') : []); paintWallet(); if (S.tab === 'science') sciUpd(); else if (S.tab === 'mine') mineUpd(); }
    catch (e) {} finally { if (seq === wSeq) wPulling = false; }
  }
  async function pullMining() { try { setMining(await call('mining.status')); } catch (e) {} }
  async function pullScience() { const seq = ++sciSeq; try { const s = await call('science.status'); if (seq !== sciSeq) return; S.sci = tidyScience(s); S.moved = null; if (S.tab === 'science') sciUpd(); else if (S.tab === 'wallet') paintRun(); else if (S.tab === 'mine') mineUpd(); else if (S.tab === 'settings') setUpd(); rbPaint(); } catch (e) {} }
  async function pullSettings() { try { S.settings = tidySettings(await call('settings.get')); if (S.tab === 'settings') setUpd(); else if (S.tab === 'mine') mineUpd(); } catch (e) {} }

  const itemKey = a => a.id || [a.kind, a.height, a.amount_goose, a.time].join('|');
  function setItems(items) {
    const first = !S.seen, seen = S.seen || new Set(), got = new Map();
    for (const a of items) {
      const k = itemKey(a);
      if (a.id && a.status === 'on its way') S.pend.add(a.id);
      else if (a.id && S.pend.has(a.id)) { S.pend.delete(a.id); if (/^in block/.test(a.status)) onLanded({ id: a.id, height: a.height }, a); else if (/^refused/.test(a.status)) onRefused({ id: a.id, code: (/\(([^)]*)\)/.exec(a.status) || [])[1] }, a); }
      if (!first && !seen.has(k) && a.kind !== 'sent' && !a.old) { const gk = a.kind === 'received' && isPay(a, items) ? 'rpay' : a.kind, g = got.get(gk) || { n: 0, base: 0n, one: actLabel(a), h: null }; g.n++; if (a.height != null) g.h = int(a.height); g.base += toBase(a.amount_goose); got.set(gk, g); a._new = true; }
      seen.add(k);
    }
    got.forEach((g, kind) => { if (kind === 'mined') minedToast(0, g.n, g.base); else if (mtoasts() || !QUIET.has(kind)) gotToast(kind, g.n, g.base, g.one); if (PAYK.has(kind)) paidIn(kind, g); if (kind === 'vault') sxCallout(g); });
    S.seen = seen; S.items = items;
  }
  function onLanded(l, item) {
    if (!l || S.landed.has(l.id)) return; S.landed.add(l.id); S.pend.delete(l.id);
    const a = item || S.items.find(x => x.id === l.id);
    const t = liveToast('landed'), n = t ? t.n + 1 : 1;
    toast(n === 1 ? 'Landed in block ' + num(l.height) : n + ' sends landed', n > 1 ? 'They are in the chain now.' : a ? fmt(a.amount_goose) + ' GOOSE reached ' + shortA(a.other) : 'Your send is in the chain.', 6000, '', 'landed', { n });
    const sc = S.tab === 'wallet' && $('#w-scene'); if (sc && !RM) { sc.classList.add('honking'); setTimeout(() => sc.classList.remove('honking'), 2400); }
    if (!item) pullWallet();
  }
  // why a send was refused, in words (the backend's refusal_words has the same ones); an unknown code is shown as it is
  const WHY = new Map([['E_TX_FUNDS', 'not enough GOOSE for the amount and the fee'], ['E_TX_AMOUNT', 'the amount must be more than zero'], ['E_TX_FEE', 'the fee is below the smallest fee'],
    ['E_TX_ADDR', 'the chain does not take a send to this address'], ['E_TX_NONCE', 'its number does not fit: another send used it, or an earlier one has not landed'], ['nonce_used_elsewhere', 'another send used its number'],
    ['E_TX_KEY', 'the node did not accept its signature'], ['E_TX_SIG', 'the node did not accept its signature']]);
  const why = code => WHY.get(code) || String(code).slice(0, 40);
  const refusedCode = st => (/^refused \(([^)]*)\)/.exec(String(st || '')) || [])[1];
  // a send on its way that the chain now refuses. Its GOOSE stays in the wallet, but it is not dead unless its number
  // is used by another send: the signed send is valid again whenever the account reaches its number and holds enough.
  const MAY_LAND = 'It could still land until your next send uses its number.';
  // a refusal that can still become valid: not a number another send used, and not a check that never changes
  // (amount, fee, address, signature: the same for the chain at any time)
  const NEVER = ['nonce_used_elsewhere', 'E_TX_AMOUNT', 'E_TX_FEE', 'E_TX_ADDR', 'E_TX_KEY', 'E_TX_SIG'];
  const canLand = code => !NEVER.includes(code);
  // that another send used the number is only the node's word
  const ASK_THEM = 'Check with the person you paid before you pay again.';
  function onRefused(r, item) {
    if (!r || S.refused.has(r.id)) return; S.refused.add(r.id); S.pend.delete(r.id);
    const a = item || S.items.find(x => x.id === r.id);
    const t = liveToast('refused'), n = t ? t.n + 1 : 1, may = canLand(r.code) || !!(t && t.may);
    const end = n > 1 ? (may ? 'Some could still land until your next send uses their numbers.' : ASK_THEM)
      : canLand(r.code) ? MAY_LAND : r.code === 'nonce_used_elsewhere' ? ASK_THEM : 'The chain will never take it.';
    toast(n === 1 ? 'A send was refused' : n + ' sends were refused', (n > 1 ? 'They did not land. ' : (a ? fmt(a.amount_goose) + ' GOOSE did not land. ' : 'It did not land. ')) + 'The GOOSE stays in your wallet. ' + end + (n === 1 && r.code ? ' Reason: ' + why(r.code) + '.' : ''), 10000, 'calm', 'refused', { n, may });
    if (!item) pullWallet();
  }
  function onBlock(b) {
    if (!b || b.height == null) return;
    const h = int(b.height);
    if (S.chain) S.chain.height = Math.max(S.chain.height, h); else S.chain = { height: h, synced: true, peers: null };
    S.tip = b.time != null ? int(b.time) : Math.floor(Date.now() / 1000); noteBlock(h, S.tip); paintChain();
    if (S.tab === 'mine') mineBlock(); else if (S.tab === 'settings') setUpd(); else if (S.tab === 'explorer') exTick(); else if (S.tab === 'pool') GOOSE_POOL.block();
    pullWallet();
  }
  function setMining(m) {
    const prev = S.mining; m = tidyMining(m);
    if (prev && Date.now() < S.thLock) m = Object.assign({}, m, { threads: prev.threads });
    S.mining = m; S.miningAt = Date.now();
    MINE.rates.push(m.on && m.state === 'mining' ? m.hashrate : 0); if (MINE.rates.length > 140) MINE.rates.shift();
    if (prev && m.blocks > prev.blocks) { minedToast(m.blocks - prev.blocks, 0, 0n); }
    if (prev && m.shares > prev.shares && S.tab === 'mine' && MINE.scene) MINE.scene.shares(m.shares - prev.shares);
    if (S.tab === 'mine') mineUpd();
    if (S.tab === 'wallet') paintRun();
    if (S.tab === 'settings') setUpd();
    rbPaint();
  }

  /* ================= WALLET: the balance, the status card, what is not spendable yet, activity ================= */
  const KINDS = new Map([['sent', 'var(--faint)'], ['received', 'var(--ink)'], ['closed', 'var(--ink)'], ['mined', 'var(--clay)'], ['pool', 'var(--mint)'], ['vault', 'var(--yolk)']]);
  const kindC = a => KINDS.get(a.kind) || K;
  const actLabel = a => a.kind === 'sent' ? 'Sent to ' + shortA(a.other) : a.kind === 'received' ? (a.other ? 'From ' + shortA(a.other) : 'Received') : a.kind === 'closed' ? 'Received while the wallet was closed' : a.kind === 'mined' ? 'Mined a block' : a.kind === 'pool' ? 'Goose pool payout' : a.kind === 'vault' ? 'Science vault release' : String(a.kind);
  // these three give markup-safe text: every word that came from the wallet, the node or a pool goes through esc()
  const dust = b => b > 0n && b < 10000n;   // under 0.0001 GOOSE: fmt would print "0.00"
  const amtW = (b, s) => dust(b) ? '<0.0001' : fmt(s != null ? s : fromBase(b));
  const actAmt = a => esc((a.kind === 'sent' ? '−' : '+') + amtW(toBase(a.amount_goose), a.amount_goose));
  const actStatus = (a, short) => { const st = String(a.status || ''); return st === 'on its way' ? '<span class="chip y">on its way</span>' : /^refused/.test(st) ? `<span class="chip c">refused</span>${refusedCode(st) ? ' ' + esc(why(refusedCode(st))) + '.' + (short ? '' : canLand(refusedCode(st)) ? ' ' + MAY_LAND : refusedCode(st) === 'nonce_used_elsewhere' ? ' ' + ASK_THEM : '') : ''}` : esc(st.replace(/\d+/, d => grp(d))); };
  const actAgo = a => esc(ago(a.time));
  // where a line leads in the Explorer: a send or receipt to its send page; nothing for the rest (a mined line's height is when the wallet noticed the reward, not the block it found)
  const actGo = a => /^refused/.test(String(a.status || '')) ? null : (a.kind === 'sent' || a.kind === 'received') && /^[0-9a-f]{64}$/i.test(String(a.id || '')) ? 'explorer/tx/' + a.id : null;
  const actTitle = a => { const g = actGo(a); return g ? `<a class="act-go" data-act="act-open" href="#${g}" title="Open in the Explorer">${esc(actLabel(a))}</a>` : esc(actLabel(a)); };
  const actNo = a => /^refused/.test(String(a.status || '')) ? ' no' : '';   // a refused send: its amount never left
  const pending = () => S.items.filter(a => a.kind === 'sent' && a.status === 'on its way');
  const cap = t => { t = String(t || ''); return t.charAt(0).toUpperCase() + t.slice(1); };
  // the balance in two parts, the whole GOOSE big and four decimals small. Anything that is not plain digits is "?".
  // Before anyone told one: no number, a 0 would be a wrong one.
  const balNum = (k, min, max) => S.bal ? fmt(S.bal[k], min, max) : '–';
  const balParts = () => { if (!S.bal) return ['–', '']; const m = /^(\d+)(?:\.(\d+))?$/.exec(String(S.bal.balance_goose).trim()); return m ? [grp(m[1]), '.' + ((m[2] || '') + '0000').slice(0, 4)] : ['?', '']; };
  V.wallet = () => head('Wallet', 'Everything he has brought back so far.', upHome()) + `<div class="page home">
      <div class="warn" id="w-node" role="status" hidden><b data-b="w-node-h"></b><span data-b="w-node-t"></span><span><button class="link" data-act="node-help">What you can do</button></span></div>
      <div class="hero">
        <section class="bal" aria-label="Your balance">
          <div class="amtbox"><p class="eyebrow">Available<span class="src" data-b="src"></span></p>
            <div class="amt" id="w-bal"><span class="i" data-b="bal-i"></span><span class="f" data-b="bal-f"></span><small>GOOSE</small></div></div>
          <p class="today" id="w-pend" hidden><span class="numchip" data-b="pend-n"></span><span data-b="pend-s"></span></p>
          <div class="srcbar empty" id="w-bar" aria-hidden="true"><i class="k" hidden></i><i class="m" hidden></i><i class="y" hidden></i></div>
          <div class="srcl"><span><i class="sq k"></i><b data-b="bal-sp"></b> to spend</span><span><i class="sq m"></i><b data-b="drip"></b> unlocking</span><span><i class="sq y"></i><b data-b="held"></b> in the science vault</span></div>
          <div class="btns acts-hm"><button class="btn go" data-act="send">${A.glyph('send')}Send</button><button class="btn" data-act="receive">${A.glyph('recv')}Receive</button><button class="btn" data-act="copy-addr" title="${esc(S.info.address || '')}">Copy address</button></div>
        </section>
        <section class="card key run" id="w-run" aria-label="Mining and science now">
          <div class="band"><div class="scene" id="w-scene">${A.homeScene()}</div><h2 class="state"><i class="pulse"></i><span data-b="run-t"></span></h2></div>
          <div class="lines">
            <p class="line"><i class="sq" id="w-mdot"></i><b data-b="min-t"></b> <span data-b="min-s"></span></p>
            <p class="line"><i id="w-sdot"></i><b data-b="sci-t"></b> <span data-b="sci-s"></span></p>
          </div>
        </section>
      </div>
      <div class="tiles">
        <div class="card tile" id="w-drip"><span class="eyebrow">Unlocking<span class="src" data-b="t-src"></span></span><b data-b="t-drip"></b></div>
        <div class="card tile" id="w-held"><span class="eyebrow">Science vault<span class="src" data-b="t-src"></span></span><b data-b="t-held"></b></div>
        <div class="card tile" id="w-day"><span class="eyebrow">Earned today</span><b data-b="t-day"></b></div>
        <div class="card tile" id="w-min"><span class="eyebrow">Miner</span><b data-b="t-min"></b></div>
      </div>
      <section class="card act" aria-label="Activity"><h3>Activity<button class="link" data-act="activity">See all <span>→</span></button></h3><div class="warn" id="w-act-note" role="status" hidden></div><div class="feed" id="w-feed"></div></section>
    </div>`;
  // the big number takes the room it has: a long balance gets smaller instead of running out of its column
  function fitBal() {
    const a = $('#w-bal'); if (!a) return;
    const [i] = balParts(), box = a.parentElement.clientWidth;
    a.style.fontSize = Math.max(30, Math.min(56, Math.floor((box - 110) / (i.length * .56 + 1.4)))) + 'px';
  }
  // Mining brings up to three payouts for one block (the block reward, the goose pool, the science vault). They are one
  // line a block with the total; its breakdown opens under it. A send, or a receipt from another wallet (its id opens the
  // Explorer), is always its own line.
  const isReward = a => a.height != null && (a.kind === 'mined' || a.kind === 'pool' || a.kind === 'vault');
  // a receipt whose sender the wallet could not read joins a block's line only when a payout shares its block
  const isPayout = (a, heights) => isReward(a) || (a.height != null && a.kind === 'received' && !actGo(a) && !a.other && heights.has(int(a.height)));
  function actEntries(list, merge = true) {
    const out = [], at = new Map(), heights = new Set(list.filter(isReward).map(a => int(a.height)));
    for (const a of list) {
      if (!isPayout(a, heights)) { out.push({ a }); continue; }
      const h = int(a.height); let g = at.get(h);
      if (!g) { g = { h, items: [], base: 0n, time: a.time, a: a }; at.set(h, g); out.push(g); }
      g.items.push(a); g.base += toBase(a.amount_goose); if (int(a.time) > int(g.time)) g.time = a.time;
    }
    const blocks = out.map(e => e.items && e.items.length === 1 ? { a: e.items[0] } : e);
    // a stretch of payout lines in a row (no send or receipt from another wallet between them) is one summary line
    if (!merge) return blocks;
    const res = [], member = e => e.items || isPayout(e.a, heights);
    for (let i = 0; i < blocks.length;) {
      if (!member(blocks[i])) { res.push(blocks[i++]); continue; }
      let j = i; while (j < blocks.length && member(blocks[j])) j++;
      const part = blocks.slice(i, j); i = j;
      if (part.length < 2) { res.push(part[0]); continue; }
      const hs = part.map(e => int(e.items ? e.h : e.a.height)), run = { run: true, key: 'r' + Math.min(...hs) + '-' + Math.max(...hs), part, hi: Math.max(...hs), lo: Math.min(...hs), base: 0n, time: 0, items: [] };
      for (const e of part) { run.base += e.items ? e.base : toBase(e.a.amount_goose); run.items.push(...(e.items || [e.a])); const t = int(e.items ? e.time : e.a.time); if (t > run.time) run.time = t; }
      res.push(run);
    }
    return res;
  }
  const payLabel = a => a.kind === 'pool' ? 'Goose pool payout' : a.kind === 'vault' ? 'Science vault release' : a.kind === 'received' ? 'Received' : 'Block reward';
  const grpOpen = h => !!(S.actOpen && S.actOpen.has(h));
  // a run is open while a height remembered at its click lies in it: new payouts and the oldest lines falling off the
  // end of the list (the wallet keeps 200) move its ends, so its own key changes, but the remembered block stays inside
  const runHits = (lo, hi) => S.actOpen ? [...S.actOpen].filter(k => typeof k === 'string' && /^r\d+$/.test(k) && +k.slice(1) >= lo && +k.slice(1) <= hi) : [];
  const runOpen = g => runHits(g.lo, g.hi).length > 0;
  const runHead = (g, cls, tail) => `<button type="button" class="${cls} grp${runOpen(g) ? ' open' : ''}${g.items.some(x => x._new) ? ' new' : ''}" data-act="act-grp" data-h="${g.key}" aria-expanded="${runOpen(g)}"><i${cls === 'row' ? ' class="dot"' : ''} style="--c:var(--clay)"></i><span class="l"><b>Mining payouts</b><span>${g.part.length} blocks · ${esc(num(g.lo))} to ${esc(num(g.hi))}</span></span>${tail(g)}</button>`;
  const runSub = (g, cls) => runOpen(g) ? `<div class="gsub">${g.part.map(e => { const a = e.items ? null : e.a, h = e.items ? e.h : int(a.height), b = e.items ? e.base : toBase(a.amount_goose), c = a ? kindC(a) : 'var(--clay)';
    return `<div class="${cls}"><i${cls === 'row' ? ' class="dot"' : ''} style="--c:${c}"></i><div class="l"><b>${esc(a ? payLabel(a) : 'Block payouts')}</b><span style="margin-left:.6em">in block ${esc(num(h))}</span></div><div class="r">${cls === 'row' ? '+' + esc(amtW(b)) + '<span>GOOSE</span>' : `<span class="amt-s">+${esc(amtW(b))}</span><span class="when"></span>`}</div></div>`; }).join('')}</div>` : '';
  const grpHead = (g, cls, tail) => `<button type="button" class="${cls} grp${grpOpen(g.h) ? ' open' : ''}${g.items.some(x => x._new) ? ' new' : ''}" data-act="act-grp" data-h="${g.h}" aria-expanded="${grpOpen(g.h)}"><i${cls === 'row' ? ' class="dot"' : ''} style="--c:var(--clay)"></i><span class="l"><b>Block payouts</b><span>in block ${esc(num(g.h))} · ${g.items.length} payouts</span></span>${tail(g)}</button>`;
  const grpSub = (g, cls) => grpOpen(g.h) ? `<div class="gsub">${g.items.map(a => `<div class="${cls}"><i${cls === 'row' ? ' class="dot"' : ''} style="--c:${kindC(a)}"></i><div class="l"><b>${esc(payLabel(a))}</b></div><div class="r">${cls === 'row' ? actAmt(a) + '<span>GOOSE</span>' : `<span class="amt-s">${actAmt(a)}</span><span class="when"></span>`}</div></div>`).join('')}</div>` : '';
  const feedHTML = n => S.items.length ? actEntries(S.items).slice(0, n).map(e => e.run ? runHead(e, 'item', g => `<span class="r"><span class="amt-s">+${esc(amtW(g.base))}</span><span class="when">${esc(ago(g.time))}</span></span>`) + runSub(e, 'item') : e.items ? grpHead(e, 'item', g => `<span class="r"><span class="amt-s">+${esc(amtW(g.base))}</span><span class="when">${esc(ago(g.time))}</span></span>`) + grpSub(e, 'item') : (a => `<div class="item${a._new ? ' new' : ''}${actNo(a)}"><i style="--c:${kindC(a)}"></i><div class="l"><b>${actTitle(a)}</b><span>${actStatus(a, true)}</span></div><div class="r"><span class="amt-s">${actAmt(a)}</span><span class="when">${actAgo(a)}</span></div></div>`)(e.a)).join('')
    : '<p class="none">Nothing yet. GOOSE you mine, receive or send shows up here.</p>';
  // what mining, the pool and the science vault brought in since local midnight, as far as the activity list goes back
  const earnedToday = () => { const d = new Date(); d.setHours(0, 0, 0, 0); const t0 = d.getTime() / 1000;
    return S.items.reduce((n, a) => (a.kind === 'mined' || a.kind === 'pool' || a.kind === 'vault') && int(a.time) >= t0 ? n + toBase(a.amount_goose) : n, 0n); };
  // The status card: what this PC is doing now, in two lines. It only shows: mining and science are switched in the
  // bar at the bottom, and nothing on this tab ever turns science on.
  function paintRun() {
    const card = $('#w-run'); if (!card) return;
    const m = S.mining, s = S.sci, st = s ? sciState(s) : '', mining = !!m && m.on && m.state === 'mining', sci = st === 'run', [v, u] = hashParts(m && m.on ? m.hashrate : 0), p = sciProg();
    card.classList.toggle('on', mining || sci); card.classList.toggle('sci', sci);
    put('run-t', !m ? 'Looking…' : mining && sci ? 'Both running' : mining ? 'Mining' : sci ? 'Science running' : m.on ? 'Getting ready' : 'Resting');
    $('#w-mdot').className = 'sq' + (mining ? ' c' : m && m.on ? ' y' : '');
    put('min-t', !m ? 'Asking the miner…' : mining ? `Mining ${v} ${u}` : m.on ? cap(m.state) : 'Mining is stopped');
    put('min-s', m && m.on ? `${m.threads} of ${m.max_threads} threads` : '');
    $('#w-sdot').className = { run: 'm', idle: 'm', paused: 'y' }[st] || '';
    put('sci-t', !s ? 'Asking the science client…' : { run: 'Science running', idle: 'Science is on', paused: 'Science is paused', off: 'Science is off' }[st]);
    put('sci-s', !s ? '' : st === 'off' ? unsure(s, '') : st === 'paused' ? (s.stop_unsure ? s.note : sciUntil(s)) : s.boinc !== 'connected' ? cap(s.boinc) : p != null ? `task ${Math.round(p * 100)}%` : st === 'run' ? '' : 'no task right now');
    put('t-min', !m ? '…' : mining ? 'Running' : m.on ? 'Waiting' : 'Stopped'); $('#w-min').classList.toggle('zero', !mining);
  }
  function paintWallet() {
    if (S.tab !== 'wallet' || !$('#w-bal')) return;
    const b = S.bal || {}, [i, f] = balParts(), w = src();
    put('bal-i', i); put('bal-f', f); fitBal();
    put('src', w ? ' · ' + w : S.bal ? '' : nodeDown() ? ' · waits for your node' : ' · counting your GOOSE…'); put('t-src', mini() ? w : '');   // light mode: the two balance tiles say so too
    const parts = [toBase(b.balance_goose), toBase(b.dripping_goose), toBase(b.held_goose)], all = parts[0] + parts[1] + parts[2], bar = $('#w-bar');
    put('bal-sp', balNum('balance_goose')); put('drip', balNum('dripping_goose')); put('held', balNum('held_goose'));
    bar.classList.toggle('empty', all === 0n);
    parts.forEach((p, k) => { const seg = bar.children[k]; seg.hidden = p === 0n; seg.style.flexGrow = all > 0n ? String(Number(p * 10000n / all)) : '0'; });
    const day = earnedToday(); put('t-drip', balNum('dripping_goose', 2, 2)); put('t-held', balNum('held_goose', 2, 2)); put('t-day', '+' + fmt(fromBase(day), 2, 2));
    $('#w-drip').classList.toggle('zero', parts[1] === 0n); $('#w-held').classList.toggle('zero', parts[2] === 0n); $('#w-day').classList.toggle('zero', day === 0n);
    const p = pending(); $('#w-pend').hidden = !p.length;
    if (p.length) { put('pend-n', '−' + fmt(fromBase(p.reduce((n, a) => n + toBase(a.amount_goose), 0n)))); put('pend-s', (p.length === 1 ? 'on its way' : `on its way in ${p.length} sends`) + ', lands in the next block'); }
    // one line a row: the card scrolls inside (a phone shows seven), and "See all" has every line
    const fd = $('#w-feed'), h = feedHTML(30); if (fd.dataset.h !== h) { fd.dataset.h = h; fd.innerHTML = h; }
    // something was wrong with the activity file (wallet.activity's notice): one line, the wallet works on
    const an = $('#w-act-note'); if (an && an.textContent !== (S.actNote || '')) { an.textContent = S.actNote || ''; an.hidden = !S.actNote; }
    S.items.forEach(a => { delete a._new; });
    const ar = $('#act-rows'); if (ar) { const f = actRows(); if (ar.dataset.h !== f) { ar.dataset.h = f; ar.innerHTML = f; } }
    paintRun();
  }
  WIRE.wallet = () => { paintUpHome(); paintNode(); paintWallet(); pullWallet(); pullScience(); if (document.fonts && document.fonts.ready) document.fonts.ready.then(fitBal); every(() => { if (!wPulling) paintWallet(); }, 20000); every(pullScience, 30000); };

  // the filter on the "See all" sheet: one pick at a time; a line that came in while the wallet was closed counts as received
  const ACT_F = [['all', 'All'], ['received', 'Received'], ['sent', 'Sent'], ['mined', 'Mined'], ['pool', 'Pool'], ['vault', 'Vault']];
  const actFits = a => S.actF === 'all' || (S.actF === 'received' ? a.kind === 'received' || a.kind === 'closed' : a.kind === S.actF);
  const actFilterHTML = () => `<div class="filt" role="group" aria-label="Show">${ACT_F.map(([k, w]) => `<button type="button" class="fbtn" data-act="act-filter" data-f="${k}" aria-pressed="${S.actF === k}">${w}</button>`).join('')}</div>`;
  const actRows = () => { const list = S.items.filter(actFits); return list.length ? actEntries(list, S.actF === 'all').map(e => e.run ? runHead(e, 'row', g => `<span class="r">+${esc(amtW(g.base))}<span>GOOSE · ${esc(ago(g.time))}</span></span>`) + runSub(e, 'row') : e.items ? grpHead(e, 'row', g => `<span class="r">+${esc(amtW(g.base))}<span>GOOSE · ${esc(ago(g.time))}</span></span>`) + grpSub(e, 'row') : (a => `<div class="row${actNo(a)}"><i class="dot" style="--c:${kindC(a)}"></i><div class="l"><b>${actTitle(a)}</b><span>${actStatus(a)} · ${actAgo(a)}</span></div><div class="r">${actAmt(a)}<span>GOOSE</span></div></div>`)(e.a)).join('') : S.items.length ? `<p>No ${esc(ACT_F.find(f => f[0] === S.actF)[1].toLowerCase())} lines yet.</p>` : '<p>Nothing yet. GOOSE you mine, receive or send shows up here.</p>'; };
  const ACT = Object.create(null), FORMS = Object.create(null), IN = Object.create(null), CH = Object.create(null);
  ACT.close = closeSheet;
  ACT.lang = () => {
    const now = I18N.code(), miss = I18N.missing() ? `<p class="warn">${esc(I18N.fontHelp())}</p>` : '';
    openSheet('Language', `<div class="choices lang-list" translate="no">${I18N.list().map(([c, n]) => `<button type="button" class="choice${c === now ? ' go' : ''}" data-act="lang-pick" data-lang="${esc(c)}" lang="${esc(c)}" aria-pressed="${c === now}"><b>${esc(n)}</b></button>`).join('')}</div>${miss}<p class="err" id="lang-err" role="alert"></p>`);
  };
  // the choice is saved first, then the screens start again in it (the wallet itself keeps running: nothing stops)
  ACT['lang-pick'] = async t => {
    const c = t.dataset.lang; if (c === I18N.code()) { closeSheet(); return; }
    try { await call('settings.set', { language: c }); location.reload(); } catch (e) { const er = $('#lang-err'); if (er) er.textContent = dot(e.message); }
  };
  ACT['act-grp'] = t => { const h = /^r/.test(t.dataset.h) ? t.dataset.h : int(t.dataset.h), o = S.actOpen || (S.actOpen = new Set()), box = t.closest('#act-rows, #w-feed');
    if (typeof h === 'string') { const [lo, hi] = h.slice(1).split('-').map(Number), hit = runHits(lo, hi); if (hit.length) hit.forEach(k => o.delete(k)); else o.add('r' + hi); }
    else if (!o.delete(h)) o.add(h);
    const fd = $('#w-feed'); if (fd) { const f = feedHTML(30); fd.dataset.h = f; fd.innerHTML = f; } const ar = $('#act-rows'); if (ar) { const f = actRows(); ar.dataset.h = f; ar.innerHTML = f; }
    const k = box && $(`[data-act="act-grp"][data-h="${h}"]`, box.id === 'act-rows' ? $('#act-rows') : $('#w-feed')); if (k) k.focus({ preventScroll: true }); };
  ACT['act-open'] = t => { closeSheet(true); location.hash = t.getAttribute('href').slice(1); };
  ACT.link = async t => { const url = link(t.dataset.link); if (!url) return; try { await call('app.open_link', { url }); toast('Opened in your browser', t.textContent, 4000, 'calm'); } catch (e) { oops(e); } };
  ACT['act-filter'] = t => { S.actF = t.dataset.f; document.querySelectorAll('.filt .fbtn').forEach(b => b.setAttribute('aria-pressed', String(b.dataset.f === S.actF))); $('#act-rows').innerHTML = actRows(); };
  ACT.activity = () => { S.actF = 'all'; openSheet('Activity', `<p>Everything that reached or left your wallet, newest first.</p>${S.actNote ? `<div class="warn" role="status">${esc(S.actNote)}</div>` : ''}${actFilterHTML()}<div class="rows" id="act-rows">${actRows()}</div>
    <p class="eyebrow">Not spendable yet${src() ? ' · ' + esc(src()) : ''}</p><div class="rows"><div class="row"><i class="dot" style="--c:var(--yolk)"></i><div class="l"><b>In the science vault</b><span>released after its hold</span></div><div class="r" data-b="held">${balNum('held_goose')}</div></div><div class="row"><i class="dot" style="--c:var(--mint)"></i><div class="l"><b>Unlocking for you</b><span>a little more in every block</span></div><div class="r" data-b="drip">${balNum('dripping_goose')}</div></div></div>${link('explorer') ? `<p>Every block and every send is public. ${linkBtn('explorer', 'Open the chain explorer', 'link')}</p>` : ''}`); };
  ACT['copy-addr'] = t => copyText(S.info.address || '', t);
  // the QR code is the plain address, drawn by the wallet itself (qr.js): no network, nothing leaves the page
  const qrPic = a => { const q = window.GOOSE_QR && window.GOOSE_QR.svg(a, 'QR code of your address'); return q ? `<div class="qrbox">${q}</div>` : ''; };
  ACT.receive = () => openSheet('Receive', `<p>Anyone can send GOOSE to this address. Give it to them as it is, or let a phone scan the code.</p>${qrPic(S.info.address || '')}<span class="lab">Your address</span><div class="addr">${esc(S.info.address)}</div><div class="btns"><button class="btn go big grow" data-act="copy-addr" data-focus>Copy address</button></div><p>It shows up under Activity as soon as it is in a block.</p>`);

  /* ---- send, in three steps: the amount and the address, one more look, done. The wallet checks the address and
     gives the quote; the last step waits for a held button, and for a switch when the address is the burn address
     or the goose pool's account, or when the fee is very high. ---- */
  const SEND = { to: '', addr: null, amt: '', quote: null, seq: 0, qseq: 0 };
  const TO_HINT = 'A goose address starts with goose1.', RES_HINT = 'This is not a person\'s address.';
  const OWN_HINT = 'That is your own address. You cannot send GOOSE to yourself.';
  const RES_YES = { burn: 'Yes, send to the burn address', pool: 'Yes, send to the goose pool\'s account' };
  const amtOk = s => /^\d+(\.\d{1,8})?$/.test(s) && toBase(s) > 0n;
  // the amount with a point: a keypad with only a comma types 0,5. A comma before exactly three digits (1,000) is never guessed: null
  const amtText = s => { s = s.trim(); return /,\d{3}$/.test(s) ? null : s.replace(',', '.'); };
  const dots = n => `<div class="stepdots" role="img" aria-label="Step ${n} of 3">${[1, 2, 3].map(i => `<i${i === n ? ' class="on"' : ''}></i>`).join('')}</div>`;
  const qRow = (k, v, sub = '', cls = '') => `<div class="row${cls}"><div class="l"><b>${k}</b>${sub ? `<span>${sub}</span>` : ''}</div><div class="r">${v}</div></div>`;
  const quoteRows = q => qRow('Network fee', esc(q.fee_goose) + ' GOOSE', 'goes to the chain, not to this wallet') + qRow('Total', esc(q.total_goose) + ' GOOSE', '', ' total');
  function sendForm() {
    sheetBody(`<form data-form="send-review" novalidate>
      <label class="lab" for="s-amt">Amount</label>
      <div class="amtwrap"><input class="amount" id="s-amt" inputmode="decimal" placeholder="0.00" autocomplete="off" spellcheck="false" aria-describedby="s-amt-msg" value="${esc(SEND.amt)}"><span class="unit">GOOSE</span></div>
      <p class="hint" id="s-amt-msg" aria-live="polite"></p>
      <label class="lab" for="s-to">To</label><input class="field mono" id="s-to" placeholder="goose1…" autocomplete="off" autocapitalize="none" spellcheck="false" aria-describedby="s-to-msg" value="${esc(SEND.to)}">
      <p class="hint" id="s-to-msg" aria-live="polite">${TO_HINT}</p>
      <p class="hint"><button type="button" class="link" data-act="send-book">Pick from the address book</button></p>
      <div class="rows" id="s-quote" hidden></div>
      <button class="btn go big" id="s-review" disabled>Review</button></form>${dots(1)}`);
    sendAmtHint(); if (SEND.to) checkTo(); $(SEND.amt && !SEND.to ? '#s-to' : '#s-amt').focus();
  }
  const sendAmtHint = (bad) => { const m = $('#s-amt-msg'); if (!m) return; m.className = 'hint' + (bad ? ' bad' : ''); m.textContent = bad || (S.bal ? `You can spend ${fmt(S.bal.spendable_goose || S.bal.balance_goose, 2, 8)} GOOSE, ${src()}.` : ''); };
  ACT.send = async () => { Object.assign(SEND, { to: '', addr: null, amt: '', quote: null, qfor: null }); await bkLoad(); openSheet('Send', ''); sendForm(); };
  async function checkTo() {
    const seq = ++SEND.seq, to = SEND.to.trim(), f = $('#s-to'), m = $('#s-to-msg'); SEND.addr = null; SEND.quote = null; sendGate();
    if (!to) { m.textContent = TO_HINT; m.className = 'hint'; f.classList.remove('good', 'bad'); return; }
    try { const r = await call('wallet.check_address', { to }); if (seq !== SEND.seq) return;
      if (r.own) { m.textContent = OWN_HINT; m.className = 'hint bad'; f.classList.add('bad'); f.classList.remove('good'); return; }
      SEND.addr = r.address; f.classList.remove('bad');
      // the burn and the pool address are real addresses the chain takes: the wallet's words say where the GOOSE goes, nothing is blocked
      if (r.reserved) { m.textContent = r.reserved_warning || RES_HINT; m.className = 'hint warn'; f.classList.remove('good'); }
      else { const nm = bkName(r.address); m.textContent = nm ? `That is ${nm}. The spelling checks out.` : 'That is a goose address. The spelling checks out.'; m.className = 'hint ok'; f.classList.add('good'); }
      quoteNow(); }
    catch (e) { if (seq !== SEND.seq) return; m.textContent = e.message; m.className = 'hint bad'; f.classList.add('bad'); f.classList.remove('good'); }
  }
  async function quoteNow() {
    const seq = ++SEND.qseq, amt = amtText(SEND.amt); SEND.quote = null; sendGate();
    if (amt === null) return sendAmtHint('That comma can be read two ways. For thousands leave it out; for decimals add a zero at the end.');
    if (amt && !amtOk(amt)) return sendAmtHint('Type an amount like 2.5, with at most 8 decimals.');
    sendAmtHint(); if (!SEND.addr || !amt) return;
    try { const q = await call('wallet.quote', { to: SEND.addr, amount: amt }); if (seq !== SEND.qseq) return; SEND.quote = q; SEND.qfor = { to: SEND.addr, amt }; if (!q.enough) sendAmtHint(q.why || 'That is more than you can spend.'); }
    catch (e) { if (seq !== SEND.qseq) return; sendAmtHint(e.message); }
    sendGate();
  }
  function sendGate() { const q = SEND.quote, box = $('#s-quote'), b = $('#s-review'); if (!b) return; box.hidden = !q; if (q) box.innerHTML = quoteRows(q); b.disabled = !quoteFits(); }
  const checkToSoon = debounce(checkTo, 350), quoteSoon = debounce(quoteNow, 350);
  // typing drops any answer still on its way for the old text (the counters), so an old quote can never come back
  IN['s-to'] = t => { SEND.to = t.value; SEND.seq++; SEND.qseq++; SEND.addr = null; SEND.quote = null; sendGate(); checkToSoon(); };
  IN['s-amt'] = t => { SEND.amt = t.value; SEND.qseq++; SEND.quote = null; sendGate(); quoteSoon(); };
  // the quote on the screen is for exactly this address and this amount
  const quoteFits = () => { const q = SEND.quote, f = SEND.qfor; return !!(q && q.enough && SEND.addr && f && f.to === SEND.addr && f.amt === amtText(SEND.amt)); };
  FORMS['send-review'] = () => { const q = SEND.quote; if (!quoteFits()) return;
    const secs = int(S.chain && S.chain.block_seconds) || 30, [ai, af] = esc(fmt(q.amount_goose, 4, 8)).split('.');
    sheetBody(`<p class="eyebrow center">You're sending</p>
      <div class="sending"><span class="i">${ai}</span>${af ? `<span class="f">.${af}</span>` : ''}<small>GOOSE</small></div>
      <span class="lab">To${bkName(SEND.addr) ? ` <span translate="no">· ${esc(bkName(SEND.addr))}</span>` : ''}</span><div class="addr">${esc(SEND.addr)}</div>
      ${q.reserved ? `<div class="warn"><b>${esc(q.reserved_warning || RES_HINT)}</b><label class="sw-t"><input type="checkbox" id="s-res-ok"><span>${esc(RES_YES[q.reserved] || 'Yes, send to this address')}</span></label></div>` : ''}
      <div class="rows">${qRow('Arrives', `next block, about ${secs} seconds`)}${quoteRows(q)}</div>
      ${q.fee_high ? `<div class="warn"><b>This fee is over 100 times the smallest fee.</b><p>You would pay ${esc(fmt(q.fee_goose, 0, 8))} GOOSE just to send. Go back if that is not what you want.</p><label class="sw-t"><input type="checkbox" id="s-fee-ok"><span>Yes, send with this high fee</span></label></div>` : ''}
      ${q.maybe_paid ? `<div class="warn"><b>${esc(q.maybe_paid)}</b><label class="sw-t"><input type="checkbox" id="s-again-ok"><span>Yes, I checked: send it</span></label></div>` : ''}
      <p class="err" id="s-err" role="alert"></p>
      <div class="btns"><button class="btn big" data-act="send-back">Back</button><button class="btn go big grow hold" id="s-now" data-hold="send-now" aria-describedby="s-hold-hint"${q.fee_high || q.reserved || q.maybe_paid ? ' disabled' : ''}><span class="fill" aria-hidden="true"></span><span class="hl">${A.glyph('send')}<span id="s-now-l">Hold to send</span></span></button></div>
      <p class="hint center" id="s-hold-hint" style="margin:0">Press and hold for a moment. The Enter key works too.</p>
      <p class="center strong">Once it is in a block it cannot be undone.</p>${dots(2)}`);
    const f = $('#s-res-ok') || $('#s-fee-ok') || $('#s-again-ok') || $('#s-now'); if (f) f.focus(); };
  // Send wakes up only when every switch on this screen is on (a high fee, a burn or pool address, a refused send that may have landed)
  CH['s-fee-ok'] = CH['s-res-ok'] = CH['s-again-ok'] = () => { const b = $('#s-now'); if (b) b.disabled = $$('#s-fee-ok,#s-res-ok,#s-again-ok').some(x => !x.checked); };
  ACT['send-back'] = sendForm;
  ACT['send-now'] = async t => {
    if (!quoteFits()) return;   // what goes out is what the review screen showed
    const args = { to: SEND.qfor.to, amount: SEND.qfor.amt }, lab = $('#s-now-l');
    // a high fee goes out only after the person ticked the box on this very screen
    if (SEND.quote && SEND.quote.fee_high) { const ok = $('#s-fee-ok'); if (!ok || !ok.checked) return; args.fee_high_ok = true; }
    // the same for the burn or pool address: reserved_ok goes out only with its switch on
    if (SEND.quote && SEND.quote.reserved) { const ok = $('#s-res-ok'); if (!ok || !ok.checked) return; args.reserved_ok = true; }
    if (SEND.quote && SEND.quote.maybe_paid) { const ok = $('#s-again-ok'); if (!ok || !ok.checked) return; args.again_ok = true; }
    t.disabled = true; if (lab) lab.textContent = 'Signing…';
    try { const r = await call('wallet.send', args); if (r.id) S.pend.add(r.id);
      sheetBody(`<svg class="done" viewBox="0 0 84 84" aria-hidden="true"><circle class="d-sh" cx="46" cy="46" r="36"/><circle class="d-fc" cx="42" cy="42" r="36"/><path d="M27 43l10.5 10.5L58 31"/></svg><h2 class="center sent">Sent</h2><p class="center donetxt"><b>${esc(fmt(r.amount_goose || SEND.amt, 0, 8))} GOOSE</b> is ${esc(r.status || 'on its way')}. It lands in the next block. The goose honks when it does, and Activity shows the block.</p>${warnUL(r.warnings)}<div class="btns" style="justify-content:center"><button class="btn go big" data-act="close" data-focus>Done</button></div>${dots(3)}`);
      const d = $('.sheet [data-focus]'); if (d) d.focus();
      pullWallet(); }
    catch (e) { const m = $('#s-err'); if (m) m.textContent = e.message; if (t.isConnected) { t.disabled = false; if (lab) lab.textContent = 'Hold to send'; } }
  };
  /* ---- the address book: named goose addresses the wallet keeps in its data folder (contacts.list, contacts.save,
     contacts.delete). The wallet checks each address when it is saved. It is only a convenience: it never blocks an
     address or a send. From Settings it is managed; from Send a click on a row picks that address. ---- */
  const BK = { list: [], pick: false, edit: null, ask: null };
  const bkName = a => { const c = BK.list.find(x => x.address === a); return c ? c.name : ''; };
  async function bkLoad() { try { BK.list = (await call('contacts.list')).contacts || []; } catch (e) {} }
  const bkBack = () => { if (BK.pick) { openSheet('Send', ''); sendForm(); } else closeSheet(); };
  function bkShow(err = '') {
    const rows = BK.list.slice().sort((a, b) => a.name.localeCompare(b.name)).map(c => BK.ask === c.address
      ? `<div class="row"><div class="l"><b>Delete ${esc(c.name)}?</b><span>Only the saved name goes. The address and your GOOSE are not touched.</span></div><div class="r"><button class="btn sm" data-act="bk-keep">Keep</button> <button class="btn sm go" data-act="bk-del" data-a="${esc(c.address)}">Delete</button></div></div>`
      : BK.pick ? `<button class="row bk-pick" data-act="bk-pick" data-a="${esc(c.address)}"><span class="l"><b translate="no">${esc(c.name)}</b><span class="mono">${esc(shortA(c.address))}</span></span></button>`
      : `<div class="row"><div class="l"><b translate="no">${esc(c.name)}</b><span class="mono" title="${esc(c.address)}">${esc(shortA(c.address))}</span></div><div class="r"><button class="btn sm" data-act="bk-edit" data-a="${esc(c.address)}">Edit</button> <button class="btn sm" data-act="bk-ask" data-a="${esc(c.address)}">Delete</button></div></div>`).join('');
    sheetBody(`<p>${BK.pick ? 'Pick who to send to.' : 'Names for the addresses you use. Only this wallet keeps them.'}</p>
      ${rows ? `<div class="rows bk-rows">${rows}</div>` : '<p class="none">No saved addresses yet.</p>'}${err ? `<p class="hint bad" role="alert">${esc(err)}</p>` : ''}
      <div class="btns"><button class="btn go" data-act="bk-add" data-focus>Add an address</button>${BK.pick ? '<button class="btn" data-act="bk-back">Back</button>' : ''}</div>`);
  }
  function bkOpen(pick) { BK.pick = pick; BK.edit = null; BK.ask = null; openSheet('Address book', ''); bkLoad().then(bkShow); bkShow(); }
  ACT['bk-open'] = () => bkOpen(false);
  ACT['send-book'] = () => bkOpen(true);
  ACT['bk-back'] = bkBack;
  ACT['bk-keep'] = () => { BK.ask = null; bkShow(); };
  ACT['bk-ask'] = t => { BK.ask = t.dataset.a; bkShow(); };
  ACT['bk-pick'] = t => { SEND.to = t.dataset.a; SEND.addr = null; SEND.quote = null; openSheet('Send', ''); sendForm(); };
  function bkForm(c) {
    BK.edit = c;
    sheetBody(`<form data-form="bk-save" novalidate><label class="lab" for="bk-name">Name</label><input class="field" id="bk-name" maxlength="40" autocomplete="off" placeholder="Mum" value="${esc(c.name)}">
      <label class="lab" for="bk-addr">Address</label><input class="field mono" id="bk-addr" autocomplete="off" autocapitalize="none" spellcheck="false" placeholder="goose1…" value="${esc(c.address)}">
      <p class="hint bad" id="bk-err" role="alert"></p>
      <div class="btns"><button class="btn go" data-focus>Save</button><button type="button" class="btn" data-act="bk-cancel">Cancel</button></div></form>`);
    $('#bk-name').focus();
  }
  ACT['bk-add'] = () => bkForm({ name: '', address: '', was: null });
  ACT['bk-edit'] = t => { const c = BK.list.find(x => x.address === t.dataset.a); if (c) bkForm({ name: c.name, address: c.address, was: c.address }); };
  ACT['bk-cancel'] = () => { BK.edit = null; bkShow(); };
  FORMS['bk-save'] = async () => {
    const e = BK.edit, err = $('#bk-err'), b = $('.sheet form .go'); if (!e) return;
    const name = $('#bk-name').value, address = $('#bk-addr').value.trim(); err.textContent = ''; if (b) b.disabled = true;
    try { const r = await call('contacts.save', e.was ? { name, address, was: e.was } : { name, address }); BK.list = r.contacts || []; BK.edit = null; bkShow(); }
    catch (x) { err.textContent = x.message || 'The wallet could not save it.'; if (b) b.disabled = false; }
  };
  ACT['bk-del'] = async t => { let err = ''; try { BK.list = (await call('contacts.delete', { address: t.dataset.a })).contacts || []; } catch (e) { err = e.message || 'The wallet could not save it.'; await bkLoad(); } BK.ask = null; bkShow(err); };

  /* Hold to send: the button has to be held for a moment (mouse, finger, or the Enter or space key), so a slip never
     sends. Letting go, leaving the button or losing the keyboard stops it. A screen reader's own "activate" comes as a
     click with no press before it, and counts as the hold. */
  const HOLD = { el: null, t: 0, via: '', at: 0 }, HOLD_MS = 900;
  function holdEnd() { clearTimeout(HOLD.t); if (HOLD.el) HOLD.el.classList.remove('holding'); HOLD.el = null; }
  function holdFire(el) { holdEnd(); const fn = ACT[el.dataset.hold]; if (fn && el.isConnected && !el.disabled) fn(el); }
  function holdStart(el, via) {
    HOLD.at = Date.now(); if (HOLD.el || el.disabled) return;
    HOLD.el = el; HOLD.via = via; el.classList.add('holding'); HOLD.t = setTimeout(() => holdFire(el), HOLD_MS);
  }
  const holdBtn = e => e.target && e.target.closest ? e.target.closest('[data-hold]') : null;
  const holdKey = e => e.key === 'Enter' || e.key === ' ';
  document.addEventListener('pointerdown', e => { const t = holdBtn(e); if (t && e.button === 0) holdStart(t, 'p'); });
  ['pointerup', 'pointercancel'].forEach(ev => document.addEventListener(ev, () => { if (HOLD.via === 'p') holdEnd(); }));
  document.addEventListener('pointermove', e => { if (!HOLD.el || HOLD.via !== 'p') return; const r = HOLD.el.getBoundingClientRect(); if (e.clientX < r.left || e.clientX > r.right || e.clientY < r.top || e.clientY > r.bottom) holdEnd(); });
  document.addEventListener('pointerout', e => { if (HOLD.el && HOLD.via === 'p' && holdBtn(e) === HOLD.el && !HOLD.el.contains(e.relatedTarget)) holdEnd(); });
  document.addEventListener('keydown', e => { const t = holdKey(e) && holdBtn(e); if (!t) return; e.preventDefault(); if (!e.repeat) holdStart(t, 'k'); });
  document.addEventListener('keyup', e => { if (!holdKey(e) || !holdBtn(e)) return; e.preventDefault(); if (HOLD.via === 'k') holdEnd(); });
  document.addEventListener('focusout', e => { if (HOLD.el && e.target === HOLD.el) holdEnd(); });
  document.addEventListener('click', e => { const t = holdBtn(e); if (t && e.detail === 0 && Date.now() - HOLD.at > 1500) holdFire(t); });

  /* ================= MINE: the campus raid (the old wallet's Mine tab, ported) =================
     The scene is raid.js, one canvas. What it acts out is real: he runs while this PC mines, strolls while only GPU
     science runs, and stops to honk at every block the chain finds. Bites out of the campus are the science task's
     progress, when the wallet knows it. The two cards on the scene and the tape under them carry the numbers and
     the controls. Nothing on this tab turns GPU science on. */
  const PAYK = new Set(['mined', 'pool', 'vault']);   // what mining and science bring in
  const SES = { earned: 0n, paid: 0 };                // GOOSE they brought to this wallet since the app opened
  const MINE = { canvas: null, scene: null, rates: [], blocks: [], heights: null, prog: 0 };
  const rng = (cls, id, attrs) => `<div class="rng ${cls}"><span class="bar"></span><span class="fill"></span><input type="range" id="${id}" ${attrs}></div>`;
  const paintRng = el => { const lo = +el.min, hi = +el.max; el.parentElement.style.setProperty('--f', hi > lo ? String((el.value - lo) / (hi - lo)) : '1'); };
  const kv = (k, key) => `<div class="kv"><span>${k}</span><span class="v" data-b="${key}">…</span></div>`;
  // the newest blocks, as the screens saw them: the tip when the app opened, then every block event
  function noteBlock(h, t) {
    const B = MINE.blocks; h = int(h); if (!(h > 0) || (B.length && h <= B[0].h)) return;
    B.unshift({ h, t: t ? int(t) : Math.floor(Date.now() / 1000) }); if (B.length > 10) B.length = 10;
  }
  V.mine = () => {
    const m = S.mining || { threads: 1, max_threads: 1 };
    const tile = (k, key) => `<div class="mt"><p class="eyebrow" data-b="${key}-k">${k}</p><div class="mt-v" data-b="${key}">…</div><p class="mt-d" data-b="${key}-d"></p></div>`;
    return head('Mine', 'He is raiding the campus. You get paid.') + `<div class="page mineview" id="v-mine">
    <div class="mv-top">
      <section class="card sx-hero mv-hero" id="mv-hero" aria-labelledby="mv-head">
      <div class="raid" id="raid">
        <div class="raid-scene" id="raidScene">
          <div class="raid-key">
            <div class="key-links"><button class="link" id="mFull" data-act="mine-full" aria-pressed="false">Full view</button><button class="link" data-act="mine-real" aria-expanded="false" aria-controls="mReal">What am I looking at?</button></div>
            <div class="real" id="mReal" tabindex="0" role="note" hidden>
              <p><b>He runs</b> while this PC is mining and strolls while it is not. When the chain finds a block he stops and honks.</p>
              <p><b>The campus</b> takes a bite for every bit of this PC's Kessler task that is done, when the science client says how far it is.</p>
              <p><b>The pile by the sign</b> is what is set aside for this wallet in the science vault.</p>
              <p><b>Theatre only:</b> the scientists, the crumbs, the flying paper, what he carries and his nibbles. Proof of work has no progress to show.</p>
            </div>
          </div>
          <div id="mCallouts" aria-live="polite"></div>
        </div>
      </div>
        <div class="sx-now">
          <p class="eyebrow sx-eye"><i class="sx-live"></i>Right now on this PC's CPU</p>
          <h2 class="sx-head" id="mv-head" data-b="mv-head">Asking the miner</h2>
          <p class="sx-lede" data-b="mv-lede"></p>
        </div>
      </section>
      <section class="card mv-tiles" aria-label="Mining on this PC">
        <div class="mt mt-speed"><p class="eyebrow">Your speed</p><div class="mt-big" id="mRate"></div>
          <svg class="spark" id="mRateSpark" viewBox="0 0 300 46" preserveAspectRatio="none" aria-hidden="true"></svg><p class="mt-d" data-b="m-rl"></p></div>
        <div class="mt-grid">${tile('Shares this session', 'm-sh')}${tile('Blocks found', 'm-bl')}${tile('Earned this session', 'm-earn')}${tile('Mined today', 'm-day')}</div>
        <div class="mt-th"><label class="lvr-lbl" for="th"><span>CPU threads</span><b data-b="thk"></b></label>
          <div class="stepper"><button class="btn sm" data-act="th-dn" aria-label="One thread fewer">−</button>${rng('acc', 'th', `min="1" max="${Math.max(1, m.max_threads)}" step="1" value="${m.threads}" aria-label="CPU threads for mining"`)}<button class="btn sm" data-act="th-up" aria-label="One more thread">+</button></div></div>
      </section>
    </div>
    <section class="card sx-gpu" id="mv-ctl" aria-label="Mining controls">
      <div class="sx-rule sx-sw"><p class="eyebrow">Mining</p><h3 data-b="mv-st">…</h3><button class="btn big go" id="mv-btn" data-act="mine-toggle" disabled>Start mining</button><p class="mut" data-b="mv-sts"></p></div>
      <div class="sx-rule"><p class="eyebrow">Start with the wallet</p><label class="sw-t"><input type="checkbox" id="mv-start" disabled><span>Start mining when the wallet opens</span></label><p class="mut" data-b="mv-starts"></p></div>
      <div class="sx-rule span2"><p class="eyebrow">Where it mines</p><h3 data-b="mv-where">…</h3><span class="pill mv-url" data-b="mv-url" hidden></span><p class="mut"><span data-b="mv-wheres"></span> <button class="link" type="button" data-act="mv-pool-go">RandomX pool card</button></p></div>
    </section>
    <section class="card mv-net" aria-label="The chain">
      <div class="mv-stats">${tile('Block height', 'n-h')}${tile('Newest block', 'n-new')}${tile('Block time', 'n-bt')}${tile('Your part of the RandomX pool', 'n-you')}</div>
      <div class="tape" id="mTape" aria-label="Newest blocks"></div>
    </section>
    <section class="card mv-pool" aria-label="The RandomX pool">
      <h2><span>RandomX pool</span><span class="pill" data-b="p-name">…</span></h2>
      <div class="pa">
        <p class="eyebrow">RandomX pool address</p>
        <div class="lk-code"><span class="mono-wrap" data-b="pa-cur"></span><button type="button" class="btn sm" data-act="pa-copy" id="pa-copy">Copy</button></div>
        <form class="pa-form" data-form="pa" id="pa-form"><input class="field mono" id="pa-in" placeholder="https://pool.example.org" autocomplete="off" autocapitalize="none" spellcheck="false" aria-label="Goose pool address"><button class="btn">Save</button></form>
        <label class="sw-t" id="pa-solo-l"><input type="checkbox" id="pa-solo"><span>Mine solo</span></label>
        <p class="mut" id="pa-msg" role="status"></p>
      </div>
      <div class="mv-stats" id="mPool"></div>
      <div class="mv-mined"><p class="eyebrow">Mining brought this wallet</p><div class="mv-stats">${tile('Today', 'p-day')}${tile('This week', 'p-week')}${tile('All time', 'p-all')}</div>
        <p class="mut" data-b="p-src"></p></div>
      <p class="mv-open"><a class="link" href="#pool">Open the Pool tab</a></p>
    </section></div>`;
  };
  function spark(svg, vals, color) {
    if (!svg) return; if (vals.length < 2) { svg.innerHTML = ''; return; }
    const W = 300, H = 46, top = Math.max(...vals, 1e-9), step = W / (vals.length - 1);
    const d = vals.map((v, i) => (i ? 'L' : 'M') + (i * step).toFixed(1) + ' ' + (H - 4 - (v / top) * (H - 9)).toFixed(1)).join(' ');
    svg.innerHTML = `<path d="${d} L${W} ${H} L0 ${H}Z" fill="${color}" opacity=".16"/><path d="${d}" fill="none" stroke="${color}" stroke-width="2.5" stroke-linejoin="round" vector-effect="non-scaling-stroke"/>`;
  }
  // a note that floats up by the science vault's sign: "+0.0220 GOOSE", a goose pool payout
  function mineCallout(html, kind = '') {
    const box = $('#mCallouts'), sc = MINE.scene; if (!box || !sc || S.tab !== 'mine') return;
    const d = sc.dock(), el = document.createElement('div');
    el.className = 'callout ' + kind + (RM ? ' hold' : ''); el.innerHTML = html;
    el.style.left = Math.max(110, d[0]) + 'px'; el.style.top = d[1] - box.children.length * 40 + 'px';
    box.appendChild(el); setTimeout(() => el.remove(), 3200);
  }
  // GOOSE from mining or science reached this wallet (setItems saw new activity)
  function paidIn(kind, g) {
    SES.earned += g.base; SES.paid += g.n;
    const amt = '+' + esc(fmt(fromBase(g.base), 4, 4));
    mineCallout(kind === 'pool' ? `Goose pool payout ${amt} <small>GOOSE</small>` : kind === 'vault' ? `Science vault release ${amt} <small>GOOSE</small>` : `${amt} <small>GOOSE${g.h != null ? ' · block ' + num(g.h) : ''}</small>`, kind === 'mined' ? 'earned' : kind === 'pool' ? 'pool' : 'sci');
  }
  // what the scene acts out. The last progress the wallet told is kept while no task runs, so a pause never reads as a fresh task.
  function mineFeed() {
    const sc = MINE.scene; if (!sc) return;
    const m = S.mining, b = S.bal, p = sciProg(); if (p != null) MINE.prog = p;
    sc.setData({ ein: { running: sciRun(), progress: MINE.prog }, hash: { on: !!m && m.on && m.state === 'mining', rate: m ? m.hashrate : 0 },
      vault: { total: 0, held: b ? Number(b.held_goose) || 0 : 0, note: mini() ? 'reported by the pool' : 'released after its hold' }, unit: 'GOOSE' });
  }
  // the scene sits in a 360 px frame (less on a phone) or, in full view, over the whole window: tell it its size
  function mineLayout() { const sc = MINE.scene; if (!sc || S.tab !== 'mine' || !$('#raid')) return; sc.keepClear(null); sc.resize(); }
  // full view: nothing but the diorama, over the whole window. Esc or the link brings the page back.
  function mineFull(on) {
    const raid = $('#raid'); if (!raid || raid.classList.contains('full') === on) return;
    raid.classList.toggle('full', on); const b = $('#mFull'); b.textContent = on ? 'Exit full view' : 'Full view'; b.setAttribute('aria-pressed', String(on)); mineLayout();
  }
  ACT['mine-full'] = () => mineFull(!$('#raid').classList.contains('full'));
  ACT['mine-real'] = t => { const r = $('#mReal'), open = r.hidden; r.hidden = !open; t.setAttribute('aria-expanded', String(open)); };
  // the tape of the newest blocks. A block that paid this wallet shows what it paid, and the bar takes the colors of the pay.
  function mineTape() {
    const box = $('#mTape'); if (!box) return;
    const B = MINE.blocks, heights = B.map(b => b.h).join(','), fresh = MINE.heights != null && MINE.heights !== heights && B.length > 0; MINE.heights = heights;
    const cells = B.map((b, i) => { let base = 0n; const kinds = new Set();
      for (const a of S.items) if (a.height != null && int(a.height) === b.h && PAYK.has(a.kind)) { base += toBase(a.amount_goose); kinds.add(a.kind); }
      return `<div class="tcell${i === 0 && fresh ? ' new' : ''}"><span class="hd"><b class="h">${num(b.h)}</b><span class="t">${esc(ago(b.t))}</span></span>
        <span class="split">${[...kinds].map(k => `<i style="background:${KINDS.get(k)}"></i>`).join('')}</span>
        <span class="e${base > 0n ? '' : ' mutec'}">${base > 0n ? '+' + esc(fmt(fromBase(base), 4, 4)) : esc(clock(b.t))}</span></div>`; }).join('');
    const html = '<span class="tape-lbl">Blocks</span>' + cells + (B.length < 3 ? `<span class="tape-none">${B.length ? 'New blocks land here as the chain finds them.' : 'No blocks yet. They show up here as the chain finds them.'}</span>` : '');
    if (box.dataset.h !== html) { box.dataset.h = html; box.innerHTML = html; }
  }
  // GOOSE that mining brought in (mined blocks and goose pool payouts) since a time, as far as the activity list goes back
  const minedSince = t0 => S.items.reduce((n, a) => (a.kind === 'mined' || a.kind === 'pool') && int(a.time) >= t0 ? n + toBase(a.amount_goose) : n, 0n);
  const dayStart = (back = 0) => { const d = new Date(); d.setHours(0, 0, 0, 0); d.setDate(d.getDate() - back); return d.getTime() / 1000; };
  const g4 = b => '+' + fmt(fromBase(b), 4, 4);
  // the goose pool's own numbers (pool.stats): asked once a minute while the Mine tab is open
  async function pullPoolStats() {
    try { S.pstats = await call('pool.stats'); S.pErr = ''; } catch (e) { S.pErr = e.message || 'The goose pool is not answering.'; }
    S.pAt = Date.now(); mineUpd();
  }
  // the goose pool's address (settings.pool_url): readable and copyable, editable with the wallet's own node, and
  // "Mine solo" clears it. Light mode always has a pool, so there the address is only shown.
  const PA = { msg: '', bad: false };
  function mineAddr() {
    const s = S.settings, f = $('#pa-form'); if (!s || !f) return;
    const url = s.pool_url || '', own = !!S.info && !mini(), inp = $('#pa-in'), solo = $('#pa-solo');
    put('pa-cur', url || 'None: this wallet mines solo'); $('#pa-copy').hidden = !url;
    f.hidden = !own; $('#pa-solo-l').hidden = !own;
    if (document.activeElement !== inp && !PA.dirty) inp.value = url || PA.last || '';
    if (!PA.busy) solo.checked = !url;
    const m = $('#pa-msg'); m.className = PA.bad ? 'mut bad' : 'mut'; m.textContent = PA.msg || (own ? '' : !S.info ? '' : 'Light mode always mines for a goose pool. Turn on Run my own node in Settings to change it or mine solo.');
  }
  async function paSet(url, ok) {
    if (PA.busy) return; PA.busy = true; PA.bad = false; PA.msg = 'Saving…'; mineAddr();
    try { if (url) PA.last = url; else if (S.settings && S.settings.pool_url) PA.last = S.settings.pool_url;
      S.settings = tidySettings(await call('settings.set', { pool_url: url })); PA.dirty = false; PA.msg = ok(S.settings); PA.busy = false; await pullMining(); }
    catch (e) { PA.bad = true; PA.msg = e.message || 'The wallet could not change it.'; pullSettings(); }
    PA.busy = false; mineAddr(); }
  FORMS.pa = () => { const v = $('#pa-in').value.trim(); if (!v) { PA.bad = true; PA.msg = 'Type a goose pool address, or switch on Mine solo.'; mineAddr(); return; }
    paSet(v, () => 'Saved. Mining uses this RandomX pool.'); };
  CH['pa-solo'] = t => { if (t.checked) paSet('', () => 'Saved. This wallet mines solo.');
    else { const v = $('#pa-in').value.trim() || PA.last || ''; if (!v) { t.checked = true; PA.bad = true; PA.msg = 'Type a RandomX pool address first.'; mineAddr(); return; } paSet(v, () => 'Saved. Mining uses this RandomX pool.'); } };
  IN['pa-in'] = () => { PA.dirty = true; PA.msg = ''; PA.bad = false; };
  ACT['pa-copy'] = t => { const u = S.settings && S.settings.pool_url; if (u) copyText(u, t); };
  // GOOSE text of a whole number of base units from the pool (cut at 4 decimals, never rounded up)
  const nextGoose = b => fmt(fromBase(BigInt(Number.isFinite(Number(b)) ? Math.max(0, Math.floor(Number(b))) : 0)), 2, 4);
  // what this wallet would get of the next pool block now (its `cut` of what all miners get), as GOOSE text; null when
  // the pool does not say or this wallet is not in the pay window
  const nextCut = p => { const me = p && Array.isArray(p.list) ? p.list.find(r => r.you) : null; return me && typeof me.cut === 'number' && typeof p.miners_part === 'number' ? nextGoose(me.cut * p.miners_part) : null; };
  function minePool() {
    const p = S.pstats, m = S.mining, me = p && Array.isArray(p.list) ? p.list.find(r => r.you) : null, box = $('#mPool'); if (!box) return;
    const pct = f => Math.round(Math.min(1, Math.max(0, Number(f) || 0)) * 100) + '%';
    const st = (k, v, d) => `<div class="mt"><p class="eyebrow">${k}</p><div class="mt-v">${v}</div><p class="mt-d">${d}</p></div>`;
    put('p-name', m && m.mode === 'alone' ? 'not used: mining alone' : (m && m.pool) || 'the RandomX pool');
    const [hv, hu] = hashParts(p ? p.hashrate : 0);
    const html = !p ? `<p class="mut">${esc(S.pErr || 'Asking the goose pool…')}</p>`
      : st('Miners now', num(p.miners), `${num(p.miners_all_time)} ever`) + st('Pool speed', `${esc(hv)} <small>${hu}</small>`, S.pErr ? 'its last numbers' : 'all miners together')
      + st('Pay window', num(p.window_shares), 'newest shares') + st('Pool blocks', num(p.blocks.day), `today · ${num(p.blocks.all)} all time`)
      + st('Your shares today', me ? num(me.shares.day) : '0', me && p.shares.day ? (me.shares.day / p.shares.day * 100).toFixed(1) + '% of the pool\'s' : 'none today')
      + st('Your uptime', me ? pct(me.uptime.day) : '–', me ? pct(me.uptime.week) + ' over 7 days' : 'today') + st('Next pool block pays you', nextCut(p) != null ? nextCut(p) : '–', 'GOOSE, your part of a block');
    if (box.dataset.h !== html) { box.dataset.h = html; box.innerHTML = html; }
    put('p-day', g4(minedSince(dayStart()))); put('p-week', g4(minedSince(dayStart(6)))); put('p-all', g4(minedSince(0)));
    ['p-day', 'p-week', 'p-all'].forEach(k => put(k + '-d', 'GOOSE'));
    put('p-src', 'Mined blocks and goose pool payouts in this wallet\'s activity' + (src() ? ', ' + src() : '') + '.');
  }
  function mineUpd() {
    if (S.tab !== 'mine' || !$('#raid')) return;
    const m = S.mining, live = !!m && m.on && m.state === 'mining', [v, u] = hashParts(m && m.on ? m.hashrate : 0);
    mineAddr(); mineFeed();
    swap($('#mRate'), live ? `${esc(v)}<small>${u}</small>` : `<span class="word${m && m.on ? '' : ' nil'}">${!m ? '–' : m.on ? 'Waiting' : 'Stopped'}</span>`);
    put('m-rl', !m ? 'Asking the miner…' : live ? `${m.threads} of ${m.max_threads} CPU threads · last 10 minutes` : !m.on ? 'Mining is off. Start mining turns it on.'
      : m.state === 'pool not answering' ? 'The RandomX pool is not answering. Mining keeps trying.' : m.state === 'waiting for the chain' ? 'Waiting for the chain to catch up. Mining starts by itself.' : cap(m.state) + '.');
    spark($('#mRateSpark'), MINE.rates, 'var(--clay)');
    const alone = !!m && m.mode === 'alone';
    mineCtl(m, live, alone);
    put('m-sh', !m ? '…' : alone ? '–' : num(m.shares)); put('m-sh-d', !m ? '' : alone ? 'mining alone: no shares' : 'accepted by the RandomX pool');
    put('m-bl', !m ? '…' : num(m.blocks)); put('m-bl-d', alone ? 'found alone, this session' : 'alone only: the pool finds its own');
    put('m-earn', g4(SES.earned)); put('m-earn-d', SES.paid === 1 ? '1 payout reached you' : `${SES.paid} payouts reached you`);
    put('m-day', g4(minedSince(dayStart()))); put('m-day-d', 'GOOSE since midnight');
    if (m) { const r = $('#th'); r.max = Math.max(1, m.max_threads); if (document.activeElement !== r || Date.now() > S.thLock) r.value = m.threads; paintRng(r); put('thk', `${m.threads} of ${m.max_threads}`); }
    // the chain strip
    const B = MINE.blocks, top = B[0], h = tipHeight();
    put('n-h', h == null ? '…' : num(h)); put('n-h-d', S.chain && S.chain.synced === false ? 'catching up' : 'the chain\'s tip');
    put('n-new', top ? ago(top.t) : '–'); put('n-new-d', top ? 'block ' + num(top.h) : 'none seen yet');
    const span = B.length >= 3 ? (B[0].t - B[B.length - 1].t) / (B.length - 1) : null;
    put('n-bt', span != null ? Math.round(span) + ' s' : '–'); put('n-bt-d', `average of the last ${B.length >= 3 ? B.length : 'few'} blocks · aim ${S.chain ? S.chain.block_seconds : 30} s`);
    const ph = S.pstats ? Number(S.pstats.hashrate) : 0;
    put('n-you', live && !alone && ph > 0 ? Math.min(100, m.hashrate / ph * 100).toFixed(1) + '%' : '–'); put('n-you-d', alone ? 'not used: mining alone' : !live ? 'while this PC mines' : ph > 0 ? 'of the pool\'s speed' : 'asking the goose pool…');
    minePool(); mineTape();
  }
  const alonePick = s => s.open_alone && !!S.info && !S.info.protected;   // settings.get open_alone does nothing while the wallet has a password
  // the hero's caption and the controls band: the big Start / Stop (mining.set, as the bar's switch), start with the wallet, where it mines
  function mineCtl(m, live, alone) {
    const hero = $('#mv-hero'); if (!hero) return;
    const wait = !!m && m.on && !live, why = !m ? '' : m.state === 'pool not answering' ? 'The RandomX pool is not answering. Mining keeps trying.' : m.state === 'waiting for the chain' ? 'Waiting for the chain to catch up. Mining starts by itself.' : cap(m.state || 'starting') + '.';
    hero.classList.toggle('running', live); hero.classList.toggle('warn', wait);
    put('mv-head', !m ? 'Asking the miner' : live ? (alone ? 'Mining alone' : 'Mining for the RandomX pool') : m.on ? 'Mining, not hashing yet' : 'Mining is off');
    put('mv-lede', !m ? '' : live ? `Your CPU is hashing ${alone ? 'alone for the next block' : 'for the RandomX pool'}, and the goose is raiding the campus.` : m.on ? why : 'Press Start mining and the goose starts running laps.');
    const b = $('#mv-btn'); b.disabled = !m || S.mBusy; b.textContent = m && m.on ? 'Stop mining' : 'Start mining'; b.classList.toggle('ink', !!m && m.on); b.classList.toggle('go', !m || !m.on);
    put('mv-st', !m ? '…' : live ? 'On, mining now' : m.on ? 'On, waiting' : 'Off');
    put('mv-sts', !m ? 'Asking the miner…' : m.on ? `${m.threads} of ${m.max_threads} CPU threads. The bar below has the same switch.` : 'The bar below has the same switch.');
    const s = S.settings, sw = $('#mv-start'); sw.disabled = !s; if (s) sw.checked = !!s.start_mining;
    put('mv-starts', !s ? '' : alonePick(s) && !s.mining_waits ? 'The wallet opens and mines by itself each time it starts.' : s.start_mining && !s.mining_waits ? 'Mining starts by itself when the wallet opens.' : 'When the wallet opens, mining waits for you.');
    const url = s ? s.pool_url || '' : '', solo = alone || (!!s && !url), own = !!S.info && !mini(), u = $('[data-b="mv-url"]');
    put('mv-where', !s && !m ? '…' : solo ? 'Solo, on its own' : 'Goose pool'); u.hidden = solo || !url; put('mv-url', url.replace(/^https?:\/\//, '').replace(/\/$/, ''));
    put('mv-wheres', !S.info ? '' : own ? 'Change it, or mine solo, in the' : 'Light mode always mines for a goose pool. See the');
  }
  ACT['mv-pool-go'] = () => { const c = $('.mv-pool'); if (c) c.scrollIntoView({ block: 'start', behavior: RM ? 'auto' : 'smooth' }); };
  CH['mv-start'] = async t => { if (!S.settings) { t.checked = !t.checked; return; } await setSet({ start_mining: t.checked }); mineUpd(); };
  // the chain found a block: he stops and honks. Mining alone, ask at once whether it was this wallet's.
  function mineBlock() {
    if (MINE.scene) { mineFeed(); MINE.scene.block(); }
    const m = S.mining; if (m && m.on && m.mode === 'alone') pullMining(); else mineUpd();
  }
  const sendThreads = debounce(async () => { const m = S.mining; try { const r = await call('mining.set', { on: m.on, threads: m.threads }); S.thLock = 0; setMining(r); if (S.settings) S.settings.threads = S.mining.threads; } catch (e) { S.thLock = 0; oops(e); pullMining(); } }, 300);
  function setThreads(v) { const m = S.mining; if (!m || S.mBusy) return; v = Math.max(1, Math.min(m.max_threads, v | 0)); if (v === m.threads) return; S.thLock = Date.now() + 2500; m.threads = v; mineUpd(); rbPaint(); sendThreads(); }
  IN.th = t => setThreads(+t.value);
  ACT['th-dn'] = () => S.mining && setThreads(S.mining.threads - 1);
  ACT['th-up'] = () => S.mining && setThreads(S.mining.threads + 1);
  // Start / Stop on the Mine tab is grey while either switch waits for its answer. The answer is painted while S.mBusy
  // still holds, so paint once more after it lets go: a switch in the bar, an error, or a tab drawn again while it waited (#71).
  ACT['mine-toggle'] = async t => { const m = S.mining; if (!m || t.dataset.busy || S.mBusy) return; const on = t.getAttribute('role') === 'switch' ? t.getAttribute('aria-checked') === 'true' : m.on;
    sendThreads.cancel(); S.thLock = 0; S.mBusy = true; hold(t);
    try { if (S.tab === 'mine') mineUpd(); setMining(await call('mining.set', { on: !on, threads: m.threads })); } catch (e) { oops(e); }
    finally { S.mBusy = false; unhold(t); if (S.tab === 'mine') mineUpd(); if (S.settings && S.settings.mining_waits) pullSettings(); } }; // after a crash mining waits for the person (settings.get mining_waits): their start ends that
  WIRE.mine = () => {
    // one canvas and one scene for as long as the app runs: the campus keeps its bites and its eggs between visits
    if (!MINE.scene) {
      const c = MINE.canvas = document.createElement('canvas'); c.id = 'raidCanvas'; c.setAttribute('role', 'img');
      c.setAttribute('aria-label', 'A paper diorama of a research campus on an island. The goose runs laps round it with stolen equipment in his beak, chased by a crowd of tiny scientists, and takes bites out of the buildings.');
      MINE.scene = GOOSE_RAID.createRaid(c); MINE.scene.readColors(); MINE.scene.setLevel(RM ? 'still' : 'full');
    }
    const sc = MINE.scene; $('#raidScene').prepend(MINE.canvas); MINE.heights = null;
    mineUpd(); sc.setShown(true); mineLayout(); requestAnimationFrame(mineLayout);
    const ro = new ResizeObserver(mineLayout); [$('#stage'), $('#raidScene')].forEach(x => ro.observe(x));
    onLeave(() => { ro.disconnect(); sc.setShown(false); });
    pullMining(); pullScience(); if (!S.bal) pullWallet(); if (!S.settings) pullSettings();
    every(mineUpd, 5000); every(() => { if (Date.now() - S.miningAt > 5000) pullMining(); if (!S.settings) pullSettings(); }, 4000); every(pullScience, 15000);
    if (!S.pAt || Date.now() - S.pAt > 30000) pullPoolStats(); every(pullPoolStats, 60000);
  };

  /* ================= POOL: the whole goose pool, mining and science side by side (pool.js) ================= */
  const PX = { S, call, esc, num, shortA, ago, hashParts, head, every, onLeave, openSheet, pullScience, $, RM, goose: nextGoose, cut: nextCut };
  V.pool = () => GOOSE_POOL.view(PX);
  WIRE.pool = () => GOOSE_POOL.wire(PX);
  ACT['pool-miner'] = t => GOOSE_POOL.minerSheet(t);
  /* ================= LEADERBOARD: team 79's place on Kessler@Home and its climb (board.js) ================= */
  V.leaderboard = () => GOOSE_BOARD.view(PX);
  WIRE.leaderboard = () => GOOSE_BOARD.wire(PX);

  /* ================= SCIENCE: the old wallet's Science tab, ported =================
     The setup steps, the mint band (what the GPU does now, and what the science vault holds for this wallet), the GPU
     switch with its pause, and the list of science projects with the link to this wallet. The hard rules: nothing here
     turns science on by itself, a pause that runs out stays off, and signing in does not turn science on. */
  const sciState = s => !s ? 'off' : s.gpu === 'off' ? 'off' : s.gpu === 'paused' ? 'paused' : s.running ? 'run' : 'idle';
  const sciUntil = s => s.paused_until ? 'until ' + clock(s.paused_until) : '';
  const sciRun = () => sciState(S.sci) === 'run';
  const sciProg = () => { const s = S.sci; return s && s.progress != null && sciRun() ? s.progress : null; };
  // which of the four link states the card shows. A science_move event counts at once, before the next status says so.
  const lkState = s => S.moved != null ? 'move waiting' : s && LINKS.includes(s.link) ? s.link : 'none';
  const lkUser = s => S.moved != null && !(s && s.link === 'move waiting') ? S.moved : s ? s.user : null;
  // why GPU science rests, in the wallet's words. What the link has to say is on the link card.
  const sciSub = s => s && s.note && s.note !== s.link_note ? s.note : '';
  // a battery or heat hold (paused with no end time) goes on by itself: its note, not "it stays off"; and off or paused
  // while the BOINC on this PC did not take the wallet's stop: say so
  const sciHeld = s => !!s && s.gpu === 'paused' && !s.paused_until;
  // off, or paused by the person: the wallet reads no temperature then (#187), so "not readable" would be wrong
  const sciCold = s => !!s && s.temp_c == null && (s.gpu === 'off' || (s.gpu === 'paused' && !!s.paused_until));
  const unsure = (s, words) => s && s.note && (s.stop_unsure || sciHeld(s)) ? s.note : words;
  const CHECK = '<svg viewBox="0 0 12 12" aria-hidden="true"><path d="M2.5 6.4 5 8.8l4.6-5.6"/></svg>';
  const teamWords = s => `The GOOSECOIN team (team ${s.team})`;
  /* The setup steps. ok: true done, false to do, null nothing to do here. btn: [label, data-act, more attributes].
     The wallet signs in only to the BOINC that comes with it (client "bundled"); a BOINC the person installed is theirs. */
  function setupItems(s) {
    const bundled = s.client === 'bundled', up = s.boinc === 'connected', acct = s.account, inn = bundled && acct === 'signed in', st = lkState(s), user = lkUser(s);
    const view = link('kessler_team') ? ['View team', 'link', 'data-link="kessler_team" title="Opens in your browser"'] : null;
    return [
      bundled ? { name: 'Science client', ok: s.gpu === 'off' || up, txt: s.gpu === 'off' || up ? 'Comes with the wallet. It runs only while science is on.' : dot(cap(s.boinc)) }
        : s.client === 'none' ? { name: 'Science client', ok: false, txt: dot(cap(s.boinc)) }
        : { name: 'Science client', ok: up, txt: up ? 'Running, the BOINC on this PC' : dot(cap(s.boinc)) + ' The wallet never starts a BOINC you installed.' },
      !bundled ? { name: 'Kessler@Home account', ok: null, txt: s.client === 'none' ? 'Needs the science client.' : 'Your own BOINC holds the account. The wallet does not sign in there.' }
        : acct === 'signed in' ? { name: 'Kessler@Home account', ok: true, txt: s.account_name || 'Signed in' }
        : acct === 'working' ? { name: 'Kessler@Home account', ok: null, txt: s.setup_note || 'Signing in…' }
        : s.installed_account && acct !== 'failed' ? { name: 'Kessler@Home account', ok: false, txt: acct === 'failed' ? dot(s.setup_note || 'That did not work') : 'The BOINC on this PC already has a Kessler@Home account. The wallet can use it, with no password to type.', btn: ['Use my BOINC account', 'sx-useinstalled', ''] }
        : { name: 'Kessler@Home account', ok: false, txt: acct === 'failed' ? dot(s.setup_note || 'The sign-in did not work') : 'Not signed in yet.', btn: ['Sign in', 'sx-signin', ''] },
      !inn ? { name: teamWords(s), ok: null, txt: bundled ? 'Joined automatically after you sign in.' : 'Join it on the Kessler@Home site, so your credit counts with the team.', btn: bundled ? null : view, quiet: true }
        : s.team_state === 'joined' ? { name: teamWords(s), ok: true, txt: 'Joined', btn: view, quiet: true }
        : s.team_state === 'not joined' ? { name: teamWords(s), ok: false, txt: dot(s.setup_note || 'Not on the team yet'), btn: ['Join now', 'sx-join', ''] }
        : { name: teamWords(s), ok: null, txt: 'Checking with Kessler@Home…' },
      st === 'linked' ? { name: 'Linked to this wallet', ok: true, txt: user ? `Kessler user ${user} pays this wallet` : 'Your Kessler account pays this wallet' }
        : st === 'waiting for the code' ? { name: 'Linked to this wallet', ok: false, txt: 'Waiting for the code to show in your Kessler user name.', btn: ['Show', 'sx-golink', ''], quiet: true }
        : st === 'move waiting' ? { name: 'Linked to this wallet', ok: false, txt: 'Change your Kessler@Home password. Details are under Science projects.', btn: ['Show', 'sx-golink', ''], quiet: true }
        : { name: 'Linked to this wallet', ok: false, txt: 'Not linked yet. Science pay finds this wallet through the link.', btn: ['Link', 'sx-golink', ''] },
    ];
  }
  function stepsHTML(items) {
    const first = items.findIndex(i => i.ok === false && i.btn && !i.quiet);
    return items.map((it, i) => {
      const st = it.ok === true ? 'ok' : it.ok === null ? 'info' : 'todo';
      const mark = st === 'ok' ? `<span class="sx-mark ok" role="img" aria-label="Done" title="Done">${CHECK}</span>` : `<span class="sx-mark ${st}" role="img" aria-label="${st === 'todo' ? 'Not done yet' : 'Nothing to do'}"></span>`;
      const btn = it.btn ? `<div class="sx-step-act"><button class="btn ${i === first ? 'ink' : 'sm'}" type="button" data-act="${it.btn[1]}" ${it.btn[2]}>${esc(it.btn[0])}</button></div>` : '';
      return `<li class="sx-step ${st}"><div class="sx-step-top"><span class="sx-step-n">${String(i + 1).padStart(2, '0')}</span>${mark}</div><b class="sx-step-name">${esc(it.name)}</b><span class="sx-step-txt">${esc(it.txt)}</span>${btn}</li>`;
    }).join('');
  }
  const setupPill = cls => `<button class="pill sx-setup-pill ${cls}" type="button" data-act="sx-setup" hidden>${A.mark(18)}<span data-b="sx-pill">Kessler set up</span></button>`;
  V.science = () => {
    const s = S.sci || { temp_limit_c: 80 };
    const tile = (k, key) => `<div class="mt"><p class="eyebrow">${k}</p><div class="mt-v" data-b="${key}">…</div><p class="mt-d" data-b="${key}-d"></p></div>`;
    return head('Science <em>on Kessler@Home</em>', 'He is eating the debris. Kessler keeps score.', setupPill('in-top')) + `<div class="page sx" id="v-science">
      ${setupPill('in-view')}
      <section class="card sx-strip" id="sx-setup" aria-label="Kessler@Home setup" hidden>
        <p class="eyebrow">Kessler@Home setup</p><ol class="sx-dots" id="sx-dots"></ol>
        <span class="sx-score" data-b="sx-score"></span><button class="btn sm ink" type="button" data-act="sx-finish">Finish setup</button>
      </section>
      <div class="mv-top">
        <section class="card sx-hero idle" id="sx-hero" aria-labelledby="sx-head">
          <div class="raid sky" id="sky"><div class="raid-scene" id="skyScene">
            <div class="raid-key">
              <div class="key-links"><button class="link" id="sxFull" data-act="sx-full" aria-pressed="false">Full view</button><button class="link" data-act="sx-real" aria-expanded="false" aria-controls="sxReal">What am I looking at?</button></div>
              <div class="real" id="sxReal" tabindex="0" role="note" hidden>
                <p><b>Real:</b> the pieces of debris left are this PC's Kessler@Home task: one piece goes for every 5% done, and a new task brings a full sky. He works only while a science task runs on the GPU; off or paused, the picture stands still.</p>
                <p><b>"Task finished"</b> pops when the task's progress starts again from the beginning. Notes by the island are science vault releases that reached this wallet.</p>
                <p><b>Theatre only:</b> which piece he eats next, the stars, the moon and the clouds. Nothing in the picture switches science on or off.</p>
              </div>
            </div>
            <div id="sxCallouts" aria-live="polite"></div>
          </div></div>
          <div class="sx-now">
            <p class="eyebrow sx-eye"><i class="sx-live"></i>Right now on this PC's GPU</p>
            <h2 class="sx-head" id="sx-head" data-b="sx-head">Checking the science client</h2>
            <p class="sx-lede" data-b="sx-lede"></p>
          </div>
        </section>
        <section class="card mv-tiles sx-tiles" aria-label="Science numbers">
          <div class="mt"><p class="eyebrow">This task</p><div class="mt-big"><span data-b="sx-pn"></span><small data-b="sx-pu"></small></div>
            <div class="sx-eat" id="sx-eatbar" role="progressbar" aria-label="Share of this task done" aria-valuemin="0" aria-valuemax="100" aria-valuenow="0"><i id="sx-eat"></i></div></div>
          <div class="mt-grid">${tile('GPU temperature', 'sx-temp')}${tile('Tasks finished an hour', 'sx-rate')}${tile('Science vault for you', 'held')}${tile('Unlocking for you', 'drip')}</div>
          <div class="mt-th"><label class="lvr-lbl" for="sx-gp"><span>GPU effort</span><b data-b="sx-gpk"></b></label>
            <div class="stepper"><button class="btn sm" data-act="gp-dn" aria-label="5 percent less" disabled>−</button>${rng('', 'sx-gp', `min="30" max="100" step="5" value="${s.gpu_pct || 100}" aria-label="GPU effort for science, in percent of the time" disabled`)}<button class="btn sm" data-act="gp-up" aria-label="5 percent more" disabled>+</button></div>
            <p class="mt-d" data-b="sx-gpn"></p></div>
        </section>
      </div>
      <p class="sx-nolink" id="sx-nolink" hidden>Your Kessler account is not linked to this wallet, so this work may not be paid. <button class="link" type="button" data-act="sx-finish">Finish setup</button></p>
      <section class="card sx-gpu" id="sx-gpu" aria-label="GPU science controls">
        <div class="sx-rule sx-sw"><p class="eyebrow">GPU science</p><h3 data-b="sciv">…</h3><button class="btn big" id="sci-btn" data-act="sci-toggle" disabled>…</button><p class="mut" data-b="scis"></p></div>
        <div class="sx-rule"><p class="eyebrow">Pause it for</p><div class="btns" id="sci-pause"></div><p class="mut" data-b="pauses"></p></div>
        <div class="sx-rule"><p class="eyebrow">When on battery</p><label class="sw-t"><input type="checkbox" id="sci-bat" aria-label="Pause science when on battery"><span>Pause science</span></label><p class="mut" data-b="bats"></p></div>
        <div class="sx-rule"><p class="eyebrow">Heat limit <b data-b="tempk"></b></p><input type="range" id="sci-temp" min="60" max="95" step="1" value="${s.temp_limit_c || 80}" aria-label="GPU temperature limit in degrees Celsius" style="--c:var(--mint-d)"><p class="mut" data-b="temps">Pauses at this.</p></div>
      </section>
      <section class="card mv-net sx-team" aria-label="Team ${s.team == null ? 79 : s.team}">
        <p class="eyebrow">Team ${s.team == null ? 79 : s.team}</p>
        <div class="mv-stats">${tile('Place', 'sx-rank')}${tile('Place by recent credit', 'sx-rr')}${tile('Team credit a day', 'sx-tc')}${tile('Credit to the next place', 'sx-gap')}</div>
      </section>
      <section class="card sx-proj" aria-labelledby="sx-proj-h">
        <div class="sx-ch">
          <div><p class="eyebrow">Science projects</p><h3 id="sx-proj-h">What your GPU works for</h3><p>Each project is linked to this wallet on its own, so its science pay finds you.</p></div>
          ${linkBtn('kessler_team', 'Kessler team page')}
        </div>
        <ol class="sx-tasks">
          <li class="sx-task" id="sx-kessler">
            <div class="sx-task-top"><span class="sx-task-title"><i class="sx-task-dot"></i>Kessler@Home <span class="chip">GPU</span></span><span class="sx-task-state" data-b="sx-tstate"></span></div>
            <div class="sx-task-sci" data-b="sx-tline"></div>
            <div class="meter sci"><i id="sx-tbar"></i></div>
            <div class="klink" id="sci-link" aria-label="Link your Kessler@Home account to this wallet"></div>
          </li>
        </ol>
      </section>
      <section class="card sx-gl" aria-labelledby="sx-gl-h">
        <p class="eyebrow">Science workers</p><h3 id="sx-gl-h">GPUs on team 79</h3>
        <div id="sx-gl"></div>
      </section>
    </div>`;
  };
  // the setup card's title, score, steps and busy line, on Settings (the Science tab has a strip of dots). Returns whether anything is left to do.
  function setupPaint(s) {
    const items = setupItems(s), done = items.filter(i => i.ok === true).length, left = items.filter(i => i.ok === false).length, busy = s.account === 'working';
    put('sx-stitle', left > 0 ? `${left} ${left === 1 ? 'step' : 'steps'} left to set up Kessler@Home` : busy ? 'Signing in to Kessler@Home' : 'Kessler@Home is set up'); put('sx-score', `${done} of ${items.length} done`);
    swap($('#sx-steps'), stepsHTML(items));
    const bz = $('#sx-busy'); bz.textContent = busy ? s.setup_note || 'Signing in to Kessler@Home…' : 'Everything here happens inside the wallet.'; bz.classList.toggle('busy', busy);
    return left > 0 || busy;
  }
  function sciUpd() {
    const hero = $('#sx-hero'), s = S.sci; if (S.tab !== 'science' || !hero || !s) return;
    const st = sciState(s), p = sciProg(), down = s.boinc !== 'connected', pct = p != null ? (p * 100).toFixed(1) : '', bal = S.bal || {};
    // the setup strip (only while something is left to do), the pill (once it is done) and the open setup sheet
    const items = setupItems(s), left = items.filter(i => i.ok === false).length, need = left > 0 || s.account === 'working';
    $('#sx-setup').hidden = !need; put('sx-score', `${items.filter(i => i.ok === true).length} of ${items.length} done`);
    swap($('#sx-dots'), items.map((it, i) => `<li class="${it.ok === true ? 'ok' : it.ok === null ? 'info' : 'todo'}"><i></i>${esc(['Client', 'Account', 'Team ' + s.team, 'Linked'][i])}<span class="vh">${it.ok === true ? ', done' : it.ok === false ? ', to do' : ''}</span></li>`).join(''));
    $$('.sx-setup-pill').forEach(b => { b.hidden = need; }); put('sx-pill', s.account_name ? `Kessler set up · ${s.account_name}` : lkUser(s) && lkState(s) === 'linked' ? `Kessler set up · user ${lkUser(s)}` : 'Kessler set up');
    $('#sx-nolink').hidden = lkState(s) === 'linked';
    sxSheetPaint();
    // the hero and the tiles: what the GPU does now, the team, the science vault
    skyFeed(); hero.classList.toggle('idle', p == null); hero.classList.toggle('running', st === 'run'); hero.classList.toggle('warn', st === 'idle' && down);
    put('sx-head', st === 'run' ? 'Simulating orbital debris' : st === 'idle' ? (down ? cap(s.boinc) : 'No task on the GPU right now') : st === 'paused' ? ('GPU science is paused ' + sciUntil(s)).trim() : 'GPU science is off');
    put('sx-pn', p != null ? pct : { run: 'Running', idle: 'Waiting', paused: 'Paused', off: 'Off' }[st]); put('sx-pu', p != null ? '% done' : '');
    $('#sx-eat').style.width = p != null ? pct + '%' : '0'; $('#sx-eatbar').setAttribute('aria-valuenow', p != null ? String(Math.round(p * 100)) : '0');
    put('sx-lede', st === 'run' ? 'Your GPU is simulating collision cascades of orbital debris in low Earth orbit (Kessler syndrome) for Kessler@Home.'
      : st === 'idle' ? (sciSub(s) || 'Kessler sends new work when it has some.') : st === 'paused' ? unsure(s, 'When the time is up, science stays off until you turn it on.') : unsure(s, 'It stays off until you turn it on. Nothing starts it but you.'));
    put('sx-temp', s.temp_c != null ? s.temp_c + ' °C' : '–'); put('sx-temp-d', (s.temp_c == null && !sciCold(s) ? `limit ${s.temp_limit_c} °C, temperature not readable` : `pauses at ${s.temp_limit_c} °C`) + (s.on_battery == null ? '' : s.on_battery ? ' · on battery' : ' · plugged in'));
    const th = s.tasks_hour, td = s.tasks_day;
    swap($('[data-b="sx-rate"]'), th == null ? '–' : String(th)); put('sx-rate-d', th == null ? 'not read yet' : `in the last hour · ${td} in the last 24 h, from the tasks BOINC still lists`);
    const t = S.team && S.team.ready ? S.team : null;
    put('sx-rank', t ? '#' + num(t.rank) : '–'); put('sx-rank-d', t ? `of ${num(t.teams)} teams, by total credit` : S.teamErr ? 'the goose pool is not answering' : 'the goose pool has not read it yet');
    put('sx-tc', t ? num(Math.round(t.recent_credit)) : '–'); put('sx-tc-d', t ? 'recent average, the whole team' : '');
    put('sx-rr', t && t.rank_recent != null ? '#' + num(t.rank_recent) : '–'); put('sx-rr-d', t ? 'by recent average credit' : '');
    put('sx-gap', t && t.gap_ahead != null ? num(Math.round(t.gap_ahead)) : '–'); put('sx-gap-d', !t ? '' : t.gap_ahead == null ? (t.rank === 1 ? 'first place: no team ahead' : 'not known yet') : 'total credit the team one place up has more');
    // the GPU effort slider (science.set gpu_pct): never turns science on, never ends a pause
    const gr = $('#sx-gp'), none = s.client === 'none';
    if (document.activeElement !== gr || Date.now() - RB.gAt > 2500) gr.value = s.gpu_pct; paintRng(gr); put('sx-gpk', `${+gr.value}%`); gr.setAttribute('aria-valuetext', `${+gr.value} percent of the time`);
    gr.disabled = none; $$('[data-act="gp-dn"],[data-act="gp-up"]').forEach(x => { x.disabled = none; });
    put('sx-gpn', none ? 'No BOINC was found on this PC, so there is nothing to turn up or down.' : s.gpu_pct_live === false ? 'Kept, but only the wallet\'s own science client on Windows applies it. Science runs at full speed here.' : 'How much of the time the GPU task runs. 100 is all of it. Never turns science on.');
    put('held', S.bal ? fmt(bal.held_goose) : '…'); put('held-d', 'GOOSE, released after its hold' + (src() ? ' · ' + src() : ''));
    put('drip', S.bal ? fmt(bal.dripping_goose) : '–'); put('drip-d', 'GOOSE, a little more every block');
    // the switch, the pause, battery and heat
    put('sciv', { run: 'On, running now', idle: 'On, no task right now', paused: ('Paused ' + sciUntil(s)).trim(), off: 'Off' }[st]);
    put('scis', { run: 'A science task is on the GPU.', idle: down ? dot(cap(s.boinc)) : 'No science task is on the GPU now.', paused: unsure(s, 'After the pause it stays off until you turn it on.'), off: unsure(s, 'Nothing starts it but you.') }[st]);
    const b = $('#sci-btn'); if (!b.dataset.ready) { b.dataset.ready = '1'; b.disabled = false; }   // the switch wakes up with the first answer
    b.textContent = st === 'off' ? 'Turn science on' : st === 'paused' ? 'Resume now' : 'Turn science off'; b.classList.toggle('ink', st !== 'off' && st !== 'paused'); b.classList.toggle('go', st === 'off' || st === 'paused');
    if (st === 'paused') { b.dataset.act = 'sci-pause'; b.dataset.h = '0'; } else { b.dataset.act = 'sci-toggle'; delete b.dataset.h; }
    const pz = $('#sci-pause'), key = st === 'paused' ? 'p' : st === 'off' ? 'o' : 'n';
    if (pz.dataset.k !== key) { pz.dataset.k = key; pz.innerHTML = key === 'p' ? '<button class="btn sm" data-act="sci-toggle">Turn science off</button>' : [['1', '1 h'], ['4', '4 h'], ['t', 'Until tomorrow']].map(([h, t]) => `<button class="btn sm" data-act="sci-pause" data-h="${h}"${key === 'o' ? ' disabled' : ''}>${t}</button>`).join(''); }
    put('pauses', st === 'paused' ? (sciHeld(s) ? '' : 'When the time is up, science stays off until you turn it on. Resume now starts it again.') : st === 'off' ? 'Science is off. Nothing to pause.' : 'After a pause, science stays off until you turn it on.');
    $('#sci-bat').checked = !!s.pause_on_battery; put('bats', s.on_battery == null ? 'Power state unknown.' : s.on_battery ? 'On battery now.' : 'Plugged in now.');
    const tr = $('#sci-temp'); if (document.activeElement !== tr) tr.value = s.temp_limit_c; const tv = +tr.value; tr.style.setProperty('--p', ((tv - 60) / 35 * 100) + '%'); put('tempk', tv + ' °C');
    const hot = s.temp_c != null && s.temp_c >= tv;
    put('temps', sciCold(s) ? '' : s.temp_c == null ? (sciHeld(s) ? 'The wallet cannot read this GPU\'s temperature now, so a heat pause stays until it can.' : 'The wallet cannot read this GPU\'s temperature, so the limit cannot pause science.') : hot ? `GPU at ${s.temp_c} °C, at the limit or over it.` : `GPU at ${s.temp_c} °C now. Science pauses at the limit.`); $$('[data-b="temps"]').forEach(e => e.classList.toggle('bad', hot));
    // the project row
    const row = $('#sx-kessler'); row.classList.toggle('run', st === 'run');
    put('sx-tstate', { run: 'running', idle: 'waiting', paused: 'paused', off: 'off' }[st]);
    put('sx-tline', `Orbital debris simulation · the GOOSECOIN team (team ${s.team})${p != null ? ' · ' + pct + '% done' : ''}`);
    $('#sx-tbar').style.width = p != null ? pct + '%' : '0';
    lkPaint();
    gpuList();
  }
  let sciSeq = 0;
  function setSci(s) { sciSeq++; S.sci = tidyScience(s); rbPaint(); }
  async function sciCmd(name, args, t) {
    if (t && t.dataset.busy) return false;
    hold(t); sciSeq++;
    let ok = false; try { const r = await call(name, args); setSci(r); ok = true; if (r && r.mining_note) { toast(r.mining_started ? 'Mining turned on' : 'Mining did not start', String(r.mining_note)); pullMining(); } } catch (e) { oops(e); }
    sciSeq++; unhold(t); if (S.tab === 'science') sciUpd(); else if (S.tab === 'mine') mineUpd(); else if (S.tab === 'settings') setUpd(); rbPaint();
    if (ok && S.settings && S.settings.mining_waits) pullSettings(); // science turned on ends the wait after a crash too
    return ok;
  }
  const sciSet = (args, t) => sciCmd('science.set', args, t);
  const tomorrowHours = () => { const n = new Date(), t = new Date(n.getFullYear(), n.getMonth(), n.getDate() + 1, 8); return Math.max(1, Math.min(24, Math.ceil((t - n) / 3600000))); };
  // Until the wallet has said what the state is (S.sci), none of these sends anything: a click can never turn science on by mistake.
  const shows = t => t.getAttribute('role') === 'switch' ? t.getAttribute('aria-checked') === 'true' : null;
  ACT['sci-toggle'] = t => { if (!S.sci) return; const on = shows(t); sciSet({ gpu: (on == null ? sciState(S.sci) !== 'off' : on) ? 'off' : 'on' }, t); };
  ACT['sci-pause'] = t => S.sci && sciSet({ pause_hours: t.dataset.h === 't' ? tomorrowHours() : +t.dataset.h }, t);
  CH['sci-bat'] = t => { if (S.sci) sciSet({ pause_on_battery: t.checked }); else t.checked = !t.checked; };
  const sendTemp = debounce(v => sciSet({ temp_limit_c: v }), 350);
  function setGpu(v) { const s = S.sci; if (!s || s.client === 'none') return; v = Math.max(30, Math.min(100, v | 0)); sciSeq++; RB.gAt = Date.now(); s.gpu_pct = v; sciUpd(); rbPaint(); sendWork(v); }
  IN['sx-gp'] = t => setGpu(+t.value);
  ACT['gp-dn'] = () => S.sci && setGpu(S.sci.gpu_pct - 5);
  ACT['gp-up'] = () => S.sci && setGpu(S.sci.gpu_pct + 5);
  IN['sci-temp'] = t => { if (!S.sci) return; t.style.setProperty('--p', ((+t.value - 60) / 35 * 100) + '%'); put('tempk', t.value + ' °C'); sendTemp(+t.value); S.sci.temp_limit_c = +t.value; sciUpd(); };
  /* the sky watch (sky.js): real are the task's progress (pieces left), whether a task runs, a pause, a finished task */
  const SKY = { canvas: null, scene: null, last: null };
  function skyFeed() {
    const sc = SKY.scene, s = S.sci; if (!sc || !s) return;
    const st = sciState(s), p = sciProg();
    if (st === 'run' && SKY.last != null && SKY.last >= 0.9 && (p == null || p < 0.2)) sc.taskDone(null);   // the task started over: it finished
    if (p != null) SKY.last = p; else if (st !== 'run') SKY.last = null;
    sc.setData({ running: st === 'run', progress: p != null ? p : SKY.last || 0, paused: st === 'paused' ? (s.paused_until ? clock(s.paused_until) : 'later') : '', on: st === 'run' || st === 'idle' });
  }
  function sxFull(on) {
    const f = $('#sky'); if (!f || f.classList.contains('full') === on) return;
    f.classList.toggle('full', on); const b = $('#sxFull'); b.textContent = on ? 'Exit full view' : 'Full view'; b.setAttribute('aria-pressed', String(on)); if (SKY.scene) SKY.scene.resize();
  }
  ACT['sx-full'] = () => sxFull(!$('#sky').classList.contains('full'));
  ACT['sx-real'] = t => { const r = $('#sxReal'), open = r.hidden; r.hidden = !open; t.setAttribute('aria-expanded', String(open)); };
  // a science vault release reached this wallet while the Science tab is open: a note floats up over the island
  function sxCallout(g) {
    const box = $('#sxCallouts'); if (!box || S.tab !== 'science') return;
    const el = document.createElement('div'); el.className = 'callout sci' + (RM ? ' hold' : '');
    el.innerHTML = `Science vault release +${esc(fmt(fromBase(g.base), 4, 4))} <small>GOOSE</small>`;
    el.style.left = '50%'; el.style.top = 64 + box.children.length * 40 + 'px'; box.appendChild(el); setTimeout(() => el.remove(), 3200);
  }
  // team 79's place, as the goose pool read it (pool.team): once every 5 minutes while the Science tab is open
  async function pullTeam() {
    const [t, g] = await Promise.allSettled([call('pool.team'), call('pool.science')]);   // neither waits for the other
    if (t.status === 'fulfilled') { S.team = t.value; S.teamErr = false; } else S.teamErr = true;
    if (g.status === 'fulfilled') { S.gpus = g.value; S.gpusErr = false; } else S.gpusErr = true;   // keep the last good list: a failed refresh does not wipe it
    S.teamAt = Date.now(); sciUpd();
  }
  // "GPUs on team 79" (pool.science): the top 8 by credit an hour, all of them (100 at most) after "See all"
  const GPU_ROWS = 8;
  ACT['sx-gl-all'] = () => { SX.glAll = !SX.glAll; sciUpd(); };
  function gpuList() {
    const box = $('#sx-gl'), g = S.gpus && S.gpus.ready ? S.gpus : null; if (!box) return;
    const w = g ? g.workers || [] : [];
    if (!w.length) {
      const p = S.gpus, txt = S.gpusErr ? 'The goose pool is not answering.' : !p ? 'The goose pool has not read the numbers yet.' : g ? `No GPUs on team ${S.sci ? S.sci.team : 79} yet.` : p.missing ? 'This goose pool does not list them.' : 'The goose pool has not read the numbers yet.';
      swap(box, `<p class="mut">${txt}</p>`); return;
    }
    const day = Math.floor((int(g.time) > 0 ? int(g.time) * 1000 : Date.now()) / 86400000), seen = t => { if (t == null || int(t) <= 0) return '–';   // 0 is the pool's "no time"
      const d = day - Math.floor(int(t) / 86400); return d <= 0 ? 'today' : d === 1 ? 'yesterday' : d + ' d ago'; };
    // how long the pool has seen this worker on the team (first_seen, the UTC day it first saw it), with the day itself.
    // The pool's first day of records is the earliest first_seen: a worker first seen then was there before, so it reads
    // "3+ days" (at least). A worker last seen before the pool first saw it was not watched at all: a dash.
    const t0 = Math.min(...w.map(r => int(r.first_seen) > 0 ? int(r.first_seen) : Infinity));
    const onTeam = r => { const t = r.first_seen; if (t == null || int(t) <= 0 || (r.last_seen != null && int(r.last_seen) > 0 && int(r.last_seen) < int(t))) return '–';
      const d = Math.max(0, day - Math.floor(int(t) / 86400)), f = new Date(int(t) * 1000), more = int(t) <= t0 ? '+' : '';
      return `<span title="${more ? 'On team since at least' : 'On team since'} ${f.getUTCDate()} ${MONTHS[f.getUTCMonth()]} ${f.getUTCFullYear()}">${d < 1 ? (more ? '–' : 'new') : d === 1 && !more ? '1 day' : num(d) + more + ' days'}</span>`; };
    // the name is the person's public Kessler@Home name as the pool read it (its link code taken out): text, never an
    // identity. A worker without one shows its GPU in its place.
    const who = r => r.name ? `<span class="sx-gl-n">${esc(r.name)}</span>${r.gpu ? `<span class="sx-gl-gpu">${esc(r.gpu)}</span>` : ''}` : r.gpu ? esc(r.gpu) : '–';
    const all = !!SX.glAll, rows = w.slice(0, all ? w.length : GPU_ROWS), n = Math.max(int(g.count), w.length);
    const h = $('#sx-gl-h'); if (h) h.textContent = `GPUs on team ${int(g.team) || 79}`;
    // the list holds 100 at most: say so when the pool counts more
    const allText = n > w.length ? `See the top ${num(w.length)} of ${num(n)}` : `See all ${num(w.length)}`;
    swap(box, `<div class="sx-gl-h" aria-hidden="true"><span>Credit an hour</span><span>Worker</span><span>Total</span><span>On team</span><span>Seen</span></div><ol class="sx-gl-l">${rows.map(r => `<li><b>${r.credit_hour == null ? '–' : r.credit_hour >= 100 ? num(r.credit_hour) : (Math.round(r.credit_hour * 10) / 10).toFixed(1)}<span class="vh"> credit an hour</span></b><span class="sx-gl-g">${who(r)}</span><span class="sx-gl-t"><span class="vh">total: </span>${r.credit == null ? '–' : num(r.credit)}</span><span class="sx-gl-d"><span class="vh">on team: </span>${onTeam(r)}</span><span class="sx-gl-s"><span class="vh">seen </span>${seen(r.last_seen)}</span></li>`).join('')}</ol>`
      + `<p class="mut sx-gl-note">Names are public Kessler@Home names as the pool read them: anyone can pick any name.</p>`
      + (w.length > GPU_ROWS ? `<button class="link sx-gl-more" type="button" data-act="sx-gl-all" aria-expanded="${all}">${all ? 'Show the top ' + GPU_ROWS : allText}</button>` : ''));
  }
  // "Finish setup": the setup steps live in Settings
  ACT['sx-finish'] = () => { SX.goSetup = true; location.hash = 'settings'; };
  WIRE.science = () => {
    if (!SKY.scene) {
      const c = SKY.canvas = document.createElement('canvas'); c.id = 'skyCanvas'; c.setAttribute('role', 'img');
      c.setAttribute('aria-label', 'A paper diorama of a small island under a night sky ringed with orbital debris. The goose stands by a radar dish and eats a piece of debris for every bit of the science task that is done.');
      SKY.scene = GOOSE_SKY.createSky(c); SKY.scene.readColors(); SKY.scene.setLevel(RM ? 'still' : 'full');
    }
    $('#skyScene').prepend(SKY.canvas); SKY.scene.setShown(true); skyFeed(); requestAnimationFrame(() => SKY.scene && SKY.scene.resize());
    const ro = new ResizeObserver(() => SKY.scene.resize()); ro.observe($('#skyScene'));
    onLeave(() => { ro.disconnect(); SKY.scene.setShown(false); });
    sciUpd(); if (!S.teamAt || Date.now() - S.teamAt > 60000) pullTeam(); every(pullTeam, 300000); if (SX.goLink) { SX.goLink = false; requestAnimationFrame(() => ACT['sx-golink']()); } pullScience().then(() => { if (S.sci && S.sci.account === 'working') sxWatch(); }); if (!S.bal) pullWallet(); every(pullScience, 15000); };

  /* ---- the setup sheet (the pill and "Account details" open it) and the Kessler@Home sign-in.
     The sign-in is only for the BOINC that comes with the wallet. The email and the password go to science.sign_in
     once and nowhere else: they are never kept in the screens' state, storage, the URL or the console, and the
     fields are wiped when the sheet closes. Signing in does not turn science on. ---- */
  function sxSheetHTML() {
    const s = S.sci; if (!s) return '<p>Asking the science client…</p>';
    const items = setupItems(s), done = items.filter(i => i.ok === true).length, st = lkState(s), user = lkUser(s), bundled = s.client === 'bundled';
    const row = (k, v) => `<div class="kv"><span>${k}</span><span class="v">${esc(v)}</span></div>`;
    return `<p class="eyebrow">${done} of ${items.length} done · ${s.account === 'working' ? esc(s.setup_note || 'signing in') : 'everything happens inside the wallet'}</p>
      <ol class="sx-steps">${stepsHTML(items)}</ol>
      <div class="sh-sx-rows">${row('Science client', bundled ? 'comes with the wallet' : s.client === 'none' ? 'not found' : 'the BOINC on this PC')}
        ${row('Account', bundled ? (s.account === 'signed in' ? s.account_name || 'signed in' : s.account === 'working' ? 'signing in' : 'not signed in') : 'in your own BOINC')}
        ${row('Linked to this wallet', st === 'linked' ? (user ? 'Kessler user ' + user : 'yes') : st === 'waiting for the code' ? 'waiting for the code' : st === 'move waiting' ? 'someone asked to move it' : 'not yet')}
        ${row('GPU science', { run: 'on, running now', idle: 'on, no task right now', paused: ('paused ' + sciUntil(s)).trim(), off: 'off' }[sciState(s)])}</div>
      <div class="btns">${linkBtn('kessler_team', 'View team')}${bundled && (s.account === 'signed in' || s.account === 'failed') ? '<button class="btn sm" type="button" data-act="sx-signout">Sign out</button>' : ''}<button class="btn sm" type="button" data-act="close">Done</button></div>`;
  }
  function sxSheetPaint() { const b = $('#sx-sheet'); if (b) swap(b, sxSheetHTML()); }
  ACT['sx-setup'] = () => { openSheet('Kessler@Home', `<div class="sheet-body" id="sx-sheet">${sxSheetHTML()}</div>`); $('.sheet').classList.add('sh-sx'); };
  ACT['sx-golink'] = () => { closeSheet(); const r = $('#sx-kessler'); if (!r) { SX.goLink = true; location.hash = 'science'; return; } r.scrollIntoView({ block: 'center', behavior: RM ? 'auto' : 'smooth' }); const i = $('#lk-id'); if (i) i.focus({ preventScroll: true }); };
  ACT['sx-join'] = async t => { if (SX.joining) return; SX.joining = true; await sciCmd('science.join_team', {}, t); SX.joining = false; };
  // #105: a sign-in of a wallet that is not linked yet (or that asks for the user signed in) puts this wallet's code in the
  // account's Kessler name (account.rs, auto_link): the sheet says so first, so that someone with two accounts picks the right one
  const SX_NAME = 'Signing in also adds this wallet\'s code to your Kessler@Home user name, so that this account pays this wallet for its science. Sign in with the account you want paid here.';
  const sxName = () => { const st = lkState(S.sci), u = lkUser(S.sci);
    return st === 'none' ? `<p>${SX_NAME}</p>` : st === 'waiting for the code' && u ? `<p>If you sign in as Kessler@Home user ${esc(u)}, the one this wallet asks for, the wallet also adds its code to that user name, so that it pays this wallet for its science.</p>` : ''; };
  const SX_HINT = 'Signing in does not turn science on.';
  // issue #104: a new account is offered to a wallet with no account linked or asked for (a second one would not pay it)
  const sxNew = () => S.sci && lkState(S.sci) === 'none' ? '<button class="btn" type="button" data-act="sx-create">New here? Create an account</button>' : '';
  ACT['sx-signin'] = () => { if (SX.signing) return toast('Signing in to Kessler@Home', 'One moment. The wallet is still at it.', 4000, 'calm'); openSheet('Sign in to Kessler@Home', `<form data-form="sx-signin" novalidate>
    <p>Use the email and the password of your own Kessler@Home account. The wallet uses the password once to sign in, then drops it: it is never saved and never logged.</p>
    ${sxName()}
    <label class="lab" for="k-email">Email</label><input class="field" id="k-email" type="email" autocomplete="off" autocapitalize="none" spellcheck="false">
    <label class="lab" for="k-pw">Password</label><input class="field" id="k-pw" type="password" autocomplete="off">
    <p class="err" id="k-err" role="alert"></p>
    <button class="btn go big" id="k-go">Sign in</button>
    ${sxNew()}
    <p class="hint" style="margin:0"><button class="btn sm" type="button" data-act="sx-signinkey">I have an account key instead</button></p>
    <p class="hint" style="margin:0">${SX_HINT}</p></form>`,
    () => { $$('#k-email,#k-pw').forEach(i => { i.value = ''; }); }); };
  /* A new Kessler@Home account (issue #104). What is typed goes to science.create_account once and nowhere else, as with a
     sign-in: never kept in the screens' state, storage, the URL or the console; the fields are wiped when the sheet closes.
     The sheet stays open until the wallet says how it ended, so that a no from Kessler@Home can be put right there. Below
     the form is the other way: Kessler's own sign-up page in the person's browser, with the invite code to copy. */
  const sxInvite = () => (S.info && S.info.kessler_invite) || '';
  ACT['sx-create'] = () => { if (SX.signing) return toast('Signing in to Kessler@Home', 'One moment. The wallet is still at it.', 4000, 'calm'); openSheet('Create a Kessler@Home account', `<form data-form="sx-create" novalidate>
    <p>Kessler@Home runs the GPU science. The wallet uses the password once to make your account there, then drops it: it is never saved and never logged.</p>
    <label class="lab" for="k-nname">User name (anyone can see it)</label><input class="field" id="k-nname" maxlength="60" autocomplete="off" spellcheck="false">
    <label class="lab" for="k-nemail">Email</label><input class="field" id="k-nemail" type="email" autocomplete="off" autocapitalize="none" spellcheck="false">
    <label class="lab" for="k-npw">Password</label><input class="field" id="k-npw" type="password" autocomplete="off">
    <label class="lab" for="k-npw2">Password, again</label><input class="field" id="k-npw2" type="password" autocomplete="off">
    <label class="lab" for="k-ninv">Invite code</label><input class="field" id="k-ninv" value="${esc(sxInvite())}" autocomplete="off" autocapitalize="none" spellcheck="false">
    <p class="hint" style="margin:0">Check the email twice: you need it if you forget the password. The wallet also adds its code to your user name, so that this account pays this wallet for its science. Science stays off until you turn it on.</p>
    <p class="err" id="k-nerr" role="alert"></p>
    <button class="btn go big" id="k-ngo">Create account</button><p class="hint" id="k-nsay" role="status" style="margin:0"></p></form>
    <div class="sx-web"><p>You can also sign up on Kessler's web site, then sign in here. It asks for this invite code:</p>
    <div class="lk-code"><span class="mono-wrap">${esc(sxInvite())}</span><button type="button" class="btn sm" data-act="sx-invcopy">Copy</button></div>
    <div class="btns">${linkBtn('kessler_signup', 'Open the sign-up page')}<button class="btn sm" type="button" data-act="sx-signin">I have an account</button></div></div>`,
    () => { $$('#k-nname,#k-nemail,#k-npw,#k-npw2').forEach(i => { i.value = ''; }); }); };
  ACT['sx-invcopy'] = t => copyText(sxInvite(), t);
  IN['k-nname'] = IN['k-nemail'] = IN['k-npw'] = IN['k-npw2'] = IN['k-ninv'] = () => { const e = $('#k-nerr'); if (e) e.textContent = ''; };
  const sxNewBusy = on => { const b = $('#k-ngo'); if (b) { b.disabled = on; b.textContent = on ? 'Creating your account…' : 'Create account'; } sxNewSay(on); };
  // what the wallet is doing for the new account, under the button of the open form (BOINC's first start can take minutes)
  const sxNewSay = on => { const e = $('#k-nsay'), w = on && S.sci && S.sci.account === 'working' ? S.sci.setup_note : ''; if (!e) return;
    const t = /^Starting the science client/.test(w) ? 'Science is starting. This can take a few minutes; the wallet waits for it.' : w; if (e.dataset.w !== t) { e.dataset.w = t; e.textContent = t; } };
  // why it did not work: in the open form (true), or nowhere when that was closed (false: the caller says it in a toast)
  const sxNewFailed = why => { const er = $('#k-nerr'); if (!er) return false; er.replaceChildren(dot(cap(why || 'try again in a moment')), ' Type the password again.'); sxNewBusy(false); $('#k-npw').focus(); return true; };
  FORMS['sx-create'] = async f => {
    const pw = $('#k-npw'), pw2 = $('#k-npw2'), err = $('#k-nerr'); if ($('#k-ngo').disabled || SX.signing) return;
    const name = $('#k-nname').value.trim(), email = $('#k-nemail').value.trim(), invite = $('#k-ninv').value.trim(), password = pw.value;
    if (!name || !email || !password || !invite) { err.textContent = 'Fill in all of the fields.'; return; }
    if (password !== pw2.value) { err.textContent = 'The two passwords are not the same. Type them again.'; return; }
    SX.signing = true; pw.value = pw2.value = ''; sxNewBusy(true); err.textContent = '';   // the password leaves the fields before the call
    try { setSci(await call('science.create_account', { name, email, password, invite })); if (S.tab === 'science') sciUpd(); else if (S.tab === 'settings') setUpd(); sxNewSay(true); sxWatch(false, true); }
    catch (e) { if (f.isConnected) { if (coded(e)) sxNewBusy(false); else sxNewFailed(e && e.message); } }
    SX.signing = false;
  };
  /* Signing in with the account key (like 570_ and 32 hex digits) that the person copied from their Kessler@Home account page.
     It goes to science.sign_in_key once and nowhere else: never kept in the screens' state, storage, the URL or the console;
     the field is a password field and is wiped when the sheet closes. */
  ACT['sx-signinkey'] = () => { if (SX.signing) return toast('Signing in to Kessler@Home', 'One moment. The wallet is still at it.', 4000, 'calm'); openSheet('Sign in with an account key', `<form data-form="sx-signinkey" novalidate>
    <p>Paste the account key from your Kessler@Home account page. It looks like 570_ followed by 32 letters and digits. The wallet uses it once to sign in, then drops it: it is never saved and never logged.</p>
    ${sxName()}
    <label class="lab" for="k-key">Account key</label><input class="field" id="k-key" type="password" autocomplete="off" autocapitalize="none" spellcheck="false">
    <p class="err" id="k-kerr" role="alert"></p>
    <button class="btn go big" id="k-kgo">Sign in</button>
    <p class="hint" style="margin:0">${SX_HINT}</p></form>`,
    () => { const i = $('#k-key'); if (i) i.value = ''; }); };
  IN['k-key'] = () => { const e = $('#k-kerr'); if (e) e.textContent = ''; };
  FORMS['sx-signinkey'] = async f => {
    const inp = $('#k-key'), btn = $('#k-kgo'), err = $('#k-kerr'); if (btn.disabled || SX.signing) return;
    const key = inp.value.trim();
    if (!key) { err.textContent = 'Paste the account key of your Kessler@Home account.'; return; }
    SX.signing = true; inp.value = ''; btn.disabled = true; btn.textContent = 'Signing in…'; err.textContent = '';
    try { setSci(await call('science.sign_in_key', { key })); if (f.isConnected) closeSheet(); if (S.tab === 'science') sciUpd(); else if (S.tab === 'settings') setUpd(); sxWatch(); }
    catch (e) { if (f.isConnected) { if (!coded(e)) err.textContent = dot(cap(e && e.message)) + ' Paste the key again.'; btn.disabled = false; btn.textContent = 'Sign in'; inp.focus(); } }
    SX.signing = false;
  };
  /* The question about the Kessler account the person's own BOINC already has. Only a yes reads it: the wallet then
     takes the account key from that BOINC's file for this one job and keeps no copy; that BOINC is not changed. */
  ACT['sx-useinstalled'] = () => { if (SX.signing) return toast('Signing in to Kessler@Home', 'One moment. The wallet is still at it.', 4000, 'calm'); openSheet('Use the Kessler account from your BOINC?', `<p>The BOINC on this PC is signed in to Kessler@Home. The wallet can read that account's key once, give it to the science client that comes with the wallet, and join team 79. It keeps no copy, and your BOINC is not changed.</p>
    ${sxName()}
    <p class="err" id="ui-err" role="alert"></p>
    <div class="btns"><button class="btn" data-act="sx-signin">No, I'll sign in</button><button class="btn ink big grow" id="ui-go" data-act="sx-useinstalled-now" data-focus>Yes, use it</button></div>`); };
  ACT['sx-useinstalled-now'] = async t => { if (SX.signing) return; SX.signing = true; t.disabled = true;
    try { setSci(await call('science.use_installed_account')); if (t.isConnected) closeSheet(); if (S.tab === 'science') sciUpd(); else if (S.tab === 'settings') setUpd(); sxWatch(); }
    catch (e) { const er = $('#ui-err'); if (t.isConnected) { if (!coded(e) && er) er.textContent = dot(cap(e && e.message)); t.disabled = false; } }
    SX.signing = false; };
  IN['k-email'] = IN['k-pw'] = () => { const e = $('#k-err'); if (e) e.textContent = ''; };
  const SX = { signing: false, joining: false };   // one sign-in and one join at a time. No secret is kept here.
  FORMS['sx-signin'] = async f => {
    const em = $('#k-email'), pw = $('#k-pw'), btn = $('#k-go'), err = $('#k-err'); if (btn.disabled || SX.signing) return;
    const email = em.value.trim(), password = pw.value;
    if (!email || !password) { err.textContent = 'Type the email and the password of your Kessler@Home account.'; return; }
    SX.signing = true; pw.value = ''; btn.disabled = true; btn.textContent = 'Signing in…'; err.textContent = '';   // the password leaves the field before the call
    try { setSci(await call('science.sign_in', { email, password })); if (f.isConnected) closeSheet(); if (S.tab === 'science') sciUpd(); else if (S.tab === 'settings') setUpd(); sxWatch(); }
    catch (e) { if (f.isConnected) { if (!coded(e)) err.textContent = dot(cap(e && e.message)) + ' Type the password again.'; btn.disabled = false; btn.textContent = 'Sign in'; pw.focus(); } }
    SX.signing = false;
  };
  // the sign-in runs in the wallet for a few seconds to a few minutes (a client slow to start gets about 5, #85): ask
  // every 2 seconds until it is over, then say how it ended
  let sxTimer = 0, sxOut = false, sxMade = false;   // sxOut: watching a sign-out; sxMade: watching a new account being made
  function sxWatch(out, made) {
    sxOut = !!out; if (out || made) sxMade = !!made;
    if (sxTimer) return;
    let n = 0;
    sxTimer = setInterval(async () => {
      if (S.mode === 'app') await pullScience();
      if (sxMade) sxNewSay(true);
      const s = S.sci; if (S.mode === 'app' && s && s.account === 'working' && ++n < 170) return;   // about six minutes at most
      const was = sxOut, made = sxMade; sxOut = sxMade = false;
      clearInterval(sxTimer); sxTimer = 0; if (S.mode !== 'app' || !s) return;
      if (was) { if (s.account === 'working') toast('Still signing out', 'Look here again in a minute.', 9000, 'calm'); else if (s.account === 'none') toast('Signed out of Kessler@Home', 'GPU science is off.', 6000, 'calm'); else sxOutFailed(s.setup_note); }
      else if (made && s.account === 'signed in') { if ($('#k-nerr')) closeSheet(); toast('Your Kessler@Home account is ready', (s.account_name ? s.account_name + '. ' : '') + 'Science stays off until you turn it on.', 9000); }
      else if (made) { const why = s.account === 'failed' ? s.setup_note : 'Look here again in a minute.';
        if (!sxNewFailed(why)) toast('That did not work', why || 'Try again in a moment.', 12000, 'calm'); }
      else if (s.account === 'signed in') toast('Signed in to Kessler@Home', (s.account_name ? s.account_name + '. ' : '') + 'Science stays off until you turn it on.', 7000);
      else if (s.account === 'failed') toast('The sign-in did not work', s.setup_note || 'Try again in a moment.', 9000, 'calm');
    }, 2000);
  }
  // #106: a link still waiting for the code stops with the sign-out (backend science_sign_out); a link the chain shows stays
  const sxOutLink = () => lkState(S.sci) === 'waiting for the code' ? `<p>This wallet also stops asking to be linked to ${lkUser(S.sci) ? 'Kessler@Home user ' + esc(lkUser(S.sci)) : 'that account'}. To ask again, sign in again or enter the user ID in the link card.</p>` : '';
  ACT['sx-signout'] = () => openSheet('Sign out of Kessler@Home?', `<p>This PC is detached from Kessler@Home and GPU science is turned off. Your Kessler account itself is not touched.</p>${sxOutLink()}
    <div class="btns"><button class="btn" data-act="close">Stay signed in</button><button class="btn ink big grow" data-act="sx-signout-now" data-focus>Sign out</button></div>`);
  const sxOutFailed = why => toast('The sign-out did not finish', dot(cap(why || 'try again in a moment')) + ' GPU science is off.', 12000, 'calm');
  // the dialog always closes (answer, words, or 15 s without one); how the sign-out ended is said once it is over
  ACT['sx-signout-now'] = async t => { t.disabled = true;
    let r = null, err = null;
    const slow = new Promise((_, no) => setTimeout(() => { const e = new Error('the wallet is still busy with the science client: you are told how it ends'); e.slow = true; no(e); }, 15000));
    try { r = await Promise.race([call('science.sign_out'), slow]); } catch (e) { err = e; }
    if (t.isConnected) closeSheet();
    if (r) setSci(r);
    if (err && err.slow) { toast('Still signing out', dot(cap(err.message)), 9000, 'calm'); sxWatch(true); }
    else if (err) { if (!coded(err)) sxOutFailed(err.message); }
    else if (r.account === 'working') sxWatch(true);
    else if (r.account === 'none') toast('Signed out of Kessler@Home', 'GPU science is off.', 6000, 'calm');
    else sxOutFailed(r.setup_note);
    if (err && !err.slow && !coded(err)) pullScience().catch(() => {});
    if (S.tab === 'science') sciUpd(); else if (S.tab === 'settings') setUpd(); };

  /* ---------- the link, in the Kessler@Home row of the project list: this wallet's code goes into the Kessler@Home user
     name, the Kessler user ID goes in here. Every word that comes from the wallet (code, user, link_note, errors) is
     escaped or set as plain text. ---------- */
  const LK = { err: '', mvErr: '', busy: false };
  const MOVE_WORDS = 'Someone who knows your Kessler@Home password asked to move your science pay to another wallet. This wallet cancels it by itself. Change your Kessler@Home password.';
  const MOVE_OPEN = 'It can do that only while it is open. Keep it open and online until this warning is gone.';
  // said before Link is pressed, not only after the request is on its way
  const LK_BEFORE = 'Before you link: if this Kessler account pays another wallet now, that wallet cancels this move whenever it is open (running and unlocked) in the next 7 days, unless you first give it this wallet\'s address there (Science, Allow a move). If it cancels this move, a new try can start 7 days after this one.';
  // light mode: the wallet sees a move only as the goose pool tells it
  const LK_LIGHT = 'This wallet hears of moves through the goose pool. Run my own node to see them yourself.';
  const lkLight = () => mini() ? `<span class="mut">${LK_LIGHT}</span>` : '';
  const LK_HINT = 'It is on your Kessler account page.', LK_OPEN = 'Open the wallet first. Your code shows here when the wallet is open.';
  const lkTop = (cls, chip, title, rest) => `<div class="kl-c ${cls}"><p class="eyebrow">Link to this wallet${chip}</p><b class="lk-t">${title}</b>${rest}</div>`;
  const lkCode = c => c ? `<div class="lk-code"><span class="mono-wrap">${esc(c)}</span><button type="button" class="btn sm" data-act="lk-copy">Copy</button></div>` : `<span class="mut">${LK_OPEN}</span>`;
  const lkAllow = () => `<form class="kl-c lk-allow" data-form="sci-allow"><label class="eyebrow" for="lk-to">Allow a move</label>
    <div class="inline"><input class="field" id="lk-to" placeholder="goose1…" aria-describedby="lk-allow-s" maxlength="90" autocomplete="off" autocapitalize="none" spellcheck="false"><button class="btn sm">Allow</button></div>
    <span class="mut"><span id="lk-allow-s" aria-live="polite"></span> <button type="button" class="link" id="lk-clear" data-act="lk-clear" hidden>Clear</button></span></form>`;
  const lkIdRow = (go, more = '') => `<div class="inline"><input class="field" id="lk-id" inputmode="numeric" maxlength="10" placeholder="digits only" autocomplete="off" spellcheck="false"${more ? ' aria-label="Kessler user ID"' : ''}><button class="btn sm${go}">Link</button>${more}</div>
        <span class="mut" id="lk-msg" aria-live="polite"></span>`;
  function linkHtml(s) {
    const st = lkState(s), user = lkUser(s), title = 'Link your Kessler@Home account';
    if (st === 'move waiting') return lkTop('wide', user ? ' · user ' + esc(user) : '', 'Change your Kessler@Home password', `<span class="mut">${esc(s.link === st && s.link_note ? s.link_note : MOVE_WORDS)}</span><span class="mut">${MOVE_OPEN}</span>${lkLight()}`) + lkAllow();
    if (st === 'linked') { const t = user ? `Kessler@Home user ${user} pays this wallet` : 'Your Kessler@Home account pays this wallet', n = s.link_note.startsWith(t + '.') ? s.link_note.slice(t.length + 1).trim() : s.link_note;
      return lkTop('wide', ' <span class="chip m">linked</span>', esc(t), `<span class="mut">${esc(n)}</span>${lkLight()}`) + lkAllow(); }
    if (st === 'waiting for the code') return lkTop('lk-wait', ` <span class="chip y">${esc(st)}</span>`, title, lkCode(s.code)
      + `<span class="mut">Kessler user ID <b>${esc(user)}</b> &nbsp;<button type="button" class="link" data-act="lk-stop">Stop linking</button></span><span class="mut bad" id="lk-err" role="alert"></span>`)
      + `<div class="kl-c wide lk-note"><span class="mut">${esc(s.link_note)}</span></div>`;
    if (!s.code) return lkTop('wide', '', title, `<span class="mut">${LK_OPEN}</span>`);
    return lkTop('wide', '', title, '<span class="mut">Put this code in your Kessler@Home user name, in place of any old [goose:...] code, then enter your Kessler user ID.</span>')
      + `<div class="kl-c lk-mid"><p class="eyebrow">Your code</p>${lkCode(s.code)}</div>`
      + `<form class="kl-c lk-form" data-form="sci-link"><label class="eyebrow" for="lk-id">Kessler user ID</label>
        ${lkIdRow(' go')}</form>`
      + `<div class="kl-c wide lk-note"><span class="mut">${LK_BEFORE}</span></div>`;
  }
  function lkMsgs() {
    const say = (id, text, bad) => { const e = document.getElementById(id); if (e) { e.textContent = text; e.classList.toggle('bad', !!bad); } };
    say('lk-err', LK.err, true);
    const mv = lkState(S.sci) === 'move waiting', to = S.sci && S.sci.allow_move_to;
    say('lk-msg', LK.err || LK_HINT, LK.err);
    say('lk-allow-s', LK.mvErr || (to ? 'Allowed: ' + to + (mv ? '. This move goes somewhere else, so this wallet cancels it.' : '')
      : mv ? 'Did you ask for this move yourself? Enter the address of your other wallet and this wallet does not cancel it.' : 'Only when you move this Kessler account to your other wallet yourself. Enter the address of that wallet.'), LK.mvErr);
    const c = document.getElementById('lk-clear'); if (c) c.hidden = !to;
  }
  function lkPaint() {
    const box = $('#sci-link'), s = S.sci; if (!box || !s) return;
    const st = lkState(s), key = [st, lkUser(s), s.code, s.link_note, mini()].join('\n');
    if (box.dataset.k === key) return lkMsgs();
    if (box.dataset.st !== st) { if (box.dataset.st) LK.err = LK.mvErr = ''; box.dataset.st = st; }
    const typed = {}, at = document.activeElement && box.contains(document.activeElement) ? document.activeElement.id : '';
    $$('input', box).forEach(i => { typed[i.id] = i.value; });
    box.dataset.k = key; box.className = 'klink' + (st === 'move waiting' ? ' alarm' : '');
    if (st === 'move waiting') box.setAttribute('role', 'alert'); else box.removeAttribute('role');
    box.innerHTML = linkHtml(s);
    $$('input', box).forEach(i => { if (typed[i.id]) i.value = typed[i.id]; });
    const f = at && document.getElementById(at); if (f) f.focus();
    lkMsgs();
  }
  // one link command at a time. A refusal shows in the card, in the wallet's own words.
  async function lkCall(name, args, t, slot, then) {
    if (LK.busy) return; LK.busy = true; LK[slot] = ''; if (t) t.disabled = true; lkMsgs();
    try { setSci(await call(name, args)); S.moved = null; if (then) then(); }
    catch (e) { if (!coded(e)) { const m = e && e.message ? String(e.message).slice(0, 300) : 'That did not work. Try again in a moment.'; LK[slot] = m.charAt(0).toUpperCase() + m.slice(1); } }
    LK.busy = false; if (t && t.isConnected) t.disabled = false;
    if (S.tab === 'science') sciUpd();
  }
  ACT['lk-copy'] = t => copyText((S.sci && S.sci.code) || '', t);
  ACT['lk-stop'] = t => lkCall('science.link', { user_id: null }, t, 'err');
  ACT['lk-clear'] = t => lkCall('science.allow_move', { to: null }, t, 'mvErr');
  IN['lk-id'] = t => { const v = t.value.replace(/[^0-9]/g, ''); if (v !== t.value) t.value = v; if (LK.err) { LK.err = ''; lkMsgs(); } };
  IN['lk-to'] = () => { if (LK.mvErr) { LK.mvErr = ''; lkMsgs(); } };
  FORMS['sci-link'] = f => { const v = $('#lk-id').value.trim();
    if (!/^[0-9]+$/.test(v)) { LK.err = 'A Kessler user ID is digits only, like 4242.'; return lkMsgs(); }
    lkCall('science.link', { user_id: v }, f.querySelector('button'), 'err'); };
  FORMS['sci-allow'] = f => { const i = $('#lk-to'), v = i.value.trim().toLowerCase();
    if (!v) { LK.mvErr = 'Paste the goose1 address of your other wallet.'; return lkMsgs(); }
    lkCall('science.allow_move', { to: v }, f.querySelector('button.btn'), 'mvErr', () => { i.value = ''; }); };
  // the chain shows someone asking to move this wallet's Kessler account away. An open wallet cancels it by itself; a
  // locked one cannot, and says so on the unlock screen for as long as the move waits (app.info science_move)
  function onMove(m) {
    const u = m && m.user != null ? String(m.user).slice(0, 20) : '';
    if (m && m.locked) { if (S.mode === 'gate' && S.info) { S.info.science_move = u; gateMove(); } return; }
    toast('Change your Kessler@Home password', `Someone asked to move ${u ? 'Kessler@Home user ' + u : 'your Kessler@Home account'} to another wallet. This wallet cancels it by itself.`, 15000, 'calm');
    if (S.mode !== 'app') return;
    S.moved = u; if (S.tab === 'science') sciUpd(); pullScience();
  }

  /* ================= EXPLORER: the chain's blocks, read through chain.status and chain.blocks =================
     #explorer            the overview: the height, a few numbers, the newest blocks
     #explorer/blocks     every block, 20 a page, newest first
     #explorer/blocks/N   the page whose top block is N
     #explorer/block/Q    one block, by its height or its id: its record and the sends in it
     #explorer/tx/ID      one send, by its id: in a block, waiting at the node, or not known to it
     The overview and the first page follow the tip. The wallet asks its node for each block of a list, so a new
     block is read alone and put on top: a page is not read again just because the chain moved (it is, every five
     minutes, and so is a block's own page, so a block the chain dropped does not stay). Back leads up the trail (EX.trail),
     and every note offers a way on. Every word that comes from the node or the pool goes through esc(), every
     height and time through int(), and an id is 64 hex digits or it is nothing. */
  const EX_PAGE = 20, EX_HOME = 10, HEX64 = /^[0-9a-f]{64}$/;
  // d: the list on show, next: the height the answer gives for the page under it; b: the block on show, miss: the chain has no such block
  const EX = { r: { page: 'home', top: null }, key: '', seq: 0, d: null, next: null, b: null, miss: false, x: null, fseq: 0, err: '', busy: false, trail: [] };   // x: the send on show
  const exId = i => HEX64.test(i) ? i : '';
  const exQ = t => { t = String(t == null ? '' : t).trim().toLowerCase().replace(/^#/, '').replace(/[,\s]/g, ''); return /^\d{1,12}$/.test(t) ? int(t) : HEX64.test(t) ? t : null; };   // a height, an id, or neither
  const exRoute = p => p[0] === 'blocks' ? { page: 'blocks', top: /^\d{1,12}$/.test(p[1] || '') ? int(p[1]) : null } : p[0] === 'block' ? { page: 'block', q: exQ(p[1]) } : p[0] === 'tx' ? { page: 'tx', q: exId(String(p[1] || '').toLowerCase()) || null } : { page: 'home', top: null };
  const exHash = r => r.page === 'blocks' ? 'explorer/blocks' + (r.top != null ? '/' + r.top : '') : r.page === 'block' ? 'explorer/block/' + (r.q == null ? '-' : r.q) : r.page === 'tx' ? 'explorer/tx/' + (r.q || '-') : 'explorer';
  const EX_UP = { blocks: 'explorer', block: 'explorer/blocks', tx: 'explorer' };   // where Back leads when the person came from nowhere in this tab
  const EX_DEEP = { home: 0, blocks: 1, block: 2, tx: 3 };
  // The trail of pages behind this one, each deeper than the one before (overview, a list page, a block, a send). A
  // page takes the place of every page on the trail that is as deep or deeper, so Back always leads up and never
  // round in a circle, and it never walks through pager steps (Older, the block after).
  function exEnter(r) {
    const t = EX.trail;
    while (t.length && EX_DEEP[t[t.length - 1].page] >= EX_DEEP[r.page]) t.pop();
    t.push({ page: r.page, hash: exHash(r) });
    return t.length > 1 ? t[t.length - 2].hash : EX_UP[r.page];
  }
  const exLive = () => (EX.r.page === 'home' || EX.r.page === 'blocks') && EX.r.top == null, exSize = () => EX.r.page === 'home' ? EX_HOME : EX_PAGE;
  const exAddr = a => typeof a === 'string' && a ? a.slice(0, 90) : null;
  const exList = d => (d && Array.isArray(d.blocks) ? d.blocks : []).filter(b => b && typeof b === 'object').map(b => ({ id: exId(b.id), height: int(b.height), time: int(b.time), miner: exAddr(b.miner), txs: int(b.tx_count) }));
  const exBlock = b => ({ id: exId(b.id), height: int(b.height), time: int(b.time), miner: exAddr(b.miner), prev: exId(b.prev), conf: int(b.confirmations), size: int(b.size_bytes),
    txs: (Array.isArray(b.txs) ? b.txs : []).filter(t => t && typeof t === 'object').map(exTx) });
  const exTx = t => ({ id: exId(t.id), send: t.kind === 'send', from: exAddr(t.from), to: exAddr(t.to), amount: t.amount_goose, fee: t.fee_goose, height: int(t.height), time: int(t.time), conf: int(t.confirmations),
    status: t.status === 'mined' || t.status === 'waiting' ? t.status : 'unknown' });
  const exWhy = e => e && e.message ? String(e.message).slice(0, 300) : 'The node did not answer.';
  V.explorer = () => {
    const r = EX.r = exRoute(S.path), back = exEnter(r), seg = (to, name, on, here = on) => `<a href="#${to}"${on ? ' class="on"' : ''}${here ? ' aria-current="page"' : ''}>${name}</a>`;
    return head('Explorer', 'He has read every block. Look through them yourself.') + `<div class="page ex">
      <div class="ex-bar"><nav class="ex-nav" aria-label="Explorer pages">${r.page === 'home' ? '' : `<a class="btn sm" href="#${back}">${A.glyph('back')}Back</a>`}
        <div class="ex-seg">${seg('explorer', 'Overview', r.page === 'home')}${seg('explorer/blocks', 'Blocks', r.page !== 'home', r.page === 'blocks')}</div></nav>
        <form class="ex-find" data-form="ex-find" role="search" novalidate><input class="field" id="ex-q" type="search" autocomplete="off" autocapitalize="none" spellcheck="false" placeholder="Block height, block id or send id" aria-label="Find a block by its height or its id, or a send by its id" aria-describedby="ex-q-msg"><button class="btn sm">Find</button></form>
        <p class="hint bad" id="ex-q-msg" role="status"></p></div>
      ${r.page === 'tx' ? `<section class="card key" aria-labelledby="ex-x-h"><p class="eyebrow" id="ex-x-k">Send</p><h2 class="ex-big ex-amt" id="ex-x-h" tabindex="-1">Send</h2>
        <p class="st-sub" id="ex-x-sub"></p><div id="ex-x-rec"></div></section>`
      : r.page === 'block' ? `<section class="card key" aria-labelledby="ex-b-h"><div class="ex-head"><h2 class="ex-big" id="ex-b-h" data-b="ex-b-t" tabindex="-1">${typeof r.q === 'number' ? 'Block ' + num(r.q) : 'Block'}</h2><div class="btns" id="ex-b-nav"></div></div>
        <p class="st-sub" id="ex-b-sub"></p><div id="ex-b-rec"></div></section>
      <section class="card" id="ex-b-sc" aria-labelledby="ex-b-sh" hidden><h3 id="ex-b-sh" data-b="ex-b-sh">Sends in this block</h3><div id="ex-b-sends"></div></section>`
      : r.page === 'home' ? `<section class="card key ex-hero" aria-labelledby="ex-h">
        <div class="ex-hero-top"><div class="ex-hero-txt"><p class="eyebrow">The chain now</p><h2 class="ex-big" id="ex-h" data-b="ex-tip" tabindex="-1">Block …</h2><p class="st-sub" data-b="ex-src"></p></div>${A.explorerScene()}</div>
        <div class="ex-stats" id="ex-stats"></div></section>
      <section class="card" aria-labelledby="ex-new-h"><h3 id="ex-new-h">Newest blocks<a class="link" href="#explorer/blocks">See all <span>→</span></a></h3><div id="ex-list"></div></section>`
      : `<section class="card key" aria-labelledby="ex-bl-h"><div class="ex-head"><h2 id="ex-bl-h" data-b="ex-range" tabindex="-1">Blocks</h2><div class="btns" id="ex-pg1"></div></div><p class="mut" data-b="ex-of"></p>
        <div id="ex-list"></div><div class="btns ex-pg2" id="ex-pg2" hidden></div></section>`}</div>`;
  };
  const setHTML = (el, h) => { if (el && el.dataset.h !== h) { el.dataset.h = h; el.innerHTML = h; } };
  const exWho = m => m == null ? '<span class="ex-faint">the chain’s own rules</span>' : `${m === S.info.address ? '<span class="chip m">you</span> ' : ''}<span class="mono" title="${esc(m)}">${esc(shortA(m))}</span>`;
  const exRow = b => `<tr class="click" data-act="ex-open" data-to="explorer/block/${b.height}"><th scope="row"><a href="#explorer/block/${b.height}">${num(b.height)}</a></th><td class="ex-age" data-ago="${b.time}" title="${esc(clock(b.time))}">${esc(ago(b.time))}</td><td>${exWho(b.miner)}</td>
    <td class="r">${b.txs ? num(b.txs) : '<span class="ex-faint">0</span>'}</td><td class="mono ex-id" title="${b.id}">${b.id ? b.id.slice(0, 10) + '…' + b.id.slice(-6) : ''}</td></tr>`;
  function exHead() {
    const c = S.chain, h = tipHeight();
    put('ex-tip', h == null ? 'Block …' : 'Block ' + num(h));
    put('ex-src', !c ? 'Asking for the chain…' : mini() ? 'Every block of the chain, as the goose pool’s node reports it. With “Run my own node” in Settings, this wallet checks each one itself.'
      : nodeDown() ? 'Your own node is not running, so the wallet cannot read the chain. The Wallet tab says why.' : c.synced ? 'Every block of the chain, checked by your own node.' : 'Your node is still catching up with the chain. The list fills in as it goes.');
  }
  const exStat = (k, v, sub) => `<div class="ex-stat"><p class="eyebrow">${k}</p><b>${v}</b><span>${sub}</span></div>`;
  function exStats() {
    const bs = EX.d || [], n = bs.length, c = S.chain, secs = int(c && c.block_seconds) || 30, avg = n > 1 ? (bs[0].time - bs[n - 1].time) / (n - 1) : 0;
    setHTML($('#ex-stats'), exStat('Newest block', n ? esc(ago(bs[0].time)) : '…', n ? 'at ' + esc(clock(bs[0].time)) : '&nbsp;')
      + exStat('Average block', avg > 0 ? avg.toFixed(1) + '<small>s</small>' : '…', `the rules aim for ${secs} s`)
      + exStat('Sends', n ? num(bs.reduce((a, b) => a + b.txs, 0)) : '…', n ? `in the newest ${n} blocks` : '&nbsp;')
      + exStat('Read from', mini() ? 'The goose pool' : 'Your node', !c ? '&nbsp;' : c.peers == null ? 'light mode' : num(int(c.peers)) + (int(c.peers) === 1 ? ' peer' : ' peers') + (c.synced ? '' : ', catching up')));
  }
  function exPager() {
    const bs = EX.d || [], tip = tipHeight(), hi = bs.length ? bs[0].height : null, lo = bs.length ? bs[bs.length - 1].height : null;
    const newer = !exLive() && hi != null && tip != null && hi < tip, older = bs.length > 0 && EX.next != null && EX.next > 0;
    const btn = (on, to, label, aria) => on ? `<a class="btn sm" href="#${to}" aria-label="${aria}">${label}</a>` : `<button class="btn sm" aria-label="${aria}" disabled>${label}</button>`;
    const h = btn(newer, newer && hi + EX_PAGE < tip ? 'explorer/blocks/' + (hi + EX_PAGE) : 'explorer/blocks', '‹ Newer', 'Newer blocks') + btn(older, 'explorer/blocks/' + (EX.next - 1), 'Older ›', 'Older blocks');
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
  const exEnd = a => a == null ? '<span class="ex-faint">–</span>' : `${a === S.info.address ? '<span class="chip m">you</span> ' : ''}<span class="mono" title="${esc(a)}">${esc(shortA(a))}</span>`;
  function exBlockPaint() {
    const rec = $('#ex-b-rec'); if (!rec) return;
    const b = EX.b, q = EX.r.q, tip = tipHeight(), sub = $('#ex-b-sub'), nav = $('#ex-b-nav'), sc = $('#ex-b-sc');
    if (!b) { setHTML(sub, ''); setHTML(nav, ''); sc.hidden = true;
      return setHTML(rec, q == null ? exNote('That is not a block.', 'A block is found by its height (a number) or by its id (64 letters and digits).', EX_NEWEST)
        : EX.miss ? (typeof q === 'number' ? exNote(`There is no block ${num(q)} yet.`, tip != null ? `The chain is at block ${num(tip)}.` : 'The chain has not reached that height.', EX_NEWEST) : exNote('No block has this id.', 'Check the id, or find the block by its height. A send has an id of the same shape.', `<a class="btn sm" href="#explorer/tx/${q}">Look for a send with this id</a>`))
        : EX.err ? exNote('The block could not be read.', esc(EX.err), '<button class="btn sm" data-act="ex-again">Try again</button>') : '<p class="ex-wait">Reading the block…</p>'); }
    const conf = Math.max(b.conf, tip != null ? tip - b.height + 1 : 0), sends = b.txs.filter(t => t.send).length, own = b.txs.length - sends;
    const step = (on, h, label, aria) => on ? `<a class="btn sm" href="#explorer/block/${h}" aria-label="${aria}">${label}</a>` : `<button class="btn sm" aria-label="${aria}" disabled>${label}</button>`;
    put('ex-b-t', 'Block ' + num(b.height));
    setHTML(nav, step(b.height > 0, b.height - 1, '‹ Before', 'The block before') + step(conf > 1, b.height + 1, 'After ›', 'The block after'));
    setHTML(sub, `Found <span data-ago="${b.time}">${esc(ago(b.time))}</span>, with ${conf === 1 ? 'no block on top of it yet' : num(conf - 1) + (conf === 2 ? ' block' : ' blocks') + ' on top of it'}.`);
    setHTML(rec, exKv('Found by', b.miner == null ? 'the chain’s own rules: the first block is not mined' : `${b.miner === S.info.address ? '<span class="chip m">you</span> ' : ''}<span class="mono">${esc(b.miner)}</span> ${exCopy(b.miner)}`, ' long')
      + exKv('Time', esc(new Date(b.time * 1000).toLocaleString()))
      + exKv('Confirmations', num(conf)) + exKv('Sends', num(sends) + (own ? ` <span class="ex-faint">and ${num(own)} of the chain’s own entries</span>` : '')) + exKv('Size', num(b.size) + ' bytes')
      + exKv('Block id', b.id ? `<span class="mono">${b.id}</span> ${exCopy(b.id)}` : '–', ' long')
      + exKv('The block before', b.prev && b.height > 0 ? `<a class="mono" href="#explorer/block/${b.height - 1}">${b.prev}</a>` : '<span class="ex-faint">none: this is the first block</span>', ' long'));
    sc.hidden = !b.txs.length; put('ex-b-sh', sends === b.txs.length ? (sends === 1 ? '1 send in this block' : num(sends) + ' sends in this block') : 'In this block');
    setHTML($('#ex-b-sends'), `<table class="ex-t"><thead><tr><th scope="col">From</th><th scope="col">To</th><th scope="col" class="r">Amount</th><th scope="col">Fee</th></tr></thead><tbody>${b.txs.map(t => t.send
      ? `<tr${t.id ? ` class="click" data-act="ex-open" data-to="explorer/tx/${t.id}"` : ''} title="${t.id}"><td>${exEnd(t.from)}</td><td>${exEnd(t.to)}</td><td class="r">${t.id ? `<a href="#explorer/tx/${t.id}" aria-label="Open this send of ${esc(fmt(t.amount, 2, 8))} GOOSE"><b>${esc(fmt(t.amount, 2, 8))}</b></a>` : `<b>${esc(fmt(t.amount, 2, 8))}</b>`}</td><td>${esc(fmt(t.fee, 2, 8))}</td></tr>`
      : `<tr title="${t.id}"><td colspan="4" class="ex-faint">An entry of the chain’s own (the keys of the science fetchers). It moves no GOOSE.</td></tr>`).join('')}</tbody></table>`);
  }
  async function exPullBlock() {
    const q = EX.r.q, seq = ++EX.seq; if (q == null) return exBlockPaint();
    EX.busy = true;
    try { const b = await call('chain.block', typeof q === 'number' ? { height: q } : { id: q }); if (seq !== EX.seq) return; if (!b || typeof b !== 'object') throw 0; EX.b = exBlock(b); EX.miss = false; EX.err = ''; }
    catch (e) { if (seq !== EX.seq) return; EX.miss = /^No such block/.test(exWhy(e)); EX.err = EX.miss ? '' : exWhy(e); if (EX.miss) EX.b = null; }   // a block read before stays on show unless the chain dropped it
    EX.busy = false; exBlockPaint();
  }
  /* ---- one send ---- */
  const exFull = a => a == null ? '–' : `${a === S.info.address ? '<span class="chip m">you</span> ' : ''}<span class="mono">${esc(a)}</span> ${exCopy(a)}`;
  function exTxPaint() {
    const rec = $('#ex-x-rec'); if (!rec) return;
    const t = EX.x, id = EX.r.q, tip = tipHeight(), sub = $('#ex-x-sub'), again = '<button class="btn sm" data-act="ex-again">Look again</button>';
    const top = (kind, title, words) => { setHTML($('#ex-x-k'), kind); setHTML($('#ex-x-h'), title); setHTML(sub, words); };
    if (id == null) { top('Send', 'Send', ''); return setHTML(rec, exNote('That is not the id of a send.', 'The id of a send is 64 letters and digits (0 to 9, a to f).', EX_NEWEST)); }
    const idRow = exKv('Send id', `<span class="mono">${id}</span> ${exCopy(id)}`, ' long');
    if (!t) { top('Send', 'Send', ''); return setHTML(rec, EX.err ? exNote('The send could not be read.', esc(EX.err), again) : '<p class="ex-wait">Looking for the send…</p>'); }
    if (t.status === 'unknown') { top('Send', 'No send with this id', 'It is in no block, and it is not waiting at the node this wallet reads. A send made a moment ago can take a few seconds to show: this page looks again at every new block.');
      return setHTML(rec, idRow + `<div class="btns ex-acts">${again}<a class="btn sm" href="#explorer/block/${id}">Try it as a block id</a></div>`); }
    if (t.status === 'waiting') { top('Send', 'On its way', '<span class="chip y">waiting</span> The node has this send, and no block holds it yet. It usually lands in the next block: this page looks again at every new one.');
      return setHTML(rec, idRow); }
    const conf = Math.max(t.conf, tip != null ? tip - t.height + 1 : 0), mine = t.from === S.info.address ? 'From your wallet' : t.to === S.info.address ? 'To your wallet' : '';
    const block = `<a href="#explorer/block/${t.height}">${num(t.height)}</a>`, [ai, af] = esc(fmt(t.amount, 2, 8)).split('.');
    top((t.send ? 'Send' : 'Chain entry') + (mine ? ` <span class="chip m">${mine}</span>` : ''), t.send ? `${ai}${af ? `<span class="f">.${af}</span>` : ''} <small>GOOSE</small>` : 'An entry of the chain’s own',
      `<span class="chip m">in a block</span> In block ${block}, <span data-ago="${t.time}">${esc(ago(t.time))}</span>, with ${conf <= 1 ? 'no block on top of it yet' : num(conf - 1) + (conf === 2 ? ' block' : ' blocks') + ' on top of it'}.`);
    setHTML(rec, (t.send ? exKv('From', exFull(t.from), ' long') + exKv('To', exFull(t.to), ' long') + exKv('Amount', esc(fmt(t.amount, 2, 8)) + ' GOOSE') + exKv('Network fee', esc(fmt(t.fee, 2, 8)) + ' GOOSE')
        + ([t.amount, t.fee].every(v => /^\d+(\.\d{1,8})?$/.test(String(v).trim())) ? exKv('Total from the sender', esc(fmt(fromBase(toBase(t.amount) + toBase(t.fee)), 2, 8)) + ' GOOSE') : '')   // only from numbers that add up exactly
      : exKv('What it is', 'The keys of the science fetchers, set by the chain’s rules. It moves no GOOSE.'))
      + exKv('Block', block) + exKv('Confirmations', num(conf)) + exKv('Time', t.time ? esc(new Date(t.time * 1000).toLocaleString()) : '–') + idRow);
  }
  async function exPullTx() {
    const id = EX.r.q, seq = ++EX.seq; if (id == null) return exTxPaint();
    EX.busy = true; EX.xTip = tipHeight();   // the tip this answer is for: a send not in a block yet is asked for again when it moves
    try { const t = await call('chain.tx', { id }); if (seq !== EX.seq) return; if (!t || typeof t !== 'object') throw 0; EX.x = exTx(t); EX.err = ''; }
    catch (e) { if (seq !== EX.seq) return; if (!EX.x) EX.err = exWhy(e); }   // a send already on show stays as it is
    EX.busy = false; exTxPaint();
  }
  ACT['ex-copy'] = t => copyText(t.dataset.copy || '', t);
  ACT['ex-open'] = (t, e) => { if (!e.target.closest('a, button') && String(getSelection()) === '') location.hash = t.dataset.to; else if (e.target.closest('a')) location.hash = e.target.closest('a').getAttribute('href').slice(1); };
  FORMS['ex-find'] = () => { const f = $('#ex-q'), q = exQ(f.value), m = $('#ex-q-msg');
    if (q == null) { m.className = 'hint bad'; m.textContent = f.value.trim() ? 'Type a block height, like 1200, or the id of a block or a send (64 letters and digits).' : ''; return f.focus(); }
    m.textContent = ''; if (typeof q === 'number') { f.value = ''; location.hash = 'explorer/block/' + q; return; }
    // 64 hex digits: a send or a block. The send is asked for first; anything else is tried as a block, whose page says so if there is none.
    const seq = ++EX.fseq, go = to => { if (seq !== EX.fseq || !f.isConnected) return; f.value = ''; m.textContent = ''; location.hash = to; };
    m.className = 'hint'; m.textContent = 'Looking…';
    call('chain.tx', { id: q }).then(t => go((exTx(t).status === 'unknown' ? 'explorer/block/' : 'explorer/tx/') + q)).catch(() => go('explorer/block/' + q)); };
  IN['ex-q'] = () => { const m = $('#ex-q-msg'); EX.fseq++; m.textContent = ''; m.className = 'hint bad'; };

  function exPaint() {
    if (EX.r.page === 'block') return exBlockPaint(); if (EX.r.page === 'tx') return exTxPaint();
    const box = $('#ex-list'); if (!box) return;
    const r = EX.r, bs = EX.d, tip = tipHeight();
    setHTML(box, !bs ? (EX.err ? `<div class="ex-note"><p><b>The blocks could not be read.</b> ${esc(EX.err)}</p><button class="btn sm" data-act="ex-again">Try again</button></div>` : '<p class="ex-wait">Reading the blocks…</p>')
      : !bs.length ? `<div class="ex-note"><p><b>No blocks here.</b> ${r.top != null && tip != null && r.top > tip ? `The chain has not reached block ${num(r.top)} yet.` : 'The node has none for this page.'}</p><a class="btn sm" href="#explorer/blocks">Newest blocks</a></div>`
      : (EX.err ? `<p class="mut bad">The newest block could not be read just now: ${esc(EX.err)}</p>` : '') + `<table class="ex-t"><thead><tr><th scope="col">Block</th><th scope="col">Age</th><th scope="col">Found by</th><th scope="col" class="r">Sends</th><th scope="col" class="ex-id">Block id</th></tr></thead><tbody>${bs.map(exRow).join('')}</tbody></table>`);
    exHead(); if (r.page === 'home') exStats(); else exPager();
  }
  const exNext = d => d && d.next_before != null && int(d.next_before) > 0 ? int(d.next_before) : null;
  async function exPull() {
    if (EX.r.page === 'block') return exPullBlock(); if (EX.r.page === 'tx') return exPullTx();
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
    if (S.tab !== 'explorer' || !exLive() || EX.busy) return;
    const bs = EX.d, tip = tipHeight(); if (!bs || !bs.length) return exPull();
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
  // A send that is not in a block yet is asked for again at every new block.
  function exTick() { const r = EX.r, tip = tipHeight(); exPaint();
    if (r.page === 'block' && EX.miss && !EX.busy && typeof r.q === 'number' && tip >= r.q) exPullBlock();
    else if (r.page === 'tx' && EX.x && EX.x.status !== 'mined' && !EX.busy && tip !== EX.xTip) { EX.xTip = tip; exPullTx(); }
    else exFollow(); }
  const exAges = () => { $$('[data-ago]').forEach(e => { const t = ago(e.dataset.ago); if (e.textContent !== t) e.textContent = t; }); if (EX.r.page === 'home') exStats(); };
  ACT['ex-again'] = () => { EX.err = ''; exPaint(); exPull(); };
  WIRE.explorer = came => {
    const key = exHash(EX.r), moved = key !== EX.key, have = EX.r.page === 'block' ? EX.b : EX.r.page === 'tx' ? EX.x : EX.d;
    if (moved) { EX.key = key; EX.d = EX.b = EX.x = null; EX.next = null; EX.miss = false; EX.err = ''; EX.seq++; EX.busy = false; }
    exPaint();
    // another page of this tab: the top of the page, and its heading gets the keyboard (and is read out)
    if (moved && !came) { $('#stage').scrollTop = 0; const h = $('#ex-h, #ex-bl-h, #ex-b-h, #ex-x-h'); if (h) h.focus({ preventScroll: true }); }
    if (moved || !have) exPull(); else exFollow();
    every(() => { exAges(); exFollow(); }, 10000); every(() => { if (!EX.busy && (exLive() || EX.b || EX.x)) exPull(); }, 300000);
  };

  /* ================= SETTINGS (the old wallet's js/settings.js) =================
     Top to bottom: Your wallet (Backup, Sign a message, Check a proof, three tiles), the Kessler@Home setup steps,
     then how hard the PC works: two dials (the GPU's heat limit for Kessler@Home, the CPU threads for GOOSE mining)
     and three presets. Under it, "Everything else looks after itself" is a checklist of facts the wallet already
     has. Then Security with Updates beside it, and one closed "Advanced" section with everything else that can
     be set or read here: start-up, the proxy, the address, the wallet's own node, and plain facts.
     V.settings builds the page; setUpd() only flips states and patches text, so a control the person is touching
     is never rebuilt. The old wallet's GPU power dial has no command in the contract, so the GPU dial is the heat
     limit (science.set temp_limit_c), the same setting the Science tab has. Neither dial ever turns science on. */
  const NODE = { busy: false, want: false, err: '', at: 0 };
  const ST = { adv: false, sch: false, goUp: false, heatAt: 0, workAt: 0 };   // adv, sch: Advanced and the schedule stay open when the page is drawn again. goUp: come in at the Updates card. heatAt: the heat dial was last moved
  const PRESETS = [
    { id: 'quiet', name: 'Quiet', gpu: 30, txt: 'Fans stay low. Fine while you work or play.', th: () => 1 },
    { id: 'balanced', name: 'Balanced', gpu: 60, txt: 'Leaves half the PC for you.', th: max => Math.max(1, Math.ceil(max / 2)) },
    { id: 'flat', name: 'Flat out', gpu: 100, txt: 'Every thread but one goes to mining.', th: max => max },
  ];
  const threadsW = n => n + (n === 1 ? ' thread' : ' threads');
  // the marks in front of each checklist line: a tick, a dark-clay mark, a quiet "waiting", a quiet "i"
  const MARKS = {
    ok: '<svg class="st-mk" viewBox="0 0 26 26" role="img" aria-label="Fine"><circle cx="13" cy="13" r="13" fill="var(--mint-d)"/><path d="M7.5 13.4l3.7 3.7 7.3-7.6" fill="none" stroke="var(--paper)" stroke-width="2.6" stroke-linecap="round" stroke-linejoin="round"/></svg>',
    bad: '<svg class="st-mk" viewBox="0 0 26 26" role="img" aria-label="Needs a look"><circle cx="13" cy="13" r="13" fill="var(--clay-d)"/><path d="M13 7v7.2" fill="none" stroke="var(--paper)" stroke-width="2.8" stroke-linecap="round"/><circle cx="13" cy="18.7" r="1.7" fill="var(--paper)"/></svg>',
    wait: '<svg class="st-mk" viewBox="0 0 26 26" role="img" aria-label="Waiting"><circle cx="13" cy="13" r="13" fill="var(--line)"/><circle cx="7.6" cy="13" r="1.8" fill="var(--mute)"/><circle cx="13" cy="13" r="1.8" fill="var(--mute)"/><circle cx="18.4" cy="13" r="1.8" fill="var(--mute)"/></svg>',
    info: '<svg class="st-mk" viewBox="0 0 26 26" role="img" aria-label="For your information"><circle cx="13" cy="13" r="13" fill="var(--line)"/><circle cx="13" cy="8.3" r="1.8" fill="var(--ink)"/><rect x="11.6" y="11.6" width="2.8" height="7.6" rx="1.4" fill="var(--ink)"/></svg>',
  };
  const setH = (el, h) => { if (el && el._h !== h) { el._h = h; el.innerHTML = h; } };
  const into = el => { if (el) el.scrollIntoView({ behavior: RM ? 'auto' : 'smooth', block: 'start' }); };
  const monoS = t => `<span class="mono">${esc(t)}</span>`;
  const stDial = d => `<div class="st-dial ${d.cls}">
      <div class="st-dial-top"><div class="st-dial-id"><p class="eyebrow st-dial-key"><i aria-hidden="true"></i>${d.eyebrow}</p><h3>${d.title}</h3><p class="st-dial-sub">${d.sub}</p></div>
        <div class="st-num"><span class="st-big" data-b="st-${d.k}-now">–</span><span class="u" aria-hidden="true" data-b="st-${d.k}-u">${d.u}</span></div></div>
      <div class="st-rngwrap"><div class="st-rng"><i class="bar"></i><i class="fill"></i><input type="range" id="${d.id}" min="${d.min}" max="${d.max}" step="1" value="${d.val}" aria-label="${d.label}" aria-describedby="st-${d.k}-txt"></div>
        <div class="st-ticks" id="st-${d.k}-ticks" aria-hidden="true"></div></div>
      <p class="st-dial-txt" id="st-${d.k}-txt"></p></div>`;
  V.settings = () => {
    const i = S.info, s = S.settings || { threads: 1, max_threads: 1, proxy: '', start_mining: false, idle_lock: false, idle_lock_minutes: 15, own_node: false }, sc = S.sci || { temp_limit_c: 80 };
    const sw = (id, label, on, end = '') => `<div class="kv"><label for="${id}">${label}</label><span class="st-row-end">${end}<input type="checkbox" class="sw" id="${id}"${on ? ' checked' : ''}></span></div>`;
    const kv = (k, b) => `<div class="kv"><span>${k}</span><span class="v" data-b="${b}">…</span></div>`;
    const facts = (name, dot, list) => `<div><p class="eyebrow"><i class="dot" style="background:var(--${dot})"></i>${name}</p><ul>${list.map(t => `<li>${t}</li>`).join('')}</ul></div>`;
    const links = linkBtn('source', 'Source code', 'btn') + linkBtn('explorer', 'Chain explorer', 'btn');
    return head('Settings', 'One thing to set. The rest is already done.', '', langBtn()) + `<div class="page st"><div id="st-unread">${unreadCard(S.settings)}</div>
      <p class="eyebrow st-secl" id="st-wallet-h">Your wallet</p>
      <section class="card st-links st-tiles" aria-labelledby="st-wallet-h">
        <div class="st-link"><h3 class="st-tile-h">Backup</h3><p class="mut">24 words that bring this wallet back anywhere. Write them on paper. Anyone who has them can take your GOOSE.${i.passphrase ? ' This wallet also has a passphrase: the words alone do not open it.' : ''}</p>
          <div class="btns"><button class="btn ink" type="button" data-act="words">Show recovery words</button>${i.protected ? '<button class="btn" type="button" data-act="kf-save">Save a key file copy</button>' : ''}</div></div>
        <div class="st-link"><h3 class="st-tile-h">Sign a message</h3><p class="mut">Prove that this wallet is yours. It sends nothing.</p>
          <div class="btns"><button class="btn" type="button" data-act="msg-sign">Sign a message</button></div></div>
        <div class="st-link"><h3 class="st-tile-h">Check a proof</h3><p class="mut">Check a signed message someone gave you, here in the wallet.</p>
          <div class="btns"><button class="btn" type="button" data-act="msg-check">Check a proof</button></div></div>
      </section>

      <div class="sx st-kes">
        <section class="card sx-setup" aria-labelledby="sx-setup-title">
          <div class="sx-setup-head">
            <div class="sx-setup-name"><p class="eyebrow">Kessler@Home</p><h2 class="sx-setup-title st-h2" id="sx-setup-title" data-b="sx-stitle">Checking the science client</h2></div>
            <div class="sx-setup-end"><span class="sx-score" data-b="sx-score"></span><button class="btn sm" type="button" data-act="sx-setup">Account details</button></div>
          </div>
          <ol class="sx-steps" id="sx-steps"></ol>
          <p class="sx-setup-busy" id="sx-busy" role="status"></p>
        </section>
      </div>

      <section class="card key st-hero" aria-labelledby="st-hero-h">
        <div class="st-hero-top"><div class="st-hero-txt"><p class="eyebrow">Mining intensity</p><h2 class="st-h2" id="st-hero-h">How hard should this PC work?</h2>
          <p class="st-sub">Slide either dial, or pick a preset below. It takes effect straight away.</p></div>${A.settingsScene()}</div>
        <div class="st-dials">
          ${stDial({ k: 'p', cls: 'gpu', id: 'st-gpu', eyebrow: 'Kessler@Home · GPU', title: 'GPU work', sub: 'How much of the graphics card Kessler may use.', u: '%', min: 30, max: 100, val: sc.gpu_pct || 100, label: 'GPU work, in percent of the time' })}
          ${stDial({ k: 'g', cls: 'gpu', id: 'st-heat', eyebrow: 'Kessler@Home · GPU', title: 'GPU heat limit', sub: 'How hot the graphics card may get.', u: '°C', min: 60, max: 95, val: sc.temp_limit_c || 80, label: 'GPU heat limit, in degrees Celsius' })}
          ${stDial({ k: 'c', cls: 'cpu', id: 'st-th', eyebrow: 'GOOSE mining · CPU', title: 'CPU intensity', sub: 'How many of the processor’s threads mining may use.', u: '', min: 1, max: Math.max(1, s.max_threads), val: s.threads, label: 'CPU intensity, in threads' })}
        </div>
        <div class="st-presets-wrap"><p class="eyebrow" id="st-presets-h">Presets</p>
          <div class="st-presets" role="group" aria-labelledby="st-presets-h">${PRESETS.map(p => `<button type="button" class="st-preset" data-act="st-preset" data-preset="${p.id}" aria-pressed="false">
            <span class="st-preset-h"><b>${p.name}</b><span class="st-now" hidden>now</span></span><span class="st-preset-d">${p.txt}</span><span class="st-preset-v" data-b="st-p-${p.id}">CPU …</span></button>`).join('')}</div></div>
        <details class="st-sch" id="st-sch"${ST.sch ? ' open' : ''}>
          <summary><span class="st-adv-t"><b>Schedule</b><span class="st-sch-sub" data-b="st-sch-sum">Switch to a preset at set times, like a thermostat.</span></span>
            <span class="st-adv-chev" aria-hidden="true"><svg viewBox="0 0 24 24"><path d="M6 9l6 6 6-6"/></svg></span></summary>
          <div class="kv"><label for="st-sch-on">Follow the schedule</label><input type="checkbox" class="sw" id="st-sch-on"></div>
          <p class="st-sch-now" data-b="st-sch-now" role="status"></p>
          <div class="st-sch-rows" id="st-sch-rows"></div>
          <button class="btn sm" type="button" id="st-sch-add" data-act="sch-add">Add a change</button>
          <p class="st-sch-note">Rest stops mining and holds GPU science until the next change. The schedule never turns science on: off or paused stays that way. A change you make by hand lasts until the next one.</p>
        </details>
      </section>

      <section class="card st-auto" aria-labelledby="st-auto-h">
        <div class="st-auto-head"><h2 class="st-h2" id="st-auto-h">Everything else looks after itself</h2><span class="pill" id="st-auto-pill" style="--d:var(--faint)"><i></i><span data-b="st-auto-n">…</span></span></div>
        <div class="st-auto-cols"><div><p class="eyebrow">Connected</p><ul class="st-chks" id="st-list-a"></ul></div><div><p class="eyebrow">This PC</p><ul class="st-chks" id="st-list-b"></ul></div></div>
      </section>

      <div class="st-sec" id="st-security">
        <section class="card key st-seccard" aria-labelledby="st-sec-h">
          <h3><span class="st-h3l" id="st-sec-h">Security <span class="st-h3s">${i.protected ? 'Unlocked' : 'Not protected'}</span></span><span class="st-padwrap">${A.padlock()}</span></h3>
          ${i.protected ? `<div class="st-box"><p class="eyebrow">Lock</p><p class="st-sub">The key file is sealed with your password. Lock the wallet when you step away: locking stops mining, and the wallet asks for the password again.</p>
            <div class="btns"><button class="btn ink big" type="button" data-act="lock">Lock now</button></div>
            ${sw('st-idle', `Lock the wallet after ${s.idle_lock_minutes} minutes without use`, s.idle_lock)}</div>
            <div class="st-box"><p class="eyebrow">Password</p><p class="st-sub">Change the password that seals the key file. Your 24 words stay the same.</p>
            <div class="btns"><button class="btn" type="button" data-act="pw-change">Change password</button></div></div>`
          : `<div class="st-box"><p class="eyebrow">Wallet password</p><p class="st-sub">This wallet has no password, so anyone using this PC can send your GOOSE and read your recovery words. Add one to seal the key file.</p>
            <div class="btns"><button class="btn ink" type="button" data-act="pw-change">Add a password</button></div>
            ${s.idle_lock ? sw('st-idle', `Lock the wallet after ${s.idle_lock_minutes} minutes without use`, true) : ''}</div>`}
          <div class="st-box"><p class="eyebrow">Quit</p><p class="st-sub">Quitting stops mining, GPU science in BOINC (for every project on this PC) and the wallet’s own node. Nothing keeps running behind your back.</p>
            <div class="btns"><button class="btn" type="button" data-act="quit">Quit wallet</button></div></div>
          <div class="st-box"><p class="eyebrow">Report a bug</p><p class="st-sub">Tell the team what went wrong. It goes to your goose pool.</p>
            <div class="btns"><button class="btn" type="button" data-act="report">Report a bug</button></div></div>
        </section>
        <div class="st-side">
          <section class="card st-upcard" id="set-up" aria-label="Updates">${upCard()}</section>
        </div>
      </div>

      <details class="st-adv" id="st-adv"${ST.adv ? ' open' : ''}>
        <summary><span class="st-adv-t"><span class="st-adv-h">Advanced</span><span class="st-adv-s">Run my own node, a proxy, start-up, your address, and plain facts about this wallet.</span></span>
          <span class="st-adv-chev" aria-hidden="true"><svg viewBox="0 0 24 24"><path d="M6 9l6 6 6-6"/></svg></span></summary>
        <div class="st-adv-body">
          <div class="st-cols">
            <section class="st-blk" aria-labelledby="st-fx-h"><h3 id="st-fx-h">Start-up</h3>
              ${sw('st-start', 'Start mining when the wallet opens', s.start_mining)}
              ${sw('st-alone', 'Open and mine by itself when this PC restarts', alonePick(s))}
              <p class="mut">${i.protected ? 'This wallet has a password, so it never opens by itself.' : 'After a power cut too. The wallet does not add itself to your PC’s start-up apps: do that yourself. GPU science stays off until you turn it on.'}</p>
              ${sw('st-mtoast', 'Show a message for each payout from mining or the goose pool', s.mining_toasts)}
              ${sw('st-tray', 'Keep running in the tray when I close the window', s.keep_in_tray !== false)}
              ${sw('st-classic', 'Classic mining, as in 1.0.0. Try it if mining got slower after an update.', s.classic_mining)}
              ${RM ? '<p class="st-note">This PC asks apps to reduce motion, so the wallet stays still.</p>' : ''}
            </section>
            <section class="st-blk" aria-labelledby="st-px-h"><h3 id="st-px-h">Proxy <span class="pill" id="st-px-pill" style="--d:var(--faint)"><i></i><span data-b="st-px-n">…</span></span></h3>
              <p class="mut">Everything the wallet sends can go through a proxy of yours. Leave it empty for none.</p>
              <p class="mut" data-b="st-px-sci"></p>
              <form class="st-proxy" data-form="proxy"><input class="field mono" id="st-proxy" placeholder="socks5://host:port" autocomplete="off" autocapitalize="none" spellcheck="false" aria-label="Proxy address" value="${esc(s.proxy)}"><button class="btn">Save</button></form>
              <p class="mut" id="st-proxy-msg" role="status"></p>
            </section>
          </div>
          <div class="st-cols">
            <section class="st-blk" aria-labelledby="st-wallet-h"><h3 id="st-wallet-h">Your address</h3>
              <div class="st-addr">${esc(i.address || '')}</div>
              <div class="btns st-btns"><button class="btn" type="button" data-act="st-copy">Copy address</button><button class="btn" type="button" data-act="bk-open">Address book</button></div>
            </section>
            <section class="st-blk st-node" id="st-node-cell" aria-labelledby="st-node-h"><h3 id="st-node-h">This wallet’s node <span class="pill" id="st-node-pill"><i></i><span data-b="st-node-n">…</span></span></h3>
              ${sw('st-node', 'Run my own node', s.own_node)}
              <p class="mut" id="st-node-s"><span class="n-off"><b>Off:</b> light and quick, trusts the goose pool for your balance.</span> <span class="n-on"><b>On:</b> checks everything itself, uses more disk and memory, syncs first.</span></p>
              <p class="mut st-busy" role="status" data-b="st-node-busy"></p><p class="mut bad" role="alert" data-b="st-node-err"></p><p class="mut" id="st-node-fix" hidden><button class="link" type="button" data-act="node-help">What you can do</button></p>
              ${kv('Status', 'st-n-status')}${kv('Chain height', 'st-n-height')}
            </section>
          </div>
          <section class="st-blk st-about" id="st-about" aria-labelledby="st-about-h"><h3 id="st-about-h" tabindex="-1">About this wallet</h3>
            <p class="st-about-lede">GOOSECOIN WALLET <b>${esc(i.version || '')}</b> on <b>${esc(i.net || '')}</b>, in <b data-b="st-ed">${edWords()}</b>.</p>
            <div class="st-about-cols">
              ${facts('The screens', 'mint-d', ['The screens cannot reach the internet or your files.', 'No fonts or scripts are loaded from the internet.'])}
              ${facts('Your keys', 'clay', ['Your keys stay in the wallet under the screens.', i.protected ? 'The key file is sealed with your password.' : 'No password: the key file is not sealed.'])}
              ${facts('This wallet', 'yolk', ['Signatures are post-quantum (ML-DSA-44).', 'Quitting stops mining and GPU science.'])}
            </div>
            ${links ? `<div class="btns st-btns">${links}</div>` : ''}
          </section>
        </div>
      </details>
    </div>`;
  };
  // one dial from its slider: the number, the filled bar, the ticks and the sentence under it
  function gpuText(v) {
    const s = S.sci; if (!s) return 'Asking the wallet…';
    if (s.client === 'none') return 'No BOINC was found on this PC, so there is no GPU science to hold back.';
    // where the temperature cannot be read the limit cannot work: say so
    const now = s.temp_c != null ? ` The card is at ${s.temp_c} °C now.` : sciCold(s) ? '' : sciHeld(s) ? ' The wallet cannot read this card\'s temperature now.' : ' The wallet cannot read this card\'s temperature now, so the limit cannot hold science back.';
    return s.gpu === 'on' ? `GPU science holds at ${v} °C and goes on by itself once the card has cooled.${now}`
      : sciHeld(s) ? `GPU science holds at ${v} °C. It is on hold now and goes on by itself when the hold ends.${now}`
      : `GPU science would hold at ${v} °C. It is ${s.gpu === 'paused' ? 'paused' : 'off'} now, and it stays off until you turn it on.${now}`;
  }
  function workText(v) {
    const s = S.sci; if (!s) return 'Asking the wallet…';
    if (s.client === 'none') return 'No BOINC was found on this PC, so there is no GPU science to turn up or down.';
    if (s.gpu_pct_live === false) return `The wallet keeps the dial at ${v}%, but it can only apply it to the science client it runs itself, on Windows. Science runs at full speed here.`;
    const how = v >= 100 ? 'Kessler runs all the time.' : `Kessler runs ${v}% of the time, with short pauses: cooler and quieter, and science credit comes slower.`;
    return how + (s.gpu === 'on' ? '' : ` Science is ${s.gpu === 'paused' ? 'paused' : 'off'} now, and this dial never turns it on.`);
  }
  function cpuText(v) {
    const s = S.settings; if (!s) return 'Asking the wallet…';
    return `Mining may use ${v} of ${threadsW(s.max_threads)}. One thread of this PC always stays free.` + (S.mining && !S.mining.on ? ' Mining is stopped now.' : '');
  }
  function ticksHTML(min, mid, max, unit) {
    const at = v => (max > min ? (v - min) / (max - min) * 100 : 100).toFixed(1);
    const vals = max > min ? [min].concat(mid > min && mid < max ? [mid] : [], [max]) : [max];
    return vals.map((v, n) => `<span${n === vals.length - 1 ? ' class="end"' : ''} style="--x:${at(v)}%"><i></i><b>${v}${unit}</b></span>`).join('');
  }
  function paintDial(k) {
    const g = k === 'g', p = k === 'p', el = $(p ? '#st-gpu' : g ? '#st-heat' : '#st-th'); if (!el) return;
    const v = +el.value, min = +el.min, max = +el.max, rng = el.parentNode;
    rng.style.setProperty('--f', max > min ? (v - min) / (max - min) : 1); rng.classList.toggle('off', el.disabled);
    el.setAttribute('aria-valuetext', p ? v + ' percent' : g ? v + ' degrees Celsius' : threadsW(v));
    put(`st-${k}-now`, el.disabled ? '–' : v); if (k === 'c') put('st-c-u', el.disabled ? '' : 'of ' + max);
    setH($(`#st-${k}-ticks`), ticksHTML(min, p ? 60 : g ? 80 : Math.round((min + max) / 2), max, p ? '%' : g ? '°' : ''));
    const txt = $(`#st-${k}-txt`), words = p ? workText(v) : g ? gpuText(v) : cpuText(v); if (txt.textContent !== words) txt.textContent = words;
  }
  // the preset that matches the CPU dial as it stands is shown selected (ink block, "now"); none when it matches none
  function markPresets() {
    const s = S.settings, t = s ? s.threads : 0, max = s ? s.max_threads : 0;
    const gp = S.sci && S.sci.client !== 'none' ? S.sci.gpu_pct : null;   // no BOINC: the GPU dial matches nothing
    const on = s ? PRESETS.filter(p => p.th(max) === t && (gp == null || p.gpu === gp)).pop() : null;   // on a PC with few threads two presets are the same: the last one says it best
    $$('.st-preset').forEach(b => { const p = PRESETS.find(x => x.id === b.dataset.preset), is = p === on;
      b.classList.toggle('on', is); b.setAttribute('aria-pressed', String(is)); $('.st-now', b).hidden = !is; b.disabled = !s;
      put('st-p-' + p.id, s ? 'CPU ' + threadsW(p.th(max)) + ' · GPU ' + p.gpu + '%' : 'CPU …'); });
  }
  /* the checklist: every line is read from what the wallet already told the screens (chain.status, mining.status,
     science.status, app.info, update.check). A line the wallet has no data for is not shown. [state, html]: ok,
     bad, wait, info. Words from the wallet go through esc(). */
  function stChecks() {
    const c = S.chain, m = S.mining, s = S.sci, i = S.info, h = tipHeight(), blk = monoS('block ' + (h == null ? '…' : num(h))), A1 = [], B1 = [];
    if (!c) A1.push(['wait', 'Asking for the chain']);
    else if (mini()) A1.push(c.synced ? ['ok', `Chain from the goose pool, at ${blk}`] : ['wait', `The goose pool is catching up, at ${blk}`]);
    else if (nodeDown()) A1.push(['bad', 'Your own node is not running. See Advanced, This wallet’s node.']);
    else A1.push(c.synced ? ['ok', `Your own node is in sync at ${blk}`] : ['wait', `Your own node is catching up, at ${blk}`]);
    if (!m) A1.push(['wait', 'Asking about mining']);
    else if (m.state === 'pool not answering') A1.push(['bad', 'The goose pool is not answering right now']);
    else if (m.on && m.state === 'waiting for the chain') A1.push(['wait', 'Mining waits for the chain']);
    else if (m.mode === 'alone') A1.push(m.on ? ['ok', 'Mining alone on your own node'] : ['info', 'Mining is off. When it runs, it mines alone on your own node.']);
    else A1.push(m.on ? ['ok', 'Mining with the RandomX pool'] : ['info', 'Mining is off. When it runs, it mines with the RandomX pool.']);
    if (!s) A1.push(['wait', 'Checking Kessler@Home']);
    else {
      const team = `the GOOSECOIN team (team ${int(s.team)})`;
      if (s.client === 'none') A1.push(['bad', 'No BOINC was found on this PC, so GPU science cannot run']);
      else if (s.client === 'installed') A1.push(s.boinc === 'connected' ? ['ok', 'The BOINC on this PC is connected'] : ['bad', esc(cap(s.boinc))]);
      else if (s.account === 'signed in') A1.push(['ok', `Kessler@Home signed in as ${monoS(s.account_name || 'your account')}`]);
      else if (s.account === 'working') A1.push(['wait', 'Setting up Kessler@Home']);
      else if (s.account === 'failed') A1.push(['bad', 'The Kessler@Home sign-in did not work. Try again on the Science tab.']);
      else A1.push(['bad', 'Not signed in to Kessler@Home yet. Use the setup steps above.']);
      if (s.team_state === 'joined') A1.push(['ok', `Team joined: ${monoS(team)}`]);
      else if (s.client === 'bundled' && s.account !== 'signed in') A1.push(['wait', 'The team joins by itself once you sign in']);
      else if (s.client === 'bundled') A1.push(s.team_state === 'not joined' ? ['bad', `Not on ${esc(team)} yet. Join it on the Science tab.`] : ['wait', 'Checking the team']);
      if (s.link === 'linked') A1.push(['ok', `Kessler@Home user ${monoS(s.user || '')} pays this wallet`]);
      else if (s.link === 'waiting for the code') A1.push(['wait', 'Linking your Kessler@Home account to this wallet']);
      else if (s.link === 'move waiting') A1.push(['wait', 'A move of your Kessler@Home account is waiting']);
      else if (s.client !== 'none') A1.push(['info', 'No Kessler@Home account pays this wallet yet']);
      if (s.client !== 'none') B1.push(s.gpu === 'on' ? ['ok', 'GPU science is on'] : s.stop_unsure ? ['bad', esc(s.note)] : sciHeld(s) ? ['info', esc(s.note)] : ['info', `GPU science is ${s.gpu === 'paused' ? 'paused' + (s.paused_until ? ' until ' + esc(clock(s.paused_until)) : '') : 'off'}. It stays off until you turn it on.`]);
      if (s.temp_c != null) B1.push(s.temp_c > s.temp_limit_c ? ['bad', `The GPU is at ${s.temp_c} °C, over its limit of ${s.temp_limit_c} °C`] : ['ok', `The GPU is at ${s.temp_c} °C`]);
      if (s.on_battery) B1.push(['info', s.pause_on_battery ? 'On battery, so GPU science holds' : 'This PC is on battery']);
    }
    if (keyLost()) B1.push(['bad', keyLine()]);
    else B1.push(i.protected ? ['ok', 'The key file is sealed with your password'] : ['info', 'No password: the key file is not sealed']);
    const k = upShown(), ver = monoS((k && k.version) || i.version || '');
    if (k && k.withdrawn) B1.push(['bad', `Wallet version ${ver} was withdrawn. See Updates, below.`]);
    else if (k && (k.state === 'refused' || k.state === 'failed')) B1.push(['bad', `Wallet version ${ver}. ${esc(upView().title)}.`]);
    else if (k && k.state === 'up to date') B1.push(['ok', `Wallet version ${ver}, up to date`]);
    else if (k && k.state === 'waiting' && k.latest) B1.push(['wait', `Wallet version ${ver}. Version ${monoS(k.latest)} is out.`]);
    else if (k && k.state === 'installed' && k.latest && !keyLost()) B1.push(['wait', `Version ${monoS(k.latest)} ${UP_ROW[+upByHand()]}`]);
    else B1.push(['info', `Wallet version ${ver}`]);
    return [A1, B1];
  }
  const chkHTML = rows => rows.map(([st, h]) => `<li class="st-chk ${st}">${MARKS[st]}<span class="st-chk-t">${h}</span></li>`).join('');
  function paintChecks() {
    const la = $('#st-list-a'); if (!la || !S.info) return;
    const [A1, B1] = stChecks(), all = A1.concat(B1).filter(x => x[0] !== 'info'), fine = all.filter(x => x[0] === 'ok').length, bad = all.some(x => x[0] === 'bad');
    setH(la, chkHTML(A1)); setH($('#st-list-b'), chkHTML(B1));
    put('st-auto-n', `${fine} of ${all.length} fine`); $('#st-auto-pill').style.setProperty('--d', bad ? 'var(--clay-d)' : fine === all.length ? 'var(--mint-d)' : 'var(--faint)');
  }
  function setUpd() {
    if (S.tab !== 'settings' || !$('#st-th')) return;
    const s = S.settings, sc = S.sci, c = S.chain;
    // while the heat dial is being moved it leads: an answer that was asked before the move must not pull it back
    const hr = $('#st-heat'); hr.disabled = !sc || sc.client === 'none'; if (sc) { if (Date.now() - ST.heatAt < 2500) sc.temp_limit_c = Math.max(60, Math.min(95, +hr.value | 0)); else hr.value = sc.temp_limit_c; } paintDial('g');
    const wr = $('#st-gpu'); wr.disabled = !sc || sc.client === 'none'; if (sc) { if (Date.now() - ST.workAt < 2500) sc.gpu_pct = Math.max(30, Math.min(100, +wr.value | 0)); else wr.value = sc.gpu_pct; } paintDial('p');
    const tr = $('#st-th'); tr.disabled = !s; if (s) { tr.max = Math.max(1, s.max_threads); if (document.activeElement !== tr) tr.value = s.threads; } paintDial('c'); markPresets();
    paintChecks(); schPaint(); swap($('#st-unread'), unreadCard(s));
    if (sc) { setupPaint(sc); sxSheetPaint(); }
    if (!s) return;
    $('#st-start').checked = !!s.start_mining; const al = $('#st-alone'); al.checked = alonePick(s); al.disabled = !S.info || S.info.protected; $('#st-mtoast').checked = !!s.mining_toasts; $('#st-tray').checked = s.keep_in_tray !== false; $('#st-classic').checked = !!s.classic_mining; const idl = $('#st-idle'); if (idl) idl.checked = !!s.idle_lock;
    const px = $('#st-proxy'); if (document.activeElement !== px) px.value = s.proxy || '';
    // whose BOINC it is decides: the wallet gives its proxy to the client it runs itself, and never touches one the person installed
    put('st-px-sci', !sc || sc.client === 'none' ? '' : sc.client === 'installed' ? 'GPU science does not use it: it runs in the BOINC you installed, which has a proxy setting of its own.' : 'GPU science uses it too. The science client starts again when you change it.');
    put('st-px-n', s.proxy ? 'Proxy on' : 'No proxy'); $('#st-px-pill').style.setProperty('--d', s.proxy ? 'var(--mint-d)' : 'var(--faint)');
    const own = NODE.busy ? NODE.want : s.own_node, nc = $('#st-node-cell'), nb = $('#st-node');
    nc.classList.toggle('busy', NODE.busy); nc.classList.toggle('on', own); nb.checked = own; nb.disabled = NODE.busy;
    put('st-node-busy', !NODE.busy ? '' : NODE.want ? 'Starting your own node. This can take a few seconds…' : 'Switching to light mode. This can take a few seconds…'); 
    const nt = NODE.busy ? null : nodeTrouble(); put('st-node-err', NODE.busy ? '' : nt ? nodeWords(nt) : NODE.err); $('#st-node-fix').hidden = !nt;
    put('st-node-n', NODE.busy ? 'Switching…' : mini() ? 'Light mode' : 'Own node'); $('#st-node-pill').style.setProperty('--d', NODE.busy ? 'var(--yolk-d)' : mini() || nt ? 'var(--clay)' : 'var(--mint-d)'); $('#st-node-pill').classList.toggle('wait', NODE.busy);
    put('st-n-status', !c ? '…' : nodeDown() ? 'Not running' : c.peers == null ? (c.synced ? 'Chain from the goose pool' : 'The goose pool is catching up') : (c.synced ? 'In sync' : 'Catching up') + ', ' + c.peers + (c.peers === 1 ? ' peer' : ' peers'));
    put('st-n-height', tipHeight() == null ? '…' : num(tipHeight())); put('st-ed', edWords());
  }
  async function setSet(args) { try { S.settings = tidySettings(await call('settings.set', args)); if (S.mining && args.threads) S.mining.threads = S.settings.threads; setUpd(); rbPaint(); return true; } catch (e) { oops(e); pullSettings(); return false; } }
  const sendSetThreads = debounce(() => setSet({ threads: S.settings.threads }), 300);
  function setSetThreads(v) { const s = S.settings; if (!s) return; v = Math.max(1, Math.min(s.max_threads, v | 0)); if (v === s.threads) return; s.threads = v; setUpd(); sendSetThreads(); }
  IN['st-th'] = t => setSetThreads(+t.value);
  const sendWork = debounce(v => sciSet({ gpu_pct: v }), 350);
  IN['st-gpu'] = t => { if (!S.sci) return; const v = Math.max(30, Math.min(100, +t.value | 0)); ST.workAt = Date.now(); S.sci.gpu_pct = v; paintDial('p'); markPresets(); sendWork(v); };
  IN['st-heat'] = t => { if (!S.sci) return; const v = Math.max(60, Math.min(95, +t.value | 0)); ST.heatAt = Date.now(); S.sci.temp_limit_c = v; paintDial('g'); paintChecks(); sendTemp(v); };
  ACT['st-preset'] = t => { const p = PRESETS.find(x => x.id === t.dataset.preset), s = S.settings; if (p && s) { $('#st-th').value = p.th(s.max_threads); setSetThreads(p.th(s.max_threads)); if (S.sci && S.sci.client !== 'none') { ST.workAt = Date.now(); S.sci.gpu_pct = p.gpu; $('#st-gpu').value = p.gpu; paintDial('p'); sendWork(p.gpu); } } };
  /* the weekly schedule (settings.set schedule_on, schedule; issue 81): at set times the wallet switches to a preset, or
     to Rest. The wallet keeps the list and acts on it, also with the window closed; these rows only edit it. */
  const SCH_L = [['quiet', 'Quiet'], ['balanced', 'Balanced'], ['flat', 'Flat out'], ['rest', 'Rest']], DAY = ['Mon', 'Tue', 'Wed', 'Thu', 'Fri', 'Sat', 'Sun'];
  const SCH_D = [[127, 'Every day'], [31, 'Weekdays'], [96, 'Weekends']].concat(DAY.map((d, i) => [1 << i, d]));
  const hhmm = m => String(Math.floor(m / 60)).padStart(2, '0') + ':' + String(m % 60).padStart(2, '0');
  const schClock = m => new Date(2000, 0, 3, Math.floor(m / 60), m % 60).toLocaleTimeString([], { hour: 'numeric', minute: '2-digit' });   // as the time boxes show it
  const schList = () => (S.settings && Array.isArray(S.settings.schedule) ? S.settings.schedule : []);
  const lvName = k => (SCH_L.find(l => l[0] === k) || [k, k])[1];
  function schPaint() {
    const el = $('#st-sch-rows'); if (!el) return;
    const s = S.settings, on = !!(s && s.schedule_on), L = schList(), nx = s && s.schedule_next;
    const opt = (list, v) => list.map(([k, n]) => `<option value="${k}"${String(k) === String(v) ? ' selected' : ''}>${n}</option>`).join('');
    $('#st-sch-on').checked = on; $('#st-sch-on').disabled = !s; $('#st-sch-add').disabled = !s || L.length >= 8;   // not while busy: a click there right after a time box is kept (below)
    setH(el, L.map((c, i) => `<div class="st-sch-row"><input type="time" class="field" id="sch-t-${i}" value="${hhmm(c.at)}" aria-label="Change ${i + 1}: time">
      <select class="field" id="sch-d-${i}" aria-label="Change ${i + 1}: days">${opt(SCH_D.some(d => d[0] === c.days) ? SCH_D : SCH_D.concat([[c.days, 'Some days']]), c.days)}</select>
      <select class="field" id="sch-l-${i}" aria-label="Change ${i + 1}: switch to">${opt(SCH_L, c.level)}</select>
      <button class="btn sm" type="button" data-act="sch-del" data-i="${i}" aria-label="Remove change ${i + 1}">×</button></div>`).join(''));
    $$('#st-sch-rows .field, #st-sch-rows .btn').forEach(f => { f.disabled = SCH.busy; });
    put('st-sch-sum', !s || !on ? 'Off. Switch to a preset at set times, like a thermostat.' : `On, ${L.length} ${L.length === 1 ? 'change' : 'changes'}` + (s.schedule_now ? `. Now: ${lvName(s.schedule_now)}.` : '.'));
    put('st-sch-now', !s ? '' : !on ? 'Off. The dials stay as you set them.' : !L.length ? 'On, with no changes yet. Add one.'
      : s.schedule_now == null ? 'This PC’s clock cannot be read, so the schedule waits.'
      : `Now: ${lvName(s.schedule_now)}.` + (nx ? ` Next: ${lvName(nx.level)}, ${DAY[Math.floor(nx.at / 1440)]} ${schClock(nx.at % 1440)}.` : ''));
  }
  // one edit at a time: each sends the whole list, so the rows wait for the answer before the next edit
  const SCH = { busy: false };
  const schSend = async L => { SCH.busy = true; schPaint(); await setSet({ schedule: L }); SCH.busy = false; schPaint(); pullMining(); pullScience();
    if (SCH.add) { SCH.add = false; ACT['sch-add'](); } };
  CH['st-sch-on'] = t => setSet({ schedule_on: t.checked }).then(() => { pullMining(); pullScience(); });
  // a new change starts at the next full hour, so it does not act the moment it is added (unless it is the only one)
  ACT['sch-add'] = () => { const L = schList(), d = new Date(); if (SCH.busy) { SCH.add = true; return; } if (L.length < 8) schSend(L.concat([{ days: 127, at: (d.getHours() + 1) % 24 * 60, level: 'quiet' }])); };
  ACT['sch-del'] = t => !SCH.busy && schSend(schList().filter((c, i) => i !== +t.dataset.i));
  // the rows' fields are sch-<t|d|l>-<row>: one change handler for all of them
  function schEdit(t) {
    const [, k, i] = t.id.split('-'), L = schList().map(c => Object.assign({}, c)), c = L[+i]; if (!c) return;
    if (k === 't') {
      const [h, m] = String(t.value).split(':').map(Number); if (!(h >= 0 && h < 24 && m >= 0 && m < 60)) { t.value = hhmm(c.at); return; } if (c.at === h * 60 + m) return; c.at = h * 60 + m; }
    else if (k === 'd') c.days = +t.value; else c.level = t.value;
    schSend(L);
  }
  ACT['st-copy'] = t => { if (S.info && S.info.address) copyText(S.info.address, t); };
  ACT['see-up'] = () => { if (S.tab === 'settings') return into($('#set-up')); ST.goUp = true; location.hash = 'settings'; };
  // "Run my own node": the wallet switches between light mode and its own node without a restart. It can take a few
  // seconds and it can fail. Afterwards app.info is read again (the edition may have changed) and everything that
  // depends on it is painted again: where the balance comes from, the peers, the mining line.
  CH['st-node'] = t => {
    if (NODE.busy || !S.settings) { t.checked = !t.checked; return; }
    return nodeGo(t.checked);
  };
  // renew: node.renew first, the person's word that the node starts in a new folder (the old one is kept)
  async function nodeGo(want, renew) {
    Object.assign(NODE, { busy: true, want, err: '', at: Date.now() }); setUpd();
    let gone = false;
    try {
      if (renew) NODE.kept = (await call('node.renew')).kept;
      S.settings = tidySettings(await (renew ? call('settings.get') : call('settings.set', { own_node: want })));
      const i = await call('app.info'); S.info = i; gone = i.wallet !== 'open';
      if (!gone) await Promise.all([pullChain(), pullWallet(true), pullMining()]);
    } catch (e) { if (coded(e)) gone = true; else { NODE.err = (e && e.message) || 'It did not switch. Try again in a moment.'; await Promise.all([pullSettings(), pullChain()]); } }
    NODE.busy = false;
    if (gone) { if (S.mode === 'app') route(); return; }
    if (S.mode !== 'app') return;
    paintEd(); paintChain();
    if (S.tab === 'settings') setUpd(); else if (!$('.sheet')) show();   // Settings patches itself, so the switch keeps its place
  }
  // the own node is not running: what is wrong and the ways out. Nothing here happens without a click, and the old
  // folder is never deleted
  ACT['node-help'] = () => {
    const t = nodeTrouble(); if (!t) return;
    const way = (how, name, words) => `<div class="node-way"><button class="btn" type="button" data-act="node-way" data-how="${how}">${name}</button><p class="mut">${words}</p></div>`;
    openSheet(nodeTitle(t), `<p>${esc(nodeWords(t))}</p><p>Your keys and your GOOSE are safe: the node only keeps a copy of the chain.</p>`
      + (t.running ? '' : way('again', 'Try again', 'Starts the node now, in the folder it has.'))
      + (mini() ? '' : way('light', 'Use light mode', 'The goose pool tells the wallet its balance, so the pool sees your address. You can turn your own node on again in Settings.'))
      + (t.renew ? way('renew', 'Start with a new folder', 'What the node saved on this PC cannot be used. The node downloads the chain again, which takes time and disk space. The old folder is kept beside the new one: nothing is deleted.') : '')
      + '<p class="mut" id="node-msg" role="status"></p>');
  };
  ACT['node-way'] = async t => {
    if (NODE.busy) return;
    const how = t.dataset.how, m = $('#node-msg'), btns = $$('.node-way .btn');
    btns.forEach(b => { b.disabled = true; }); m.className = 'mut'; m.textContent = 'This can take a few seconds…';
    await nodeGo(how !== 'light', how === 'renew');
    if (!m.isConnected) return;   // the sheet was closed, or the wallet locked
    if (NODE.err) { btns.forEach(b => { b.disabled = false; }); m.className = 'mut bad'; m.textContent = dot(cap(NODE.err)); return; }
    closeSheet(); if (S.tab !== 'settings') show();
    toast(how === 'light' ? 'Light mode is on' : 'Your own node is running', how === 'light' ? 'The goose pool reports your balance.' : how === 'renew' ? 'It downloads the chain again. The old folder is kept: ' + NODE.kept : 'It catches up with the chain by itself.', how === 'renew' ? 15000 : 6000, 'calm');
  };
  CH['st-start'] = t => setSet({ start_mining: t.checked });
  CH['st-alone'] = t => setSet({ open_alone: t.checked });
  CH['st-mtoast'] = t => setSet({ mining_toasts: t.checked });
  CH['st-idle'] = t => setSet({ idle_lock: t.checked });
  CH['st-tray'] = t => setSet({ keep_in_tray: t.checked });
  CH['st-classic'] = t => setSet({ classic_mining: t.checked });
  FORMS.proxy = async () => { const m = $('#st-proxy-msg'), v = $('#st-proxy').value.trim(); m.className = 'mut'; m.textContent = 'Saving…';
    try { S.settings = tidySettings(await call('settings.set', { proxy: v })); setUpd(); m.textContent = S.settings.unread ? 'Kept. Press “Use these settings” at the top of this page to go online with it.' : S.settings.proxy ? 'Saved. Traffic goes through it.' : 'Saved. Traffic goes direct.'; }
    catch (e) { m.className = 'mut bad'; m.textContent = e.message; } };
  // update.check is asked once each time Settings opens (the wallet itself allows one look at the log a minute)
  WIRE.settings = came => { if (SX.goSetup) { SX.goSetup = false; requestAnimationFrame(() => { const h = $('#sx-setup-title'); if (h) h.scrollIntoView({ block: 'center', behavior: RM ? 'auto' : 'smooth' }); }); } if (!NODE.busy && Date.now() - (NODE.at || 0) > 60000) NODE.err = ''; setUpd(); pullSettings(); pullScience();
    if (came) UP.err = ''; if (came || !S.up) upCheck(true); every(upTick, 5000); every(pullScience, 20000);
    const adv = $('#st-adv'); adv.addEventListener('toggle', () => { ST.adv = adv.open; });
    const sch = $('#st-sch'); sch.addEventListener('toggle', () => { ST.sch = sch.open; });   // closed until asked, kept open while the page is redrawn
    if (ST.goUp) { ST.goUp = false; after(() => into($('#set-up')), 80); } };
  ACT.lock = async () => { try { await call('wallet.lock'); S.info = await call('app.info'); route(); } catch (e) { oops(e); } };
  ACT.quit = async () => { await keyLook();
    if (keyLost()) return openSheet('Quit without the key file?', `<p><b>${S.info.key_file_gone ? 'Your key file is gone from this PC' : 'The key file on this PC is damaged, or another file took its place'}, and this wallet holds the last copy of your key.</b> If you quit now, only your 24 words${S.info.passphrase ? ' and your passphrase' : ''} can bring your GOOSE back.</p><p>Put the key file back first, or make sure you have all 24 words on paper.${S.info.key_file_gone ? '' : ' If you put this file there yourself, quit the wallet and open it again to use it.'}</p><p class="err" id="q-err" role="alert"></p><div class="btns"><button class="btn go big" type="button" data-act="key-back" data-focus>Put the key file back</button><button class="btn" type="button" data-act="close">Stay</button><button class="btn" type="button" data-act="quit-now">Quit without the key file</button></div>`);
    openSheet('Quit the wallet?', `<p>Quitting stops mining, GPU science in BOINC (for every project on this PC) and the wallet's own node. Then the window closes. Nothing keeps running behind your back.</p><p>Your GOOSE stays where it is, on the chain.</p><p class="err" id="q-err" role="alert"></p><div style="display:flex;gap:10px"><button class="btn" data-act="close">Stay</button><button class="btn ink big" style="flex:1" data-act="quit-now" data-focus>Quit wallet</button></div>`); };
  ACT['quit-now'] = async t => { const was = t.textContent; t.disabled = true; t.textContent = 'Stopping everything…'; try { await call('app.quit'); sheetBody('<p>Everything is stopped. You can close this window.</p>'); } catch (e) { const m = $('#q-err'); if (m) m.textContent = e.message; t.disabled = false; t.textContent = was; } };
  /* Report a bug (report.send): what went wrong, and if the person likes, what they were doing and a Discord name for a
     reply. The wallet adds its version, system, edition, the tab they came from, uptime, mining and science state and,
     unless unticked, its recent log scrubbed of addresses, keys, paths and IPs. "See what gets sent" shows it all. */
  // from the bug button of a tab, the report names that tab; from the Settings card, the tab the person came from
  ACT.report = t => { REPORT.tab = t && t.dataset && t.dataset.from === 'tab' ? S.tab : (S.prevTab || S.tab); const on = (TABS.find(x => x[0] === REPORT.tab) || [])[1];
    openSheet('Report a bug', `<form data-form="report" novalidate>
    <label class="lab" for="r-text">What went wrong?${on ? ` <span class="mut">(on the ${on} tab)</span>` : ''}</label><textarea class="field" id="r-text" rows="4" ${FIELD_OFF}></textarea>
    <p class="mut" id="r-n">0 / 1000</p>
    <label class="lab" for="r-doing">What were you doing? <span class="mut">(optional)</span></label><textarea class="field" id="r-doing" rows="2" ${FIELD_OFF}></textarea>
    <label class="lab" for="r-contact">Your Discord name, for a reply <span class="mut">(optional)</span></label><input class="field" id="r-contact" maxlength="40" ${FIELD_OFF}>
    <label class="sw-t"><input type="checkbox" id="r-log" checked><span>Add the recent log (addresses, keys, paths and IPs are taken out first)</span></label>
    <details id="r-prev-box"><summary>See what gets sent</summary><pre class="proofbox" translate="no" id="r-prev" style="height:180px">…</pre></details>
    <p class="mut">Sent to your goose pool and read by the team. Do not paste keys, passwords or secret words.</p>
    <p class="err" id="r-warn" role="status"></p>
    <p class="err" id="r-err" role="alert">${REPORT.solo() ? 'Reports go through your goose pool.' : ''}</p>
    <div style="display:flex;gap:10px"><button class="btn" type="button" data-act="close">Cancel</button><button class="btn go big" id="r-go" style="flex:1" disabled>Send</button></div></form>`); };
  // lengths count characters (code points) of the trimmed text, as the desk does; a long paste is never cut, Send waits
  const REPORT = { solo: () => !!S.mining && S.mining.mode === 'alone', n: v => [...v.trim()].length,
    args: () => ({ text: $('#r-text').value, doing: $('#r-doing').value, contact: $('#r-contact').value, tab: REPORT.tab || S.prevTab || S.tab, log: $('#r-log').checked }),
    // a warning (never a block) when what was typed looks like a key, a password or secret words
    warn: () => { clearTimeout(REPORT.wt); REPORT.wt = setTimeout(async () => { const w = $('#r-warn'); if (!w) return;
      try { const r = await call('report.send', Object.assign(REPORT.args(), { preview: true })); if (w.isConnected) w.textContent = r && r.warn ? 'This looks like it holds a key, a password or secret words. Take them out before you send.' : ''; } catch (e) { if (w.isConnected) w.textContent = ''; } }, 400); },
    prev: async () => { const box = $('#r-prev-box'), pre = $('#r-prev'); if (!box || !box.open) return;
      try { const r = await call('report.send', Object.assign(REPORT.args(), { preview: true })); if (pre.isConnected) pre.textContent = r.preview; }
      catch (e) { if (pre.isConnected) pre.textContent = 'No preview yet: ' + dot(e && e.message); } } };
  IN['r-text'] = t => { REPORT.warn(); const n = REPORT.n(t.value), long = n > 1000; $('#r-go').disabled = n < 5 || long || REPORT.solo();
    $('#r-n').textContent = n + ' / 1000' + (long ? '. Too long: shorten it to send.' : ''); $('#r-err').textContent = REPORT.solo() ? 'Reports go through your goose pool.' : ''; };
  CH['r-log'] = () => REPORT.prev();
  document.addEventListener('toggle', e => { if (e.target && e.target.id === 'r-prev-box') REPORT.prev(); }, true);
  IN['r-doing'] = IN['r-contact'] = () => { REPORT.prev(); REPORT.warn(); };
  FORMS.report = async f => { const inp = $('#r-text'), btn = $('#r-go'), named = !!$('#r-contact').value.trim(); if (btn.disabled) return; btn.disabled = inp.readOnly = true; btn.textContent = 'Sending…';
    try { const r = await call('report.send', REPORT.args()); if (!f.isConnected) return;
      sheetBody('<p class="center" role="status"><b>Sent' + (r && /^[0-9A-F]{4}$/.test(r.id || '') ? ' as report #' + r.id : '') + '.</b> Thank you. The team will read it' + (named ? ' and may reply on Discord.' : '.') + '</p><div class="btns" style="justify-content:center"><button class="btn go big" data-act="close" data-focus>Done</button></div>'); const d = $('.sheet [data-focus]'); if (d) d.focus(); }
    catch (e) { if (!f.isConnected) return; $('#r-err').textContent = 'Not sent: ' + dot(e && e.message); btn.disabled = inp.readOnly = false; btn.textContent = 'Send'; inp.focus(); } };
  /* the 24 words again, behind the password. Shown only in this sheet; wiped when it closes. translate="no" (here and
     where they are typed back): a browser that translates the page must never change one. */
  const wordsOL = w => `<ol class="words" translate="no">${w.map(x => `<li><span>${esc(x)}</span></li>`).join('')}</ol>`;
  const warnUL = w => Array.isArray(w) && w.length ? `<ul class="warn">${w.map(x => `<li>${esc(x)}</li>`).join('')}</ul>` : '';
  ACT.words = () => openSheet('Your 24 words', `<form data-form="words"><p>These words open this wallet anywhere. Anyone who sees them can take your GOOSE, so make sure nobody is looking at your screen.</p>
    ${S.info.protected ? '<label class="lab" for="w-pw">Your password</label><input class="field" type="password" id="w-pw" autocomplete="current-password">' : ''}
    <p class="err" id="w-err" role="alert"></p><button class="btn go big">Show the words</button></form>`, () => { const b = $('#sheet-body'); if (b) b.innerHTML = ''; });
  FORMS.words = async f => { const pw = $('#w-pw'), btn = f.querySelector('button'); btn.disabled = true;
    try { const r = await call('wallet.words', { password: pw && pw.value ? pw.value : null }); if (pw) pw.value = ''; if (!f.isConnected) return;   // the sheet was closed meanwhile: the words are drawn nowhere
      sheetBody(`<p>Write them on paper, in this order. Do not photograph them or paste them anywhere.</p>${wordsOL(wordList(r.words))}${r.passphrase ? '<p class="warn"><b>This wallet also has a passphrase.</b> The words alone do not open it. The passphrase is not shown anywhere.</p>' : ''}${warnUL(r.warnings)}<button class="btn" data-act="close">Done, hide them</button>`); }
    catch (e) { if (!f.isConnected) return; const m = $('#w-err'); if (m) m.textContent = e.message; btn.disabled = false; } };
  /* the shortest password a new one may be (the backend refuses a shorter one too: PASSWORD_MIN in backend.rs) */
  const PW_MIN = 10, PW_SHORT = `Use at least ${PW_MIN} characters. Three or four words in a row work well.`;
  /* a copy of the sealed key file (wallet.backup): it opens only with the password; the 24 words stay the main way back */
  ACT['kf-save'] = () => openSheet('Save a key file copy', `<p>This saves a copy of the wallet’s sealed key file. It opens only with your password. Move it to a USB stick or another safe place.</p><p class="mut">If it is saved in a folder that syncs to a cloud drive, the sealed copy goes there too, and it is only as strong as your password.</p>
    <p class="mut">Your 24 words stay the main way back: they work even if the password is forgotten.</p><p class="err" id="kf-err" role="alert"></p><button class="btn go big" type="button" data-act="kf-go">Save the copy</button>`);
  ACT['kf-go'] = async t => { t.disabled = true;
    try { const r = await call('wallet.backup'); sheetBody(`<p>Saved. The copy is here:</p><p class="mono" style="word-break:break-all">${esc(r.path || '')}</p><p>Move it somewhere safe, away from this wallet. It opens with the password the wallet has now.</p><p class="err" id="kf-err" role="alert"></p><div class="btns">${r.can_show ? '<button class="btn go" type="button" data-act="kf-show">Show in folder</button>' : ''}<button class="btn" data-act="close">Done</button></div>`); }
    catch (e) { const m = $('#kf-err'); if (m) m.textContent = e.message; t.disabled = false; } };
  /* opens the folder of the copy just saved (desktop only: a web page cannot, and its answer has no can_show) */
  ACT['kf-show'] = async () => { const m = $('#kf-err'); if (m) m.textContent = '';
    try { await call('wallet.show_copy'); } catch (e) { const x = $('#kf-err'); if (x) x.textContent = e.message; } };
  /* a new password for the key file on this PC (wallet.password). The fields are wiped when the sheet closes. */
  ACT['pw-change'] = () => { const p = S.info.protected; openSheet(p ? 'Change password' : 'Add a password', `<form data-form="pw-change"><p>${p ? 'The new password seals the key file. Your address, your GOOSE and your 24 words stay the same.' : 'A password seals the key file on this PC, so nobody using it can send your GOOSE or read your words.'}</p>
    ${p ? '<label class="lab" for="pw-cur">Current password</label><input class="field" type="password" id="pw-cur" autocomplete="current-password">' : ''}
    <label class="lab" for="pw-new">New password</label><input class="field" type="password" id="pw-new" autocomplete="new-password">
    <p class="hint">At least ${PW_MIN} characters.</p><label class="lab" for="pw-new2">New password, again</label><input class="field" type="password" id="pw-new2" autocomplete="new-password">
    <p class="err" id="pw-err" role="alert"></p><button class="btn go big">${p ? 'Change password' : 'Add the password'}</button></form>`, () => { const b = $('#sheet-body'); if (b) b.innerHTML = ''; }); };
  FORMS['pw-change'] = async f => { const cur = $('#pw-cur'), a = $('#pw-new').value, b = $('#pw-new2').value, e = $('#pw-err'), btn = f.querySelector('button');
    if (!a) { e.textContent = 'Type a new password.'; return; }
    if ([...a].length < PW_MIN) { e.textContent = PW_SHORT; return; }
    if (a !== b) { e.textContent = 'The two new passwords are not the same. Type them again.'; return; }
    if (cur && !cur.value) { e.textContent = 'Type your current password.'; return; }
    e.textContent = ''; btn.disabled = true;
    try { await call('wallet.password', { password: cur ? cur.value : null, new_password: a }); const had = S.info.protected;
      try { S.info = await call('app.info'); } catch (x) {} show(); toast(had ? 'Password changed' : 'Password added', 'Use it the next time you unlock.'); }
    catch (x) { e.textContent = x.message; btn.disabled = false; if (cur) cur.select(); } };
  /* Signed messages (UI-CONTRACT.md): proof that this wallet holds its address, and a check of someone else's proof.
     The text and the proof live only in the open sheet, never in storage, the URL or the console; closing the sheet
     drops them. A signed message sends nothing and can never move GOOSE. */
  const dot = m => { m = String(m || 'try again in a moment'); return /[.!?…]$/.test(m) ? m : m + '.'; };
  const FIELD_OFF = 'autocomplete="off" autocapitalize="none" autocorrect="off" spellcheck="false"';
  ACT['msg-sign'] = () => openSheet('Sign a message', `<form data-form="msg-sign" novalidate><p>Paste the exact text the bot gave you. Signing proves you hold this wallet. It sends nothing and costs nothing, and it can never move your GOOSE.</p>
    <label class="lab" for="m-text">Text to sign</label><input class="field" id="m-text" ${FIELD_OFF}>
    <p class="err" id="m-err" role="alert"></p><button class="btn go big" id="m-go" disabled>Sign</button></form>`);
  IN['m-text'] = t => { $('#m-go').disabled = !t.value; $('#m-err').textContent = ''; };
  FORMS['msg-sign'] = async f => { const inp = $('#m-text'), btn = $('#m-go'); if (!inp.value || btn.disabled) return; btn.disabled = inp.readOnly = true; btn.textContent = 'Signing…';
    try { const r = await call('message.sign', { text: inp.value }); if (!f.isConnected) return;   // the sheet was closed meanwhile
      sheetBody(`<div class="paperpad"><span class="lab" style="margin:0">Signed by</span><span class="mono-wrap">${esc(r.address)}</span><span class="lab" style="margin:6px 0 0">You signed</span><span class="said" translate="no">${esc(r.message)}</span></div>
        <p>Pasting this proof shows the bot which address is yours.</p>
        <span class="lab" id="m-proof-l">Proof</span><pre class="proofbox" translate="no" id="m-proof" tabindex="0" aria-labelledby="m-proof-l">${esc(r.proof)}</pre>
        <div style="display:flex;gap:10px"><button class="btn" data-act="close">Done</button><button class="btn go big" style="flex:1" data-act="msg-copy">Copy proof</button></div>
        <p>Paste it to the bot. Discord turns a long paste into a file; that is fine.</p>`);
      $('.sheet [data-act="msg-copy"]').focus(); }
    catch (e) { if (!f.isConnected) return; $('#m-err').textContent = 'Not signed: ' + dot(e && e.message); btn.disabled = inp.readOnly = false; btn.textContent = 'Sign'; } };
  ACT['msg-copy'] = t => { const p = $('#m-proof'); if (p) copyText(p.textContent, t); };
  ACT['msg-check'] = () => openSheet('Check a signed message', `<form data-form="msg-check" novalidate><p>Paste a proof someone gave you. The wallet checks it right here. Nothing is sent anywhere.</p>
    <label class="lab" for="v-proof">Proof</label><textarea class="field proof-in" id="v-proof" rows="7" placeholder="-----BEGIN GOOSECOIN SIGNED MESSAGE-----" ${FIELD_OFF}></textarea>
    <p class="err" id="v-err" role="alert"></p><button class="btn go big" id="v-go" disabled>Check</button></form>`);
  IN['v-proof'] = t => { $('#v-go').disabled = !t.value.trim(); $('#v-err').textContent = ''; };
  FORMS['msg-check'] = async f => { const ta = $('#v-proof'), btn = $('#v-go'); if (!ta.value.trim() || btn.disabled) return; btn.disabled = ta.readOnly = true; btn.textContent = 'Checking…';
    try { const r = await call('message.verify', { proof: ta.value }); if (!f.isConnected) return;
      sheetBody(`<p class="hint ok" style="margin:0" role="status">The proof is good. Whoever holds this address signed this message.</p>
        <div class="paperpad"><span class="lab" style="margin:0">Signed by</span><span class="mono-wrap">${esc(r.address)}</span>${r.mine === true ? '<span class="chip m" style="align-self:flex-start">This is your wallet</span>' : ''}
          <span class="lab" style="margin:6px 0 0">Message</span><span class="said" translate="no">${esc(r.message)}</span></div>
        <p>A proof does not say when it was signed, or for whom.</p>
        <div style="display:flex;gap:10px"><button class="btn" data-act="msg-check">Check another</button><button class="btn go big" style="flex:1" data-act="close">Done</button></div>`);
      $('.sheet [data-act="close"].btn').focus(); }
    catch (e) { if (!f.isConnected) return; $('#v-err').textContent = 'This proof is not good: ' + dot(e && e.message); btn.disabled = ta.readOnly = false; btn.textContent = 'Check'; } };

  /* ================= UPDATES: the card on Settings, and the bar when this version was withdrawn =================
     The wallet looks at the public release log by itself and tells the screens with the update event. update.check
     also starts a look (the wallet allows one a minute), so the screens ask only when the wallet opens, when Settings
     opens and when the person clicks "Check now". "Update now" is one command: the wallet does every check itself, and restarts into
     the new version by itself once no send is on its way. Words from the wallet (versions, note, errors) are escaped before they go into the page. */
  const UP = { busy: false, now: false, err: '', said: 0, since: 0 };   // now: the person clicked "Update now" and it is not over yet
  const tidyUpdate = u => ({ version: String(u.version == null ? '' : u.version).slice(0, 40), state: String(u.state || '').slice(0, 40), latest: typeof u.latest === 'string' && u.latest ? u.latest.slice(0, 40) : null,
    ready_at: u.ready_at == null ? null : int(u.ready_at), note: String(u.note == null ? '' : u.note).slice(0, 600), checked_at: u.checked_at == null ? null : int(u.checked_at), withdrawn: u.withdrawn === true, update_now: u.update_now === true });
  // while the wallet is looking ("checking") the screens keep showing what it knew before, so nothing jumps
  const upLooking = () => !!S.up && S.up.state === 'checking';
  const upShown = () => upLooking() && S.upKnown ? S.upKnown : S.up;
  const upInstalling = k => UP.now || (!!k && k.state === 'installing');
  // a wallet that is open with a password never restarts into an installed version by itself: the restart would lock
  // it and stop mining (the wallet's restart_ok). Its screens ask the person to quit and open it again (issue 220).
  const upByHand = () => !!S.info && S.info.wallet === 'open' && !!S.info.protected;
  // what an installed version says, [a wallet that restarts by itself, one that is open with a password]: the row in
  // Settings' checks (after "Version 1.0.5") and the line on the Updates card
  const UP_ROW = ['is installed: the wallet restarts into it when no send is on its way', 'is installed: quit the wallet and open it again to finish the update'];
  const UP_CARD = ['The wallet restarts into it when no send is on its way. Mining and science carry on as they were.', 'Quit the wallet and open it again to finish the update. A wallet with a password does not restart by itself while it is open: the restart would lock it and stop mining.'];
  function setUpdate(u) {
    if (!u || typeof u !== 'object') return;
    u = tidyUpdate(u); const was = UP.now;
    if (u.state === 'checking') { if (!upLooking()) UP.since = Date.now(); UP.said = 0; }
    else { S.upKnown = u; if (u.state !== 'installing') UP.now = false; }
    S.up = u; upPaint();
    // "Update now" clicked away from Settings (Home's line) and the install did not go through: say so there
    if (was && !UP.now && !['installed', 'up to date'].includes(u.state) && S.mode === 'app' && S.tab !== 'settings')
      toast('The update was not installed', u.note || 'Settings, Updates says more.', 9000, 'calm', 'up-now');
  }
  // each state in plain words: tone (the color behind the goose), title, lines of [text, class], and which buttons show.
  // "off" (a build from source) and "refused" (a check failed) offer nothing to click.
  const UPV = {
    off: (k, note) => ({ check: false, title: 'Updates are off', lines: note }),
    'not checked yet': () => ({ title: 'Not checked yet' }),
    checking: () => ({ tone: 'y', title: 'Looking for a newer version…' }),
    'up to date': (k, note) => ({ tone: 'm', title: 'Up to date', lines: note }),
    waiting: (k, note, ver) => ({ tone: 'y', now: k.update_now, title: ver + ' is out', lines: [[`It installs by itself ${when(k.ready_at)}.`, 'plain']].concat(note) }),
    installed: (k, note, ver) => ({ tone: 'm', title: ver + ' is installed', lines: [[keyLost() ? keyLine() : UP_CARD[+upByHand()], 'plain']].concat(k.note === `Version ${k.latest} is installed and checked.` ? [] : note) }),
    offline: (k, note) => ({ title: 'Could not check', lines: note }),
    failed: (k, note) => ({ tone: 'c', title: k.latest ? 'The update was not installed' : 'The check did not finish', lines: note }),
    refused: k => ({ tone: 'c', check: false, title: 'A safety check failed', lines: [[k.note || 'Updates are stopped.', 'plain']] }),
  };
  function upView() {
    const k = upShown(), o = { version: (k && k.version) || (S.info && S.info.version) || '', tone: '', busy: upLooking(), title: '', meta: '', lines: [], now: false, check: true };
    if (!k) Object.assign(o, UP.err ? { title: 'The wallet did not answer' } : { title: 'Asking the wallet…', busy: true, check: false });
    else if (upInstalling(k)) Object.assign(o, { tone: 'y', busy: true, check: false, title: `${k.latest ? 'Version ' + k.latest : 'The new version'} is being installed`, lines: [['The download is checked before anything is installed. The wallet stays open.', '']] });
    else {
      const note = k.note ? [[k.note, '']] : [], ver = k.latest ? 'Version ' + k.latest : 'A newer version';
      Object.assign(o, Object.prototype.hasOwnProperty.call(UPV, k.state) ? UPV[k.state](k, note, ver) : { title: k.state || 'Updates', lines: note });
      o.meta = k.state === 'off' ? '' : upLooking() ? 'looking now' : k.checked_at ? 'checked ' + (Date.now() / 1000 - k.checked_at < 60 ? 'just now' : ago(k.checked_at)) : '';
      if (o.meta && Date.now() - UP.said < 7000) o.meta += ' · the wallet looks at most once a minute';
    }
    if (UP.err) o.lines = o.lines.concat([[UP.err, 'bad']]);
    return o;
  }
  // a button that has to wait keeps the keyboard: it is marked aria-disabled, never disabled
  const upBtn = (act, cls, label, wait) => `<button class="${cls}" data-act="${act}"${wait ? ' aria-disabled="true"' : ''}>${label}</button>`;
  function upCard() {
    // next to "Update now", "Check now" steps back to a plain link beside it
    const v = upView(), both = v.now && v.check, btns = (v.now ? upBtn('up-now', 'btn go', 'Update now', UP.busy || v.busy) : '') + (v.check ? upBtn('up-check', both ? 'link' : 'btn', 'Check now', UP.busy) : '');
    return `<h3>Updates <span class="pill" style="--d:var(--faint)"><i></i>running ${esc(v.version)}</span></h3>
      <div class="up-main"><i class="up-g ${v.tone}">${A.head(40)}</i><div class="up-w"><b class="up-title${v.busy ? ' busy' : ''}">${esc(v.title)}</b><span class="mut">${esc(v.meta)}</span></div></div>`
      + v.lines.map(([t, c]) => `<p class="st-sub up-line${c ? ' ' + c : ''}"${c === 'bad' ? ' role="alert"' : ''}>${esc(t)}</p>`).join('')
      + (btns ? `<div class="btns up-btns">${btns}</div>` : '');
  }
  // new markup goes into a box only when it changed, and the keyboard stays on the button it was on
  function swap(box, html) {
    if (box.dataset.h === html) return;
    const at = box.contains(document.activeElement) ? document.activeElement.dataset.act : '';
    box.dataset.h = html; box.innerHTML = html;
    const f = at && $(`[data-act="${at}"]`, box); if (f) f.focus();
  }
  // the bar: this version was withdrawn in the release log. It stands above every tab and above the unlock screen.
  function upBar() {
    const bar = $('#upbar'); if (!bar) return;
    const k = upShown(), on = !!k && k.withdrawn && S.mode != null, was = bar.hidden;
    bar.hidden = !on; if (was === on) placeToasts();   // the bar came or went
    if (!on) return swap(bar, '');
    const ver = k.latest ? 'version ' + k.latest : 'the newer version', Ver = ver.charAt(0).toUpperCase() + ver.slice(1), inst = upInstalling(k);
    const words = inst ? `${Ver} is being installed now.`
      : k.state === 'installed' ? `${Ver} is installed. Quit the wallet and open it again to start it.`
      : k.state === 'waiting' ? (k.update_now ? `Please update to ${ver} now, or it installs by itself ${when(k.ready_at)}.` : `${Ver} replaces it and installs by itself ${when(k.ready_at)}.`)
      : k.state === 'up to date' ? 'No newer version is out yet. The wallet keeps looking.'
      : k.note || 'Please update when a newer version is out.';
    swap(bar, `<i class="up-g">${A.head(38)}</i><p><b>This version was withdrawn.</b> ${esc(words)}</p>`
      + (S.mode === 'app' && S.tab !== 'settings' ? '<a class="link" href="#settings" data-act="see-up">See Updates</a>' : '')
      + (k.update_now && !inst ? upBtn('up-now', 'btn sm ink', 'Update now', UP.busy || upLooking()) : ''));
  }
  /* the key file is gone from this PC, damaged or swapped while the wallet holds its key (app.info key_file_gone and
     key_file_wrong, the key_file event): a bar above every tab and above the unlock screen until the file is back. Quitting would drop the last copy of the key. */
  const keyLost = () => !!S.info && (S.info.key_file_gone === true || S.info.key_file_wrong === true);
  const keyLine = () => S.info.key_file_gone ? 'The key file is gone from this PC. See the bar above.' : 'The key file on this PC is damaged, or another file. See the bar above.';
  const keySet = (gone, wrong) => { S.info = Object.assign({}, S.info, { key_file_gone: gone === true, key_file_wrong: wrong === true }); };
  function keyBar() {
    const bar = $('#keybar'); if (!bar) return;
    const on = keyLost() && S.mode != null, was = bar.hidden;
    bar.hidden = !on; if (was === on) placeToasts();
    swap(bar, !on ? '' : `<i class="up-g">${A.head(38)}</i><p>${S.info.key_file_gone ? '<b>Your key file is gone from this PC.</b> The wallet still holds your key, but only until it quits. Put the key file back now, and make sure you have your 24 words on paper.' : '<b>The key file on this PC is not the one this wallet opened.</b> It is damaged, or another file took its place. The wallet still holds your key, but only until it quits. Make sure you have your 24 words on paper, move that file away, then put yours back. If you put this file there yourself, quit the wallet and open it again to use it.'}</p>`
      + (S.mode === 'app' ? '<button class="link" type="button" data-act="words">See my 24 words</button>' : '')
      + '<button class="btn sm ink" type="button" data-act="key-back">Put the key file back</button>');
  }
  /* settings.json could not be read at this start (app.info settings_unread, settings.get unread): the wallet is offline
     and does not mine until the person has looked at the settings and pressed the button on the card in Settings. */
  function setBar() {
    const bar = $('#setbar'); if (!bar) return;
    const on = !!S.info && S.info.settings_unread === true && S.mode != null, was = bar.hidden;
    bar.hidden = !on; if (was === on) placeToasts();
    swap(bar, !on ? '' : `<i class="up-g">${A.head(38)}</i><p><b>Your settings could not be read.</b> The wallet stays offline and does not mine until you have looked at Settings.</p>`
      + (S.mode === 'app' && S.tab !== 'settings' ? '<a class="btn sm ink" href="#settings">Look at Settings</a>' : ''));
  }
  const unreadCard = s => !s || !s.unread ? '' : `<section class="card st-auto" aria-labelledby="su-h"><h2 class="st-h2" id="su-h">Look at these settings first</h2>
    <p style="margin:0"><b>The wallet could not read your settings, so everything on this page is as in a new wallet.</b> It connects to nothing and does not mine until you press the button here.</p>
    <p style="margin:0">If you use a proxy, such as Tor, type it in again. Without it, the goose pool and other servers see the internet address of this PC. Look at the idle lock, start-up mining, the schedule, science, its heat limit and your own node below too, and at “Allow a move” in the Science tab.</p>
    <form data-form="unread" style="display:grid;gap:12px;justify-items:start"><label class="lab" for="su-proxy">Proxy address (leave it empty for none)</label><input class="field mono" id="su-proxy" placeholder="socks5://host:port" autocomplete="off" autocapitalize="none" spellcheck="false" value="${esc(s.proxy)}">
    <p class="mut">Goose pool: ${s.pool_url ? monoS(s.pool_url) : 'none'}</p>
    <p class="err" id="su-err" role="alert"></p><button class="btn go big">Use these settings</button></form>
    <p class="mut">Why: ${esc(s.unread)}. That file is not lost: it stays in the wallet’s folder, under a name with “damaged” in it once you press the button. If another program is only holding the file, quit the wallet, close that program and open the wallet again: your old settings are then back.</p></section>`;
  FORMS.unread = async f => { const btn = f.querySelector('button'), e = $('#su-err'); btn.disabled = true; e.textContent = '';
    try { S.settings = tidySettings(await call('settings.set', { proxy: $('#su-proxy').value.trim(), checked: true })); S.info = await call('app.info'); setBar(); show();
      pullChain(); pullWallet(); pullMining(); pullScience(); toast('Settings saved', S.settings.proxy ? 'The wallet is online again, through your proxy.' : 'The wallet is online again, with no proxy.'); }
    catch (x) { e.textContent = dot(x && x.message); btn.disabled = false; } };
  const keyLook = async () => { try { const i = await G.call('app.info'); keySet(i.key_file_gone, i.key_file_wrong); } catch (e) {} keyBar(); };
  ACT['key-back'] = async t => { t.disabled = true;
    try { await call('wallet.put_back'); await keyLook(); if ($('.sheet')) closeSheet(); toast('Your key file is back', 'It is the same file as before.'); }
    catch (e) { const m = $('#q-err'), why = String((e && e.message) || 'Try again in a moment.'); await keyLook();
      if (m) m.textContent = why; else toast('The key file is not back', why.charAt(0).toUpperCase() + why.slice(1), 15000, 'calm', 'key-back'); t.disabled = false; } };
  function upPaint() { upBar(); paintUpHome(); const box = $('#set-up'); if (box) { swap(box, upCard()); paintChecks(); } }
  // Home's one line while a newer version waits out its day before it installs by itself: "1.0.1 is ready · Update
  // now". Only while "Update now" may install it (update_now: never during a release-key move), not when this version
  // was withdrawn (the bar above every tab already asks, with its own button), and not while the wallet installs by
  // itself. After a click on it the line stays, as "Installing 1.0.1…", until the wallet answers.
  const upHomeState = () => { const k = upShown(); if (!k || !k.latest || k.withdrawn) return '';
    return UP.now ? 'inst' : k.state === 'waiting' && k.update_now ? 'ready' : ''; };
  const upHomeIn = st => { const v = esc((upShown() || {}).latest || ''); return st === 'inst' ? `<i></i><span>Installing ${v}…</span>`
    : st ? `<i></i><span>${v} is ready</span><span class="sep" aria-hidden="true">·</span>${upBtn('up-now', 'link', 'Update now', UP.busy || upLooking())}` : ''; };
  const upHome = () => { const st = upHomeState(); return `<span class="pill up-rdy${st === 'inst' ? ' wait' : ''}" id="w-up" role="status" tabindex="-1" style="--d:var(--yolk-d)"${st ? '' : ' hidden'}>${upHomeIn(st)}</span>`; };
  function paintUpHome() {
    const el = $('#w-up'); if (!el) return;
    const st = upHomeState(), had = el.contains(document.activeElement);
    el.hidden = !st; el.classList.toggle('wait', st === 'inst'); swap(el, upHomeIn(st));
    if (had && st && !el.contains(document.activeElement)) el.focus();   // the button went (installing): the keyboard stays on the line
  }
  // a refusal shows in the card, in the wallet's own words. Away from Settings it is a calm toast.
  function upFail(e) {
    const m = e && e.message ? String(e.message).slice(0, 300) : 'That did not work. Try again in a moment.'; UP.err = m.charAt(0).toUpperCase() + m.slice(1);
    if (S.mode !== 'app' || S.tab !== 'settings') toast('That did not work', UP.err, 7000, 'calm');
  }
  // quiet: asked by the screens (Settings opened), not by a click. Then nothing is said about the one look a minute.
  async function upCheck(quiet) {
    if (UP.busy) return; UP.busy = true; if (!quiet) UP.err = ''; upPaint();
    try { const u = await call('update.check'); UP.said = quiet || !u || u.state === 'checking' ? 0 : Date.now(); setUpdate(u); if (UP.said) setTimeout(upPaint, 7200); }
    catch (e) { if (!quiet || !S.up) upFail(e); }
    UP.busy = false; upPaint();
  }
  // on Settings: keep "checked 3 min ago" fresh. While the wallet is looking, ask again in case the update event got
  // lost: asking in the first 50 seconds of a look can never start another look (the wallet allows one a minute).
  function upTick() { const t = Date.now() - UP.since; if (upLooking() && t > 4000 && t < 50000) upCheck(true); else upPaint(); }
  ACT['up-check'] = () => upCheck(false);
  ACT['up-now'] = async () => {
    if (UP.busy || UP.now || upLooking()) return; UP.busy = UP.now = true; UP.err = ''; UP.said = 0; upPaint();
    try { setUpdate(await call('update.now')); } catch (e) { UP.now = false; upFail(e); }
    UP.busy = false; upPaint();
  };

  /* ================= THE GATE: first run and unlock ================= */
  // GATE holds the setup secrets only while the setup screens are up. gateWipe() clears them.
  let GATE = null;
  const gateWipe = () => { GATE = { step: 'welcome', mode: null, words: null, rwords: '', warnings: [], ask: [] }; };
  const steps = (n, of) => `<div class="stepdots" role="img" aria-label="Step ${n} of ${of}">${Array.from({ length: of }, (_, i) => `<i${i === n - 1 ? ' class="on"' : ''}></i>`).join('')}</div>`;
  // what stands beside the goose on each screen: a lock where a password is asked, a sheet of paper for the words
  const GPROP = { kfile: 'paper', pass: 'lock', fpass: 'lock', unlock: 'lock', rwords: 'paper', words: 'paper', check: 'paper', restored: 'tick' };
  function gate(step) {
    S.mode = 'gate'; GATE.step = step; clearTimers(); closeSheet(); document.body.classList.remove('in-app'); delete document.body.dataset.tab;
    const i = S.info, tag = `<p class="eyebrow">GOOSECOIN WALLET${testnet() ? ' · test network' : ''}</p>`;
    const restore = GATE.mode === 'restore', forgot = GATE.mode === 'forgot';
    const H = {
      welcome: () => `${tag}<h1>A wallet for your GOOSE.</h1><p class="why">It lives in one small file. You hold the keys, and nobody else does.</p>
        <div class="card key gcard"><div class="choices"><button class="choice go" data-act="g-new"><b>Make a new wallet</b><span>You get 24 words to write down.</span></button><button class="choice" data-act="g-restore"><b>I have my 24 words</b><span>Bring back a wallet you already own.</span></button></div><div><button type="button" class="link" data-act="g-kfile">I have a key file copy</button></div></div>
        <div class="gate-lang">${langBtn()}</div>
        <p class="fine">${esc(i.version || '')} · ${esc(i.net || '')}</p>`,
      rwords: () => `${tag}<h1>Type your 24 words</h1><p class="why">${forgot ? 'They bring back this wallet with a new password. Words for another wallet change nothing.' : 'In the order you wrote them, one after another.'}</p>
        <form class="card key gcard" data-form="g-rwords"><label class="lab" for="g-rw">The 24 words</label><textarea class="field" id="g-rw" translate="no" rows="4" autocomplete="off" autocorrect="off" autocapitalize="none" spellcheck="false"></textarea>
        <p class="hint" id="g-rw-n" style="margin:0">0 of 24 words</p><p class="err" id="g-err" role="alert"></p>
        <div class="acts"><button type="button" class="link" data-act="g-back">Back</button><button class="btn go big">Continue</button></div>${steps(1, 2)}</form>`,
      kfile: () => `${tag}<h1>Open a key file copy</h1><p class="why">A copy you saved from your wallet. It opens with the password the wallet had when you saved it.</p>
        <form class="card key gcard" data-form="g-kfile"><label class="lab" for="g-kf">The key file copy</label><input class="field" type="file" id="g-kf" accept=".key,.json">
        <label class="lab" for="g-kpw">Its password</label><input class="field" type="password" id="g-kpw" autocomplete="current-password">
        <p class="err" id="g-err" role="alert"></p>
        <div class="acts"><button type="button" class="link" data-act="g-back">Back</button><button class="btn go big" id="g-go">Open my wallet</button></div></form>`,
      pass: () => `${tag}<h1>Lock it with a password</h1><p class="why">The password seals the key file. You type it each time you open the wallet. Use at least ${PW_MIN} characters.</p>
        <form class="card key gcard" data-form="g-pass">
        <div class="pair"><div><label class="lab" for="g-pw">Password</label><input class="field" type="password" id="g-pw" autocomplete="new-password"></div><div><label class="lab" for="g-pw2">Password, again</label><input class="field" type="password" id="g-pw2" autocomplete="new-password"></div></div>
        <details class="adv"><summary>Advanced</summary><div class="adv-in">
          <label class="sw-t"><input type="checkbox" id="g-pp-on"><span>${restore ? 'These words have a passphrase' : 'Add a passphrase to the 24 words'}</span></label>
          <div id="g-pp-box" class="adv-in" hidden><p class="warn"><b>${restore ? 'Type it exactly as it was.' : 'Forget the passphrase and the wallet is gone for good.'}</b>${restore ? 'A different passphrase opens a different, empty wallet. Nobody can look it up for you.' : 'It is an extra secret on top of the 24 words. Nobody can reset it or look it up, and the words alone will not open the wallet.'}</p>
            <div class="pair"><div><label class="lab" for="g-pp">Passphrase</label><input class="field" type="password" id="g-pp" autocomplete="off"></div><div><label class="lab" for="g-pp2">Passphrase, again</label><input class="field" type="password" id="g-pp2" autocomplete="off"></div></div></div>
        </div></details>
        <p class="err" id="g-err" role="alert"></p>
        <div class="acts"><button type="button" class="link" data-act="g-back">Back</button><button class="btn go big" id="g-go">${restore ? 'Bring my wallet back' : 'Make my wallet'}</button></div>
        <div><button type="button" class="link" data-act="g-skip">Go on without a password</button></div>
        <div class="warn" id="g-skip-box" hidden><b>No password: anyone who can read this file can spend from it.</b><p>Set a password if you do not want to lose your GOOSE.</p><div><button type="button" class="btn sm" data-act="g-skip-yes">I understand, use no password</button></div></div>
        ${steps(restore ? 2 : 1, restore ? 2 : 3)}</form>`,
      fpass: () => `${tag}<h1>Choose a new password</h1><p class="why">It seals the key file again. Your address and your GOOSE stay the same. Use at least ${PW_MIN} characters.</p>
        <form class="card key gcard" data-form="g-fpass">
        <div class="pair"><div><label class="lab" for="g-pw">New password</label><input class="field" type="password" id="g-pw" autocomplete="new-password"></div><div><label class="lab" for="g-pw2">New password, again</label><input class="field" type="password" id="g-pw2" autocomplete="new-password"></div></div>
        ${i.passphrase ? '<label class="lab" for="g-pp">This wallet’s passphrase</label><input class="field" type="password" id="g-pp" autocomplete="off"><p class="hint">The words open this wallet only with it.</p>' : ''}
        <p class="err" id="g-err" role="alert"></p>
        <div class="acts"><button type="button" class="link" data-act="g-back">Back</button><button class="btn go big" id="g-go">Open my wallet</button></div>${steps(2, 2)}</form>`,
      words: () => `${tag}<h1>Write these 24 words down</h1><p class="why">On paper, in this order. They are the only way back into this wallet if the key file is lost. This screen shows them once.</p>
        <div class="card key gcard">${wordsOL(GATE.words)}${warnUL(GATE.warnings)}<div class="acts"><span></span><button class="btn go big" data-act="g-wrote">I wrote them down</button></div>${steps(2, 3)}</div>`,
      check: () => `${tag}<h1>Check two of them</h1><p class="why">Read them from your paper, not from memory.</p>
        <form class="card key gcard" data-form="g-check">
        <div class="pair"><div><label class="lab" for="g-c1">Word ${GATE.ask[0] + 1}</label><input class="field mono" id="g-c1" translate="no" ${FIELD_OFF}></div><div><label class="lab" for="g-c2">Word ${GATE.ask[1] + 1}</label><input class="field mono" id="g-c2" translate="no" ${FIELD_OFF}></div></div>
        <p class="err" id="g-err" role="alert"></p><div class="acts"><button type="button" class="link" data-act="g-again">Show the words again</button><button class="btn go big">Open my wallet</button></div>${steps(3, 3)}</form>`,
      restored: () => `${tag}<h1>Your wallet is back.</h1><p class="why">Before you go in, read this once.</p>
        <div class="card key gcard">${warnUL(GATE.warnings)}<div class="acts"><span></span><button class="btn go big" data-act="g-enter">Open my wallet</button></div></div>`,
      unlock: () => `${tag}<h1>The goose is guarding your wallet.</h1><p class="why">${i.protected ? 'Type your password to open it.' : 'It has no password. Open it when you are ready.'}</p>
        <form class="card key gcard" data-form="unlock"><p class="eyebrow" title="${esc(i.address || '')}">${esc(shortA(i.address))}</p>
        ${i.protected ? '<label class="lab" for="u-pw">Password</label><input class="field" type="password" id="u-pw" autocomplete="current-password">' : ''}
        <div class="warn" id="g-move" role="alert" hidden></div>
        <p class="err" id="g-err" role="alert"></p><div class="acts"><button type="button" class="link" data-act="quit">Quit wallet</button><button class="btn go big">${i.protected ? 'Unlock' : 'Open my wallet'}</button></div>
        ${i.protected ? '<div><button type="button" class="link" data-act="g-forgot">Forgot your password? Use your 24 words</button></div>' : ''}</form>`,
    };
    root.innerHTML = `<div class="gate"><div class="gate-wrap"><div class="gate-art">${A.gateArt(GPROP[step])}</div><main class="gate-in">${H[step]()}</main></div></div>`;
    gateMove(); upBar(); keyBar(); setBar(); placeToasts(); const f = $('.gate-in input, .gate-in textarea') || (step === 'welcome' || step === 'unlock' ? $('.gate-in .choice.go, .gate-in .btn.go') : null); if (f && !mq.matches) f.focus(); if (mq.matches) scrollTo(0, 0);
  }
  // the unlock screen's warning; only its own box is painted, so a password being typed stays
  function gateMove() { const e = $('#g-move'); if (!e) return; const u = S.info && S.info.science_move; e.hidden = !u; if (e.dataset.u === String(u || '')) return; e.dataset.u = String(u || '');
    e.innerHTML = u ? `<b>Someone asked to move your science pay</b><p>Kessler@Home user ${esc(u)} is to be paid to another wallet. This wallet cannot cancel that while it is locked.</p><p>Open it now and keep it open until the warning on the Science tab is gone, then change your Kessler@Home password. A move that is not cancelled is made about 7 days after it was asked for.</p>` : ''; }
  // an error shows under the fields, and the goose shakes his head
  const gateErr = m => { const e = $('#g-err'); if (e) e.textContent = m || ''; const g = $('#gate-goose'); if (m && g && !RM) { g.classList.remove('nope'); void g.getBoundingClientRect(); g.classList.add('nope'); } };
  ACT['g-kfile'] = () => { GATE.mode = 'kfile'; gate('kfile'); };
  // a key file copy (wallet.import): its text is read here and handed over once; nothing of it is kept on the page
  FORMS['g-kfile'] = async () => { const f = $('#g-kf').files && $('#g-kf').files[0], pw = $('#g-kpw');
    if (!f) return gateErr('Choose the key file copy first.');
    if (!pw.value) return gateErr('Type the password the wallet had when you saved the copy.');
    if (f.size > 64 * 1024) return gateErr('That file is far too big to be a key file copy.');
    gateErr(''); const btn = $('#g-go'); $$('.gate-in button').forEach(x => { x.disabled = true; }); btn.textContent = 'Opening the key file…';
    try { const r = await call('wallet.import', { text: await f.text(), password: pw.value }); pw.value = ''; $('#g-kf').value = '';
      GATE.warnings = Array.isArray(r.warnings) ? r.warnings : []; if (GATE.warnings.length) gate('restored'); else enterFresh(); }
    catch (e) { $$('.gate-in button').forEach(x => { x.disabled = false; }); btn.textContent = 'Open my wallet'; gateErr(e.message); pw.select(); } };
  ACT['g-new'] = () => { GATE.mode = 'create'; gate('pass'); };
  ACT['g-restore'] = () => { GATE.mode = 'restore'; gate('rwords'); };
  ACT['g-back'] = () => { if ((GATE.step === 'pass' && GATE.mode === 'restore') || GATE.step === 'fpass') gate('rwords'); else if (GATE.mode === 'forgot') { gateWipe(); gate('unlock'); } else { gateWipe(); gate('welcome'); } };
  ACT['g-forgot'] = () => { gateWipe(); GATE.mode = 'forgot'; gate('rwords'); };
  ACT['g-skip'] = () => { $('#g-skip-box').hidden = false; $('#g-skip-box button').focus(); };
  ACT['g-skip-yes'] = () => gateMake(null);
  ACT['g-wrote'] = () => { const n = GATE.words.length, a = Math.floor(Math.random() * n); let b = Math.floor(Math.random() * (n - 1)); if (b >= a) b++; GATE.ask = [a, b].sort((x, y) => x - y); gate('check'); };
  ACT['g-again'] = () => gate('words');
  ACT['g-enter'] = () => enterFresh();
  CH['g-pp-on'] = t => { $('#g-pp-box').hidden = !t.checked; if (t.checked) $('#g-pp').focus(); };
  IN['g-rw'] = t => { const n = wordList(t.value).length; $('#g-rw-n').textContent = `${n} of 24 words`; $('#g-rw-n').className = 'hint' + (n === 24 ? ' ok' : ''); };
  FORMS['g-rwords'] = () => { const w = wordList($('#g-rw').value.toLowerCase()); if (w.length !== 24) return gateErr(`That is ${w.length} ${w.length === 1 ? 'word' : 'words'}. It takes all 24.`); GATE.rwords = w.join(' '); gate(GATE.mode === 'forgot' ? 'fpass' : 'pass'); };
  FORMS['g-pass'] = () => { const a = $('#g-pw').value, b = $('#g-pw2').value;
    if (!a) return gateErr('Type a password, or choose to go on without one below.');
    if ([...a].length < PW_MIN) return gateErr(PW_SHORT);
    if (a !== b) return gateErr('The two passwords are not the same. Type them again.');
    gateMake(a); };
  async function gateMake(password) {
    let passphrase = null;
    if ($('#g-pp-on').checked) { const a = $('#g-pp').value, b = $('#g-pp2').value; if (!a) return gateErr('Type the passphrase, or switch it off under Advanced.'); if (a !== b) return gateErr('The two passphrases are not the same. Type them again.'); passphrase = a; }
    gateErr(''); const btn = $('#g-go'); $$('.gate-in button').forEach(x => { x.disabled = true; }); btn.textContent = 'Sealing the key file…';
    try {
      if (GATE.mode === 'restore') { const r = await call('wallet.restore', { words: GATE.rwords, password, passphrase }); GATE.rwords = ''; GATE.warnings = Array.isArray(r.warnings) ? r.warnings : []; if (GATE.warnings.length) gate('restored'); else enterFresh(); }
      else { const r = await call('wallet.create', { password, passphrase }); GATE.words = wordList(r.words); GATE.warnings = Array.isArray(r.warnings) ? r.warnings : []; gate('words'); }
    } catch (e) { $$('.gate-in button').forEach(x => { x.disabled = false; }); btn.textContent = GATE.mode === 'restore' ? 'Bring my wallet back' : 'Make my wallet'; gateErr(e.message); }
  }
  // a forgotten password: the words bring this PC's wallet back, sealed with a new password (wallet.recover)
  FORMS['g-fpass'] = async () => { const a = $('#g-pw').value, b = $('#g-pw2').value, pp = $('#g-pp');
    if (!a) return gateErr('Type a new password.');
    if ([...a].length < PW_MIN) return gateErr(PW_SHORT);
    if (a !== b) return gateErr('The two passwords are not the same. Type them again.');
    if (pp && !pp.value) return gateErr('Type this wallet’s passphrase too.');
    gateErr(''); const btn = $('#g-go'); $$('.gate-in button').forEach(x => { x.disabled = true; }); btn.textContent = 'Sealing the key file…';
    try { await call('wallet.recover', { words: GATE.rwords, password: a, passphrase: pp ? pp.value : null }); $('#g-pw').value = $('#g-pw2').value = ''; if (pp) pp.value = '';
      gateWipe(); try { S.info = await call('app.info'); } catch (e) { S.info = Object.assign({}, S.info, { wallet: 'open', protected: true }); } route(); if (S.mode === 'app') toast('New password set', 'Use it the next time you unlock.'); }
    catch (e) { $$('.gate-in button').forEach(x => { x.disabled = false; }); btn.textContent = 'Open my wallet'; gateErr(e.message); } };
  FORMS['g-check'] = () => { const ok = [['#g-c1', 0], ['#g-c2', 1]].every(([id, k]) => $(id).value.trim().toLowerCase() === GATE.words[GATE.ask[k]]);
    if (!ok) return gateErr('Those do not match your words. Look at the paper again, or show the words once more.');
    enterFresh(); };
  async function enterFresh() { gateWipe(); try { S.info = await call('app.info'); } catch (e) {} route(); if (S.mode === 'app') toast('Your wallet is ready', 'The goose is on watch.'); }
  FORMS.unlock = async f => { const pw = $('#u-pw'), btn = f.querySelector('button.btn'); btn.disabled = true;
    try { await call('wallet.unlock', { password: pw && pw.value ? pw.value : null }); if (pw) pw.value = ''; S.info = await call('app.info'); route(); }
    catch (e) { if (e && e.code === 'no_wallet') { try { S.info = await call('app.info'); gateWipe(); return route(); } catch (x) {} }
      btn.disabled = false; gateErr(e.message); if (pw) pw.select(); } };

  /* ---------- wiring: one listener per kind of event ---------- */
  document.addEventListener('click', e => { const t = e.target.closest('[data-act]'); if (!t || t.disabled) return; const fn = ACT[t.dataset.act]; if (fn) { e.preventDefault(); fn(t, e); } });
  document.addEventListener('keydown', e => {
    if (e.key === 'Escape') { if (!$('.sheet')) { mineFull(false); sxFull(false); } closeSheet(); }
    if (e.key === 'Tab') sheetTab(e);
    if (e.key === 'Enter' && /^sch-t-\d$/.test(e.target.id || '')) e.target.blur();   // a schedule time is saved on Enter
    if ((e.key === 'Enter' || e.key === ' ') && e.target.matches && e.target.matches('a[role=button][data-act]')) { e.preventDefault(); const fn = ACT[e.target.dataset.act]; if (fn) fn(e.target, e); }
  });
  document.addEventListener('submit', e => { e.preventDefault(); const fn = FORMS[e.target.dataset.form]; if (fn) fn(e.target); });
  document.addEventListener('input', e => { const fn = IN[e.target.id]; if (fn) fn(e.target); });
  document.addEventListener('change', e => { const id = e.target.id || '', fn = CH[id] || (/^sch-[dl]-\d$/.test(id) && schEdit); if (fn) fn(e.target); });
  // a time box says "change" at every key: a schedule time is saved once the person leaves the box (or presses Enter)
  document.addEventListener('focusout', e => { if (/^sch-t-\d$/.test(e.target.id || '')) schEdit(e.target); });
  addEventListener('hashchange', show);
  addEventListener('resize', debounce(() => { placeToasts(); fitBal(); }, 150));   // the big balance takes the room it has
  mq.addEventListener('change', () => { if (S.mode === 'app') show(); });

  /* ---------- the bar at the bottom of every tab: a Mining switch and a Science switch. A switch that is on shows its
     slider beside it (CPU threads, GPU work). It uses the same commands as the Mine and Science tabs and keeps their rules:
     nothing is sent before the wallet has said what the state is; science only turns on from the person's own click on
     its switch; a pause is ended only by "Resume"; the GPU slider never turns science on (science.set gpu_pct). ---------- */
  const RB = { gAt: 0 };
  const rbHTML = () => `<section class="runbar" id="runbar" aria-label="Mining and science">
    <div class="rb-grp" id="rb-m"><button class="rb-sw" role="switch" aria-checked="false" aria-describedby="rb-mv" data-act="mine-toggle" disabled><i class="rb-tr"><i></i></i><span>Mining</span></button>
      <span class="rb-v" id="rb-mv" data-b="rb-mv">…</span><label class="rb-sl" hidden><input type="range" id="rb-th" aria-label="CPU threads for mining" min="1" max="1" step="1" value="1"><output><span data-b="rb-mk"></span><span class="rb-u"> threads</span></output></label></div>
    <div class="rb-grp" id="rb-s"><button class="rb-sw" role="switch" aria-checked="false" aria-describedby="rb-sv" data-act="sci-toggle" disabled><i class="rb-tr"><i></i></i><span>Science</span></button>
      <span class="rb-v" id="rb-sv" data-b="rb-sv">…</span><button class="btn sm go" data-act="sci-pause" data-h="0" hidden>Resume</button>
      <label class="rb-sl" hidden><input type="range" id="rb-gpu" aria-label="GPU work for science, in percent of the time" min="30" max="100" step="5" value="100"><output><span data-b="rb-sk"></span><span class="rb-u"> GPU</span></output></label></div>
    <a class="rb-pill" href="#science" hidden><i></i><span class="rb-long">Not connected to Kessler: this science may not be paid</span><span class="rb-short">Kessler not linked</span></a>
  </section>`;
  const rbFill = r => r.style.setProperty('--p', ((+r.value - +r.min) / Math.max(1, +r.max - +r.min) * 100) + '%');
  function rbPaint() {
    const bar = $('#runbar'); if (!bar) return;
    const m = S.mining, s = S.sci, st = s ? sciState(s) : '';
    // Mining
    const mg = $('#rb-m'), mb = $('.rb-sw', mg), mon = !!m && m.on, live = mon && m.state === 'mining', [v, u] = hashParts(live ? m.hashrate : 0);
    mb.disabled = !m; mb.setAttribute('aria-checked', String(mon)); mg.classList.toggle('on', mon); mg.classList.toggle('wait', mon && !live);
    put('rb-mv', !m ? '…' : !mon ? 'Off' : live ? `${v} ${u}` : cap(m.state));
    const ml = $('.rb-sl', mg), th = $('#rb-th'); ml.hidden = !mon; mg.classList.toggle('has-sl', mon); mg.classList.toggle('sl', mon && live);
    if (m) { th.max = m.max_threads; if (document.activeElement !== th || Date.now() > S.thLock) th.value = m.threads; rbFill(th); put('rb-mk', `${m.threads} of ${m.max_threads}`); th.setAttribute('aria-valuetext', `${+th.value} of ${m.max_threads} CPU threads`); }
    // Science: on (running or waiting), paused, or off. A paused switch is still on: turning it off ends the pause too.
    const sg = $('#rb-s'), sb = $('.rb-sw', sg), son = st === 'run' || st === 'idle', held = st === 'paused', none = !!s && s.client === 'none';
    sb.disabled = !s || (none && st === 'off'); sb.setAttribute('aria-checked', String(son || held)); sg.classList.toggle('on', son); sg.classList.toggle('wait', held || (son && st !== 'run'));
    put('rb-sv', !s ? '…' : held ? ('Paused ' + sciUntil(s)).trim() : st === 'off' ? (none ? 'No BOINC found' : 'Off') : st === 'run' ? 'Running' : s.boinc !== 'connected' ? cap(s.boinc) : 'No task right now');
    $('[data-act="sci-pause"]', sg).hidden = !held;
    const sl = $('.rb-sl', sg), g = $('#rb-gpu'); sl.hidden = !son || none; sg.classList.toggle('has-sl', !sl.hidden); sg.classList.toggle('sl', !sl.hidden && (st === 'run' || s.boinc === 'connected'));
    if (s) { if (document.activeElement !== g || Date.now() - RB.gAt > 2500) g.value = s.gpu_pct; rbFill(g); put('rb-sk', `${+g.value}%`); g.setAttribute('aria-valuetext', `${+g.value} percent of the time`);
      sl.title = s.gpu_pct_live === false ? 'The wallet keeps this, but can only apply it to the science client it runs itself, on Windows.' : ''; }
    // Kessler: while no Kessler user pays this wallet, say so once, small. It opens the Science tab, where the link is made.
    $('.rb-pill', bar).hidden = !s || none || !!s.linked || !(son || held) || S.tab === 'science';
  }
  IN['rb-th'] = t => { rbFill(t); setThreads(+t.value); };
  IN['rb-gpu'] = t => { if (!S.sci) return; const v = Math.max(30, Math.min(100, +t.value | 0)); sciSeq++; RB.gAt = Date.now(); S.sci.gpu_pct = v; rbPaint(); sciUpd(); sendWork(v); };
  // the bar's height, so the toasts, the phone's page and the Mine tab's scene leave room for it
  const rbH = () => { const b = $('#runbar'); return b ? b.offsetHeight : 0; };
  const tbH = () => { const b = $('#tabbar'); return b && b.offsetHeight ? b.offsetHeight : 70; };
  let rbRO = null;
  function rbMount() {
    const old = $('#runbar'); if (old) old.remove();
    $('.app').insertAdjacentHTML('beforeend', rbHTML());
    if (rbRO) rbRO.disconnect();
    rbRO = new ResizeObserver(() => { document.body.style.setProperty('--rb', rbH() + 'px'); document.body.style.setProperty('--tb', tbH() + 'px'); if (S.tab === 'mine' && mq.matches && $('#raid')) mineLayout(); }); rbRO.observe($('#runbar')); rbRO.observe($('#tabbar'));
    rbPaint();
  }

  function enterApp() {
    S.mode = 'app'; shell(); rbMount(); show();
    pullChain(); pullWallet(); pullMining(); pullSettings(); pullScience();
    if (S.started) return; S.started = true;
    if (G.on) {
      G.on('balance', b => { if (S.mode !== 'app' || !b) return; S.bal = b; paintWallet(); if (S.tab === 'science') sciUpd(); else if (S.tab === 'mine') mineUpd(); });
      G.on('block', b => { if (S.mode === 'app') onBlock(b); });
      G.on('mining', m => { if (S.mode === 'app' && m) setMining(m); });
      G.on('schedule', () => { if (S.mode === 'app') { pullSettings(); pullMining(); pullScience(); } });
      G.on('landed', l => { if (S.mode === 'app') onLanded(l); });
      G.on('refused', r => { if (S.mode === 'app') onRefused(r); });
      G.on('node', () => { if (S.mode === 'app') { pullChain(); pullMining(); if (S.tab === 'settings') pullSettings(); } });   // the own node stopped, or runs again
    }
    // with the idle lock on, the person's own clicks and keys tell the wallet it is in use (at most twice a minute)
    let touchedAt = 0;
    ['pointerdown', 'keydown', 'wheel'].forEach(ev => document.addEventListener(ev, () => {
      if (S.mode !== 'app' || !S.settings || !S.settings.idle_lock || Date.now() - touchedAt < 30000) return;
      touchedAt = Date.now(); call('app.touch').catch(() => {});
    }, { passive: true, capture: true }));
    setInterval(() => { if (S.mode === 'app') pullChain(); }, 15000);
    setInterval(() => { if (S.mode === 'app') pullWallet(); }, 30000);
    setInterval(() => { if (S.mode === 'app' && S.tab !== 'mine' && Date.now() - S.miningAt > 12000) pullMining(); }, 12000);
    // every tab but Explorer asks for science itself; there the bar asks
    setInterval(() => { if (S.mode === 'app' && S.tab === 'explorer') pullScience(); }, 20000);
  }
  function route() {
    const w = S.info.wallet;
    if (w === 'open') return enterApp();
    while (TOASTS.length) dropToast(TOASTS[0]);   // they can hold amounts and addresses: none stays on the lock screen
    S.seen = null; S.items = []; S.bal = null; S.pend.clear(); S.moved = null; LK.err = LK.mvErr = ''; SES.earned = 0n; SES.paid = 0; S.pstats = null; S.pErr = ''; S.pAt = 0; S.sci = null; S.mining = null; S.thLock = 0; S.miningAt = 0;
    gate(w === 'locked' ? 'unlock' : 'welcome');
  }
  async function boot() {
    document.body.insertAdjacentHTML('afterbegin', A.symbols()); gateWipe();
    root.insertAdjacentHTML('beforebegin', '<div class="upbar" id="keybar" role="alert" hidden></div><div class="upbar" id="setbar" role="alert" hidden></div><div class="upbar" id="upbar" role="status" hidden></div>');
    if (G && G.on) G.on('update', setUpdate);   // updates also come while the wallet is locked: they never touch the keys
    if (G && G.on) G.on('science_move', onMove);   // also while the wallet is locked: it cannot cancel the move then, but it says so
    setInterval(() => { if (S.mode === 'gate' && $('#g-move')) call('app.info').then(i => { if (S.mode === 'gate' && S.info) { S.info.science_move = i.science_move || null; gateMove(); } }, () => {}); }, 30000);
    // the key file went or changed, or is back. With `quit`, the person asked to quit from the tray or by closing the window
    if (G && G.on) G.on('key_file', d => { keySet(d.gone, d.wrong); keyBar(); if (S.tab === 'settings') paintChecks(); if (d.quit && S.mode) ACT.quit(); });
    // the wallet locked by itself: back to the unlock screen, with a toast that says why when it was the idle lock. A new wallet's 24 words on the setup screens go too
    if (G && G.on) G.on('locked', async ev => { if (S.mode !== 'app' && !GATE.words) return; gateWipe(); try { S.info = await call('app.info'); } catch (e) {} route(); toast('The wallet is locked', ev && ev.why !== 'idle' ? '' : `Locked after ${(S.settings && S.settings.idle_lock_minutes) || 15} minutes without use.`, 8000, 'calm', 'idle-locked'); });
    // the first close to the tray: the window stays a few seconds, and the wallet says it is still running
    if (G && G.on) G.on('tray', () => { const st = S.settings || {}; toast('Still running in the tray', (st.idle_lock && S.info && S.info.protected ? `Science carries on. Mining stops when the wallet locks after ${st.idle_lock_minutes} minutes. ` : 'Mining and science carry on. ') + 'To stop everything, choose Quit from the goose icon’s menu.', 5000, 'calm', 'tray'); });
    if (!G || !G.call) { root.innerHTML = `<div class="gate"><div class="gate-wrap"><div class="gate-art">${A.gateArt()}</div><main class="gate-in"><h1>The wallet is not here.</h1><p class="why">These screens only work inside the GOOSECOIN WALLET app. To try them in a browser, open ui/dev/index.html.</p></main></div></div>`; return; }
    if (I18N && I18N.ready) await I18N.ready;   // the saved language first (at most 1.5 s)
    try { S.info = await call('app.info'); route(); if (!S.up) bootUp(0); if (I18N && I18N.missing()) toast(I18N.fontHelp(), '', 15000, 'calm', 'lang-font'); }
    catch (e) { root.innerHTML = `<div class="gate"><div class="gate-wrap"><div class="gate-art">${A.gateArt()}</div><main class="gate-in"><h1>The wallet did not answer.</h1><p class="why">${esc(dot(e.message))}</p><div><button class="btn go" data-act="reload">Try again</button></div></main></div></div>`; }
  }
  // what the wallet knows about updates already (an update event sent before this page listened is not lost). While its
  // look runs, ask again a few times: inside a look's first minute this never starts another. Quiet: no toast if it fails.
  const bootUp = n => call('update.check').then(u => { setUpdate(u); if (S.up && S.up.state === 'checking' && n < 3) setTimeout(() => bootUp(n + 1), 8000); }, () => {});
  ACT.reload = () => location.reload();
  boot();
})();
