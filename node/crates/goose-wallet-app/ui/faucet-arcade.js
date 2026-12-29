/* faucet-arcade.js: native wallet controller for Kessler Goose & Egg Scramble inside the Faucet tab.
   Routes every start/finish call through window.goose.call('faucet.arcade.*'), shares the wallet's
   cooldown, daily pool, confirmation watch, and universal payouts feed, and leaves Nest Sneak untouched. */
(function (root) {
  'use strict';

  const C = root.GOOSE_ARCADE;
  const FE = root.GOOSE_FLAPPY_ENGINE;
  const FS = root.GOOSE_FLAPPY_SCENE;
  const SE = root.GOOSE_SCRAMBLE_ENGINE;
  const SS = root.GOOSE_SCRAMBLE_SCENE;

  const MAX_FREE_TRIES = 3;
  const MIN_CASHOUT = 1000000;
  const BASKET_CAP = 100000000;
  const CRASH_OVERLAY_DELAY_MS = 450;
  const ACTION_GUARD_MS = 2200;
  const WIN_CELEBRATION_MS = 3200;
  const SVG_NS = 'http://www.w3.org/2000/svg';

  function emptyLoot() {
    return { coin: 0, white: 0, brown: 0, speckled: 0, bronze: 0, silver: 0, golden: 0 };
  }

  function el(tag, cls, text) {
    const node = document.createElement(tag);
    if (cls) node.className = cls;
    if (text != null) node.textContent = String(text);
    return node;
  }

  function makeNestSvg() {
    const svg = document.createElementNS(SVG_NS, 'svg');
    svg.setAttribute('width', '18');
    svg.setAttribute('height', '18');
    svg.setAttribute('viewBox', '0 0 24 24');
    svg.setAttribute('aria-hidden', 'true');
    const p1 = document.createElementNS(SVG_NS, 'path');
    p1.setAttribute('d', 'M12 3.5C9.2 3.5 7.4 7.8 7.4 11.4C7.4 14.2 9.3 15.8 12 15.8C14.7 15.8 16.6 14.2 16.6 11.4C16.6 7.8 14.8 3.5 12 3.5Z');
    p1.setAttribute('fill', '#F4B728');
    p1.setAttribute('stroke', '#2B2A3A');
    p1.setAttribute('stroke-width', '2');
    const p2 = document.createElementNS(SVG_NS, 'path');
    p2.setAttribute('d', 'M4.2 14.5C5.2 18.2 8.1 20 12 20C15.9 20 18.8 18.2 19.8 14.5Z');
    p2.setAttribute('fill', '#E07A4F');
    p2.setAttribute('stroke', '#2B2A3A');
    p2.setAttribute('stroke-width', '2');
    p2.setAttribute('stroke-linejoin', 'round');
    svg.appendChild(p1);
    svg.appendChild(p2);
    return svg;
  }

  function deathCopy(game, reason) {
    if (game === 'flappy') {
      if (reason === 'golden_cap') return ['Golden Goose Egg!', 'You reached the full 1.00 GOOSE goal!'];
      if (reason === 'flying_scientist') return ['Mid-Air Scientist!', 'The rocket truck punted a road scientist right into your flight path!'];
      if (reason === 'scientist_net') return ['Caught in a Scientist Net!', 'A campus scientist scooped you out of mid-air.'];
      if (reason === 'falling_junk') return ['Bonked by Space Junk!', 'Kessler orbital debris dropped right onto your goggles.'];
      if (reason === 'space_junk_gate') return ['Clipped Orbital Debris!', 'You grazed floating Kessler space junk.'];
      if (reason === 'ground') return ['Crash Landing!', 'You dropped onto the campus track.'];
      return ['Flight Complete!', 'Reached the 3-minute flight cap!'];
    }
    if (reason === 'golden_cap') return ['Golden Goose Egg!', 'You reached the full 1.00 GOOSE goal!'];
    if (reason === 'stomped') return ['Flattened by Goose Stomp!', 'The giant Goose slammed right onto your lab coat.'];
    if (reason === 'eaten') return ['Gobbled by Enraged Goose!', 'Stealing a shiny egg made the Goose furious!'];
    if (reason === 'bitten') return ['Goose Bite!', 'You ran right into a snapping beak lunge.'];
    if (reason === 'falling_junk') return ['Bonked by Space Junk!', 'Bait the Goose under the radar ring to bonk it instead!'];
    return ['Run Complete!', 'Survived the full 3-minute track sprint!'];
  }

  let bestFlappy = 0;
  let bestScramble = 0;

  let active = null;

  function clearTimers(ctx) {
    if (!ctx) return;
    if (ctx.overlayDelayTimer) { clearTimeout(ctx.overlayDelayTimer); ctx.overlayDelayTimer = 0; }
    if (ctx.actionGuardTimer) { clearInterval(ctx.actionGuardTimer); ctx.actionGuardTimer = 0; }
    if (ctx.winCelebrateTimer) { clearTimeout(ctx.winCelebrateTimer); ctx.winCelebrateTimer = 0; }
  }

  function isActionGuarded(ctx) {
    return Boolean(ctx && Date.now() < ctx.actionUnlockAt);
  }

  function syncServerSession(ctx, arc) {
    if (!ctx || !arc || typeof arc !== 'object') return;
    ctx.serverEnabled = Boolean(arc.enabled);
    const s = arc.session;
    if (s && typeof s === 'object' && !ctx.inFlight && !ctx.finishing) {
      ctx.basketUnits = Math.max(0, Math.min(BASKET_CAP, Number(s.basket_units) || 0));
      ctx.freeTriesLeft = Math.max(0, Math.min(MAX_FREE_TRIES, s.free_tries_left == null ? MAX_FREE_TRIES : Number(s.free_tries_left)));
      ctx.extraFlightUsed = Boolean(s.extra_flight_used);
      ctx.cashoutReady = Boolean(s.cashout_ready);
      if (s.loot && typeof s.loot === 'object') {
        const l = emptyLoot();
        for (const k in l) l[k] = Math.max(0, Number(s.loot[k]) || 0);
        ctx.sessionLoot = l;
      } else {
        ctx.sessionLoot = emptyLoot();
      }
    }
  }

  function renderNestCard(ctx) {
    if (!ctx || !ctx.alive || !ctx.nestBox) return;
    const box = ctx.nestBox;
    box.replaceChildren();
    box.className = 'card gf-rocket-card gf-basket-compact';
    const inCd = ctx.host.inCooldown();
    const liveTotalUnits = inCd
      ? Math.min(BASKET_CAP, ctx.settledNestUnits)
      : Math.min(BASKET_CAP, ctx.basketUnits + (ctx.inFlight ? ctx.liveRunUnits : 0));
    const bPct = Math.max(0, Math.min(100, (liveTotalUnits / BASKET_CAP) * 100));

    const head = el('div', 'gf-rocket-head');
    const wrap = el('div', 'gf-rocket-title-wrap');
    const ico = el('span', 'gf-rocket-mini-ico');
    ico.appendChild(makeNestSvg());
    wrap.appendChild(ico);
    wrap.appendChild(el('h3', '', 'Nest'));
    head.appendChild(wrap);

    const right = el('div', 'basket-head-right');
    const freeDisp = inCd ? 0 : Math.min(MAX_FREE_TRIES, ctx.freeTriesLeft + ctx.liveExtraFlights);
    const pips = el('div', 'pips');
    pips.title = 'Free flights remaining (3 free per session)';
    for (let i = 0; i < MAX_FREE_TRIES; i++) {
      pips.appendChild(el('span', 'pip' + (i < freeDisp ? '' : ' used')));
    }
    right.appendChild(pips);
    right.appendChild(el('span', 'gf-chip ' + (liveTotalUnits >= MIN_CASHOUT ? 'm' : 'y'), C.fmtGooseFloor(liveTotalUnits, 3) + ' / 1.000'));
    head.appendChild(right);
    box.appendChild(head);

    const track = el('div', 'basket-track');
    const fill = el('div', 'basket-fill');
    fill.style.width = bPct.toFixed(1) + '%';
    track.appendChild(fill);
    const mark = el('div', 'basket-mark');
    mark.title = '0.01 G min payout';
    track.appendChild(mark);
    box.appendChild(track);

    const haul = el('div', 'nest-haul');
    const sl = (inCd && ctx.settledGame === ctx.game) ? ctx.settledLoot : ctx.sessionLoot;
    const ll = ctx.inFlight ? ctx.liveLoot : emptyLoot();
    const specs = ctx.game === 'flappy'
      ? [
          { key: 'coin', title: 'GOOSE Coins', coin: true },
          { key: 'speckled', title: 'Speckled Eggs (2×)', cls: 'gf-egg-speckled' },
          { key: 'bronze', title: 'Bronze Eggs (3×)', cls: 'gf-egg-bronze' },
          { key: 'silver', title: 'Silver Eggs (4×)', cls: 'gf-egg-silver' },
          { key: 'golden', title: 'Golden Eggs (5×)', cls: 'gf-egg-golden' },
        ]
      : [
          { key: 'white', title: 'White Eggs', cls: 'gf-egg-white' },
          { key: 'brown', title: 'Brown Eggs', cls: 'gf-egg-brown' },
          { key: 'speckled', title: 'Speckled Eggs', cls: 'gf-egg-speckled' },
          { key: 'bronze', title: 'Bronze Eggs', cls: 'gf-egg-bronze' },
          { key: 'silver', title: 'Silver Eggs', cls: 'gf-egg-silver' },
          { key: 'golden', title: 'Golden Eggs', cls: 'gf-egg-golden' },
        ];
    specs.forEach(function (sp) {
      const cnt = (sl[sp.key] || 0) + (ll[sp.key] || 0);
      const item = el('div', 'nest-haul-item' + (cnt === 0 ? ' empty' : ''));
      item.title = sp.title + ': ' + cnt;
      if (sp.coin) item.appendChild(el('span', 'nest-mini-coin', 'G'));
      else item.appendChild(el('span', 'nest-mini-egg ' + sp.cls));
      item.appendChild(el('span', '', '×' + cnt));
      haul.appendChild(item);
    });
    box.appendChild(haul);
  }

  function updateHud(ctx, snap) {
    if (!ctx || !ctx.alive) return;
    const inCd = ctx.host.inCooldown();
    const isFlappy = ctx.game === 'flappy';
    const s = snap || (isFlappy ? { score: 0, earnedUnits: 0 } : { eggsCaught: 0, earnedUnits: 0 });
    const scoreVal = isFlappy ? (s.score || 0) : (s.eggsCaught || 0);
    const bestVal = isFlappy ? bestFlappy : bestScramble;
    const liveEarned = ctx.inFlight ? (s.earnedUnits || 0) : 0;
    const shownNest = inCd ? ctx.settledNestUnits : Math.min(BASKET_CAP, ctx.basketUnits + liveEarned);
    const capPct = Math.min(100, (shownNest / BASKET_CAP) * 100);

    ctx.host.setMeter('Nest Goal', capPct, capPct >= (isFlappy ? 70 : 80) ? 'warn' : '');
    ctx.host.setMiniStats(
      String(scoreVal), isFlappy ? 'Gates cleared' : 'Eggs netted',
      String(bestVal), 'Personal best',
      '+' + C.fmtGoose(s.earnedUnits || 0, 3), 'Run GOOSE'
    );

    const liveEx = (s.extraFlights && !ctx.extraFlightUsed) ? 1 : 0;
    const eb = s.eggsByKind || {};
    const lKey = isFlappy
      ? (s.coins || 0) + ':' + (eb.speckled || 0) + ':' + (eb.bronze || 0) + ':' + (eb.silver || 0) + ':' + (eb.golden || 0) + ':' + (s.earnedUnits || 0)
      : (eb.white || 0) + ':' + (eb.brown || 0) + ':' + (eb.speckled || 0) + ':' + (eb.bronze || 0) + ':' + (eb.silver || 0) + ':' + (eb.golden || 0) + ':' + (s.earnedUnits || 0);
    let refreshNest = false;
    if (ctx.inFlight && liveEx !== ctx.liveExtraFlights) {
      ctx.liveExtraFlights = liveEx;
      ctx.host.refreshSide();
      refreshNest = true;
    }
    if (ctx.inFlight && lKey !== ctx.liveLootKey) {
      ctx.liveLootKey = lKey;
      ctx.liveRunUnits = s.earnedUnits || 0;
      ctx.liveLoot = {
        coin: isFlappy ? (s.coins || 0) : 0,
        white: isFlappy ? 0 : (eb.white || 0),
        brown: isFlappy ? 0 : (eb.brown || 0),
        speckled: eb.speckled || 0,
        bronze: eb.bronze || 0,
        silver: eb.silver || 0,
        golden: eb.golden || 0,
      };
      refreshNest = true;
    }
    if (refreshNest) renderNestCard(ctx);
  }

  function showArcadeOverlay(ctx, spec) {
    if (!ctx || !ctx.alive) return;
    const ov = ctx.host.overlayEl();
    const card = ctx.host.overlayCardEl();
    const pad = ctx.host.overlayPadEl();
    if (!ov || !card) return;
    card.replaceChildren();
    if (spec.chipText) {
      card.appendChild(el('span', 'gf-chip' + (spec.chipCls ? ' ' + spec.chipCls : ''), spec.chipText));
    }
    card.appendChild(el('h3', '', spec.title || ''));
    if (spec.sub) card.appendChild(el('p', '', spec.sub));
    if (spec.stats && spec.stats.length) {
      const stBox = el('div', 'ov-stats');
      spec.stats.forEach(function (st) {
        const b = el('div', 'ov-stat');
        b.appendChild(el('b', '', st[0]));
        b.appendChild(el('span', '', st[1]));
        stBox.appendChild(b);
      });
      card.appendChild(stBox);
    }
    if (spec.actions && spec.actions.length) {
      const acts = el('div', 'ov-actions');
      spec.actions.forEach(function (a) {
        const btn = el('button', 'btn ' + (a.cls || ''), a.label);
        btn.type = 'button';
        btn.disabled = Boolean(a.disabled);
        btn.onclick = a.fn;
        acts.appendChild(btn);
      });
      card.appendChild(acts);
    }
    if (pad) pad.hidden = true;
    ov.hidden = false;
  }

  function renderRunOver(ctx) {
    if (!ctx || !ctx.alive || !ctx.lastRun) return;
    const snap = ctx.lastRun;
    const v = ctx.lastVerified || { valid: false, earnedUnits: 0, extraFlights: 0 };
    const copy = deathCopy(ctx.game, snap.deathReason);
    const guardRemSec = isActionGuarded(ctx) ? Math.max(1, Math.ceil((ctx.actionUnlockAt - Date.now()) / 1000)) : 0;
    const locked = guardRemSec > 0;
    const actions = [];
    if (ctx.freeTriesLeft > 0) {
      actions.push({
        label: locked ? (guardRemSec + 's') : ('Next Free Try (' + ctx.freeTriesLeft + ' left)'),
        cls: 'yolk',
        disabled: locked,
        fn: function () { requestStart(ctx); },
      });
    } else if (ctx.cashoutReady && ctx.basketUnits >= MIN_CASHOUT) {
      actions.push({
        label: locked ? (guardRemSec + 's') : ('Cash Out Nest (' + C.fmtGooseFloor(ctx.basketUnits, 2) + ' G)'),
        cls: 'yolk',
        disabled: locked,
        fn: function () { submitArcadeCashout(ctx); },
      });
    }
    const extraNote = (v.valid && v.extraFlights > 0)
      ? (ctx.game === 'flappy' ? ' Grabbed the rare +1 Free Flight!' : ' Grabbed the rare +1 Free Run!')
      : '';
    const subText = v.valid ? (copy[1] + extraNote) : (ctx.lastError || 'Run could not be verified.');
    showArcadeOverlay(ctx, {
      title: copy[0],
      sub: subText,
      stats: [
        [ctx.game === 'flappy' ? String(snap.score) : String(snap.eggsCaught), ctx.game === 'flappy' ? 'Gates' : 'Eggs'],
        ['+' + C.fmtGoose(v.valid ? v.earnedUnits : 0, 3) + ' G', 'Run Earned'],
        [C.fmtGooseFloor(ctx.basketUnits, 3) + ' G', 'Nest'],
      ],
      actions: actions,
    });
  }

  function renderCashoutReadyOverlay(ctx) {
    if (!ctx || !ctx.alive || !ctx.cashoutReady || ctx.inFlight || ctx.finishing || ctx.pendingFinish) return;
    showArcadeOverlay(ctx, {
      chipText: 'Nest Ready',
      chipCls: 'm',
      title: 'Cash Out Your Nest',
      sub: 'Your verified ' + C.fmtGooseFloor(ctx.basketUnits, 2) + ' GOOSE Nest is ready to send to your wallet.',
      actions: [{
        label: 'Cash Out Nest (' + C.fmtGooseFloor(ctx.basketUnits, 2) + ' G)',
        cls: 'yolk',
        fn: function () { submitArcadeCashout(ctx); },
      }],
    });
  }

  async function submitArcadeCashout(ctx) {
    if (!ctx || !ctx.alive || ctx.inFlight || ctx.starting || ctx.finishing) return;
    if (ctx.host.inCooldown() || ctx.host.isPoolEmpty()) {
      ctx.host.syncHostOverlay();
      return;
    }
    ctx.finishing = true;
    ctx.host.syncSwitcherLock();
    ctx.host.hideOverlay();
    try {
      const res = await ctx.host.call('faucet.arcade.cashout', {});
      if (!ctx.alive) return;
      ctx.finishing = false;
      ctx.host.syncSwitcherLock();

      if (res.outcome === 'retry') {
        if (res.cooldown || res.daily_pool) ctx.host.applyServerMeta(res);
        if (ctx.host.inCooldown() || ctx.host.isPoolEmpty()) {
          ctx.host.syncHostOverlay();
        } else {
          showArcadeOverlay(ctx, {
            chipText: 'Retryable',
            chipCls: 'y',
            title: 'Cashout paused',
            sub: res.reason || 'Faucet temporarily busy — your Nest was preserved. Retry when ready.',
            actions: [{
              label: 'Cash Out Nest (' + C.fmtGooseFloor(ctx.basketUnits, 2) + ' G)',
              cls: 'yolk',
              fn: function () { submitArcadeCashout(ctx); },
            }],
          });
        }
        return;
      }

      if (res.outcome === 'pending') {
        ctx.cashoutReady = false;
        ctx.host.applyServerMeta(res);
        if (res.round) ctx.host.watchPayout(res.round, null);
        ctx.host.syncHostOverlay();
        return;
      }

      if (res.outcome !== 'claim') {
        if (res.arcade) syncServerSession(ctx, res.arcade);
        if (res.reason) ctx.host.toast('Cashout unavailable', res.reason, 4500, 'warn');
        renderNestCard(ctx);
        ctx.host.refreshSide();
        ctx.host.pullStatus();
        return;
      }

      const finalLoot = Object.assign({}, ctx.sessionLoot);
      const paidUnits = Math.round((parseFloat(res.amount_goose || '0') || 0) * 1e8);
      const isGoldenWin = Boolean(res.egg_type === 'golden' || paidUnits >= BASKET_CAP);
      syncServerSession(ctx, res.arcade);
      ctx.cashoutReady = false;
      ctx.settledNestUnits = isGoldenWin ? BASKET_CAP : paidUnits;
      ctx.settledLoot = finalLoot;
      ctx.settledGame = ctx.game;
      clearTimers(ctx);
      ctx.holdingOverlay = false;
      ctx.host.hideOverlay();
      ctx.host.applyClaimResult(res);
      updateHud(ctx, null);
      renderNestCard(ctx);
      ctx.host.refreshSide();
      ctx.host.syncHostOverlay();
      if (ctx.host.showRewardSheet) ctx.host.showRewardSheet(res);
    } catch (e) {
      if (!ctx.alive) return;
      ctx.finishing = false;
      ctx.host.syncSwitcherLock();
      ctx.host.oops(e);
      if (ctx.cashoutReady && !ctx.host.inCooldown() && !ctx.host.isPoolEmpty()) {
        renderCashoutReadyOverlay(ctx);
      }
    }
  }

  async function requestStart(ctx) {
    if (!ctx || !ctx.alive || ctx.inFlight || ctx.starting || ctx.finishing || ctx.pendingFinish) return;
    if (isActionGuarded(ctx)) return;
    if (ctx.cashoutReady) {
      await submitArcadeCashout(ctx);
      return;
    }
    if (ctx.host.inCooldown() || ctx.host.isPoolEmpty()) {
      ctx.host.syncHostOverlay();
      return;
    }
    ctx.starting = true;
    ctx.host.syncSwitcherLock();
    const serverGame = ctx.game === 'flappy' ? 'kessler' : 'scramble';
    try {
      const res = await ctx.host.call('faucet.arcade.start', { game: serverGame });
      if (!ctx.alive) return;
      if (res.unsupported) {
        ctx.serverEnabled = false;
        showArcadeOverlay(ctx, {
          chipText: 'Server update needed',
          chipCls: 'y',
          title: 'Coming Soon on This Server',
          sub: 'This faucet server only hosts Nest Raid right now. Switch back to Nest Raid to grab an egg.',
          actions: [{ label: 'Play Nest Raid', cls: 'yolk', fn: function () { ctx.host.switchToSneak(); } }],
        });
        return;
      }
      if (!res.started) {
        if (res.arcade) syncServerSession(ctx, res.arcade);
        ctx.host.applyServerMeta(res);
        if (ctx.cashoutReady && !ctx.host.inCooldown() && !ctx.host.isPoolEmpty()) {
          renderCashoutReadyOverlay(ctx);
        } else if (res.reason) {
          ctx.host.toast('Could not start', res.reason, 4200, 'warn');
        }
        renderNestCard(ctx);
        ctx.host.syncHostOverlay();
        return;
      }
      syncServerSession(ctx, res.arcade);
      ctx.host.applyServerMeta(res);
      ctx.activeRunHandle = res.run;
      ctx.inFlight = true;
      ctx.settledNestUnits = 0;
      ctx.settledLoot = emptyLoot();
      ctx.settledGame = '';
      ctx.liveExtraFlights = 0;
      ctx.liveRunUnits = 0;
      ctx.liveLoot = emptyLoot();
      ctx.liveLootKey = '';
      ctx.attemptSeq++;
      clearTimers(ctx);
      ctx.host.hideOverlay();
      ctx.scene.startRun(res.seed >>> 0, res.config);
      ctx.host.refreshSide();
      renderNestCard(ctx);
    } catch (e) {
      if (!ctx.alive) return;
      ctx.host.oops(e);
    } finally {
      if (ctx.alive) {
        ctx.starting = false;
        ctx.host.syncSwitcherLock();
      }
    }
  }

  function renderPendingFinishOverlay(ctx) {
    if (!ctx || !ctx.alive || !ctx.pendingFinish || ctx.finishing) return;
    const pf = ctx.pendingFinish;
    showArcadeOverlay(ctx, {
      chipText: 'Retryable',
      chipCls: 'y',
      title: pf.title || 'Cashout paused',
      sub: pf.sub || 'Faucet temporarily busy — your Nest was preserved. Retry when ready.',
      actions: [{
        label: 'Retry Cashout',
        cls: 'yolk',
        fn: function () {
          if (!ctx.alive || !ctx.pendingFinish || ctx.finishing) return;
          const cur = ctx.pendingFinish;
          ctx.host.hideOverlay();
          submitArcadeFinish(ctx, cur.snap, cur.payload, cur.seq);
        },
      }],
    });
  }

  async function submitArcadeFinish(ctx, snap, payload, seq) {
    ctx.finishing = true;
    ctx.host.syncSwitcherLock();
    try {
      const res = await ctx.host.call('faucet.arcade.finish', payload);
      if (!ctx.alive) return;
      ctx.finishing = false;
      ctx.host.syncSwitcherLock();

      if (res.outcome === 'retry') {
        ctx.pendingFinish = {
          snap: snap,
          payload: payload,
          seq: seq,
          title: 'Cashout paused',
          sub: res.reason || 'Faucet temporarily busy — your Nest was preserved. Retry when ready.',
        };
        ctx.host.syncSwitcherLock();
        if (res.cooldown || res.daily_pool) ctx.host.applyServerMeta(res);
        if (ctx.host.inCooldown() || ctx.host.isPoolEmpty()) {
          ctx.host.syncHostOverlay();
        } else {
          renderPendingFinishOverlay(ctx);
        }
        return;
      }

      ctx.pendingFinish = null;
      ctx.host.syncSwitcherLock();

      if (res.outcome === 'error') {
        if (res.arcade) syncServerSession(ctx, res.arcade);
        ctx.lastVerified = { valid: false, earnedUnits: 0, extraFlights: 0 };
        ctx.lastError = res.reason || 'Could not finish the arcade run.';
        ctx.host.toast('Cashout error', ctx.lastError, 4500, 'warn');
        clearTimers(ctx);
        ctx.actionUnlockAt = Date.now() + ACTION_GUARD_MS;
        renderNestCard(ctx);
        ctx.host.refreshSide();
        scheduleRunOver(ctx, seq);
        return;
      }

      if (res.outcome === 'pending') {
        ctx.host.applyServerMeta(res);
        if (res.round) ctx.host.watchPayout(res.round, null);
        ctx.host.syncHostOverlay();
        return;
      }

      if (res.outcome === 'rejected') {
        syncServerSession(ctx, res.arcade);
        ctx.lastVerified = { valid: false, earnedUnits: 0, extraFlights: 0 };
        ctx.lastError = res.reason || 'Run could not be verified.';
        clearTimers(ctx);
        ctx.actionUnlockAt = Date.now() + ACTION_GUARD_MS;
        renderNestCard(ctx);
        ctx.host.refreshSide();
        scheduleRunOver(ctx, seq);
        return;
      }

      ctx.lastVerified = res.verified || { valid: true, earnedUnits: snap.earnedUnits || 0, extraFlights: 0 };
      ctx.lastError = '';

      if (res.outcome === 'continue') {
        syncServerSession(ctx, res.arcade);
        ctx.host.applyServerMeta(res);
        updateHud(ctx, snap);
        renderNestCard(ctx);
        ctx.host.refreshSide();
        clearTimers(ctx);
        ctx.actionUnlockAt = Date.now() + ACTION_GUARD_MS;
        scheduleRunOver(ctx, seq);
        return;
      }

      if (res.outcome === 'bust') {
        syncServerSession(ctx, res.arcade);
        ctx.settledNestUnits = 0;
        ctx.settledLoot = emptyLoot();
        ctx.settledGame = '';
        clearTimers(ctx);
        ctx.holdingOverlay = true;
        ctx.host.hideOverlay();
        ctx.host.applyServerMeta(res);
        updateHud(ctx, snap);
        renderNestCard(ctx);
        ctx.host.refreshSide();
        ctx.overlayDelayTimer = setTimeout(function () {
          ctx.overlayDelayTimer = 0;
          ctx.holdingOverlay = false;
          if (ctx.alive) ctx.host.syncHostOverlay();
        }, CRASH_OVERLAY_DELAY_MS);
        return;
      }

      if (res.outcome === 'claim') {
        const finalLoot = Object.assign({}, ctx.sessionLoot);
        if (ctx.game === 'flappy') finalLoot.coin += (snap.coins || 0);
        if (snap.eggsByKind) {
          for (const k in snap.eggsByKind) {
            if (finalLoot[k] !== undefined) finalLoot[k] += (snap.eggsByKind[k] || 0);
          }
        }
        const paidUnits = Math.round((parseFloat(res.amount_goose || '0') || 0) * 1e8);
        const isGoldenWin = Boolean(res.egg_type === 'golden' || paidUnits >= BASKET_CAP);
        const isGoalCelebration = Boolean(res.auto_goal || isGoldenWin || (snap && snap.deathReason === 'golden_cap'));
        syncServerSession(ctx, res.arcade);
        ctx.settledNestUnits = isGoldenWin ? BASKET_CAP : paidUnits;
        ctx.settledLoot = finalLoot;
        ctx.settledGame = ctx.game;
        clearTimers(ctx);
        ctx.holdingOverlay = true;
        ctx.host.hideOverlay();
        ctx.host.applyClaimResult(res);
        updateHud(ctx, snap);
        renderNestCard(ctx);
        ctx.host.refreshSide();
        const delayMs = isGoalCelebration ? WIN_CELEBRATION_MS : CRASH_OVERLAY_DELAY_MS;
        ctx.winCelebrateTimer = setTimeout(function () {
          ctx.winCelebrateTimer = 0;
          ctx.holdingOverlay = false;
          if (ctx.alive) {
            ctx.host.syncHostOverlay();
            if (ctx.host.showRewardSheet) ctx.host.showRewardSheet(res);
          }
        }, delayMs);
      }
    } catch (e) {
      if (!ctx.alive) return;
      ctx.finishing = false;
      ctx.pendingFinish = {
        snap: snap,
        payload: payload,
        seq: seq,
        title: 'Connection interrupted',
        sub: String((e && e.message) || e || 'Could not finish run right now — your Nest was preserved.'),
      };
      ctx.host.syncSwitcherLock();
      renderPendingFinishOverlay(ctx);
    }
  }

  async function handleRunEnd(ctx, snap, tape) {
    if (!ctx || !ctx.alive || !ctx.inFlight || !ctx.activeRunHandle) return;
    const runHandle = ctx.activeRunHandle;
    const seq = ctx.attemptSeq;
    ctx.activeRunHandle = null;
    ctx.inFlight = false;
    ctx.liveExtraFlights = 0;
    ctx.liveRunUnits = 0;
    ctx.liveLoot = emptyLoot();
    ctx.liveLootKey = '';
    ctx.lastRun = snap;

    if (ctx.game === 'flappy' && (snap.score || 0) > bestFlappy) bestFlappy = snap.score;
    if (ctx.game === 'scramble' && (snap.eggsCaught || 0) > bestScramble) bestScramble = snap.eggsCaught;

    const payload = ctx.game === 'flappy'
      ? { run: runHandle, end_tick: tape.endTick, flap_deltas: tape.flapDeltas }
      : { run: runHandle, end_tick: tape.endTick, tape: tape.tape };
    await submitArcadeFinish(ctx, snap, payload, seq);
  }

  function scheduleRunOver(ctx, seq) {
    ctx.overlayDelayTimer = setTimeout(function () {
      ctx.overlayDelayTimer = 0;
      if (!ctx.alive || ctx.attemptSeq !== seq || ctx.inFlight || ctx.host.inCooldown()) return;
      renderRunOver(ctx);
      renderNestCard(ctx);
      ctx.actionGuardTimer = setInterval(function () {
        if (!ctx.alive || ctx.attemptSeq !== seq || ctx.inFlight || ctx.host.inCooldown()) {
          clearTimers(ctx);
          return;
        }
        renderRunOver(ctx);
        renderNestCard(ctx);
        if (!isActionGuarded(ctx)) clearTimers(ctx);
      }, 200);
    }, CRASH_OVERLAY_DELAY_MS);
  }

  function buildRewardsRowsHtml(game, ctx) {
    if (game === 'flappy') {
      const inCd = ctx ? ctx.host.inCooldown() : false;
      const freeLeft = inCd ? 0 : Math.min(MAX_FREE_TRIES, (ctx ? ctx.freeTriesLeft + ctx.liveExtraFlights : MAX_FREE_TRIES));
      return `<div class="gf-egg-tiers">
        <div class="gf-tier"><span class="gf-coin-swatch">G</span><div class="gf-tier-mid"><b>GOOSE Coin</b><span translate="no">0.002 – 0.035 GOOSE</span></div><span class="gf-chip">Scales</span></div>
        <div class="gf-tier"><span class="gf-badge-swatch${freeLeft === 0 ? ' used' : ''}">${freeLeft}×</span><div class="gf-tier-mid"><b>Free Flights</b><span translate="no">0.01 – 1.00 GOOSE</span></div><span class="gf-chip${freeLeft > 0 ? ' m' : ''}">${freeLeft} / ${MAX_FREE_TRIES}</span></div>
        <div class="gf-tier"><span class="gf-egg-swatch gf-egg-speckled" aria-hidden="true"></span><div class="gf-tier-mid"><b>Speckled Goose Egg</b><span translate="no">0.004 – 0.070 GOOSE</span></div><span class="gf-chip m">2× Bonus</span></div>
        <div class="gf-tier gf-tier-bronze"><span class="gf-egg-swatch gf-egg-bronze" aria-hidden="true"></span><div class="gf-tier-mid"><b>Bronze Goose Egg</b><span translate="no">0.006 – 0.105 GOOSE</span></div><span class="gf-chip c">3× Bonus</span></div>
        <div class="gf-tier gf-tier-silver"><span class="gf-egg-swatch gf-egg-silver" aria-hidden="true"></span><div class="gf-tier-mid"><b>Silver Goose Egg</b><span translate="no">0.008 – 0.140 GOOSE</span></div><span class="gf-chip s">4× Bonus</span></div>
        <div class="gf-tier gf-tier-gold"><span class="gf-egg-swatch gf-egg-golden" aria-hidden="true"></span><div class="gf-tier-mid"><b>Golden Goose Egg</b><span translate="no">0.010 – 0.175 GOOSE</span></div><span class="gf-chip y">5× Bonus</span></div>
      </div>`;
    }
    return `<div class="gf-egg-tiers">
      <div class="gf-tier"><span class="gf-egg-swatch gf-egg-white" aria-hidden="true"></span><div class="gf-tier-mid"><b>White Goose Egg</b><span translate="no">0.002 – 0.014 GOOSE</span></div><span class="gf-chip">52%</span></div>
      <div class="gf-tier"><span class="gf-egg-swatch gf-egg-brown" aria-hidden="true"></span><div class="gf-tier-mid"><b>Brown Goose Egg</b><span translate="no">0.004 – 0.028 GOOSE</span></div><span class="gf-chip">28%</span></div>
      <div class="gf-tier"><span class="gf-egg-swatch gf-egg-speckled" aria-hidden="true"></span><div class="gf-tier-mid"><b>Speckled Goose Egg</b><span translate="no">0.005 – 0.042 GOOSE</span></div><span class="gf-chip m">11%</span></div>
      <div class="gf-tier gf-tier-bronze"><span class="gf-egg-swatch gf-egg-bronze" aria-hidden="true"></span><div class="gf-tier-mid"><b>Bronze Goose Egg</b><span translate="no">0.009 – 0.070 GOOSE</span></div><span class="gf-chip c">5%</span></div>
      <div class="gf-tier gf-tier-silver"><span class="gf-egg-swatch gf-egg-silver" aria-hidden="true"></span><div class="gf-tier-mid"><b>Silver Goose Egg</b><span translate="no">0.014 – 0.112 GOOSE</span></div><span class="gf-chip s">2.5%</span></div>
      <div class="gf-tier gf-tier-gold"><span class="gf-egg-swatch gf-egg-golden" aria-hidden="true"></span><div class="gf-tier-mid"><b>Golden Goose Egg</b><span translate="no">0.027 – 0.210 GOOSE</span></div><span class="gf-chip y">1.5%</span></div>
    </div>`;
  }

  function buildInfoHtml(game) {
    if (game === 'flappy') {
      const rows = FE.TIERS.map(function (t, i) {
        const gRange = i < 5 ? (t.minGate + '–' + (FE.TIERS[i + 1].minGate - 1)) : '75+';
        return `<span class="tier-name"><span class="gf-tier-dot gf-egg-${t.id}"></span>${t.label.replace(' Goose Egg', '')}</span>`
          + `<span class="num">${gRange}</span>`
          + `<span class="coin-val">${C.fmtGoose(t.coinUnits, 3)} G</span>`;
      }).join('');
      return `<div class="gf-feed-head"><div><h3>Flight rules &amp; tiers</h3></div></div>
        <div class="gf-info-scroll">
          <div class="gf-rules-note"><b>3 free flights to 1.00 GOOSE:</b> Tap or press Space to fly through campus gates, grab coins &amp; risky eggs, and dodge nets and falling debris. Campus chaos ramps up as your Nest climbs toward 1.00 G!</div>
          <div class="gf-info-block">
            <b>Bonus Eggs &amp; Perks</b>
            <div class="gf-egg-pills">
              <div class="gf-egg-pill" title="Speckled Egg (2× coin value)"><span class="nest-mini-egg gf-egg-speckled"></span><span>2×</span></div>
              <div class="gf-egg-pill" title="Bronze Egg (3× coin value)"><span class="nest-mini-egg gf-egg-bronze"></span><span>3×</span></div>
              <div class="gf-egg-pill" title="Silver Egg (4× coin value)"><span class="nest-mini-egg gf-egg-silver"></span><span>4×</span></div>
              <div class="gf-egg-pill" title="Golden Egg (5× coin value)"><span class="nest-mini-egg gf-egg-golden"></span><span>5×</span></div>
            </div>
            <div class="gf-perk-list">
              <div class="gf-perk-row"><span class="gf-perk-tag">+1</span><span><strong>Extra Flight:</strong> Rare mid-air pickup after Gate 6 when below 3 tries (max 1/session).</span></div>
              <div class="gf-perk-row"><span class="gf-perk-tag yolk">G</span><span><strong>Auto-Payout:</strong> Pays out automatically when you’re out of flights (min 0.01 G) or hit 1.00 G.</span></div>
            </div>
          </div>
          <div class="gf-info-block">
            <div class="gf-tier-table"><span class="th th-title">Speed &amp; Coin Escalation</span><span class="th num">Gates</span><span class="th num">Coin</span>${rows}</div>
          </div>
        </div>`;
    }
    return `<div class="gf-feed-head"><div><h3>Track rules &amp; attacks</h3></div></div>
      <div class="gf-info-scroll">
        <div class="gf-rules-note"><b>3 free runs to 1.00 GOOSE:</b> Steer with WASD / Arrows or click-drag to outrace 3 rival scientists. Hold Shift to sprint and press Space or Right-Click to Jump-Vault over crashed space debris (both use stamina).</div>
        <div class="gf-info-block">
          <b>Track Chaos &amp; Perks</b>
          <div class="gf-perk-list">
            <div class="gf-perk-row"><span class="gf-perk-tag">3×</span><span><strong>Competing Rivals:</strong> 3 lab scientists race you for eggs. Bait the Goose’s Stomp or Bite onto them to take them out for the run &amp; drop bonus eggs!</span></div>
            <div class="gf-perk-row"><span class="gf-perk-tag yolk">RK</span><span><strong>Rocket Truck:</strong> Delivers rockets to the top-right pad and knocks down space debris — bait it onto the Goose for a Golden Egg!</span></div>
            <div class="gf-perk-row"><span class="gf-perk-tag">+1</span><span><strong>Dish Boost &amp; +1 Run:</strong> Sprint through the bottom-right dish beam for a speed burst, and grab the rare +1 Free Run when below 3 tries.</span></div>
          </div>
        </div>
        <div class="gf-info-block">
          <b>Goose Attacks</b>
          <p>Dodge Bite Lunges, Mega Stomps, and Enraged Chases (triggered by Silver &amp; Golden eggs — if a rival steals one, the Goose chases them first!).</p>
        </div>
      </div>`;
  }

  function mount(game, canvas, nestBox, host) {
    unmount();
    const ctx = {
      alive: true,
      game: game,
      canvas: canvas,
      nestBox: nestBox,
      host: host,
      scene: null,
      serverEnabled: false,
      inFlight: false,
      starting: false,
      finishing: false,
      pendingFinish: null,
      activeRunHandle: null,
      basketUnits: 0,
      liveRunUnits: 0,
      settledNestUnits: 0,
      settledLoot: emptyLoot(),
      settledGame: '',
      sessionLoot: emptyLoot(),
      liveLoot: emptyLoot(),
      liveLootKey: '',
      freeTriesLeft: MAX_FREE_TRIES,
      extraFlightUsed: false,
      cashoutReady: false,
      liveExtraFlights: 0,
      attemptSeq: 0,
      actionUnlockAt: 0,
      lastRun: null,
      lastVerified: null,
      lastError: '',
      overlayDelayTimer: 0,
      actionGuardTimer: 0,
      winCelebrateTimer: 0,
      holdingOverlay: false,
    };
    active = ctx;
    const stArcade = host.getArcadeStatus();
    if (stArcade) syncServerSession(ctx, stArcade);
    const hooks = {
      onRequestStart: function () { requestStart(ctx); },
      isOverlayOpen: function () {
        const ov = host.overlayEl();
        return Boolean(ov && !ov.hidden);
      },
      onHudTick: function (snap) { updateHud(ctx, snap); },
      onRunEnd: function (snap, tape) { handleRunEnd(ctx, snap, tape); },
    };
    ctx.scene = game === 'flappy' ? FS.mount(canvas, hooks) : SS.mount(canvas, hooks);
    updateHud(ctx, null);
    renderNestCard(ctx);
    return ctx;
  }

  function unmount() {
    if (!active) return;
    active.alive = false;
    clearTimers(active);
    if (active.scene && active.scene.destroy) active.scene.destroy();
    active = null;
  }

  function onStatusUpdate(arcStatus) {
    if (!active || !active.alive) return;
    syncServerSession(active, arcStatus);
    if (!active.holdingOverlay && !active.host.inCooldown() && active.settledNestUnits > 0) {
      active.settledNestUnits = 0;
      active.settledLoot = emptyLoot();
      active.settledGame = '';
    }
    updateHud(active, active.lastRun);
    renderNestCard(active);
  }

  function onCooldownExpired() {
    if (!active || !active.alive) return;
    active.settledNestUnits = 0;
    active.settledLoot = emptyLoot();
    active.settledGame = '';
    if (active.pendingFinish && !active.finishing) {
      updateHud(active, active.lastRun);
      renderNestCard(active);
      renderPendingFinishOverlay(active);
      return;
    }
    if (active.cashoutReady && !active.inFlight && !active.finishing) {
      updateHud(active, active.lastRun);
      renderNestCard(active);
      renderCashoutReadyOverlay(active);
      return;
    }
    if (!active.inFlight && active.scene && active.scene.resetIdle) {
      active.scene.resetIdle(((Date.now() ^ Math.floor(Math.random() * 0xffffffff)) >>> 0));
    }
    updateHud(active, null);
    renderNestCard(active);
  }

  function hasPendingFinish() {
    return Boolean(active && active.alive && (active.pendingFinish || (active.cashoutReady && !active.inFlight && !active.finishing)));
  }

  function restorePendingFinishOverlay() {
    if (!active || !active.alive || active.finishing) return;
    if (active.pendingFinish) {
      renderPendingFinishOverlay(active);
    } else if (active.cashoutReady && !active.inFlight) {
      renderCashoutReadyOverlay(active);
    }
  }

  function isBusy() {
    return Boolean(active && active.alive && (active.inFlight || active.starting || active.finishing || active.pendingFinish));
  }

  function isHoldingOverlay() {
    return Boolean(active && active.alive && active.holdingOverlay);
  }

  root.GOOSE_FAUCET_ARCADE = {
    mount,
    unmount,
    onStatusUpdate,
    onCooldownExpired,
    hasPendingFinish,
    restorePendingFinishOverlay,
    isBusy,
    isHoldingOverlay,
    renderNestCard: function () { if (active) renderNestCard(active); },
    buildRewardsRowsHtml: function (game) { return buildRewardsRowsHtml(game, active); },
    buildInfoHtml,
  };
})(typeof globalThis !== 'undefined' ? globalThis : window);
