/* dev/mock.js: a made-up window.goose with answers in the shapes of UI-CONTRACT.md, so the screens open in
   any browser. Nothing here is real: no keys, no chain, no network. The app never loads ui/dev/.
   Switches go in the address: ?edition=mini|full &wallet=none|locked|open &protected=0|1 &mode=pool|alone
   &gpu=on|off|paused &mining=off &battery=0|1 &linked=0|1 &mstate=<a mining state> &fast=1 (a block every 6 s) &slow=1 &bar=0
   &report=closed|many (report.send: the pool's desk is closed, or busy; with &mode=alone, in Full, it is refused: no goose pool)
   &pool=old (the Pool tab: an older pool that sends no history, luck or payout numbers; boxes show dashes)
   &gpus=0|missing|none|err (the team's GPUs: not read yet, an older pool, nobody on the team, no answer), many (143 on the team, the
   list holds the fastest 100), idle (nobody seen in the last 3 days), mineold (with &kessler=in: this wallet's own worker, goose-fan, last seen 8 days ago)
   &fee=high (every quote comes back with fee_high) &refuse=1 (the chain refuses the next send) &pending=16 (16 sends
   already on their way, so the next one is refused with words) &tip=<seconds> (age of the tip block at load).
   From the console: gooseMock.lock() and gooseMock.forget() make the next wallet command answer with the code
   "locked" or "no_wallet"; gooseMock.refuse() refuses the oldest send on its way; gooseMock.opened lists opened links.
   Settings has "Run my own node": settings.set {own_node} takes about 2.5 s here, flips app.info's edition, and a node
   that was just switched on is "catching up" for 9 s. &nodefail=1 makes that switch fail with words.
   &nohistory=1: the node is too old to list the sends of an address.
   &server=on|down|behind: an explorer server (explorer.read), one that does not answer, or one 500 blocks behind; none without it.
   &node=damaged|disk|back (with &edition=full): the own node is not running, because its folder is damaged (node.renew starts it
   in a new one) or because the disk is full ("Try again" starts it), or it runs again after such a stop (back).
   &temp=<degrees>|none (the GPU's temperature; none = unknown) &boinc=down (BOINC is not running, so no task runs), starting (the wallet's own client is still starting) or deaf (the installed BOINC runs but does not take the wallet's stop).
   The Kessler@Home link: &link=none|waiting|linked|move|switch (switch = user 4242 pays this wallet and user 777 was asked
   for by an older wallet: the wallet forgets 777 at its first look and nothing is sent for it) &fetchers=0 (no fetchers on this network, so a link waits for ever). science.link {user_id} goes to
   "waiting for the code"; after 5 s the fetchers answer "code not seen yet" and after 20 s the chain shows the link.
   gooseMock.linkShows() links at once; gooseMock.move(to) makes someone ask to move the account (to the first address of
   gooseMock.addresses unless told) and sends the science_move event; gooseMock.moveGone() ends it. The dev bar has
   buttons for the three. science.allow_move {to} with the address of the move makes the wallet let it be;
   &allow=1 starts with a move to the second address of gooseMock.addresses allowed (science.status allow_move_to).
   The BOINC that comes with the wallet: &client=bundled|installed|none (default bundled) and &kessler=none|in|nogroup (the
   Kessler@Home account at load: none = signed out, in = signed in on team 79, nogroup = signed in but not on the team).
   science.sign_in {email, password} answers at once with account "working", then ends 2.5 s later: "signed in" and
   "joined" (the password "wrong" ends as "failed" with words); science.create_account {name, email, password, invite} does the
   same for a new account (the name "taken" ends as an email that has an account, "refused" as a no from the project); science.join_team joins the team; science.sign_out signs
   out. They need &client=bundled. &installed=1: a BOINC on this PC has a Kessler account (science.status installed_account
   while signed out; science.use_installed_account signs in like science.sign_in, with nothing typed). Nothing leaves the page.
   &settings=bad: the settings could not be read (the bar, the card in Settings; offline until its button is pressed).
   &keyfile=gone: the key file is gone from this PC (the bar, wallet.put_back, and the question before a quit).
   &keyfile=wrong: it is damaged or another file (the same bar in other words; wallet.put_back refuses).
   The burn and the pool address: gooseMock.burn and gooseMock.pool hold them. A send to either is warned about and
   goes out only with reserved_ok; the dev bar's two buttons open Send with one typed in.
   Signed messages: message.sign {text} gives a made-up proof in the real shape (the key and sig are noise, nothing is
   signed); message.verify {proof} reads the message and the address back out of anything that holds a
   -----BEGIN GOOSECOIN SIGNED MESSAGE----- line and answers with words otherwise. gooseMock.proof(text, address) makes
   a proof by someone else (the first address of gooseMock.addresses unless told).
   Updates: &update= picks where a look at the made-up release log ends:
     off        a build from source: it never looks, and there is nothing to click
     uptodate   nothing newer (the default)
     waiting    version 0.1.1 is out, installs by itself in 21 hours, "Update now" is offered
     keymove    version 0.1.1 is out but the release key moved: a week's wait and no "Update now" (update_now false)
     installing version 0.1.1 is being installed (for 20 s, then installed)
     installed  version 0.1.1 is installed; the wallet restarts into it when no send is on its way, or, open with a
                password (&protected=1, the default), asks to be quit and opened again
     offline    the release log could not be reached
     failed     version 0.1.1 could not be installed
     refused    a check failed: updates are stopped and there is nothing to click
     withdrawn  the running version was withdrawn, and 0.1.1 waits with "Update now" (the bar above every tab)
   &withdrawn=1 marks the running version withdrawn in any of them (uptodate: no newer one is out yet).
   Like the app, the mock looks by itself a little after it starts (1.5 s here) and sends the update event; update.check
   starts a look at most once a minute, a look takes 1.2 s, and update.now installs in 4 s.
   gooseMock.update(name, withdrawn) switches to another of the states above while the page is open.
   gooseMock.poolDown(true) cuts the pool; poolDown(false) restores it. The warning starts after 60 seconds.
   The mock password of a ready-made wallet is "goose". */
'use strict';
(() => {
  const q = new URLSearchParams(location.search), pick = (k, list, d) => list.includes(q.get(k)) ? q.get(k) : d;
  const O = { edition: pick('edition', ['mini', 'full'], 'full'), wallet: pick('wallet', ['none', 'locked', 'open'], 'open'), protected: q.get('protected') !== '0',
    mode: pick('mode', ['pool', 'alone'], 'pool'), gpu: pick('gpu', ['on', 'off', 'paused'], 'on'), battery: q.get('battery') === '1', linked: q.get('linked') === '1',
    mstate: q.get('mstate'), fast: q.get('fast') === '1', slow: q.get('slow') === '1', bar: q.get('bar') !== '0',
    fee: pick('fee', ['high'], 'normal'), refuse: q.get('refuse') === '1', pending: q.get('pending') === '16', nodefail: q.get('nodefail') === '1', nohistory: q.get('nohistory') === '1', server: pick('server', ['on', 'down', 'behind'], ''), node: pick('node', ['damaged', 'disk', 'back'], ''), temp: q.get('temp'), boinc: pick('boinc', ['down', 'starting'], 'ok'), client: pick('client', ['bundled', 'installed', 'none'], 'bundled'), kessler: pick('kessler', ['none', 'in', 'nogroup'], 'none'), installed: q.get('installed') === '1', link: pick('link', ['none', 'waiting', 'linked', 'move', 'switch'], q.get('linked') === '1' ? 'linked' : 'none'), fetchers: q.get('fetchers') !== '0',
    update: pick('update', ['off', 'uptodate', 'waiting', 'keymove', 'installing', 'installed', 'offline', 'failed', 'refused', 'withdrawn'], 'uptodate'), withdrawn: q.get('withdrawn') === '1', tip: Math.max(0, Math.min(3600, parseInt(q.get('tip'), 10) || 0)),
    faucet: pick('faucet', ['ready', 'off', 'empty', 'cooldown', 'offline', 'mismatch', 'grace', 'uncertain'], 'ready'),
    egg: pick('egg', ['random', 'white', 'brown', 'speckled', 'bronze', 'silver', 'golden'], 'random'),
    rocket: pick('rocket', ['random', 'ko', 'miss', 'pad'], 'random') };
  const fullMode = O.mode, mini = () => O.edition === 'mini'; if (mini()) O.mode = 'pool';   // one app: the edition can flip while it runs
  const now = () => Math.floor(Date.now() / 1000);
  const T0 = Date.now() - 47 * 60000;   // the made-up wallet started 47 minutes before the page

  /* ---- addresses: goose1 + bech32m of 32 bytes, 64 characters, with the real typo check ---- */
  const CS = 'qpzry9x8gf2tvdw0s3jn54khce6mua7l', GEN = [0x3b6a57b2, 0x26508e6d, 0x1ea119fa, 0x3d4233dd, 0x2a1462b3];
  const polymod = v => { let c = 1; for (const x of v) { const b = c >>> 25; c = ((c & 0x1ffffff) << 5) ^ x; for (let i = 0; i < 5; i++) if ((b >> i) & 1) c ^= GEN[i]; } return c >>> 0; };
  const hrpX = h => [...h].map(c => c.charCodeAt(0) >> 5).concat([0], [...h].map(c => c.charCodeAt(0) & 31));
  function encode(bytes) { const d = []; let acc = 0, bits = 0; for (const b of bytes) { acc = (acc << 8) | b; bits += 8; while (bits >= 5) { bits -= 5; d.push((acc >> bits) & 31); } } if (bits) d.push((acc << (5 - bits)) & 31);
    const pm = polymod(hrpX('goose').concat(d, [0, 0, 0, 0, 0, 0])) ^ 0x2bc830a3, chk = [0, 1, 2, 3, 4, 5].map(i => (pm >> (5 * (5 - i))) & 31); return 'goose1' + d.concat(chk).map(x => CS[x]).join(''); }
  function check(to) { to = String(to || '').trim().toLowerCase();
    if (/^(0x)?[0-9a-f]{64}$/.test(to)) throw err('That is the hex form of an address. It has no typo check, so the wallet only sends to the goose1 form.');
    if (!to.startsWith('goose1')) throw err('A goose address starts with goose1.');
    if (to.length !== 64) throw err(`A goose address has 64 characters. This one has ${to.length}.`);
    const d = [...to.slice(6)].map(c => CS.indexOf(c)); if (d.includes(-1)) throw err('That address has a character goose addresses never use.');
    if (polymod(hrpX('goose').concat(d)) !== 0x2bc830a3) throw err('That address has a typo. Check it against the one you were given.');
    return to; }
  /* the two addresses the chain itself owns and takes sends to (31 zero bytes, then 0 or 1), with the wallet's words;
     the other addresses of that shape are refused, as the wallet does */
  const BURN_A = encode(Array(32).fill(0)), POOL_A = encode(Array(31).fill(0).concat(1));
  const RES_WORDS = { burn: 'This is the burn address: GOOSE sent there is gone for good.', pool: 'This is the goose pool\'s own account: GOOSE sent there is paid out to the pool\'s members, not to a person you name.' };
  function checked(to) { const address = check(to), own = address === st.address, reserved = address === BURN_A ? 'burn' : address === POOL_A ? 'pool' : null;
    if (!reserved && /^q{49}[qpzr]/.test(address.slice(6))) throw err('This is a reserved address that the chain does not take.');
    return { address, own, reserved, reserved_warning: reserved ? RES_WORDS[reserved] : null }; }
  const fakeAddr = seed => encode(Array.from({ length: 32 }, (_, i) => (seed * 73 + i * 151 + (seed >> 2) * i) & 255));
  /* An error carries the contract's code: "locked", "no_wallet" or null. Nothing else. */
  const err = (m, code = null) => Object.assign(new Error(m), { code: code === 'locked' || code === 'no_wallet' ? code : null });

  /* ---- money: base units as BigInt, GOOSE text out ---- */
  const U = 100000000n;
  const toBase = s => { const m = /^(\d+)(?:\.(\d{1,8}))?$/.exec(String(s).trim()); if (!m) throw err('That is not an amount. Type something like 2.5.'); return BigInt(m[1]) * U + BigInt((m[2] || '').padEnd(8, '0')); };
  const goose = b => { const f = (b % U).toString().padStart(8, '0').replace(/0+$/, ''); return (b / U) + (f ? '.' + f : ''); };
  const FEE = toBase('0.01');

  /* ---- the made-up world ---- */
  const others = [fakeAddr(11), fakeAddr(29), fakeAddr(47)];
  const fresh = O.wallet === 'none';
  const hexOf = h => (h >>> 0).toString(16).padStart(8, '0').repeat(8);
  // made-up blocks: a few miners take turns (this wallet among them), and the blocks are not exactly 30 seconds apart
  const mockBlock = h => ({ id: hexOf(h), height: h, time: st.tip - (st.height - h) * 30 + (h === st.height ? 0 : h * 7 % 13 - 6), miner: h === 0 ? null : h % 4 === 0 && st.address ? st.address : others[h % 3], tx_count: h === 0 ? 0 : h % 3 });
  const mockTx = (h, i) => ({ id: hexOf(h).slice(0, 62) + '0' + i, kind: 'send', from: (h + i) % 5 === 0 && st.address ? st.address : others[(h + i) % 3], to: others[(h + i + 1) % 3], amount_goose: h % 16 === 9 ? '0.00001' : ((h % 7 + 1) * 1.25 + i).toString(), fee_goose: '0.01', height: h, block: hexOf(h) });
  const st = {
    contacts: [{ name: "Mum", address: fakeAddr(11) }, { name: "Dad", address: fakeAddr(12) }],
    wallet: O.wallet, protected: fresh ? false : O.protected, passphrase: false, password: 'goose', words: null, address: fresh ? null : fakeAddr(3),
    height: 48212, balance: fresh ? 0n : toBase('2173.2494'), held: fresh ? 0n : toBase('131.82'), drip: fresh ? 0n : toBase('204.37'), nonce: fresh ? 0 : 14,
    items: fresh ? [] : [
      ...Array.from({ length: 14 }, (_, i) => ({ kind: O.mode === 'pool' && i < 3 ? 'payout' : 'pool', amount_goose: '0.00003', other: null, id: null, height: 48210 - i, time: now() - 30 - i * 30, status: 'in block ' + (48210 - i) })),
      { kind: 'mined', amount_goose: '0.0017', other: null, id: null, height: 48205, time: now() - 180, status: 'in block 48205' },
      { kind: 'received', amount_goose: '1', other: others[0], id: 'tx-aa11', height: 48195, time: now() - 500, status: 'in block 48195' },
      { kind: 'pool', amount_goose: '3.184', other: null, id: null, height: 48120, time: now() - 2760, status: 'in block 48120' },
      { kind: 'vault', amount_goose: '1.8125', other: null, id: null, height: 48120, time: now() - 2760, status: 'in block 48120' },
      { kind: 'received', amount_goose: '5', other: others[0], id: 'tx-7c1e', height: 47850, time: now() - 10800, status: 'in block 47850' },
      { kind: 'sent', amount_goose: '2.5', other: others[1], id: 'tx-51aa', height: 45330, time: now() - 86400, status: 'in block 45330' },
      { kind: 'mined', amount_goose: '0.4306', other: null, id: null, height: 44102, time: now() - 130000, status: 'in block 44102' },
      { kind: 'sent', amount_goose: '30', other: others[2], id: 'tx-09f3', height: 42990, time: now() - 172800, status: 'in block 42990' },
    ],
    mining: { on: !fresh && q.get('mining') !== 'off', threads: 12, max_threads: 23, mode: O.mode, shares: 412, blocks: O.mode === 'alone' ? 3 : 0 },
    settings: { proxy: '', start_mining: true, mining_toasts: false, idle_lock: false, keep_in_tray: true, faucet_seen: q.get('faucet_seen') !== '0', language: q.get('lang') || sessionStorage.getItem('mock-lang') || 'en' },
    sci: { gpu: O.gpu, paused_until: O.gpu === 'paused' ? now() + 3 * 3600 : null, pause_on_battery: true, temp_limit_c: 80, gpu_pct: 100, gpu_pct_live: true, on_battery: O.battery,
      want: O.link === 'waiting' ? 4242 : O.link === 'switch' ? 777 : 0, seen: ['linked', 'move', 'switch'].includes(O.link) ? 4242 : null, moveTo: O.link === 'move' ? others[0] : null, allow: q.get('allow') === '1' ? others[1] : '', heard: '', timers: [],
      acct: O.client === 'bundled' && O.kessler !== 'none' ? 'signed in' : 'none', acctName: O.client === 'bundled' && O.kessler !== 'none' ? 'goose-fan' : null, team: O.kessler === 'in' ? 'joined' : 'not joined', setup: '' },
    nextTx: 1, tip: now() - O.tip, refuseNext: O.refuse, syncUntil: 0,
  };
  // the totals the wallet keeps (wallet.activity's totals), here summed from the made-up list; counting began three days ago
  const counted = now() - 3 * 86400;
  const totals = () => { const sum = back => { const d = new Date(); d.setHours(0, 0, 0, 0); d.setDate(d.getDate() - (back || 0)); const t0 = back == null ? 0 : d.getTime() / 1000, n = { mining: 0n, pool: 0n, vault: 0n };
    for (const a of st.items) { const k = a.kind === 'mined' || a.kind === 'payout' ? 'mining' : a.kind; if (k in n && a.time >= t0) n[k] += toBase(a.amount_goose); }
    return { mining: goose(n.mining), pool: goose(n.pool), vault: goose(n.vault) }; };
    return { since: counted, today: sum(0), week: sum(6), all: sum(null) }; };
  if (O.pending && !fresh) for (let i = 0; i < 16; i++) st.items.unshift({ kind: 'sent', amount_goose: '0.25', other: others[i % 3], id: 'tx-wait-' + (i + 1), height: null, time: now() - 40 - i, status: 'on its way', _at: Date.now(), _stuck: true });
  const LINKS = { kessler_team: 'https://kessler.example/team/79', source: 'https://code.example/goosecoin/goosecoin', explorer: 'https://explorer.goosecoin.example/', kessler_signup: 'https://kessler.example/signup' };
  const opened = [];
  const WORDS = 'goose lake river stone paper lantern coal miner honest vault science orbit debris feather winter harbor signal anchor meadow copper violin puzzle garden thunder window bridge marble forest candle pencil island rocket silver danger wisdom yellow'.split(' ');
  function poolMore() {
    const h0 = Math.floor(now() / 3600) * 3600, own = st.address, mix = [own, ...others];
    const hours = Array.from({ length: 24 }, (_, i) => { const t = h0 - (23 - i) * 3600, cur = i === 23, seconds = cur ? Math.max(60, now() - t) : 3600, rate = 300000 + 90000 * Math.sin(i / 3.2) + 12000 * i;
      return { t, seconds, work: Math.round(rate * seconds), blocks: i % 6 === 2 ? 1 : 0, expected: Math.round(seconds / 3600 * 24) / 24 * 0.9 }; });
    const blocks = Array.from({ length: 8 }, (_, i) => ({ height: st.height - i * 9, time: now() - 600 - i * 3100, address: mix[i === 2 ? 0 : (i % mix.length)], you: i === 2, effort: [0.62, 1.4, 0.8, 2.35, 1.0, 0.31, 1.15, 0.9][i], reward: 220000000 }));
    return { reward: 220000000, miners_part: 43560000, dev_share: true, hours, luck_24h: { blocks: 4, expected: 3.6 }, recent_blocks: blocks, paid_today: { blocks: 2, miners: 87120000 }, vault: { height: st.height - 9, time: now() - 4100, set_aside: 53400000 } };
  }
  /* ---- an explorer server's answers (chain3/goosenode/INTERFACE.md §3) about the same made-up blocks, `h` being the newest it has read ---- */
  function served(a, h) {
    const T = v => String(v), base = g => T(toBase(g)), COIN = 10n ** 8n, before = a.before == null ? h + 1 : Number(a.before), day0 = Math.floor(st.tip / 86400) * 86400, REWARD = 218000000n;
    const at = a.addr && check(a.addr), me = at === st.address, name = at === BURN_A ? 'burn' : at === POOL_A ? 'pool' : null, used = me || others.includes(at);
    const time = n => T(mockBlock(n).time), send = (n, i) => { const t = mockTx(n, i); return { id: t.id, height: T(n), time: time(n), from: t.from, to: t.to, amount: base(t.amount_goose), fee: base(t.fee_goose) }; };
    const list = (key, rows, more, r = { height: T(h) }) => { let n = before - 1; for (; n > 0 && rows.length < 25; n--) rows.push(...more(n)); return { ...r, [key]: rows, next: n > 0 ? T(n + 1) : null }; };
    const wait = [others[0], st.address || others[1]].map((from, i) => ({ id: hexOf(st.height + 1).slice(0, 62) + 'e' + i, from, to: others[i + 1], amount: '125000000', fee: '1000000' }));
    const fees = 1000000n * BigInt(h), burned = 4200n * COIN + fees * 3n / 10n, days = n => Array.from({ length: n }, (_, i) => ({ day: day0 - (n - 1 - i) * 86400, i, part: i === n - 1 ? Math.max(1, st.tip - day0) / 86400 : 1 }));
    switch (a.what) {
      case 'overview': return { height: T(h), id: hexOf(h), time: time(h), tip: T(st.height), mined: T(REWARD * BigInt(h)), burned: T(burned), circulating: T(REWARD * BigInt(h) - burned), max_supply: T(10n ** 15n), next_reward: T(REWARD), holders: '1311', addresses: '1702', sends: T(h), sent: T(BigInt(h) * 5n * COIN), fees: T(fees), fees_burned: T(fees * 3n / 10n), fees_to_pool: T(fees * 4n / 10n) };
      case 'address': { const bal = me ? st.balance : name || used ? toBase('1204.75') : 0n, u = used ? 1n : 0n, sent = 940n * COIN * u, fee = COIN * 41n / 100n * u, mined = 310n * COIN * u, un = 420n * COIN * u, was = used || name ? { height: '12', time: time(12) } : null;
        return { height: T(h), addr: at, name, balance: T(bal), locked_pool: T(60n * COIN * u), locked_vault: T(28n * COIN * u), sends_out: T(41n * u), sends_in: used || name ? '63' : '0', sent: T(sent), received: T(bal + sent + fee - mined - un), fees: T(fee), mined: T(mined), blocks_mined: T(1420n * u), science_pool: T(300n * COIN * u), science_vault: T(208n * COIN * u), unlocked: T(un),
          first: was, last: was && { height: T(h - 3), time: time(h - 3) }, first_from: !was || name === 'pool' ? null : me ? { kind: 'mined' } : { kind: 'send', addr: others.find(o => o !== at), id: mockTx(13, 0).id } }; }
      case 'history': { const k = a.kind || 'all', is = (...l) => k === 'all' || l.includes(k);
        const D = (kind, n, amount, more) => ({ kind, height: T(n), time: time(n), amount: T(amount), ...more });
        return list('lines', !used || before <= h || !is('science') ? [] : [D('unlocked', h, 14n * COIN, { day: T(day0) }), D('vault', h - 1, 7n * COIN), D('pool', h - 1, 11n * COIN)], n => k === 'science' ? [] : (is('mined') && mockBlock(n).miner === at ? n > h - 200 ? [D('mined', n, 43600000)] : n % 40 ? [] : [D('mined', n, 43600000 * 9, { day: T(Math.floor(time(n) / 86400) * 86400), blocks: '9' })] : [])
          .concat(...Array.from({ length: mockBlock(n).tx_count }, (_, i) => send(n, i)).filter(t => (t.from === at && is('out')) || (t.to === at && is('in'))).map(t => ({ kind: t.from === at ? 'out' : 'in', ...t }))), { height: T(h), addr: at }); }
      case 'days': return at ? { height: T(h), addr: at, days: used || name ? days(40).map(d => ({ day: T(d.day), balance: d.i === 39 && me ? T(st.balance) : T((1204n + BigInt(d.i * 37 % 300)) * COIN), received: '500000000', sent: '300000000', fees: '1000000', mined: '87000000', unlocked: '14000000' })) : [] }
        : { height: T(h), days: days(17).map(d => { const n = Math.round((d.i ? 2880 : 900) * d.part) || 1, sends = n + d.i * 71 % 400; return { day: T(d.day), blocks: T(n), sends: T(sends), sent: T(BigInt(sends) * 5n * COIN), fees: T(sends * 1000000), burned: T(sends * 300000 + 5000000000), active: T(300 + d.i * 17), new: T(120 - d.i * 5), hashes: T(n * 41000000 + d.i * 9e9), mined: T(REWARD * BigInt(n)), science: d.i ? '900000000000' : '0' }; }) };
      case 'blocks': return list('blocks', [], n => { const b = mockBlock(n); return [{ height: T(n), id: b.id, time: T(b.time), miner: b.miner, pool: n % 5 === 0, paid: n % 5 ? '1' : '5', sends: T(b.tx_count), size: T(600 + 330 * b.tx_count), reward: T(REWARD), fees: T(b.tx_count * 1000000) }]; });
      case 'block': { const n = Number(a.height), b = API['chain.block']({ height: n }), all = b.split.reduce((s, m) => s + m.weight, 0), f = b.tx_count * 1000000; if (n > h) throw err('the explorer server has no such block');
        const part = 43164000, miners = all ? b.split.map(m => ({ addr: m.address, amount: T(Math.floor(part * m.weight / all)) })) : [{ addr: b.miner, amount: T(part) }];
        return { height: T(n), id: b.id, reward: T(REWARD), to_pool: '64746000', to_vault: '107910000', fees: T(f), fees_burned: T(f * 3 / 10), fees_to_pool: T(f * 4 / 10), granted_pool: n % 2880 ? '0' : '900000000000', granted_vault: n % 2880 ? '0' : '600000000000', miners }; }
      case 'sends': return list('sends', [], n => Array.from({ length: mockBlock(n).tx_count }, (_, i) => send(n, i)));
      case 'top': return { height: T(h), top: [st.address || others[2], ...others, POOL_A].map((x, i) => ({ addr: x, name: x === POOL_A ? 'pool' : null, balance: T((9000n - BigInt(i) * 1700n) * COIN), locked: i % 2 ? '8800000000' : '0', share: (9 - i * 1.7).toFixed(4) })) };
      case 'waiting': return { height: T(h), sends: wait.filter(t => !at || t.from === at || t.to === at) };
    }
    throw err('what is one of overview, address, history, days, blocks, block, sends, top, waiting');
  }
  const POOL = 'the RandomX pool', POOL_URL = 'https://pool.goosecoin.test'; st.settings.pool_url = O.mode === 'alone' ? '' : POOL_URL;
  let poolDownAt = null;

  const subs = {};
  const emit = (ev, data) => (subs[ev] || []).forEach(fn => { try { fn(JSON.parse(JSON.stringify(data))); } catch (e) { console.error(e); } });
  if (q.get('keyfile') === 'gone' && !fresh) st.keyGone = true;
  if (q.get('keyfile') === 'wrong' && !fresh) st.keyWrong = true;
  if (q.get('settings') === 'bad') { st.unread = 'settings.json is damaged'; st.mining.on = false; st.settings.proxy = ''; st.settings.start_mining = false; }
  const offline = () => { if (st.unread) throw err('the wallet is offline until its settings are checked'); };
  if (q.get('tray') === '1') setTimeout(() => emit('tray', { first: true }), 1500);   // ?tray=1: the first close to the tray, as the toast shows it
  const info = () => ({ edition: O.edition, version: RUNNING, net: 'goosecoin-3-test', wallet: st.wallet, protected: st.protected, passphrase: st.passphrase, address: st.address, key_file_gone: !!st.keyGone, key_file_wrong: !!st.keyWrong, science_move: st.wallet === 'locked' && st.sci.seen != null && st.sci.moveTo && st.sci.moveTo !== st.sci.allow ? String(st.sci.seen) : null, settings_unread: !!st.unread, faucet: { configured: O.faucet !== 'off', dev: false, payments: O.faucet !== 'mismatch' }, links: Object.assign({}, LINKS), kessler_invite: 'made-up-code' });
  const balance = () => ({ balance_base: st.balance.toString(), balance_goose: goose(st.balance), held_goose: goose(st.held), dripping_goose: goose(st.drip), nonce: st.nonce, height: st.height, source: mini() ? 'reported by the pool' : 'your node' });
  const syncing = () => !mini() && Date.now() < st.syncUntil;
  const nodeOff = () => !mini() && !!O.node && O.node !== 'back';
  const trouble = () => !O.node ? null : O.node !== 'damaged' ? { text: 'the node stopped: the store failed: database or disk is full', renew: false, running: O.node === 'back', retry: O.node === 'back' || mini() ? null : 30 } : { text: 'the node cannot start: the store failed: database disk image is malformed', renew: true, running: false, retry: mini() ? null : 30 };
  const nodeUp = () => { O.node = ''; O.edition = 'full'; O.mode = st.mining.mode = fullMode; st.syncUntil = Date.now() + 9000; };
  const mstate = () => !st.mining.on ? 'stopped' : O.mstate || (syncing() || nodeOff() ? 'waiting for the chain' : 'mining');
  const mining = () => { const m = st.mining, live = m.on && mstate() === 'mining'; return { on: m.on, threads: m.threads, max_threads: m.max_threads, hashrate: live ? Math.round(m.threads * 820 * (.97 + Math.random() * .06)) : 0, mode: m.mode, pool: m.mode === 'pool' ? POOL : null, shares: m.shares, blocks: m.blocks, state: mstate() }; };
  const settings = () => ({ unread: st.unread || null, threads: st.mining.threads, max_threads: st.mining.max_threads, proxy: st.settings.proxy, pool_url: mini() ? POOL_URL : st.settings.pool_url, start_mining: st.settings.start_mining, open_alone: !!st.settings.open_alone, mining_toasts: !!st.settings.mining_toasts, idle_lock: !!st.settings.idle_lock, idle_lock_minutes: 15, keep_in_tray: st.settings.keep_in_tray !== false, faucet_seen: !!st.settings.faucet_seen, language: st.settings.language, own_node: !mini(), node_trouble: trouble(), classic_mining: !!st.settings.classic_mining,
    schedule_on: !!st.settings.schedule_on, schedule: st.settings.schedule || [], schedule_now: st.settings.schedule_on && (st.settings.schedule || []).length ? 'flat' : null, schedule_next: st.settings.schedule_on && (st.settings.schedule || []).length ? { level: 'quiet', at: 4 * 1440 + 420 } : null });
  function science() {
    const s = st.sci; if (s.gpu === 'paused' && s.paused_until && s.paused_until <= now()) { s.gpu = 'off'; s.paused_until = null; }   // a pause that runs out reads "off" (UI-CONTRACT.md): science never starts again by itself
    // ?boinc=deaf: the installed BOINC runs but does not answer the wallet, so a stop cannot be made
    const deaf = O.client === 'installed' && O.boinc === 'deaf';
    const starting = O.client === 'bundled' && O.boinc === 'starting' && s.gpu === 'on';
    const down = O.client === 'none' || O.boinc === 'down' || deaf, boinc = O.client === 'none' ? 'BOINC was not found on this PC' : deaf ? 'BOINC would not let this account control it' : down ? 'BOINC is not running' : starting ? 'starting' : 'connected';
    const stop_unsure = deaf && s.gpu !== 'on';
    const battery = s.gpu === 'on' && s.pause_on_battery && s.on_battery, resting = down || starting || s.gpu !== 'on' || battery;
    const temp_c = O.temp === 'none' || s.gpu === 'off' || (s.gpu === 'paused' && s.paused_until) ? null : /^[0-9]+$/.test(O.temp || '') ? +O.temp : resting ? 41 : 66 + Math.floor(Date.now() / 5000) % 5;
    const hot = s.gpu === 'on' && temp_c != null && temp_c > s.temp_limit_c, running = !resting && !hot;
    const why = stop_unsure ? `The wallet could not stop BOINC's GPU work: ${boinc}. BOINC may still be using the GPU: stop it in BOINC Manager.`
      : starting ? 'Science is starting. This can take a few minutes; the wallet waits for it.'
      : s.gpu === 'off' ? 'You switched it off.' : s.gpu === 'paused' ? 'You paused it.' : deaf ? `GPU science runs through BOINC, and the wallet cannot reach it: ${boinc}.` : down ? 'BOINC is not running, so no science task can start. Open BOINC and it picks up again.' : battery ? 'The laptop is on battery, so the lab is resting.' : hot ? `The GPU is at ${temp_c} degrees, over your limit of ${s.temp_limit_c}. Science waits until it cools.` : '';
    const [link, user, code, link_note] = linkWords();
    return { gpu: s.gpu, paused_until: s.paused_until, pause_on_battery: s.pause_on_battery, temp_limit_c: s.temp_limit_c, gpu_pct: s.gpu_pct, gpu_pct_live: true, on_battery: s.on_battery, tasks_hour: 2, tasks_day: 31, temp_c, boinc, stop_unsure, running, progress: running ? Math.round(((Date.now() / 60000) % 1) * 1000) / 1000 : null, linked: link === 'linked' || link === 'move waiting', user, link, code, link_note, allow_move_to: s.allow || null, team: 79, note: why || link_note,
      client: O.client, installed_account: O.client === 'bundled' && O.installed && s.acct === 'none', account: O.client === 'bundled' ? s.acct : 'none', account_name: O.client === 'bundled' ? s.acctName : null, team_state: O.client === 'bundled' && s.acct === 'signed in' ? s.team : 'unknown', setup_note: s.setup };
  }
  /* The link, in the wallet's own words (the same sentences as the backend's link_words). */
  const CODE = '[goose:tqcqociekjbhlbvd]';
  function linkWords() {
    const s = st.sci, code = st.wallet === 'open' ? CODE : null;
    // the tick forgets a wanted user that is never to be sent: another user pays this wallet and stays, or the wanted user is the one moving away as allowed
    if (s.want && s.seen != null && ((s.seen !== s.want) !== !!(s.moveTo && s.moveTo === s.allow))) { s.want = 0; s.timers.forEach(clearTimeout); s.timers = []; s.heard = ''; }
    if (s.seen != null) {
      if (s.moveTo && s.moveTo === s.allow) return ['linked', String(s.seen), code, `Kessler@Home user ${s.seen} is moving to your other wallet, as you allowed. This wallet does not cancel it.`];
      if (s.moveTo) return ['move waiting', String(s.seen), code, 'Someone who knows your Kessler@Home password asked to move your science pay to another wallet. This wallet cancels it. Change your Kessler password.'];
      return ['linked', String(s.seen), code, `Kessler@Home user ${s.seen} pays this wallet. You can take the code out of your Kessler name now.`];
    }
    if (!s.want) return ['none', null, code, `Link your Kessler@Home account: ${code ? `put ${code} in your Kessler user name, in place of any old [goose:...] code, then enter your Kessler user ID here` : 'open your wallet to see the code for your Kessler user name'}.`];
    let n = `Put ${code || 'the code'} in your Kessler@Home user name, in place of any old [goose:...] code. The link can take up to about four and a half hours to show, and a new Kessler account has to finish its first task first.`;
    n += " If this Kessler account pays another wallet now, that wallet cancels this move whenever it is open (running and unlocked) in the next 7 days, unless you first give it this wallet's address (Science, Allow a move). If it cancels this move, a new try can start 7 days after this one.";
    if (!O.fetchers) n += ' The fetchers that confirm links are not running on this network yet, so the link waits.'; else if (s.heard) n += ` Last answer: ${s.heard}.`;
    return ['waiting for the code', String(s.want), code, n];
  }
  const linkShows = () => { const s = st.sci; s.timers.forEach(clearTimeout); s.timers = []; s.seen = s.seen != null && !(s.moveTo && s.moveTo === s.allow) ? s.seen : s.want || 4242; s.moveTo = null; s.heard = ''; };
  function linkMove(to) { const s = st.sci; if (s.seen == null || (s.want && s.want !== s.seen)) linkShows(); s.moveTo = to || others[0]; if (s.moveTo !== s.allow) emit('science_move', Object.assign({ user: String(s.seen) }, st.wallet === 'locked' ? { locked: true } : {})); }
  /* ---- updates: a made-up release log, in the wallet's own words (the same sentences as the backend's update.rs) ---- */
  const RUNNING = '0.1.0', NEWER = '0.1.1', LOOK_GAP = 60000;
  const OFF_NOTE = "This build does not update itself: a new version is a download from the project's release page.";
  const upd = { state: 'not checked yet', latest: null, ready_at: null, note: '', checked_at: null, withdrawn: false, hand_ok: false, busy: false, last: 0, done: false, seen: now() - 3 * 3600, timer: 0 };
  const upOff = () => Object.assign(upd, { state: 'off', latest: null, ready_at: null, note: OFF_NOTE, checked_at: null, withdrawn: false, hand_ok: false });
  const upStatus = () => ({ version: RUNNING, state: upd.state, latest: upd.latest, ready_at: upd.ready_at, note: upd.note, checked_at: upd.checked_at, withdrawn: upd.withdrawn, update_now: upd.state === 'waiting' && upd.hand_ok });
  const upSet = o => { Object.assign(upd, o); emit('update', upStatus()); };
  const INSTALLED = { state: 'installed', latest: NEWER, ready_at: null, note: `Version ${NEWER} is installed and checked.` };
  // where one look at the log ends
  function upLand() {
    const wd = O.withdrawn || O.update === 'withdrawn', none = { latest: null, ready_at: null, hand_ok: false, withdrawn: wd };
    const waits = { state: 'waiting', latest: NEWER, ready_at: upd.seen + 1200, hand_ok: true, withdrawn: wd, note: `Version ${NEWER} is in the public release log. It installs by itself 20 minutes after this wallet first saw it, or now if you click Update now.` };
    if (upd.done) return Object.assign({ withdrawn: wd }, INSTALLED);
    return ({
      uptodate: Object.assign({}, none, { state: 'up to date', note: wd ? 'This version was withdrawn in the release log; no newer one is out yet.' : '' }),
      waiting: waits, withdrawn: waits,
      keymove: Object.assign({}, waits, { ready_at: upd.seen + 7 * 86400, hand_ok: false, note: `Version ${NEWER} is signed by a new release key. After a key move every wallet waits a week before installing, so people have time to check the move was real.` }),
      installing: Object.assign({}, waits, { state: 'installing' }),
      installed: Object.assign({ hand_ok: false, withdrawn: wd }, INSTALLED),
      offline: Object.assign({}, none, { state: 'offline', note: 'Could not reach the release log: the server did not answer in 20 seconds' }),
      failed: Object.assign({}, waits, { state: 'failed', hand_ok: false, note: `Version ${NEWER} was not installed: the wallet may not write to its program folder. Download it from the release page instead.` }),
      refused: Object.assign({}, none, { state: 'refused', note: 'Updates are stopped: the release log no longer holds version 0.0.9, which this wallet saw in it before.' }),
    })[O.update];
  }
  const upInstalled = () => { upd.done = true; upd.busy = false; upSet(Object.assign({ checked_at: now() }, INSTALLED)); };
  function upLook() {
    if (upd.busy || O.update === 'off') return; upd.busy = true; upd.last = Date.now(); upSet({ state: 'checking' });
    upd.timer = setTimeout(() => { upd.busy = false; upSet(Object.assign({ checked_at: now() }, upLand()));
      if (upd.state === 'installing') { upd.busy = true; upd.timer = setTimeout(upInstalled, 20000); } }, 1200);
  }
  if (O.update === 'off') upOff(); else setTimeout(() => { if (!upd.last) upLook(); }, 1500);   // the first look, a little after start
  function upSwitch(name, withdrawn) { clearTimeout(upd.timer); O.update = name; O.withdrawn = !!withdrawn; Object.assign(upd, { busy: false, done: false, last: 0 }); if (name === 'off') { upOff(); emit('update', upStatus()); } else upLook(); }
  /* ---- mock faucet state machine (matches Rust faucet.rs IPC contract) ---- */
  const FAUCET_A = fakeAddr(77);
  const F_TIERS = [
    { egg_type: 'white', chance_pct: 52.0, pct_label: '52%', range: '0.01 – 0.14 GOOSE', min_goose: '0.01', max_goose: '0.14', mult: 1.12 },
    { egg_type: 'brown', chance_pct: 28.0, pct_label: '28%', range: '0.15 – 0.30 GOOSE', min_goose: '0.15', max_goose: '0.30', mult: 1.26 },
    { egg_type: 'speckled', chance_pct: 11.0, pct_label: '11%', range: '0.31 – 0.49 GOOSE', min_goose: '0.31', max_goose: '0.49', mult: 1.42 },
    { egg_type: 'bronze', chance_pct: 5.0, pct_label: '5%', range: '0.50 – 0.69 GOOSE', min_goose: '0.50', max_goose: '0.69', mult: 1.60 },
    { egg_type: 'silver', chance_pct: 2.5, pct_label: '2.5%', range: '0.70 – 0.90 GOOSE', min_goose: '0.70', max_goose: '0.90', mult: 1.80 },
    { egg_type: 'golden', chance_pct: 1.5, pct_label: '1.5%', range: '1.00 GOOSE', min_goose: '1.00', max_goose: '1.00', mult: 2.05 },
  ];
  const fst = {
    capCents: 5000,
    usedCents: O.faucet === 'empty' ? 5000 : 345,
    cooldownUntil: O.faucet === 'cooldown' ? now() + 1200 : 0,
    cooldownReason: O.faucet === 'cooldown' ? 'claim' : null,
    pendingCheck: false,
    pendingClaims: 0,
    stats: { total_claims: 142, golden_claims: 3, total_bites: 39, total_cents: 4185 },
    recent: [
      { address_masked: others[0], egg_type: 'golden', amount_goose: '1.00', txid: hexOf(48210), ts: now() - 180, game: 'kessler' },
      { address_masked: others[1], egg_type: 'silver', amount_goose: '0.82', txid: hexOf(48204), ts: now() - 720, game: 'scramble' },
      { address_masked: others[2], egg_type: 'brown', amount_goose: '0.24', txid: hexOf(48192), ts: now() - 1600, game: 'nest_sneak' },
      { address_masked: fakeAddr(11), egg_type: 'white', amount_goose: '0.09', txid: hexOf(48188), ts: now() - 2340, game: 'nest_sneak' },
      { address_masked: fakeAddr(12), egg_type: 'bronze', amount_goose: '0.63', txid: hexOf(48181), ts: now() - 3180, game: 'kessler' },
      { address_masked: fakeAddr(13), egg_type: 'speckled', amount_goose: '0.41', txid: hexOf(48175), ts: now() - 4020, game: 'scramble' },
      { address_masked: fakeAddr(14), egg_type: 'white', amount_goose: '0.12', txid: hexOf(48169), ts: now() - 4980, game: 'nest_sneak' },
      { address_masked: fakeAddr(15), egg_type: 'brown', amount_goose: '0.19', txid: hexOf(48160), ts: now() - 6120, game: 'kessler' },
      { address_masked: fakeAddr(16), egg_type: 'silver', amount_goose: '0.77', txid: hexOf(48152), ts: now() - 7340, game: 'nest_sneak' },
      { address_masked: fakeAddr(17), egg_type: 'white', amount_goose: '0.06', txid: hexOf(48144), ts: now() - 8650, game: 'scramble' },
      { address_masked: fakeAddr(18), egg_type: 'speckled', amount_goose: '0.36', txid: hexOf(48135), ts: now() - 9800, game: 'nest_sneak' },
      { address_masked: fakeAddr(19), egg_type: 'brown', amount_goose: '0.28', txid: hexOf(48126), ts: now() - 11400, game: 'kessler' },
      { address_masked: fakeAddr(20), egg_type: 'bronze', amount_goose: '0.54', txid: hexOf(48118), ts: now() - 13100, game: 'scramble' },
      { address_masked: fakeAddr(21), egg_type: 'white', amount_goose: '0.14', txid: hexOf(48109), ts: now() - 14900, game: 'nest_sneak' },
      { address_masked: fakeAddr(22), egg_type: 'golden', amount_goose: '1.00', txid: hexOf(48098), ts: now() - 16800, game: 'nest_sneak' },
    ],
    roundSeq: 0, invSeq: 0, revSeq: 0, arcadeRunSeq: 0,
    rounds: new Map(),
    arcadeRuns: new Map(),
    arcade: { active: false, game: '', basketUnits: 0, freeTriesLeft: 3, extraFlightUsed: false, loot: { coin: 0, white: 0, brown: 0, speckled: 0, bronze: 0, silver: 0, golden: 0 } },
    invoices: new Map(),
    drafts: new Map(),
    creditsReady: 0,
    launchesUsed: 0,
    koUntil: 0,
    padBroken: false,
  };
  if (O.faucet === 'grace') {
    const h = 'i_mock_grace1';
    fst.invoices.set(h, { handle: h, quantity: 1, amountBase: 1000420n, amountGoose: '0.0100042', expiresAt: now() - 20, inGrace: true, paidTx: null, settled: false });
  }
  function faucetPickEgg() {
    if (O.egg !== 'random') return F_TIERS.find(t => t.egg_type === O.egg) || F_TIERS[0];
    let r = Math.random() * 100;
    for (const t of F_TIERS) { r -= t.chance_pct; if (r <= 0) return t; }
    return F_TIERS[0];
  }
  function faucetPool() {
    const rem = Math.max(0, fst.capCents - fst.usedCents);
    const secsReset = Math.max(1, 86400 - (now() % 86400));
    return { cap_goose: (fst.capCents / 100).toFixed(2), used_goose: (fst.usedCents / 100).toFixed(2), remaining_goose: (rem / 100).toFixed(2), remaining_pct: Math.round((rem / fst.capCents) * 1000) / 10, reset_ts: now() + secsReset, secs_until_reset: secsReset, pacing_status: rem === 0 ? 'empty' : 'normal' };
  }
  function faucetEmptyLoot() {
    return { coin: 0, white: 0, brown: 0, speckled: 0, bronze: 0, silver: 0, golden: 0 };
  }
  function faucetResetArcade() {
    fst.arcade = { active: false, game: '', basketUnits: 0, freeTriesLeft: 3, extraFlightUsed: false, loot: faucetEmptyLoot() };
    fst.arcadeRuns.clear();
  }
  function faucetArcadeStatus() {
    const a = fst.arcade;
    return {
      enabled: true,
      games: ['kessler', 'scramble'],
      max_free_tries: 3,
      min_cashout_units: 1000000,
      basket_cap_units: 100000000,
      session: {
        active: a.active,
        game: a.game,
        basket_units: a.basketUnits,
        free_tries_left: a.freeTriesLeft,
        extra_flight_used: a.extraFlightUsed,
        cashout_ready: Boolean(a.active && a.freeTriesLeft <= 0 && a.basketUnits >= 1000000),
        loot: Object.assign({}, a.loot),
      },
    };
  }
  function faucetTierForUnits(u) {
    if (u >= 100000000) return 'golden';
    if (u >= 70000000) return 'silver';
    if (u >= 50000000) return 'bronze';
    if (u >= 31000000) return 'speckled';
    if (u >= 15000000) return 'brown';
    return 'white';
  }
  function faucetCooldown() {
    const left = Math.max(0, fst.cooldownUntil - now());
    if (!left) {
      if (fst.cooldownUntil > 0) { fst.launchesUsed = 0; fst.padBroken = false; faucetResetArcade(); }
      fst.cooldownUntil = 0; fst.cooldownReason = null;
    }
    return { active: left > 0, retry_after_secs: left, reason: left > 0 ? fst.cooldownReason : null, until_ts: left > 0 ? fst.cooldownUntil : 0 };
  }
  function faucetStats() {
    return { total_claims: fst.stats.total_claims, golden_claims: fst.stats.golden_claims, total_bites: fst.stats.total_bites, total_goose_sent: (fst.stats.total_cents / 100).toFixed(2), daily_goose_sent: (fst.usedCents / 100).toFixed(2), daily_cap_goose: (fst.capCents / 100).toFixed(2) };
  }
  function faucetNeedConfigured() {
    need('open');
    if (O.faucet === 'off') throw err('the faucet is not configured for this network yet');
    if (O.faucet === 'offline') throw err('The faucet did not answer.');
  }
  function faucetActiveInv() {
    for (const inv of fst.invoices.values()) {
      if (!inv.settled && (inv.expiresAt > now() || inv.inGrace || inv.paidTx)) return inv;
    }
    return null;
  }
  function faucetDraftCheck(reviewId, to, amtBase) {
    if (!reviewId) return null;
    const d = fst.drafts.get(reviewId);
    if (!d || d.expiresAt <= now()) throw err('This invoice has expired. Do not pay it.');
    if (check(to) !== d.to) throw err("The faucet address does not match this wallet's trusted address.");
    if (d.amountBase != null && amtBase !== d.amountBase) throw err('the payment amount does not match the faucet rocket invoice');
    return d;
  }

  const quote = (to, amount, fee, reviewId) => { const a = toBase(amount), f = fee == null ? (O.fee === 'high' ? FEE * 150n : FEE) : toBase(fee); if (a <= 0n) throw err('Send more than zero.'); const c = checked(to);
    faucetDraftCheck(reviewId, c.address, a);
    const enough = a + f <= st.balance; return { reserved: c.reserved, reserved_warning: c.reserved_warning, amount_goose: goose(a), fee_goose: goose(f), total_goose: goose(a + f), enough, why: enough ? null : `You can spend ${goose(st.balance)} GOOSE. This needs ${goose(a + f)} with the fee.`, fee_high: f > FEE * 100n }; };
  const need = w => { if (st.wallet === w) return;
    if (w !== 'none' && st.wallet === 'none') throw err('There is no wallet on this PC yet. Make one or bring one back first.', 'no_wallet');
    if (w === 'open') throw err('The wallet is locked. Unlock it first.', 'locked');
    throw err(w === 'none' ? 'This PC already has a wallet.' : 'The wallet is not locked.'); };
  const waiting = () => st.items.filter(x => x.kind === 'sent' && x.status === 'on its way');
  function refuse(it, code) { if (!it || it.status !== 'on its way') return false; it.status = `refused (${code})`; it.height = null;
    st.balance += it._total || 0n; if (it._total) st.nonce--; emit('refused', { id: it.id, code }); if (st.wallet === 'open') emit('balance', balance()); return true; }
  const secret = (v, what) => { if (v === '') throw err(`An empty ${what} is not a ${what}. Leave it out instead.`); return v == null ? null : String(v); };
  function born(password, passphrase) { st.wallet = 'open'; st.protected = password != null; st.password = password; st.passphrase = passphrase != null;
    const w = []; if (!st.protected) w.push('No password: anyone who can read this file can spend from it.'); if (st.passphrase) w.push('You set a passphrase. The 24 words alone will not open this wallet. If you forget the passphrase, nobody can get the wallet back.'); return w; }

  /* ---- signed messages: the shape of node/docs/SIGNED-MESSAGES.md, with noise where the key and the signature go ---- */
  const B64 = 'ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/';
  const noise = (bytes, seed) => { let x = (seed * 2654435761 + 12345) >>> 0, out = ''; const n = Math.ceil(bytes / 3) * 4, pad = (3 - bytes % 3) % 3;
    for (let i = 0; i < n - pad; i++) { x = (x * 1664525 + 1013904223) >>> 0; out += B64[x >>> 26]; } return out + '='.repeat(pad); };
  const HIDDEN = [[0, 31], [127, 159], [0x61c, 0x61c], [0x200e, 0x200f], [0x2028, 0x202e], [0x2066, 0x2069], [0xfeff, 0xfeff]];   // control characters, line separators, direction marks
  const msgText = t => { if (typeof t !== 'string') throw err('text is missing'); const n = new TextEncoder().encode(t).length;
    if (!n) throw err('the message is empty'); if (n > 1024) throw err('the message is longer than 1024 bytes');
    if (t.trim() !== t) throw err('the message starts or ends with a blank'); if (t.startsWith('-----')) throw err('the message starts with -----');
    if ([...t].some(c => HIDDEN.some(([a, b]) => c.codePointAt(0) >= a && c.codePointAt(0) <= b))) throw err('the message is one line of plain text: no line breaks, tabs or hidden direction marks');
    return t; };
  const armor = (text, address) => { const seed = [...text + address].reduce((a, c) => (a * 31 + c.codePointAt(0)) >>> 0, 7);
    return `-----BEGIN GOOSECOIN SIGNED MESSAGE-----\n${text}\n-----BEGIN SIGNATURE-----\naddress: ${address}\nkey: ${noise(1312, seed)}\nsig: ${noise(2420, seed + 1)}\n-----END GOOSECOIN SIGNED MESSAGE-----\n`; };
  function unarmor(proof) { if (typeof proof !== 'string') throw err('proof is missing'); if (proof.length > 64 * 1024) throw err('this is too long to be a signed message');
    const L = proof.split('\n').map(x => x.trim()), at = L.indexOf('-----BEGIN GOOSECOIN SIGNED MESSAGE-----'); if (at < 0) throw err('no -----BEGIN GOOSECOIN SIGNED MESSAGE----- line');
    if (L[at + 1] == null) throw err('the message line is missing'); if (L[at + 2] !== '-----BEGIN SIGNATURE-----') throw err('the message is one line, followed by -----BEGIN SIGNATURE-----');
    const end = L.indexOf('-----END GOOSECOIN SIGNED MESSAGE-----', at); if (end < 0) throw err('no -----END GOOSECOIN SIGNED MESSAGE----- line');
    const a = L.slice(at + 3, end).find(x => x.startsWith('address: ')); if (!a) throw err('the address is missing');
    let address; try { address = check(a.slice(9)); } catch (e) { throw err('the address has a typo'); }
    return { address, message: msgText(L[at + 1]), mine: st.wallet === 'open' && address === st.address }; }

  const API = {
    'app.info': () => info(),
    'wallet.put_back': () => { if (st.wallet === 'none') throw err('there is no wallet yet', 'no_wallet'); if (st.keyWrong) throw err('another file, or a damaged one, is in the key file\'s place: move wallet.key out of the folder C:\\made\\up first. Nothing was written.'); st.keyGone = false; setTimeout(() => emit('key_file', { gone: false, wrong: false }), 300); return {}; },
    'app.open_link': a => { if (typeof a.url !== 'string' || !Object.values(LINKS).includes(a.url)) throw err('The wallet only opens the links it lists itself.'); opened.push(a.url); return {}; },
    'app.quit': () => { st.mining.on = false; st.sci.gpu = 'off'; setTimeout(() => { document.body.innerHTML = '<p style="font:600 18px system-ui;padding:40px">The mock wallet has quit: mining, science and the node are stopped, and the window would close now. Reload to start again.</p>'; }, 500); return {}; },
    'wallet.create': a => { need('none'); const pw = secret(a.password, 'password'), pp = secret(a.passphrase, 'passphrase');
      st.words = Array.from({ length: 24 }, () => WORDS[Math.floor(Math.random() * WORDS.length)]); st.address = fakeAddr(Math.floor(Math.random() * 9000) + 100);
      return { address: st.address, words: st.words.join(' '), warnings: ['Write the 24 words on paper. They are the only way back into this wallet.'].concat(born(pw, pp)) }; },
    'wallet.restore': a => { need('none'); if (typeof a.words !== 'string') throw err('The words come as one line of text, one after another.'); const w = a.words.trim().split(/\s+/);
      if (w.length !== 24) throw err(`These are ${w.length} words. A wallet has 24.`); const bad = w.find(x => !/^[a-z]+$/.test(x)); if (bad) throw err(`"${bad}" is not one of the words a wallet uses.`);
      const pw = secret(a.password, 'password'), pp = secret(a.passphrase, 'passphrase'); st.words = w; st.address = fakeAddr(w.join('').length * 7 + w[0].charCodeAt(0));
      st.balance = toBase('12.5'); return { address: st.address, warnings: born(pw, pp) }; },
    'wallet.unlock': a => { need('locked'); if (st.protected && a.password !== st.password) throw err('That is not the password. Try again.'); st.wallet = 'open'; return { address: st.address }; },
    'wallet.lock': () => { need('open'); st.wallet = 'locked'; return {}; },
    'app.touch': () => ({}),   // the real wallet counts the idle lock from here; the mock never locks by itself
    'wallet.words': a => { need('open'); if (st.protected && a.password !== st.password) throw err('That is not the password. The words stay hidden.');
      return { words: (st.words || WORDS.slice(0, 24)).join(' '), passphrase: st.passphrase, warnings: ['Anyone who sees these words can spend your GOOSE.'] }; },
    'wallet.backup': () => { need('open'); if (!st.protected) throw err('add a password first: a copy without one would hold your key in plain sight'); return { path: 'C:/Users/you/Documents/goose3-key-copy-mdeq7k2a.key', can_show: true }; },
    'wallet.show_copy': () => ({}),
    'wallet.import': a => { need('none'); if (typeof a.text !== 'string' || !a.text.includes('goosecoin-3 key')) throw err('this is not a key file');
      if (a.password == null) throw err("type the copy's password"); if (a.password !== 'goose') throw err('wrong password, or the key file was changed'); st.address = fakeAddr(4242); return { address: st.address, warnings: born('goose', null) }; },
    'wallet.recover': a => { need('locked'); const w = String(a.words || '').trim().toLowerCase().split(/\s+/);
      if (w.length !== 24) throw err(`24 words are needed, not ${w.length}`); if (st.words && w.join(' ') !== st.words.join(' ')) throw err('these words open a different wallet, not the one on this PC: nothing changed');
      if (st.passphrase && !a.passphrase) throw err('this wallet has a passphrase: type it with the words');
      if (!st.passphrase && a.passphrase) throw err('this wallet has no passphrase: leave it empty');
      const pw = secret(a.password, 'password'); st.wallet = 'open'; st.protected = pw != null; st.password = pw; return { address: st.address, warnings: [] }; },
    'wallet.password': a => { need('open'); if (st.protected && a.password !== st.password) throw err('wrong password, or the key file was changed');
      const n = secret(a.new_password, 'new password'); if (n == null) throw err('choose a new password'); st.protected = true; st.password = n; st.settings.open_alone = false; return { protected: true }; },
    'wallet.balance': () => { need('open'); if (nodeOff()) throw err('your own node is not running: ' + trouble().text); return balance(); },
    'wallet.check_address': a => checked(a.to),
    // the address book (contacts.json in the real wallet): the same checks, kept in the page while it is open
    'contacts.list': () => ({ contacts: st.contacts }),
    'contacts.save': a => { const name = String(a.name || '').split(/\s+/).filter(Boolean).join(' '); if (!name) throw err('Give this address a name.'); if (name.length > 40) throw err('A name is at most 40 characters.');
      const address = checked(a.address).address, at = a.was ? st.contacts.findIndex(c => c.address === a.was) : -1; if (a.was && at < 0) throw err('That entry is no longer in the address book.');
      const dup = st.contacts.find((c, i) => c.address === address && i !== at); if (dup) throw err(`That address is already saved as ${dup.name}.`);
      if (at >= 0) st.contacts[at] = { name, address }; else st.contacts.push({ name, address }); return { contacts: st.contacts }; },
    'contacts.delete': a => { const n = st.contacts.length; st.contacts = st.contacts.filter(c => c.address !== a.address); if (st.contacts.length === n) throw err('That entry is no longer in the address book.'); return { contacts: st.contacts }; },
    'wallet.quote': a => { need('open'); return quote(a.to, a.amount, a.fee, a.review_id); },
    'wallet.send': a => { need('open'); const qv = quote(a.to, a.amount, a.fee, a.review_id); if (!qv.enough) throw err(qv.why);
      if (qv.fee_high && a.fee_high_ok !== true) throw err(`A fee of ${qv.fee_goose} GOOSE is over 100 times the smallest fee. Confirm it to send.`);
      if (qv.reserved && a.reserved_ok !== true) throw err(RES_WORDS[qv.reserved] + ' Confirm it to send.');
      if (waiting().length >= 16) throw err('16 of your sends are still on their way. Wait for one to land in a block, then send again.');
      const id = 'tx-mock-' + (st.nextTx++), total = toBase(qv.total_goose); st.balance -= total; st.nonce++;
      st.items.unshift({ kind: 'sent', amount_goose: qv.amount_goose, other: check(a.to), id, height: null, time: now(), status: 'on its way', _at: Date.now(), _total: total, _refuse: st.refuseNext });
      st.refuseNext = false;
      if (a.review_id) {
        const d = fst.drafts.get(a.review_id);
        fst.drafts.delete(a.review_id);
        if (d && d.invHandle && fst.invoices.has(d.invHandle)) fst.invoices.get(d.invHandle).paidTx = id;
      }
      emit('balance', balance()); return Object.assign({ id, status: 'on its way', warnings: [] }, qv); },
    'wallet.activity': () => { need('open'); return { items: st.items.map(({ _at, _total, _refuse, _stuck, ...x }) => x), totals: totals() }; },
    'message.sign': a => { need('open'); const text = msgText(a.text); return { address: st.address, message: text, proof: armor(text, st.address) }; },
    'report.send': a => { const tidy = v => String(v || '').replace(/\t/g, ' ').replace(/\u00ad/g, '').trim(), t = tidy(a.text), n = [...t].length; if (n < 5 || n > 1000) throw err('Write between 5 and 1,000 characters.');
      const doing = tidy(a.doing), contact = tidy(a.contact); if ([...doing].length > 500) throw err('Say what you were doing in 500 characters or fewer.');
      if (!/^[A-Za-z0-9 ._+-]{0,40}$/.test(contact)) throw err('A Discord name is up to 40 letters, digits, dots, dashes and underscores.');
      if (a.preview) { const m = mining(), up = Math.floor((Date.now() - T0) / 1000), clk = t => new Date(t * 1000).toISOString().slice(11, 19), log = a.log === false ? '' : `${clk(now() - 60)} INFO tip ${st.height - 1} from [ip]\n${clk(now() - 30)} INFO pool session open for [address]\n${clk(now())} INFO tip ${st.height}`;
        return { preview: `Bug report · app 1.6.1 · Linux\n\nWhat went wrong:\n${t}\n${doing ? `\nWhat you were doing:\n${doing}\n` : ''}\n${contact ? `Discord: ${contact}\n` : ''}Edition: ${q.get('edition') || 'mini'}\nTab: ${a.tab || 'settings'}\nMining: ${m.on ? `${m.state} ${m.mode} ${m.threads} threads` : 'off'}\nScience: ${q.get('gpu') || 'on'} task running bundled\nChain: goosecoin-3-test ${st.height} light\nCPU: 16 threads\nUptime: ${Math.floor(up / 60)} min\n${log ? `\nRecent log (3 lines, scrubbed):\n${log}\n` : ''}` }; }
      if (st.mining.mode === 'alone') throw err('Reports go through your goose pool.'); const f = q.get('report');
      if (f === 'closed') throw err('The report desk of your goose pool is closed. Try again later.'); if (f === 'many') throw err('The report desk is busy. Try again later.'); return { id: '0FA2' }; },
    'message.verify': a => unarmor(a.proof),
    'mining.status': () => mining(),
    // the Pool tab: made-up numbers in the shapes of pool.stats and pool.team. &team=0: the pool has not read the team yet; &pool=old: an older pool, none of the new numbers
    // pool.stats has the hourly rows (a gentle wave), the luck of the day, the newest pool blocks (one is this wallet's) and what was paid
    'pool.stats': () => { const day = st.height % 2880, list = [st.address, ...others].map((address, i) => { const d = Math.round(2600 * Math.pow(0.6, i)) + i; return { address, you: i === 0, shares: { day: d, week: d * 5, all: d * 9 }, blocks: { day: d >> 8, week: (d * 5) >> 8, all: (d * 9) >> 8 }, uptime: { day: Math.max(0.3, 0.97 - i * 0.14), week: Math.max(0.2, 0.9 - i * 0.15) }, last_share: now() - 20 * (i + 1), hashrate: i === 2 ? null : Math.round(48000 * Math.pow(0.55, i)), cut: i === 3 ? null : i === 0 ? 0.14 : Math.round(1000 * 0.3 * Math.pow(0.55, i)) / 1000 }; });
      return { time: now(), hashrate: 312400, miners: list.length, sessions: list.length + 2, miners_all_time: 58, window_shares: 437, blocks_found: 7400 + st.height, shares: { day: 18240, week: 96512, all: 141880 }, blocks: { day, week: 5120 + day, all: 7400 + st.height }, list, ...(q.get('pool') === 'old' ? {} : poolMore()) }; },
    'pool.team': () => { if (q.get('team') === '0') return { ready: false }; const day = Math.floor(now() / 86400), one = q.get('board') === 'first';
      const rk = one ? [9, 7, 6, 5, 4, 4, 3, 3, 2, 2, 2, 1, 1, 1] : [37, 35, 34, 31, 29, 27, 24, 21, 19, 17, 15, 14, 12, 11], history = rk.map((rank, i) => ({ day: day - 13 + i, rank, teams: 85, credit: 11504327 - (13 - i) * 870000 })).slice(q.get('team') === '1' ? -1 : 0);
      // &board=none: an older pool with no ladder; &board=first: number 1. Names are made up.
      const T = [['Crunch Collective', 95.2e6, 410e3], ['Orbit Watchers', 71.8e6, 220e3], ['Team Sentinel', 55.0e6, 180e3], ['Night Sky Lab', 38.4e6, 95e3], ['Debris Hunters <b>&amp; friends</b> of the long name club', 29.9e6, 300e3], ['Planet Patrol', 22.1e6, 60e3], ['Open Science DE', 18.7e6, 140e3], ['Kepler Friends', 15.2e6, 40e3], ['Comet Club', 13.9e6, 75e3], ['Low Orbit Crew', 12.2e6, 120e3], [null, 11504327, 910075], ['Starlight NL', 10.9e6, 50e3], ['Satellite Spotters', 9.6e6, 30e3]];
      let lad = T.map(([name, credit, rc], i) => ({ rank: i + 1, name, credit: Math.round(credit), recent_credit: Math.round(rc), us: name === null }));
      if (one) { lad = [{ rank: 1, name: null, credit: 131e6, recent_credit: 910075, us: true }, ...T.filter(r => r[0]).slice(0, 9).map(([name, credit, rc], i) => ({ rank: i + 2, name, credit: Math.round(credit), recent_credit: Math.round(rc), us: false }))]; }
      const me = lad.find(r => r.us), next = lad.find(r => r.rank === me.rank - 1);
      return { ready: true, team: 79, rank: me.rank, rank_recent: 1, teams: 85, credit: me.credit, recent_credit: me.recent_credit, gap_ahead: next ? next.credit - me.credit : null, created: 1795981784, updated: now() - 1260, first: history[0], history, ladder: q.get('board') === 'none' ? undefined : lad }; },
    // the GPUs on team 79, in the shape of pool.science (sorted by credit an hour). &gpus=0: the pool has not read them yet
    'pool.science': () => { const gq = q.get('gpus'); if (gq === '0') return { ready: false }; if (gq === 'missing') return { ready: false, missing: true }; if (gq === 'none') return { ok: true, team: 79, ready: true, time: now(), updated: now(), count: 0, workers: [] }; if (gq === 'err') throw err('the goose pool did not answer'); const d0 = Math.floor(now() / 86400) * 86400,
        // [gpu, credit an hour, credit, d, name, f]. name: the public Kessler@Home name (link code already taken out by the pool), null when none; d: days since it was last seen
        // (null: not known); f: days since the pool first saw it on the team. The earliest f is on a worker seen months ago. goose-fan is this PC with &kessler=in
        list = [['NVIDIA GeForce RTX 4090', 1284000.4, 41200000, 0, 'honk_cruncher', 3], ['NVIDIA GeForce RTX 4070 Ti SUPER', 912300, 18800000, 0, 'Ñandú <b>über</b> 鹅 the longest name', 0], ['NVIDIA GeForce RTX 4080', 820400, 22600000, 4, 'four_days_ago', 90], ['AMD Radeon RX 7900 XTX', 640250.7, 9210000, 1, null, 1],
          ['NVIDIA GeForce RTX 4070', 402100, 6350000, gq === 'mineold' ? 8 : 0, 'goose-fan', 20], ['NVIDIA GeForce RTX 3060', 218400, 12400000, 2, 'night owl 4', 2], ['NVIDIA GeForce GTX 1660 SUPER', 96.4, 3120000, 3, 'kessler_fan_42', 365], [null, 41.9, 880000, null, 'NoCardName', null], ['Intel Arc A770', 12.3, 140000, 6, null, null], ['NVIDIA GeForce GTX 1080', 0, 5400000, 200, 'months_ago', 400]],
        // &gpus=many: 143 on the team, so the list holds only the fastest 100, 62 of them seen in the last 3 days
        many = Array.from({ length: 100 }, (_, i) => ['NVIDIA GeForce RTX 30' + (50 + i % 5 * 10), Math.round(9e6 * 0.93 ** i) / 10, 90000 * (100 - i), i < 93 && i % 3 < 2 ? i % 4 : 4 + i, 'worker ' + (i + 1), i < 93 && i % 3 < 2 ? 5 + i : 104]),
        // &gpus=idle: nobody was seen in the last 3 days (goose-fan too). &gpus=mineold: goose-fan was last seen 8 days ago
        w = (gq === 'many' ? many : gq === 'idle' ? list.map(r => [...r.slice(0, 3), r[3] == null ? null : r[3] + 4, r[4], r[5] == null ? null : r[5] + 4]) : list).map(([gpu, h, credit, d, name, f]) => ({ name, gpu, credit: Math.round(credit), credit_hour: h, last_seen: d == null ? null : d0 - d * 86400, first_seen: f == null ? null : d0 - f * 86400 }));
      return { ok: true, team: 79, ready: true, time: now(), updated: now() - 1260, count: gq === 'many' ? 143 : w.length, workers: w }; },
    'faucet.status': () => {
      faucetNeedConfigured();
      const mismatch = O.faucet === 'mismatch';
      const inv = faucetActiveInv();
      const remLaunches = fst.padBroken ? 0 : Math.max(0, 2 - fst.launchesUsed);
      const usable = fst.padBroken ? 0 : Math.min(fst.creditsReady, remLaunches);
      const koLeft = Math.max(0, fst.koUntil - now());
      const cd = faucetCooldown();
      const lockedReason = (cd.active || fst.pendingCheck)
        ? 'cooldown'
        : (fst.usedCents >= fst.capCents ? 'pool_empty' : (koLeft > 0 ? 'ko_active' : (fst.padBroken ? 'pad_broken' : (remLaunches <= 0 ? 'max_launches' : ''))));
      return {
        mode: 'live', dev: false, payments_ready: !mismatch, rocket_payments_ready: !mismatch, storage_warning: false, address_mismatch: mismatch,
        server_now: now(), cooldown: cd, pending_verification: fst.pendingCheck,
        stats: faucetStats(), recent_claims: fst.recent, odds: F_TIERS.map(({ mult, ...x }) => x), daily_pool: faucetPool(),
        donation: mismatch ? null : { available: true, address: FAUCET_A, is_demo_placeholder: false },
        rocket: {
          available: true, cost_base: '1000000', cost_goose: '0.01', max_launches: 2,
          launches_used: fst.launchesUsed, launches_remaining: remLaunches,
          credits_ready: fst.creditsReady, credits_usable: usable, credits_banked: Math.max(0, fst.creditsReady - usable),
          credits_next_round: 0, credits_reorg_pending: 0,
          buyable_remaining: fst.padBroken ? 0 : Math.max(0, 2 - fst.launchesUsed - fst.creditsReady),
          min_confs: 1, ko_active: koLeft > 0, ko_deferred: false, ko_remaining_secs: koLeft, pad_broken: Boolean(fst.padBroken), locked_reason: lockedReason,
          pending_invoice: inv && !mismatch ? { invoice: inv.handle, quantity: inv.quantity, amount_base: inv.amountBase.toString(), amount_goose: inv.amountGoose, expires_in_secs: Math.max(0, inv.expiresAt - now()), in_grace: inv.inGrace, min_confs: 1, paid_txid: inv.paidTx } : null,
        },
        arcade: faucetArcadeStatus(),
        config: { bite_cooldown_secs: 1200, claim_cooldown_secs: 1200, sensitivity: { safe_speed_px: 158, danger_speed_px: 252, bite_speed_px: 387, max_step_px: 117, speed_window_ms: 240, min_roundtrip_ms: 2000, proximity_radius_px: 220, proximity_boost: 2.65, escape_mult: Object.fromEntries(F_TIERS.map(t => [t.egg_type, t.mult])) } },
      };
    },
    'faucet.attempt.start': () => {
      faucetNeedConfigured();
      const cd = faucetCooldown();
      if (cd.active || fst.pendingCheck) return { started: false, reason: 'Cooldown is active. Wait before trying again.', cooldown: cd, pending_verification: fst.pendingCheck, daily_pool: faucetPool(), odds: F_TIERS.map(({ mult, ...x }) => x) };
      if (fst.usedCents >= fst.capCents) throw err("Today's faucet pool is empty. Try again after reset.");
      const handle = 'r_mock_' + (++fst.roundSeq);
      const koLeft = Math.max(0, fst.koUntil - now());
      const koLucky = O.rocket === 'ko' ? true : (O.rocket === 'miss' || O.rocket === 'pad') ? false : Math.random() < 0.04;
      fst.rounds.set(handle, {
        egg: null, amountCents: 0, settled: false, claimValidated: false,
        startedAtMs: performance.now(), pickedUpAtMs: 0, koAllowed: koLucky || koLeft > 0,
      });
      return { started: true, round: handle, mode: 'live', ko_lucky: koLucky, paid_ko_active: koLeft > 0, ko_expires_at: koLeft > 0 ? fst.koUntil : 0, ko_remaining_secs: koLeft, cooldown: cd, daily_pool: faucetPool(), odds: F_TIERS.map(({ mult, ...x }) => x) };
    },
    'faucet.attempt.pickup': a => {
      faucetNeedConfigured();
      const rd = fst.rounds.get(a.round); if (!rd) throw err('unknown or expired round; start again from the bottom pad');
      const koActive = Boolean((rd.koAllowed || fst.koUntil > now()) && a.goose_ko);
      const elapsedMs = Math.max(0, performance.now() - rd.startedAtMs);
      const minClimb = koActive ? 250 : 560;
      const maxPeak = koActive ? 18.0 : Math.max(0.65, (387 / 540) * 1.75);
      const maxStep = koActive ? 1.5 : Math.max(0.18, (117 / 540) * 1.55);
      const pts = Array.isArray(a.trajectory) ? a.trajectory : [];
      const scanErr = (() => {
        if (elapsedMs < minClimb || pts.length < 5) return 'Too fast! The goose spotted your hand rushing the nest.';
        for (const p of pts) {
          if (!Number.isFinite(p.x) || !Number.isFinite(p.y) || !Number.isFinite(p.t) || p.x < -0.05 || p.x > 1.05 || p.y < -0.05 || p.y > 1.05) {
            return 'Invalid trajectory.';
          }
        }
        const first = pts[0], last = pts[pts.length - 1];
        if (first.y < 0.56) return 'You tried to reach in without creeping from the bottom box!';
        if (last.y > 0.38 || last.x < 0.26 || last.x > 0.74) return 'Your hand has not reached the egg yet.';
        const clientSpan = last.t - first.t;
        if (clientSpan < minClimb * 0.75 || clientSpan > elapsedMs + 3000) return 'Too fast! The goose caught your hand climbing up.';
        const cum = [0]; let tot = 0, ws = 0;
        for (let i = 1; i < pts.length; i++) {
          const p0 = pts[i - 1], p1 = pts[i];
          if (p1.t < p0.t) return 'Invalid trajectory.';
          const step = Math.hypot(p1.x - p0.x, p1.y - p0.y);
          if (p1.t === p0.t && step > 0.002) return 'Zero-time movement burst detected — the goose bit your hand!';
          tot += step; cum.push(tot);
          if (step > maxStep && !koActive) return 'Sudden jump detected! The goose lunged and bit your hand.';
          while (ws < i - 1 && (p1.t - pts[ws].t) > 240) ws++;
          const dtSec = Math.max(120, p1.t - pts[ws].t) / 1000;
          const disp = Math.hypot(p1.x - pts[ws].x, p1.y - pts[ws].y);
          const spd = Math.max(disp / dtSec, ((tot - cum[ws]) / dtSec) * 0.88);
          if (spd > maxPeak && !koActive) return 'Too fast! The goose caught your hand moving toward the nest.';
        }
        if (tot < 0.22) return 'Approach path was too short.';
        return null;
      })();
      if (scanErr) {
        fst.rounds.delete(a.round);
        fst.stats.total_bites++;
        fst.cooldownUntil = now() + 1200; fst.cooldownReason = 'bite';
        return { bitten: true, reason: scanErr, cooldown: faucetCooldown(), stats: faucetStats(), daily_pool: faucetPool(), odds: F_TIERS.map(({ mult, ...x }) => x) };
      }
      if (!rd.egg) {
        const t = faucetPickEgg();
        const lo = Math.round(parseFloat(t.min_goose) * 100), hi = Math.round(parseFloat(t.max_goose) * 100);
        rd.egg = t; rd.amountCents = lo + Math.floor(Math.random() * (hi - lo + 1));
        rd.pickedUpAtMs = performance.now();
      }
      return { bitten: false, egg_type: rd.egg.egg_type, escape_mult: rd.egg.mult, cooldown: faucetCooldown() };
    },
    'faucet.attempt.bite': a => {
      faucetNeedConfigured();
      fst.rounds.delete(a.round);
      faucetResetArcade();
      fst.stats.total_bites++;
      fst.cooldownUntil = now() + 1200; fst.cooldownReason = 'bite';
      return { bitten: true, cooldown: faucetCooldown(), stats: faucetStats(), daily_pool: faucetPool(), odds: F_TIERS.map(({ mult, ...x }) => x) };
    },
    'faucet.attempt.claim': a => {
      faucetNeedConfigured();
      const rd = fst.rounds.get(a.round); if (!rd || !rd.egg) throw err('Pick up the egg from the nest first.');
      if (!rd.claimValidated) {
        const koActive = Boolean((rd.koAllowed || fst.koUntil > now()) && a.goose_ko);
        const nowMs = performance.now();
        const totalMs = Math.max(0, nowMs - rd.startedAtMs);
        const retMs = rd.pickedUpAtMs ? Math.max(0, nowMs - rd.pickedUpAtMs) : totalMs;
        const minTotal = koActive ? 800 : 2000;
        const minRet = koActive ? 160 : 560;
        const basePeak = koActive ? 18.0 : Math.max(0.65, (387 / 540) * 1.75);
        const maxStep = koActive ? 1.5 : Math.max(0.18, (117 / 540) * 1.55);
        const escMult = koActive ? 1.0 : (rd.egg.mult || 1.0);
        const pts = Array.isArray(a.trajectory) ? a.trajectory : [];
        const scanErr = (() => {
          if (totalMs < minTotal || pts.length < 10) return 'Too fast! The goose caught your hand escaping the nest.';
          for (const p of pts) {
            if (!Number.isFinite(p.x) || !Number.isFinite(p.y) || !Number.isFinite(p.t) || p.x < -0.05 || p.x > 1.05 || p.y < -0.05 || p.y > 1.05) {
              return 'Invalid trajectory.';
            }
          }
          const first = pts[0], last = pts[pts.length - 1];
          if (first.y < 0.56) return 'You tried to reach in without creeping from the bottom pad!';
          if (last.y < 0.56) return 'Bring the egg slowly back into the Start Here box to claim it!';
          let apexIdx = 0, bestD = Infinity;
          for (let i = 0; i < pts.length; i++) {
            const d = Math.hypot(pts[i].x - 0.5, pts[i].y - 0.242);
            if (d < bestD) { bestD = d; apexIdx = i; }
          }
          const apex = pts[apexIdx];
          if (apex.y > 0.38 || apex.x < 0.28 || apex.x > 0.72) return 'Your hand did not reach the egg before pulling back.';
          if (apexIdx < 3 || (pts.length - 1 - apexIdx) < 3) return 'Too fast! The goose caught you snatching the egg.';
          const clientSpan = last.t - first.t;
          if (clientSpan < minTotal * 0.75 || clientSpan > totalMs + 3000) return 'Way too fast! The goose bit your hand.';
          const clientRetMs = last.t - apex.t;
          if (clientRetMs < minRet * 0.85 || (retMs < minRet && clientRetMs < minRet)) return 'Too fast on the way back! The goose caught you escaping.';
          if (escMult > 1.01 && clientRetMs < Math.max(minRet, 950 * Math.sqrt(escMult))) return 'Too fast escaping with a rare egg! The goose caught your hand.';
          let watchedEnd = pts.length - 1;
          while (watchedEnd > apexIdx + 1 && pts[watchedEnd].y >= 0.78 && pts[watchedEnd - 1].y >= 0.78) watchedEnd--;
          const wpts = pts.slice(0, watchedEnd + 1);
          const cum = [0]; let tot = 0, ws = 0;
          for (let i = 1; i < wpts.length; i++) {
            const p0 = wpts[i - 1], p1 = wpts[i];
            if (p1.t < p0.t) return 'Invalid trajectory.';
            const step = Math.hypot(p1.x - p0.x, p1.y - p0.y);
            if (p1.t === p0.t && step > 0.002) return 'Zero-time movement burst detected — the goose bit your hand!';
            tot += step; cum.push(tot);
            if (step > maxStep && !koActive) return 'Sudden jump detected! The goose lunged and bit your hand.';
            while (ws < i - 1 && (p1.t - wpts[ws].t) > 240) ws++;
            const dtSec = Math.max(120, p1.t - wpts[ws].t) / 1000;
            const disp = Math.hypot(p1.x - wpts[ws].x, p1.y - wpts[ws].y);
            const spd = Math.max(disp / dtSec, ((tot - cum[ws]) / dtSec) * 0.88);
            let cap = basePeak;
            if (i > apexIdx && escMult > 1.01) {
              const after = Math.max(0, p1.t - apex.t);
              const mult = after < 1050 ? 1.0 : 1 + (escMult - 1) * Math.min(1, (after - 1050) / 600);
              cap = basePeak / Math.sqrt(mult);
            }
            if (spd > cap && !koActive) return 'Too fast escaping with the egg! The goose caught your hand.';
          }
          if (tot < 0.44) return 'Roundtrip path was too short.';
          return null;
        })();
        if (scanErr) {
          fst.rounds.delete(a.round);
          fst.stats.total_bites++;
          fst.cooldownUntil = now() + 1200; fst.cooldownReason = 'bite';
          return { outcome: 'bite', bitten: true, reason: scanErr, cooldown: faucetCooldown(), stats: faucetStats(), daily_pool: faucetPool(), odds: F_TIERS.map(({ mult, ...x }) => x) };
        }
        rd.claimValidated = true;
      }
      if (O.faucet === 'uncertain' && fst.pendingClaims < 1) {
        fst.pendingClaims++; fst.pendingCheck = true;
        return { outcome: 'pending', pending_verification: true, txid: null, reason: 'The payout is still being checked. Check your wallet before trying again.', cooldown: faucetCooldown() };
      }
      fst.rounds.delete(a.round);
      const amtStr = (rd.amountCents / 100).toFixed(2);
      const txid = hexOf(st.height + 100 + fst.stats.total_claims);
      fst.usedCents = Math.min(fst.capCents, fst.usedCents + rd.amountCents);
      fst.stats.total_claims++; if (rd.egg.egg_type === 'golden') fst.stats.golden_claims++;
      fst.stats.total_cents += rd.amountCents;
      fst.recent.unshift({ address_masked: st.address || others[0], egg_type: rd.egg.egg_type, amount_goose: amtStr, txid, ts: now(), game: 'nest_sneak' });
      fst.recent = fst.recent.slice(0, 25);
      faucetResetArcade();
      fst.launchesUsed = 0; fst.koUntil = 0; fst.padBroken = false;
      fst.cooldownUntil = now() + 1200; fst.cooldownReason = 'claim';
      st.balance += toBase(amtStr);
      st.items.unshift({ kind: 'received', amount_goose: amtStr, other: FAUCET_A, id: txid, height: st.height, time: now(), status: 'in block ' + st.height });
      emit('balance', balance());
      return { outcome: 'claim', mode: 'live', confirmed: true, confirmation_status: 'confirmed', egg_type: rd.egg.egg_type, amount_goose: amtStr, txid, pending_verification: false, cooldown: faucetCooldown(), stats: faucetStats(), recent_claims: fst.recent, daily_pool: faucetPool(), odds: F_TIERS.map(({ mult, ...x }) => x) };
    },
    'faucet.attempt.check': a => {
      faucetNeedConfigured();
      const rd = fst.rounds.get(a.round);
      if (rd && rd.egg && fst.pendingCheck) {
        fst.pendingCheck = false;
        const cl = API['faucet.attempt.claim']({ round: a.round });
        return { outcome: 'claim', confirmed: true, confirmation_status: 'confirmed', claim: { egg_type: cl.egg_type, amount_goose: cl.amount_goose, txid: cl.txid, mode: 'live', confirmed: true, confirmation_status: 'confirmed' }, pending_verification: false, cooldown: cl.cooldown, stats: cl.stats, recent_claims: cl.recent_claims, daily_pool: cl.daily_pool, odds: cl.odds };
      }
      return { outcome: 'claiming', claim: null, pending_verification: fst.pendingCheck, cooldown: faucetCooldown() };
    },
    'faucet.arcade.start': a => {
      faucetNeedConfigured();
      const game = a && (a.game === 'kessler' || a.game === 'scramble') ? a.game : '';
      if (!game) throw err('choose Kessler Goose or Campus Dash');
      const cd = faucetCooldown();
      if (cd.active || fst.pendingCheck) {
        return { started: false, reason: 'Cooldown is active. Wait before trying again.', cooldown: cd, pending_verification: fst.pendingCheck, arcade: faucetArcadeStatus(), daily_pool: faucetPool(), odds: F_TIERS.map(({ mult, ...x }) => x) };
      }
      const remCents = Math.max(0, fst.capCents - fst.usedCents);
      if (remCents < 1) {
        return { started: false, reason: "Today's faucet pool is empty. Try again after reset.", cooldown: cd, arcade: faucetArcadeStatus(), daily_pool: faucetPool(), odds: F_TIERS.map(({ mult, ...x }) => x) };
      }
      if (fst.arcade.freeTriesLeft < 1) {
        return { started: false, reason: 'No free flights remaining in this session.', cooldown: cd, arcade: faucetArcadeStatus(), daily_pool: faucetPool(), odds: F_TIERS.map(({ mult, ...x }) => x) };
      }
      const maxGoal = Math.min(100000000, Math.max(1000000, remCents * 1000000));
      const allowExtra = fst.arcade.freeTriesLeft < 3 && !fst.arcade.extraFlightUsed;
      fst.arcade.active = true;
      fst.arcade.game = game;
      fst.arcade.freeTriesLeft--;
      const runCap = Math.max(1, Math.min(100000000, maxGoal - fst.arcade.basketUnits));
      const startBasket = Math.max(0, Math.min(99999999, fst.arcade.basketUnits));
      const maxTicks = game === 'kessler' ? (window.GOOSE_FLAPPY_ENGINE ? window.GOOSE_FLAPPY_ENGINE.MAX_TICKS : 10800) : (window.GOOSE_SCRAMBLE_ENGINE ? window.GOOSE_SCRAMBLE_ENGINE.MAX_TICKS : 10800);
      const cfg = game === 'kessler'
        ? { runCapUnits: runCap, startBasketUnits: startBasket, canSpawnExtraFlight: allowExtra, maxTicks }
        : { runCapUnits: runCap, startBasketUnits: startBasket, canSpawnExtraFlight: allowExtra, escapeBonusMult: 5, maxTicks };
      const seed = ((Date.now() ^ Math.floor(Math.random() * 0xffffffff)) >>> 0);
      const handle = 'a_mock_' + (++fst.arcadeRunSeq);
      fst.arcadeRuns.clear();
      fst.arcadeRuns.set(handle, { game, seed, cfg, allowExtra });
      return { started: true, run: handle, mode: 'demo', game, seed, config: cfg, arcade: faucetArcadeStatus(), cooldown: cd, daily_pool: faucetPool(), odds: F_TIERS.map(({ mult, ...x }) => x) };
    },
    'faucet.arcade.finish': a => {
      faucetNeedConfigured();
      const rec = fst.arcadeRuns.get(a && a.run);
      if (!rec) throw err('unknown or expired arcade run; start a fresh flight');
      fst.arcadeRuns.delete(a.run);
      const rep = rec.game === 'kessler'
        ? window.GOOSE_FLAPPY_ENGINE.replayFlappyTape(rec.seed, rec.cfg, a.end_tick, a.flap_deltas || [])
        : window.GOOSE_SCRAMBLE_ENGINE.replayScrambleTape(rec.seed, rec.cfg, a.end_tick, a.tape || []);
      if (!rep || !rep.valid || !rep.dead) {
        fst.arcade.freeTriesLeft = Math.min(3, fst.arcade.freeTriesLeft + 1);
        return { outcome: 'rejected', valid: false, game: rec.game, reason: 'Run could not be verified.', arcade: faucetArcadeStatus() };
      }
      const earned = Math.max(0, Math.min(rec.cfg.runCapUnits, rep.earnedUnits || 0));
      const extraF = rep.extraFlights || 0;
      if (rec.game === 'kessler') fst.arcade.loot.coin += (rep.coins || 0);
      if (rep.eggsByKind) {
        for (const k of ['white', 'brown', 'speckled', 'bronze', 'silver', 'golden']) {
          fst.arcade.loot[k] = (fst.arcade.loot[k] || 0) + (rep.eggsByKind[k] || 0);
        }
      }
      if (extraF > 0 && rec.allowExtra && !fst.arcade.extraFlightUsed && fst.arcade.freeTriesLeft < 3) {
        fst.arcade.extraFlightUsed = true;
        fst.arcade.freeTriesLeft = Math.min(3, fst.arcade.freeTriesLeft + 1);
      }
      const remCents = Math.max(0, fst.capCents - fst.usedCents);
      const maxGoal = Math.min(100000000, Math.max(1000000, remCents * 1000000));
      fst.arcade.basketUnits = Math.min(maxGoal, fst.arcade.basketUnits + earned);
      const autoGoal = fst.arcade.basketUnits >= maxGoal;
      const verified = { valid: true, dead: true, earnedUnits: earned, extraFlights: extraF, checksum: (rep.checksum >>> 0), deathReason: rep.deathReason || '', endTick: rep.endTick || a.end_tick, score: rec.game === 'kessler' ? (rep.score || 0) : (rep.eggsCaught || 0) };

      if (!autoGoal && fst.arcade.freeTriesLeft > 0) {
        return { outcome: 'continue', game: rec.game, verified, arcade: faucetArcadeStatus(), cooldown: faucetCooldown(), daily_pool: faucetPool(), odds: F_TIERS.map(({ mult, ...x }) => x) };
      }
      const payCents = Math.min(remCents, Math.floor(fst.arcade.basketUnits / 1000000));
      if (payCents < 1) {
        faucetResetArcade();
        fst.creditsReady = 0; fst.launchesUsed = 0; fst.koUntil = 0; fst.padBroken = false;
        fst.cooldownUntil = now() + 1200; fst.cooldownReason = 'bust';
        return { outcome: 'bust', game: rec.game, verified, arcade: faucetArcadeStatus(), cooldown: faucetCooldown(), stats: faucetStats(), daily_pool: faucetPool(), odds: F_TIERS.map(({ mult, ...x }) => x) };
      }
      const amtStr = (payCents / 100).toFixed(2);
      const eggType = faucetTierForUnits(payCents * 1000000);
      const txid = hexOf(st.height + 300 + fst.stats.total_claims);
      fst.usedCents = Math.min(fst.capCents, fst.usedCents + payCents);
      fst.stats.total_claims++;
      if (eggType === 'golden') fst.stats.golden_claims++;
      fst.stats.total_cents += payCents;
      fst.recent.unshift({ address_masked: st.address || others[0], egg_type: eggType, amount_goose: amtStr, txid, ts: now(), game: rec.game });
      fst.recent = fst.recent.slice(0, 25);
      faucetResetArcade();
      fst.creditsReady = 0; fst.launchesUsed = 0; fst.koUntil = 0; fst.padBroken = false;
      fst.cooldownUntil = now() + 1200; fst.cooldownReason = 'claim';
      st.balance += toBase(amtStr);
      st.items.unshift({ kind: 'received', amount_goose: amtStr, other: FAUCET_A, id: txid, height: st.height, time: now(), status: 'in block ' + st.height });
      emit('balance', balance());
      return { outcome: 'claim', auto_goal: autoGoal, game: rec.game, mode: 'demo', confirmed: true, confirmation_status: 'confirmed', egg_type: eggType, amount_goose: amtStr, txid, verified, arcade: faucetArcadeStatus(), cooldown: faucetCooldown(), stats: faucetStats(), recent_claims: fst.recent, daily_pool: faucetPool(), odds: F_TIERS.map(({ mult, ...x }) => x) };
    },
    'faucet.arcade.cashout': () => {
      faucetNeedConfigured();
      const cd = faucetCooldown();
      if (cd.active || fst.pendingCheck) {
        return { outcome: 'retry', game: fst.arcade.game || 'kessler', reason: 'Cooldown active — your Nest was preserved.', cooldown: cd, daily_pool: faucetPool() };
      }
      const remCents = Math.max(0, fst.capCents - fst.usedCents);
      if (remCents < 1) {
        return { outcome: 'retry', game: fst.arcade.game || 'kessler', reason: "Today's daily faucet pool is empty — your Nest was preserved.", daily_pool: faucetPool() };
      }
      if (fst.arcade.freeTriesLeft > 0 || fst.arcade.basketUnits < 1000000) {
        return { outcome: 'error', retryable: false, game: fst.arcade.game || 'kessler', reason: 'No banked Nest is ready to cash out right now.', arcade: faucetArcadeStatus() };
      }
      const payCents = Math.min(remCents, Math.floor(fst.arcade.basketUnits / 1000000));
      const amtStr = (payCents / 100).toFixed(2);
      const eggType = faucetTierForUnits(payCents * 1000000);
      const g = fst.arcade.game || 'kessler';
      const txid = hexOf(st.height + 300 + fst.stats.total_claims);
      fst.usedCents = Math.min(fst.capCents, fst.usedCents + payCents);
      fst.stats.total_claims++;
      if (eggType === 'golden') fst.stats.golden_claims++;
      fst.stats.total_cents += payCents;
      fst.recent.unshift({ address_masked: st.address || others[0], egg_type: eggType, amount_goose: amtStr, txid, ts: now(), game: g });
      fst.recent = fst.recent.slice(0, 25);
      faucetResetArcade();
      fst.creditsReady = 0; fst.launchesUsed = 0; fst.koUntil = 0; fst.padBroken = false;
      fst.cooldownUntil = now() + 1200; fst.cooldownReason = 'claim';
      st.balance += toBase(amtStr);
      st.items.unshift({ kind: 'received', amount_goose: amtStr, other: FAUCET_A, id: txid, height: st.height, time: now(), status: 'in block ' + st.height });
      emit('balance', balance());
      return { outcome: 'claim', auto_goal: payCents >= 100, game: g, mode: 'demo', confirmed: true, confirmation_status: 'confirmed', egg_type: eggType, amount_goose: amtStr, txid, arcade: faucetArcadeStatus(), cooldown: faucetCooldown(), stats: faucetStats(), recent_claims: fst.recent, daily_pool: faucetPool(), odds: F_TIERS.map(({ mult, ...x }) => x) };
    },
    'faucet.rocket.invoice': a => {
      faucetNeedConfigured();
      if (O.faucet === 'mismatch') throw err("The faucet address does not match this wallet's trusted address.");
      const cd = faucetCooldown();
      if (cd.active || fst.pendingCheck) throw err('Cooldown is active. Wait before buying rockets.');
      if (fst.usedCents >= fst.capCents) throw err("Today's faucet pool is empty. Try again after reset.");
      if (fst.padBroken) throw err('The launchpad is broken until the next round.');
      if (a.quantity !== 1 && a.quantity !== 2) throw err('choose 1 or 2 rockets');
      const qty = a.quantity;
      const buyRem = Math.max(0, 2 - fst.launchesUsed - fst.creditsReady);
      if (qty > buyRem) throw err('You have reached the rocket limit for this round.');
      const tag = BigInt((100 + Math.floor(Math.random() * 800)) * 10);
      const amountBase = BigInt(qty) * 1000000n + tag;
      const handle = 'i_mock_' + (++fst.invSeq);
      const inv = { handle, quantity: qty, amountBase, amountGoose: goose(amountBase), expiresAt: now() + 600, inGrace: false, paidTx: null, settled: false };
      fst.invoices.set(handle, inv);
      return { invoice: handle, quantity: qty, amount_base: amountBase.toString(), amount_goose: inv.amountGoose, expires_in_secs: 600, in_grace: false, min_confs: 1, paid_txid: null };
    },
    'faucet.rocket.check': a => {
      faucetNeedConfigured();
      const inv = fst.invoices.get(a.invoice);
      if (!inv) return { paid: false, expired: true, in_grace: false, node_busy: false, txid: null, credits_granted: 0, credits_ready: fst.creditsReady, credits_next_round: 0, expires_in_secs: 0, min_confs: 1 };
      const txItem = inv.paidTx ? st.items.find(x => x.id === inv.paidTx) : null;
      if (inv.settled || (txItem && /^in block/.test(txItem.status))) {
        if (!inv.settled) { inv.settled = true; fst.creditsReady += inv.quantity; }
        return { paid: true, expired: false, in_grace: false, node_busy: false, txid: inv.paidTx || hexOf(st.height), credits_granted: inv.quantity, credits_ready: fst.creditsReady, credits_next_round: 0, launches_used: fst.launchesUsed, launches_remaining: Math.max(0, 2 - fst.launchesUsed), expires_in_secs: 0, min_confs: 1 };
      }
      return { paid: false, expired: false, in_grace: inv.inGrace, node_busy: false, txid: null, credits_granted: 0, credits_ready: fst.creditsReady, credits_next_round: 0, expires_in_secs: Math.max(0, inv.expiresAt - now()), min_confs: 1 };
    },
    'faucet.rocket.cancel': a => {
      faucetNeedConfigured();
      const inv = fst.invoices.get(a.invoice);
      if (inv && inv.paidTx) throw err('this invoice already has a sent payment; wait for it to confirm');
      fst.invoices.delete(a.invoice);
      return { cancelled: true };
    },
    'faucet.rocket.fire': () => {
      faucetNeedConfigured();
      if (fst.padBroken) throw err('The launchpad is broken until the next round.');
      if (fst.creditsReady <= 0 || fst.launchesUsed >= 2) throw err('No fueled rockets are ready. Buy a rocket first.');
      fst.creditsReady--; fst.launchesUsed++;
      const roll = Math.random();
      const koHit = O.rocket === 'ko' ? true : (O.rocket === 'miss' || O.rocket === 'pad') ? false : roll < 0.03;
      const padHit = O.rocket === 'pad' ? true : (O.rocket === 'ko' || O.rocket === 'miss') ? false : (!koHit && roll < 0.08);
      if (koHit) fst.koUntil = now() + 14;
      if (padHit) {
        fst.padBroken = true;
        fst.creditsReady = 0;
        fst.launchesUsed = 2;
      }
      const targets = ['building', 'scientist', 'sun', 'meadow'];
      const blds = ['dish', 'obs', 'lab', 'mast'];
      const tk = koHit ? 'goose' : padHit ? 'launchpad' : targets[Math.floor(Math.random() * targets.length)];
      const tb = tk === 'building' ? blds[Math.floor(Math.random() * blds.length)] : null;
      const rem = fst.padBroken ? 0 : Math.max(0, 2 - fst.launchesUsed);
      return { fired: true, ko_hit: koHit, ko_still_active: koHit, ko_expires_at: koHit ? fst.koUntil : 0, ko_remaining_secs: koHit ? 10 : 0, target_kind: tk, target_building: tb, target_sci_idx: tk === 'scientist' ? Math.floor(Math.random() * 5) : null, pad_broken: Boolean(fst.padBroken), credits_ready: fst.creditsReady, credits_usable: Math.min(fst.creditsReady, rem), credits_banked: Math.max(0, fst.creditsReady - rem), launches_used: fst.launchesUsed, launches_remaining: rem, buyable_remaining: fst.padBroken ? 0 : Math.max(0, 2 - fst.launchesUsed - fst.creditsReady) };
    },
    'faucet.prepare': a => {
      faucetNeedConfigured();
      if (O.faucet === 'mismatch') throw err("The faucet address does not match this wallet's trusted address.");
      const rid = 'rev_mock_' + (++fst.revSeq);
      if (a.kind === 'donation') {
        const exp = now() + 180;
        fst.drafts.set(rid, { to: FAUCET_A, amountBase: null, invHandle: null, expiresAt: exp });
        return { kind: 'donation', to: FAUCET_A, amount_goose: null, review_id: rid, expires_at: exp };
      }
      const inv = fst.invoices.get(a.invoice);
      if (!inv || inv.inGrace || inv.expiresAt <= now()) throw err('This invoice has expired. Do not pay it.');
      if (inv.paidTx) throw err('This invoice already has a payment on its way.');
      const exp = Math.min(inv.expiresAt, now() + 180);
      fst.drafts.set(rid, { to: FAUCET_A, amountBase: inv.amountBase, invHandle: inv.handle, expiresAt: exp });
      return { kind: 'rocket', to: FAUCET_A, amount_goose: inv.amountGoose, amount_base: inv.amountBase.toString(), review_id: rid, expires_at: exp };
    },
    'mining.set': a => { if (a.on && st.unread) throw err('your settings could not be read, so the wallet is offline: look at Settings first'); if (typeof a.on !== 'boolean') throw err('mining.set needs on: true or false.'); if (!a.on && st.mining.on && st.sci && st.sci.gpu === 'on') throw err('Mining stays on while GPU science is on: your science is paid only in blocks this wallet helps mine. Switch science off or pause it first.'); st.mining.on = a.on; if (a.threads != null) st.mining.threads = Math.max(1, Math.min(st.mining.max_threads, a.threads | 0)); return mining(); },
    'pool.health': () => ({ warning: st.wallet === 'open' && !st.unread && st.mining.mode === 'pool' && (mini() || st.mining.on) &&
      poolDownAt !== null && performance.now() - poolDownAt >= 60000 ? (mini() ? 'light' : 'node') : null }),
    'chain.status': () => { if (mini()) { offline(); if (poolDownAt !== null) throw err('the goose pool did not answer'); }
      return nodeOff() ? { height: null, synced: false, peers: 0, source: 'your node', block_seconds: 30, tip_time: null, trouble: trouble() } : ({ trouble: mini() ? null : trouble(), height: st.height, synced: !syncing(), peers: mini() ? null : syncing() ? 3 : 8, source: mini() ? POOL_URL : 'your node', block_seconds: 30, tip_time: st.tip }); },
    // the Explorer's reads: made-up blocks, the same shapes as the real wallet (UI-CONTRACT.md "The chain")
    'chain.blocks': a => { const n = a.count == null ? 10 : a.count; if (a.before != null && !(Number.isInteger(a.before) && a.before >= 1)) throw err('before is a height above 0: the blocks under it are listed.'); const top = a.before != null ? a.before - 1 : st.height;
      if (!Number.isInteger(n) || n < 1 || n > 20) throw err('count is a whole number from 1 to 20.');
      const blocks = []; for (let h = top; h >= 0 && h > top - n && h <= st.height; h--) blocks.push(mockBlock(h));   // above the tip there is nothing, as in the wallet
      return { blocks, next_before: blocks.length && blocks[blocks.length - 1].height > 0 ? blocks[blocks.length - 1].height : null }; },
    'chain.block': a => { const h = a.height != null ? a.height : parseInt(String(a.id || '').toLowerCase().slice(0, 8), 16);
      if (!Number.isInteger(h) || h < 0 || h > st.height) throw err('No such block on the chain.');
      const b = mockBlock(h); return Object.assign(b, { prev: hexOf(h - 1), confirmations: st.height - h + 1, size_bytes: 600 + 330 * b.tx_count,
        split: h % 5 ? [] : [b.miner, ...others, fakeAddr(61)].filter((x, i, l) => x && l.indexOf(x) === i).map((address, i) => ({ address, weight: [700000, 90000, 4300, 21, 1][i] })),
        txs: Array.from({ length: b.tx_count }, (_, i) => mockTx(h, i)) }); },
    // a send is "mined" when its id is one of a made-up block's sends, "waiting" when the id ends in ee, else "unknown"
    'chain.tx': a => { if (!/^[0-9a-f]{64}$/i.test(String(a.id || ''))) throw err('An id is 64 letters and digits (0 to 9, a to f).');
      const id = a.id.toLowerCase(), h = parseInt(id.slice(0, 8), 16), i = parseInt(id.slice(63), 16), b = Number.isInteger(h) && h >= 1 && h <= st.height ? mockBlock(h) : null;
      const got = st.items.find(x => x.id === id && x.other === FAUCET_A && x.kind === 'received');   // a payout of the made-up faucet
      if (got) return { id, kind: 'send', from: got.other, to: st.address, amount_goose: got.amount_goose, fee_goose: '0.01', height: got.height, block: hexOf(got.height), status: 'mined', time: got.time, confirmations: st.height - got.height + 1, place: 1, tx_count: 1 };
      const recent = fst.recent.find(x => x.txid === id);
      if (recent && b) return { id, kind: 'send', from: FAUCET_A, to: recent.address_masked, amount_goose: recent.amount_goose, fee_goose: '0.01', height: h, block: hexOf(h), status: 'mined', time: recent.ts, confirmations: st.height - h + 1, place: 1, tx_count: 1 };
      if (!b || i >= b.tx_count || mockTx(h, i).id !== id) return { id, status: id.endsWith('ee') ? 'waiting' : 'unknown' };
      return Object.assign(mockTx(h, i), { status: 'mined', time: b.time, confirmations: st.height - h + 1, place: i + 1, tx_count: b.tx_count }); },
    // an address: the made-up people and this wallet have sends (those of the made-up blocks), any other was never used
    'chain.address': a => { const at = check(a.addr), me = at === st.address, name = at === BURN_A ? 'burn' : at === POOL_A ? 'pool' : null, used = me || others.includes(at), sends = [];
      if (a.before != null && !(Number.isInteger(a.before) && a.before >= 1)) throw err('before is a height above 0: the blocks under it are listed.');
      let h = a.before != null ? a.before - 1 : st.height;
      for (; used && !O.nohistory && h > 0 && sends.length < 25; h--) { const b = mockBlock(h);
        for (let i = b.tx_count - 1; i >= 0; i--) { const t = mockTx(h, i); if (t.from === at || t.to === at) sends.push(Object.assign(t, { time: b.time, confirmations: st.height - h + 1 })); } }
      return { address: at, name, balance_goose: me ? goose(st.balance) : name || used ? '1204.75' : '0', locked_goose: me ? goose(st.held + st.drip) : used ? '88.5' : '0', sends_made: me ? st.nonce : used ? 41 : 0,
        height: st.height, history: !O.nohistory, sends, next_before: sends.length && h > 0 ? h + 1 : null }; },
    // what the node itself counts: the overview shows it where there is no explorer server
    'chain.stats': () => ({ height: st.height, hashrate: 61200, mined_goose: '105121.72', max_goose: '10000000', next_reward_goose: '2.1748', burned_goose: '312.0855', today: { complete: true, sends: 86, sent_goose: '5230.5', fees_goose: '0.86', burned_goose: '0.258' } }),
    'explorer.read': a => { if (!O.server) return { off: true }; if (O.server === 'down') throw err('the explorer server did not answer'); return served(a, st.height - (O.server === 'behind' ? 500 : 0)); },
    'settings.get': () => settings(),
    'node.renew': () => { if (O.node !== 'damaged') throw err('a new folder would not help your own node: its folder stays as it is'); nodeUp(); return { kept: 'C:/Users/you/AppData/Roaming/GOOSECOIN/node-old' }; },
    'settings.set': a => { if (a.threads != null) st.mining.threads = Math.max(1, Math.min(st.mining.max_threads, a.threads | 0));
      if (a.proxy != null) { const p = String(a.proxy).trim(); if (p && !/^(socks5|http):\/\/[^\s:/]+:\d{1,5}$/.test(p)) throw err('A proxy looks like socks5://host:port or http://host:port.'); st.settings.proxy = p; }
      if (a.checked === true) st.unread = null;
      if (a.open_alone && st.protected) throw err('a wallet with a password never opens by itself');
      if (a.start_mining != null) { st.settings.start_mining = !!a.start_mining; if (!a.start_mining) st.settings.open_alone = false; }
      if (a.open_alone != null) { st.settings.open_alone = !!a.open_alone; if (a.open_alone) st.settings.start_mining = true; }
      if (a.mining_toasts != null) { if (typeof a.mining_toasts !== 'boolean') throw err('mining_toasts is true or false.'); st.settings.mining_toasts = a.mining_toasts; }
      if (a.faucet_seen != null) { if (typeof a.faucet_seen !== 'boolean') throw err('faucet_seen is true or false.'); st.settings.faucet_seen = a.faucet_seen; }
      if (a.idle_lock != null) { if (typeof a.idle_lock !== 'boolean') throw err('idle_lock is true or false.'); st.settings.idle_lock = a.idle_lock; }
      if (a.language != null) { if (!/^[a-z]{2,3}(-[A-Za-z]{2,4})?$/.test(String(a.language))) throw err('language is a code like en or zh-CN.'); st.settings.language = a.language; sessionStorage.setItem('mock-lang', a.language); }
      if (a.classic_mining != null) { if (typeof a.classic_mining !== 'boolean') throw err('classic_mining is true or false.'); st.settings.classic_mining = a.classic_mining; }
      if (a.keep_in_tray != null) { if (typeof a.keep_in_tray !== 'boolean') throw err('keep_in_tray is true or false.'); st.settings.keep_in_tray = a.keep_in_tray; }
      if (a.own_node != null) { if (typeof a.own_node !== 'boolean') throw err('own_node is true or false.');
        if (a.own_node && O.node === 'damaged') throw err(trouble().text);
        if (a.own_node && O.node) nodeUp(); else if (!a.own_node) O.node = '';
        if (O.nodefail && a.own_node) throw err('Your own node could not start: its port is already in use on this PC. The wallet stays in light mode.');
        if (a.own_node === mini()) { if (!a.own_node && !st.settings.pool_url) throw err('light mode needs a goose pool: type its address in the Mine tab first'); O.edition = a.own_node ? 'full' : 'mini'; O.mode = st.mining.mode = a.own_node ? fullMode : 'pool'; st.syncUntil = a.own_node ? Date.now() + 9000 : 0; if (st.wallet === 'open') setTimeout(() => emit('balance', balance()), 0); } }
      if (a.pool_url != null) { const u = String(a.pool_url).trim().replace(/\/+$/, ''); if (mini()) throw err('light mode always uses a goose pool. Turn on Run my own node in Settings to change it.');
        if (u && !/^(https:\/\/[a-z0-9.-]+|http:\/\/(localhost|127(\.\d+){3}|\[::1\]))(:\d{1,5})?$/.test(u)) throw err("a goose pool's address looks like https://pool.example.org (no path, no user name, lowercase)");
        st.settings.pool_url = u; st.mining.mode = O.mode = u ? 'pool' : 'alone'; }
      if (a.schedule_on != null) st.settings.schedule_on = !!a.schedule_on;
      if (a.schedule != null) { if (!Array.isArray(a.schedule) || a.schedule.length > 8) throw err('the schedule holds at most 8 changes'); st.settings.schedule = a.schedule; }
      return settings(); },
    'science.status': () => science(),
    'science.link': a => { need('open'); const s = st.sci, v = a.user_id; let u = 0;
      if (v != null) { u = typeof v === 'number' ? v : typeof v === 'string' && /^\d+$/.test(v.trim()) ? Number(v.trim()) : NaN;
        if (!(Number.isInteger(u) && u >= 1 && u <= 4294967295)) throw err('a Kessler user ID is a whole number, 1 or more (it is on your Kessler account page)'); }
      if (u && s.seen != null && u !== s.seen && !(s.moveTo && s.moveTo === s.allow)) throw err(`Kessler@Home user ${s.seen} pays this wallet, and a wallet is paid by one Kessler user at most: link user ${u} to another wallet`);
      s.timers.forEach(clearTimeout); s.timers = []; s.want = u; s.heard = '';
      if (u && u !== s.seen && O.fetchers) s.timers = [setTimeout(() => { s.heard = 'code not seen yet'; }, 5000), setTimeout(linkShows, 20000)];
      return science(); },
    'science.sign_in': a => { const s = st.sci;
      if (O.client !== 'bundled') throw err('This wallet has no BOINC of its own on this PC, so it cannot sign you in. Use the BOINC you have.');
      const email = String(a.email || '').trim(), pw = String(a.password || '');
      if (!email || !pw) throw err('Type the email and the password of your Kessler@Home account.');
      if (s.acct === 'working') throw err('A sign-in is running. Wait for it to end.');
      s.acct = 'working'; s.setup = 'Signing in to Kessler@Home...';
      setTimeout(() => { if (pw === 'wrong') { s.acct = 'failed'; s.setup = 'Kessler@Home says the email or the password is wrong.'; return; }
        s.acct = 'signed in'; s.acctName = email.split('@')[0].slice(0, 20) || 'goose-fan'; s.team = 'joined'; s.setup = ''; }, 2500);
      return science(); },
    'science.create_account': a => { const s = st.sci;
      if (O.client !== 'bundled') throw err('This wallet has no BOINC of its own on this PC, so it cannot sign you in. Use the BOINC you have.');
      const f = k => String(a[k] || '').trim(), name = f('name');
      if (!name || !f('email') || !a.password || !f('invite')) throw err('a user name, an email, a password and the invite code are all needed');
      if (String(a.password).length < 6) throw err('Kessler@Home wants a password of 6 characters or more, with no accents or other special letters.');
      if (s.acct === 'working') throw err('A sign-in is running. Wait for it to end.');
      s.acct = 'working'; s.setup = 'Making your Kessler@Home account...';
      setTimeout(() => { const no = { taken: 'Kessler@Home knows that email already: sign in instead, or use another email.', refused: 'Kessler@Home did not make the account: sign up on its web site, then sign in here.' }[name];
        if (no) { s.acct = 'failed'; s.setup = no; return; }
        s.acct = 'signed in'; s.acctName = name; s.team = 'joined'; s.setup = ''; }, 2500);
      return science(); },
    'science.sign_in_key': a => { const s = st.sci;
      if (O.client !== 'bundled') throw err('This wallet has no BOINC of its own on this PC.');
      const k = String(a.key || '').trim();
      if (!/^(\d{1,12}_)?[0-9a-f]{32}$/.test(k)) throw err('That does not look like a Kessler@Home account key.');
      if (s.acct === 'working') throw err('A sign-in is running. Wait for it to end.');
      s.acct = 'working'; s.setup = 'Asking Kessler@Home...';
      setTimeout(() => { s.acct = 'signed in'; s.acctName = 'goose-fan'; s.team = 'joined'; s.setup = ''; }, 2500);
      return science(); },
    'science.use_installed_account': () => { const s = st.sci;
      if (O.client !== 'bundled') throw err('This wallet has no BOINC of its own on this PC.');
      if (!O.installed) throw err('no Kessler@Home account in the BOINC on this PC could be read: sign in here instead');
      if (s.acct === 'working') throw err('A sign-in is running. Wait for it to end.');
      s.acct = 'working'; s.setup = 'Reading the account from your BOINC...';
      setTimeout(() => { s.acct = 'signed in'; s.acctName = 'goose-fan'; s.team = 'joined'; s.setup = ''; }, 2500);
      return science(); },
    'science.join_team': () => { const s = st.sci; if (O.client !== 'bundled' || s.acct !== 'signed in') throw err('Sign in to Kessler@Home first.'); s.team = 'joined'; return science(); },
    'science.sign_out': () => { const s = st.sci; if (O.client !== 'bundled') throw err('This wallet has no BOINC of its own on this PC.'); s.acct = 'none'; s.acctName = null; s.team = 'not joined'; s.setup = ''; s.gpu = 'off'; s.paused_until = null;
      if (s.want && s.seen == null) { s.want = 0; s.timers.forEach(clearTimeout); s.timers = []; s.heard = ''; }   // #106: a link still waiting stops; a shown one stays
      return science(); },
    'science.allow_move': a => { st.sci.allow = a.to == null ? '' : check(a.to); return science(); },
    'science.set': a => { const s = st.sci;
      if (a.gpu != null) { if (a.gpu !== 'on' && a.gpu !== 'off') throw err('GPU science is either on or off.'); s.gpu = a.gpu; s.paused_until = null; }
      if (a.pause_hours != null) { const h = Number(a.pause_hours); if (!(h >= 0 && h <= 24)) throw err('A pause is 1 to 24 hours.'); if (h === 0) { if (s.gpu === 'paused') s.gpu = 'on'; s.paused_until = null; } else if (s.gpu !== 'off') { s.gpu = 'paused'; s.paused_until = now() + Math.round(h * 3600); } }
      if (a.pause_on_battery != null) s.pause_on_battery = !!a.pause_on_battery;
      if (a.temp_limit_c != null) { const t = Number(a.temp_limit_c); if (!(t >= 60 && t <= 95)) throw err('The heat limit is 60 to 95 degrees.'); s.temp_limit_c = Math.round(t); }
      if (a.gpu_pct != null) { const g = a.gpu_pct; if (!Number.isInteger(g) || g < 30 || g > 100) throw err('GPU work is 30 to 100 percent.'); s.gpu_pct = g; }
      return science(); },
    'update.check': () => { if (Date.now() - upd.last >= LOOK_GAP) upLook(); return upStatus(); },
    'update.now': () => { if (O.update === 'off') throw err(upd.note);
      if (upd.busy) throw err('the wallet is looking for updates right now: try again in a moment');
      if (upd.state === 'waiting' && !upd.hand_ok) throw err('the release key moved less than a week ago: this version installs by itself when the week is over');
      if (upd.done) throw err('that version is already installed: it starts the next time the wallet starts');
      if (!upd.latest) throw err('there is no newer version to install');
      upd.busy = true; upd.last = Date.now(); upSet({ state: 'installing' }); upd.timer = setTimeout(upInstalled, 4000); return upStatus(); },
  };

  window.goose = {
    call: (name, args = {}) => new Promise((ok, no) => setTimeout(() => { try { const fn = API[name]; if (!fn) throw err(`The wallet has no command called ${name}.`); ok(JSON.parse(JSON.stringify(Object.assign({ ok: true }, fn(args || {}))))); } catch (e) { no(e); } }, name === 'settings.set' && args && args.own_node != null ? 2500 : O.slow ? 900 : 60 + Math.random() * 90)),
    on: (ev, fn) => { (subs[ev] = subs[ev] || []).push(fn); },
  };

  /* ---- time passes: a block every 30 s (6 s with fast=1), mining news every 3 s ---- */
  setInterval(() => {
    st.height++; st.tip = now(); let changed = false;
    for (const it of st.items) if (it.status === 'on its way' && !it._stuck && Date.now() - it._at > 2500) {
      if (it._refuse) { refuse(it, 'BAD_NONCE'); continue; }
      it.status = 'in block ' + st.height; it.height = st.height; emit('landed', { id: it.id, height: st.height }); changed = true; }
    const m = st.mining, live = st.wallet !== 'none' && m.on && mstate() === 'mining';
    const add = (kind, amt) => { st.items.unshift({ kind, amount_goose: amt, other: null, id: null, height: st.height, time: now(), status: 'in block ' + st.height }); st.balance += toBase(amt); changed = true; };
    if (live && m.mode === 'alone' && st.height % 4 === 0) { m.blocks++; add('mined', '2.1748'); }
    if (live && m.mode === 'pool' && st.height % 5 === 0) { add('payout', '0.1748'); add('pool', (3 + Math.random() * .3).toFixed(4)); add('vault', (1.7 + Math.random() * .2).toFixed(4)); }
    if (!mini() || poolDownAt === null) emit('block', { height: st.height, time: st.tip });
    if (changed && st.wallet === 'open') emit('balance', balance());
  }, O.fast ? 6000 : 30000);
  setInterval(() => { const m = st.mining; if (!m.on) return; if (m.mode === 'pool' && mstate() === 'mining' && Math.random() < .45) m.shares++; emit('mining', mining()); }, 3000);

  /* ---- a small dev bar to flip the switches ---- */
  if (O.bar) addEventListener('DOMContentLoaded', () => {
    const bar = document.createElement('details'); bar.style.cssText = 'position:fixed;left:6px;bottom:6px;z-index:99;font:12px system-ui;background:#2B2A3A;color:#FFFDF7;border-radius:10px;padding:4px 9px;max-width:230px;opacity:.92';
    const sel = (k, list) => `<label style="display:flex;justify-content:space-between;gap:8px;margin:4px 0">${k}<select name="${k}">${list.map(v => `<option${String(O[k]) === v || (O[k] === true && (v === '1' || v === '16')) || (O[k] === false && v === '0') ? ' selected' : ''}>${v}</option>`).join('')}</select></label>`;
    bar.innerHTML = `<summary style="cursor:pointer">dev mock</summary><form>${sel('edition', ['full', 'mini'])}${sel('wallet', ['open', 'locked', 'none'])}${sel('protected', ['1', '0'])}${sel('mode', ['pool', 'alone'])}${sel('gpu', ['on', 'off', 'paused'])}${sel('battery', ['0', '1'])}${sel('link', ['none', 'waiting', 'linked', 'move', 'switch'])}${sel('faucet', ['ready', 'off', 'empty', 'cooldown', 'offline', 'mismatch', 'grace', 'uncertain'])}${sel('egg', ['random', 'white', 'brown', 'speckled', 'bronze', 'silver', 'golden'])}${sel('rocket', ['random', 'ko', 'miss', 'pad'])}${sel('fast', ['0', '1'])}${sel('fee', ['normal', 'high'])}${sel('refuse', ['0', '1'])}${sel('pending', ['0', '16'])}${sel('nodefail', ['0', '1'])}${sel('update', ['uptodate', 'off', 'waiting', 'keymove', 'installing', 'installed', 'offline', 'failed', 'refused', 'withdrawn'])}${sel('withdrawn', ['0', '1'])}<button style="margin:4px 0;width:100%">Reload with these</button></form><p style="margin:4px 0">Password: <b>goose</b>. An address to send to:</p><p style="margin:0 0 4px;word-break:break-all;user-select:all;font-family:monospace">${others[0]}</p>`;
    const b2 = (t, fn) => { const b = document.createElement('button'); b.type = 'button'; b.textContent = t; b.style.cssText = 'margin:0 4px 4px 0'; b.addEventListener('click', fn); bar.append(b); };
    b2('Lock from outside', () => window.gooseMock.lock());
    b2('Cut pool', () => window.gooseMock.poolDown(true)); b2('Restore pool', () => window.gooseMock.poolDown(false));
    const toRes = a => { document.querySelector('[data-act="send"]').click(); const f = document.getElementById('s-to'); f.value = a; f.dispatchEvent(new Event('input', { bubbles: true })); };
    b2('Send to burn', () => toRes(BURN_A)); b2('Send to pool', () => toRes(POOL_A)); b2('Refuse a send', () => window.gooseMock.refuse());
    b2('Kessler: link shows', () => window.gooseMock.linkShows()); b2('Kessler: move asked', () => window.gooseMock.move()); b2('Kessler: move gone', () => window.gooseMock.moveGone());
    b2('Reset faucet cooldown', () => { fst.cooldownUntil = 0; fst.cooldownReason = null; fst.pendingCheck = false; faucetResetArcade(); if (window.GOOSE_FAUCET && window.GOOSE_FAUCET.onBlock) window.GOOSE_FAUCET.onBlock(st.height); });
    bar.querySelector('form').addEventListener('submit', e => { e.preventDefault(); location.search = '?' + new URLSearchParams(new FormData(e.target)).toString(); });
    document.body.append(bar);
  });
  window.gooseMock = { addresses: others, burn: BURN_A, pool: POOL_A, state: st, opened, update: upSwitch, linkShows, proof: (text, address = others[0]) => armor(msgText(text), address), move: linkMove, moveGone: () => { st.sci.moveTo = null; },
    poolDown: down => { poolDownAt = down ? (poolDownAt ?? performance.now()) : null; },
    lock: () => { if (st.wallet === 'open') st.wallet = 'locked'; },
    forget: () => { st.wallet = 'none'; st.address = null; st.protected = false; st.passphrase = false; st.items = []; st.balance = st.held = st.drip = 0n; },
    refuse: (code = 'BAD_NONCE') => refuse(waiting().filter(x => !x._stuck).pop() || waiting().pop(), code) };
})();
