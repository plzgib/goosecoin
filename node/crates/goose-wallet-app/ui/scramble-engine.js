/* Egg Scramble: Track Dash — Pure 60Hz Fixed-Point Integer Simulation
   Play as a Campus Scientist racing 3 rival scientists around a crisp oval track
   to scoop Goose eggs while dodging Bite Lunges, Mega Stomps, Enraged Eat Chases,
   and Rocket-Truck-launched Kessler satellites (which you can bait onto the Goose!).
   Zero DOM / zero floats in physics so JS client & Python scramble_sim.py replay bit-for-bit. */
(function (root) {
  'use strict';

  const C = typeof module !== 'undefined' && module.exports
    ? require('./arcade-common.js')
    : root.GOOSE_ARCADE;

  const Q = C.Q; // 256 subpixels/px
  const W = 704, H = 594;
  const CX = 352, CY = 312;
  const OUTER_RX = 290, OUTER_RY = 204;
  const NEST_RX = 138, NEST_RY = 92; // thinner running track + spacious lush central nest island!
  const PLAYER_R = 13;
  const MAX_TICKS = 10800; // 180s cap

  // Top-right Launchpad Gantry & Bottom-right Radio Dish anchors (matched pixel-for-pixel in scramble-scene.js)
  const PAD_X = 626, PAD_Y = 104;
  const DISH_X = 621, DISH_Y = 533;

  // Speeds in Q8 subpixels per tick (60 Hz)
  const WALK_SPD_Q = 960;      // ~3.75 px/tick (~225 px/s)
  const SPRINT_ADD_Q = 380;    // hold Shift while moving -> ~1340 (~314 px/s) brief sprint burst!
  const SPRINT_MAX = 180;      // 90 ticks (1.5s) full sprint at -2/tick; recovers at +1/tick
  const SPRINT_RECOVER_AT = 60;// must recover to 33% (1.0s) after exhausting stamina before sprinting/jumping again
  const JUMP_STAMINA_COST = 60;// Jump-Vault requires & costs 60/180 (1/3 bar) stamina — matches recovery threshold cleanly!
  const BOOST_ADD_Q = 230;     // +24% tailwind speed while sprinting through bottom-right dish beam!
  const DASH_SPD_Q = 1960;     // ~7.66 px/tick crisp getaway jump-vault (cleanly outruns the Goose!)
  const DASH_TICKS = 22;       // 0.37s airborne jump arc (clears crashed space debris & ground chomps!)
  const DASH_CD = 48;          // 0.80s snappy cooldown so timed jumps reliably outrun the Goose
  const WRECK_R = 23;          // solid crashed space debris blocking radius (px)
  const MAX_WRECKS = 4;        // keep thinner track navigable & exciting
  const WRECK_LIFE = 1500;     // 25s before campus cleanup clears oldest wreck
  const GOOSE_KO_TICKS = 600;  // 10.0s Goose knockout duration when bonked by falling space debris!

  // Frozen 6-tier base egg escalation (matches Nest Sneak & Kessler Goose 1.00 GOOSE pace across 3 free runs!)
  const TIERS = Object.freeze([
    Object.freeze({ id: 'white',    label: 'White Tier',    minEggs: 0,  baseUnits: 180000  }), // 0.0018..0.027 G
    Object.freeze({ id: 'brown',    label: 'Brown Tier',    minEggs: 10, baseUnits: 300000  }), // 0.0030..0.045 G
    Object.freeze({ id: 'speckled', label: 'Speckled Tier', minEggs: 20, baseUnits: 500000  }), // 0.0050..0.075 G
    Object.freeze({ id: 'bronze',   label: 'Bronze Tier',   minEggs: 30, baseUnits: 750000  }), // 0.0075..0.1125 G
    Object.freeze({ id: 'silver',   label: 'Silver Tier',   minEggs: 40, baseUnits: 1050000 }), // 0.0105..0.1575 G
    Object.freeze({ id: 'golden',   label: 'Golden Tier',   minEggs: 50, baseUnits: 1400000 }), // 0.0140..0.210 G
  ]);

  // Frozen 6-tier Goose & rival aggressiveness curve matching Nest Sneak & Kessler Goose:
  // Gentle & readable at White Tier (0.00–0.14 G), ramping smoothly to peak Golden Tier boss chaos (0.90–1.00 G)!
  const AGG_TIERS = Object.freeze([
    Object.freeze({ initDelay: 240, patrolSpd: 380, pullPct: 18, atkCd: 185, biteWindup: 44, biteSpd: 1220, biteDur: 20, stompDur: 66, stompR: 42, rageSpd: 610, rageDur: 150, rivalSpd: 600, bodyR: 22, atkR: 26 }),
    Object.freeze({ initDelay: 200, patrolSpd: 445, pullPct: 24, atkCd: 155, biteWindup: 40, biteSpd: 1360, biteDur: 21, stompDur: 62, stompR: 45, rageSpd: 670, rageDur: 175, rivalSpd: 655, bodyR: 23, atkR: 27 }),
    Object.freeze({ initDelay: 165, patrolSpd: 510, pullPct: 30, atkCd: 128, biteWindup: 36, biteSpd: 1500, biteDur: 22, stompDur: 58, stompR: 48, rageSpd: 730, rageDur: 200, rivalSpd: 710, bodyR: 24, atkR: 29 }),
    Object.freeze({ initDelay: 135, patrolSpd: 580, pullPct: 36, atkCd: 102, biteWindup: 32, biteSpd: 1640, biteDur: 23, stompDur: 54, stompR: 50, rageSpd: 790, rageDur: 225, rivalSpd: 765, bodyR: 25, atkR: 30 }),
    Object.freeze({ initDelay: 110, patrolSpd: 655, pullPct: 42, atkCd: 78,  biteWindup: 28, biteSpd: 1780, biteDur: 24, stompDur: 50, stompR: 53, rageSpd: 855, rageDur: 245, rivalSpd: 820, bodyR: 26, atkR: 32 }),
    Object.freeze({ initDelay: 90,  patrolSpd: 730, pullPct: 48, atkCd: 56,  biteWindup: 24, biteSpd: 1920, biteDur: 25, stompDur: 46, stompR: 56, rageSpd: 915, rageDur: 265, rivalSpd: 875, bodyR: 27, atkR: 34 }),
  ]);

  function tierForEggs(n) {
    for (let i = TIERS.length - 1; i >= 0; i--) {
      if (n >= TIERS[i].minEggs) return i;
    }
    return 0;
  }

  function tierForUnits(u) {
    if (u >= 90000000) return 5;
    if (u >= 70000000) return 4;
    if (u >= 50000000) return 3;
    if (u >= 31000000) return 2;
    if (u >= 15000000) return 1;
    return 0;
  }

  const EGG_TIERS = Object.freeze({
    white:    Object.freeze({ mult: 1,  life: 480, weight: 520 }),
    brown:    Object.freeze({ mult: 2,  life: 460, weight: 280 }),
    speckled: Object.freeze({ mult: 3,  life: 440, weight: 110 }),
    bronze:   Object.freeze({ mult: 5,  life: 420, weight: 50  }),
    silver:   Object.freeze({ mult: 8,  life: 390, weight: 25  }),
    golden:   Object.freeze({ mult: 15, life: 360, weight: 15  }),
  });

  const DEFAULT_CONFIG = Object.freeze({
    runCapUnits: 100000000,     // 1.00 GOOSE session goal
    startBasketUnits: 0,        // existing Nest balance (0..0.99 G) so campus chaos escalates across runs!
    canSpawnExtraFlight: false, // rare winged +1 Free Run when below 3 free runs (max 1 per session)
    escapeBonusMult: 5,         // +5x base tier bonus for surviving a Rage Chase!
    maxTicks: MAX_TICKS,
  });

  function validateSeed(seed) {
    return typeof seed === 'number' && Number.isInteger(seed) && seed >= 0 && seed <= 0xffffffff;
  }

  function validateConfig(cfg) {
    if (cfg == null) return { ok: true, config: DEFAULT_CONFIG };
    if (typeof cfg !== 'object' || Array.isArray(cfg)) return { ok: false, error: 'bad_config' };
    const runCapUnits = cfg.runCapUnits === undefined ? DEFAULT_CONFIG.runCapUnits : cfg.runCapUnits;
    const startBasketUnits = cfg.startBasketUnits === undefined ? DEFAULT_CONFIG.startBasketUnits : cfg.startBasketUnits;
    const canSpawnExtraFlight = cfg.canSpawnExtraFlight === undefined ? DEFAULT_CONFIG.canSpawnExtraFlight : cfg.canSpawnExtraFlight;
    const escapeBonusMult = cfg.escapeBonusMult === undefined ? DEFAULT_CONFIG.escapeBonusMult : cfg.escapeBonusMult;
    const maxTicks = cfg.maxTicks === undefined ? DEFAULT_CONFIG.maxTicks : cfg.maxTicks;
    if (typeof runCapUnits !== 'number' || !Number.isInteger(runCapUnits) || runCapUnits < 1 || runCapUnits > 100000000) {
      return { ok: false, error: 'bad_run_cap' };
    }
    if (typeof startBasketUnits !== 'number' || !Number.isInteger(startBasketUnits) || startBasketUnits < 0 || startBasketUnits > 99999999) {
      return { ok: false, error: 'bad_start_basket' };
    }
    if (typeof canSpawnExtraFlight !== 'boolean') {
      return { ok: false, error: 'bad_extra_flight_flag' };
    }
    if (typeof escapeBonusMult !== 'number' || !Number.isInteger(escapeBonusMult) || escapeBonusMult < 0 || escapeBonusMult > 20) {
      return { ok: false, error: 'bad_escape_mult' };
    }
    if (typeof maxTicks !== 'number' || !Number.isInteger(maxTicks) || maxTicks < 1 || maxTicks > MAX_TICKS) {
      return { ok: false, error: 'bad_max_ticks' };
    }
    return { ok: true, config: Object.freeze({ runCapUnits, startBasketUnits, canSpawnExtraFlight, escapeBonusMult, maxTicks }) };
  }

  function isqrt(n) {
    if (n <= 0) return 0;
    let x = Math.floor(Math.sqrt(n));
    while ((x + 1) * (x + 1) <= n) x++;
    while (x * x > n) x--;
    return x;
  }

  function createScrambleSim(seed, cfg) {
    if (!validateSeed(seed)) throw new TypeError('invalid_seed');
    const cv = validateConfig(cfg);
    if (!cv.ok) throw new TypeError(cv.error);
    const config = cv.config;
    const rng = C.createRng(seed);

    let tick = 0;
    // Player scientist starts at bottom-center of the oval track
    let pxQ = CX * Q;
    let pyQ = (CY + 148) * Q;
    let pFace = 1;
    let pDirAngle = 0; // 0..255
    let dashTimer = 0;
    let dashCd = 0;
    let dashDirAngle = 0;
    let pZ = 0;
    let vaultedWreckId = 0;
    let inDishBoost = false;
    let stamina = SPRINT_MAX;
    let sprintRecovering = false;
    let sprinting = false;

    // Giant Goose starts at top-center of the oval track (warm-up delay matches starting Nest tier!)
    const initAgg = AGG_TIERS[tierForUnits(config.startBasketUnits)];
    let gxQ = CX * Q;
    let gyQ = (CY - 148) * Q;
    let gFace = 1;
    let gState = 'patrol'; // patrol | bite_windup | bite_lunge | stomp_jump | stomp_slam | rage | dizzy
    let gTimer = initAgg.initDelay;
    let gStompDur = initAgg.stompDur;
    let gStompR = initAgg.stompR;
    let gVxQ = 0, gVyQ = 0;
    let gTargetX_Q = gxQ, gTargetY_Q = gyQ;
    let gZ = 0;
    let gAng = 192;
    let gRageWasActive = false;
    let gRageTargetId = -1; // -1 = player, >0 = rival.id

    let eggsCaught = 0;
    const eggsByKind = { white: 0, brown: 0, speckled: 0, bronze: 0, silver: 0, golden: 0 };
    let extraFlights = 0;
    let extraFlightSpawned = false;
    let gooseBonks = 0;
    let rageEscapes = 0;
    let rivalsEliminated = 0;
    let rivalsStole = 0;
    let rocketLaunches = 0;
    let earnedUnits = 0;
    let dead = false;
    let deathReason = '';
    let checksum = (0x811c9dc5 ^ (seed >>> 0)) >>> 0;

    let eggSpawnCd = 32;
    let nightTicks = 0;
    let dishPhaseQ = rng.nextInt(0, 16383);
    let dishLutAng = 160; // sweeps around up-left (160/256 = 225 deg) across bottom-right curve
    let nextId = 1;

    const eggs = [];       // { id, xQ, yQ, kind, mult, extraFlight, life, maxLife }
    const drops = [];      // { id, xQ, yQ, warnTicks, slamTicks, r, variant }
    const wrecks = [];     // { id, xQ, yQ, r, variant, rotQ, life, maxLife }
    const rivals = [];     // { id, xQ, yQ, face, skinIdx, state, koTimer, orbitAng, orbitDir, eggsStolen, lastStolenKind, panicTicks }
    const events = [];

    // Top-right Rocket Truck & Launchpad cycle (drives in from right, hoists rocket onto top-right pad, launches into orbit!)
    const bgRocket = {
      state: 'wait',      // wait | driving | hoisting | ignite | launching
      timer: rng.nextInt(210, 330), // first truck arrives ~3.5-5.5s in so players witness launches early!
      stateDur: 90,
      truckX: 768,
      bedAngleQ: 123,
      hasRocketOnTruck: true,
      rocketOnPad: false,
      rocketY: PAD_Y - 4,
      rocketVy: 0,
    };

    // RLE state-change tape: [deltaTick, inputByte, ...] — starts at neutral 0 so leading 0 is never emitted!
    const tape = [];
    let lastInputByte = 0;
    let lastInputTick = 0;

    function computeChaosPct() {
      const nestTotal = Math.min(100000000, config.startBasketUnits + earnedUnits);
      const nestPct = C.divFloor(nestTotal, 1000000);
      const eggPct = C.divFloor(eggsCaught * 100, 50);
      return Math.min(100, Math.max(nestPct, eggPct));
    }
    function computeAggTier() {
      const nestTotal = Math.min(100000000, config.startBasketUnits + earnedUnits);
      return Math.max(tierForEggs(eggsCaught), tierForUnits(nestTotal));
    }
    function computeChaosLevel(pct) {
      return pct >= 85 ? 3 : pct >= 60 ? 2 : pct >= 30 ? 1 : 0;
    }
    let lastChaosLevel = computeChaosLevel(computeChaosPct());

    function clampToTrack(xQ, yQ, padOuter, padInner, nestInsetX, nestInsetY) {
      let dx = (xQ >> 8) - CX;
      let dy = (yQ >> 8) - CY;
      const oRx = OUTER_RX - padOuter;
      const oRy = OUTER_RY - padOuter;
      const oLHS = dx * dx * oRy * oRy + dy * dy * oRx * oRx;
      const oLim = oRx * oRx * oRy * oRy;
      if (oLHS > oLim) {
        const s = isqrt(oLHS);
        if (s > 0) {
          const lim = oRx * oRy;
          xQ = (CX * Q) + C.divFloor(dx * Q * lim, s);
          yQ = (CY * Q) + C.divFloor(dy * Q * lim, s);
          dx = (xQ >> 8) - CX;
          dy = (yQ >> 8) - CY;
        }
      }
      if (padInner > 0) {
        const iRx = NEST_RX + padInner - (nestInsetX || 0);
        const iRy = NEST_RY + padInner - (nestInsetY || 0);
        const iLHS = dx * dx * iRy * iRy + dy * dy * iRx * iRx;
        const iLim = iRx * iRx * iRy * iRy;
        if (iLHS < iLim) {
          if (dx === 0 && dy === 0) {
            xQ = CX * Q;
            yQ = (CY + iRy) * Q;
          } else {
            const s = isqrt(iLHS) || 1;
            const lim = iRx * iRy;
            xQ = (CX * Q) + C.divFloor(dx * Q * lim, s);
            yQ = (CY * Q) + C.divFloor(dy * Q * lim, s);
          }
        }
      }
      return [xQ | 0, yQ | 0];
    }

    function pushOutOfWrecks(xQ, yQ, entR) {
      let cxQ = xQ, cyQ = yQ;
      for (let pass = 0; pass < 2; pass++) {
        for (let i = 0; i < wrecks.length; i++) {
          const wk = wrecks[i];
          const dx4 = (cxQ - wk.xQ) >> 4;
          const dy4 = (cyQ - wk.yQ) >> 4;
          const minD4 = (wk.r + entR) << 4;
          const d2 = dx4 * dx4 + dy4 * dy4;
          if (d2 < minD4 * minD4) {
            const d4 = isqrt(d2);
            const pushD4 = minD4 + 16;
            if (d4 === 0) {
              cxQ = wk.xQ + (pushD4 << 4);
            } else {
              cxQ = wk.xQ + C.divFloor(dx4 * pushD4 * 16, d4);
              cyQ = wk.yQ + C.divFloor(dy4 * pushD4 * 16, d4);
            }
          }
        }
      }
      return [cxQ | 0, cyQ | 0];
    }

    function moveTowardQ(fxQ, fyQ, txQ, tyQ, spdQ) {
      const dx = (txQ - fxQ) >> 4;
      const dy = (tyQ - fyQ) >> 4;
      const dist = isqrt(dx * dx + dy * dy);
      if (dist <= 1) return [0, 0];
      const vx = C.divFloor(dx * spdQ, dist);
      const vy = C.divFloor(dy * spdQ, dist);
      return [vx | 0, vy | 0];
    }

    // Exact Nest Sneak egg odds: White 52%, Brown 28%, Speckled 11%, Bronze 5%, Silver 2.5%, Golden 1.5%!
    function pickEggKind() {
      const r = rng.nextInt(0, 999);
      if (r < 15) return 'golden';
      if (r < 40) return 'silver';
      if (r < 90) return 'bronze';
      if (r < 200) return 'speckled';
      if (r < 480) return 'brown';
      return 'white';
    }

    function spawnEgg(forceKind, atXQ, atYQ) {
      if (eggs.length >= 7 && !forceKind) return;
      const isExtra = forceKind === 'extra_flight';
      const kind = forceKind || pickEggKind();
      const spec = isExtra ? { mult: 0, life: 420 } : EGG_TIERS[kind];
      let exQ, eyQ;
      if (atXQ != null && atYQ != null) {
        const cl = clampToTrack(atXQ, atYQ, 24, 18);
        exQ = cl[0]; eyQ = cl[1];
      } else {
        const risky = (kind === 'golden' || kind === 'silver' || kind === 'bronze');
        if (risky) {
          const ang = rng.nextInt(0, 255);
          const dist = kind === 'golden' ? rng.nextInt(54, 92) : rng.nextInt(66, 120);
          const rx = gxQ + C.cosQ(ang) * dist;
          const ry = gyQ + C.sinQ(ang) * dist;
          const cl = clampToTrack(rx, ry, 24, 18);
          exQ = cl[0]; eyQ = cl[1];
        } else {
          const ang = rng.nextInt(0, 255);
          const lane = rng.nextInt(175, 244); // sits squarely in the thinner oval track ring!
          const rx = CX * Q + C.divFloor(C.cosQ(ang) * OUTER_RX * lane, 260);
          const ry = CY * Q + C.divFloor(C.sinQ(ang) * OUTER_RY * lane, 260);
          const cl = clampToTrack(rx, ry, 24, 18);
          exQ = cl[0]; eyQ = cl[1];
        }
      }
      for (let w = 0; w < wrecks.length; w++) {
        const wk = wrecks[w];
        const dx = (exQ >> 8) - (wk.xQ >> 8);
        const dy = (eyQ >> 8) - (wk.yQ >> 8);
        const minSep = wk.r + 22;
        if (dx * dx + dy * dy < minSep * minSep) {
          const d = isqrt(dx * dx + dy * dy) || 1;
          const pushX = dx === 0 && dy === 0 ? minSep : C.divFloor(dx * minSep, d);
          const pushY = C.divFloor(dy * minSep, d);
          const cl2 = clampToTrack(wk.xQ + pushX * Q, wk.yQ + pushY * Q, 24, 18);
          exQ = cl2[0]; eyQ = cl2[1];
        }
      }
      eggs.push({
        id: nextId++,
        xQ: exQ,
        yQ: eyQ,
        kind: kind,
        mult: spec.mult,
        extraFlight: isExtra,
        life: spec.life,
        maxLife: spec.life,
      });
      events.push({ type: 'egg_spawn', kind: kind, extraFlight: isExtra, x: exQ >> 8, y: eyQ >> 8 });
    }

    function spawnOrbitalDrop() {
      // Pick a clear track spot near the Goose or track lane (not overlapping existing wrecks)
      let chosen = null;
      for (let tries = 0; tries < 6; tries++) {
        const ang = rng.nextInt(0, 255);
        const dist = rng.nextInt(42, 128);
        const rawX = gxQ + C.cosQ(ang) * dist;
        const rawY = gyQ + C.sinQ(ang) * dist;
        const cl = clampToTrack(rawX, rawY, 52, 52);
        let overlap = false;
        for (let w = 0; w < wrecks.length; w++) {
          const ox = (cl[0] >> 8) - (wrecks[w].xQ >> 8);
          const oy = (cl[1] >> 8) - (wrecks[w].yQ >> 8);
          if (ox * ox + oy * oy < 82 * 82) { overlap = true; break; }
        }
        if (!overlap) {
          for (let di = 0; di < drops.length; di++) {
            const ox = (cl[0] >> 8) - (drops[di].xQ >> 8);
            const oy = (cl[1] >> 8) - (drops[di].yQ >> 8);
            if (ox * ox + oy * oy < 82 * 82) { overlap = true; break; }
          }
        }
        if (!overlap) { chosen = cl; break; }
      }
      if (chosen) {
        const dropXQ = (chosen[0] >> 8) * Q;
        const dropYQ = (chosen[1] >> 8) * Q;
        drops.push({
          id: nextId++,
          xQ: dropXQ,
          yQ: dropYQ,
          warnTicks: 66, // 1.1s clear radar ring warning
          slamTicks: 0,
          r: 38,
          variant: rng.nextInt(0, 2),
          rotQ: rng.nextInt(0, 255),
        });
        events.push({ type: 'radar', x: dropXQ >> 8, y: dropYQ >> 8 });
      }
    }

    function stepBgRocket(chaosLevel) {
      if (bgRocket.state === 'wait') {
        bgRocket.timer--;
        if (bgRocket.timer <= 0) {
          const driveDur = chaosLevel >= 3 ? 64 : chaosLevel === 2 ? 74 : 90;
          bgRocket.state = 'driving';
          bgRocket.stateDur = driveDur;
          bgRocket.timer = driveDur;
          bgRocket.truckX = 768;
          bgRocket.bedAngleQ = 123;
          bgRocket.hasRocketOnTruck = true;
          bgRocket.rocketOnPad = false;
        }
      } else if (bgRocket.state === 'driving') {
        bgRocket.timer--;
        const prog = bgRocket.stateDur - bgRocket.timer;
        bgRocket.truckX = 768 - C.divFloor((768 - 650) * prog, bgRocket.stateDur);
        if (bgRocket.timer <= 0) {
          const hoistDur = chaosLevel >= 3 ? 30 : chaosLevel === 2 ? 36 : 45;
          bgRocket.state = 'hoisting';
          bgRocket.stateDur = hoistDur;
          bgRocket.timer = hoistDur;
          bgRocket.truckX = 650;
        }
      } else if (bgRocket.state === 'hoisting') {
        bgRocket.timer--;
        const prog = bgRocket.stateDur - bgRocket.timer;
        bgRocket.bedAngleQ = 123 + C.divFloor((402 - 123) * prog, bgRocket.stateDur);
        if (bgRocket.timer <= 0) {
          const ignDur = chaosLevel >= 3 ? 28 : chaosLevel === 2 ? 34 : 42;
          bgRocket.state = 'ignite';
          bgRocket.stateDur = ignDur;
          bgRocket.timer = ignDur;
          bgRocket.hasRocketOnTruck = false;
          bgRocket.rocketOnPad = true;
          bgRocket.rocketY = PAD_Y - 4;
          bgRocket.rocketVy = 0;
          events.push({ type: 'rocket_ignite', x: PAD_X, y: PAD_Y - 12 });
        }
      } else if (bgRocket.state === 'ignite') {
        bgRocket.timer--;
        const p = bgRocket.stateDur - bgRocket.timer;
        const lowerDur = Math.min(20, bgRocket.stateDur);
        bgRocket.bedAngleQ = Math.max(20, 402 - C.divFloor(382 * Math.min(lowerDur, p), lowerDur));
        if (p > (bgRocket.stateDur >> 2)) bgRocket.truckX = Math.min(785, bgRocket.truckX + 6);
        if (bgRocket.timer <= 0) {
          bgRocket.state = 'launching';
          bgRocket.timer = 46;
          bgRocket.rocketVy = 2;
          rocketLaunches++;
          events.push({ type: 'rocket_launch', x: PAD_X, y: PAD_Y - 12 });
        }
      } else if (bgRocket.state === 'launching') {
        bgRocket.timer--;
        if (bgRocket.truckX < 785) bgRocket.truckX += 6;
        bgRocket.rocketVy = Math.min(18, bgRocket.rocketVy + 1);
        bgRocket.rocketY -= bgRocket.rocketVy;
        if (bgRocket.rocketY <= -28 || bgRocket.timer <= 0) {
          bgRocket.rocketOnPad = false;
          bgRocket.state = 'wait';
          // Next random launch in ~35-65s (escalating faster with chaos: ~17-33s at Stage 3 Panic!)
          const minWait = Math.max(960, 2100 - chaosLevel * 380);
          const span = Math.max(720, 1800 - chaosLevel * 320);
          bgRocket.timer = rng.nextInt(minWait, minWait + span);
          events.push({ type: 'orbit_boom', x: PAD_X, y: 18 });
          spawnOrbitalDrop();
          if ((chaosLevel === 2 && rng.nextInt(0, 99) < 40) || (chaosLevel >= 3 && rng.nextInt(0, 99) < 75)) {
            spawnOrbitalDrop();
          }
          // 30% chance launch triggers temporary 15s Campus Night Cover!
          if (nightTicks === 0 && rng.nextInt(0, 99) < 30) {
            nightTicks = 900;
            events.push({ type: 'night_cover', x: PAD_X, y: 24 });
          }
        }
      }
    }

    function eliminateRival(r, reason) {
      if (r.state !== 'alive') return;
      r.state = reason === 'stomped' ? 'stomped' : 'ko';
      r.koTimer = 180; // lingers 3s flat/dizzy on the track, then clears cleanly (OUT for rest of run!)
      rivalsEliminated++;
      const rx = r.xQ >> 8, ry = r.yQ >> 8;
      // Drop a bonus egg if this rival stole eggs OR 55% lucky drop on elimination!
      let droppedKind = '';
      if (r.eggsStolen > 0 || rng.nextInt(0, 99) < 55) {
        droppedKind = (r.lastStolenKind === 'golden' || r.lastStolenKind === 'silver') ? 'silver'
          : (r.eggsStolen > 0 ? 'bronze' : 'speckled');
        spawnEgg(droppedKind, r.xQ, r.yQ);
      }
      events.push({ type: 'rival_ko', reason: reason, x: rx, y: ry, droppedKind: droppedKind });
      // If the Goose was enraged specifically at this rival, Goose calms down after getting them!
      if (gState === 'rage' && gRageTargetId === r.id) {
        gState = 'patrol';
        gTimer = 68;
        gRageTargetId = -1;
        gRageWasActive = false;
      }
    }

    function nearestRunner(fromXQ, fromYQ) {
      const fx = fromXQ >> 8, fy = fromYQ >> 8;
      const pdx = (pxQ >> 8) - fx, pdy = (pyQ >> 8) - fy;
      const pDist = isqrt(pdx * pdx + pdy * pdy);
      let bestX = pxQ, bestY = pyQ, bestScore = pDist - 26; // mild bias toward player so Goose keeps pressure on you!
      for (let i = 0; i < rivals.length; i++) {
        const r = rivals[i];
        if (r.state !== 'alive') continue;
        const rdx = (r.xQ >> 8) - fx, rdy = (r.yQ >> 8) - fy;
        const rDist = isqrt(rdx * rdx + rdy * rdy);
        if (rDist < bestScore) {
          bestScore = rDist;
          bestX = r.xQ;
          bestY = r.yQ;
        }
      }
      return [bestX, bestY];
    }

    // Seed 3 competing AI rival scientists spaced around the oval track away from player (64) & Goose (192)
    const rivalStartAngles = [16, 112, 232];
    for (let i = 0; i < 3; i++) {
      const ang = (rivalStartAngles[i] + rng.nextInt(-6, 6)) & 255;
      const rx = CX * Q + C.divFloor(C.cosQ(ang) * 214 * Q, 256);
      const ry = CY * Q + C.divFloor(C.sinQ(ang) * 148 * Q, 256);
      const cl = clampToTrack(rx, ry, PLAYER_R + 4, PLAYER_R + 4);
      rivals.push({
        id: nextId++,
        xQ: cl[0],
        yQ: cl[1],
        face: i === 1 ? 1 : -1,
        skinIdx: i + 1,
        state: 'alive',
        koTimer: 0,
        orbitAng: ang,
        orbitDir: i % 2 === 0 ? 1 : -1,
        eggsStolen: 0,
        lastStolenKind: '',
        panicTicks: 0,
        fleeHold: 0,
        fleeDir: i % 2 === 0 ? 1 : -1,
        targetEggId: 0,
        targetHold: 0,
        faceHold: 0,
      });
    }

    // Track-aware tangential target around the oval so rivals run cleanly along the ring
    // instead of vibrating into the center nest wall or outer curb.
    function trackTangentTargetQ(rxQ, ryQ, tanSign) {
      const rx = rxQ >> 8, ry = ryQ >> 8;
      const ox = rx - CX, oy = ry - CY;
      const tangX = C.divFloor(-oy * 214, 148) * tanSign;
      const tangY = C.divFloor(ox * 148, 214) * tanSign;
      const rNorm = isqrt(
        C.divFloor(ox * ox * 10000, 214 * 214) + C.divFloor(oy * oy * 10000, 148 * 148)
      );
      let radX = 0, radY = 0;
      if (rNorm < 92) {
        radX = C.divFloor(ox, 2);
        radY = C.divFloor(oy, 2);
      } else if (rNorm > 108) {
        radX = -C.divFloor(ox, 2);
        radY = -C.divFloor(oy, 2);
      }
      return [rxQ + (tangX + radX) * Q, ryQ + (tangY + radY) * Q];
    }

    function steerTowardAroundNestQ(rxQ, ryQ, goalXQ, goalYQ, fallbackDir) {
      const rx = rxQ >> 8, ry = ryQ >> 8;
      const gx = goalXQ >> 8, gy = goalYQ >> 8;
      const mdx = ((rx + gx) >> 1) - CX;
      const mdy = ((ry + gy) >> 1) - CY;
      const rxN = NEST_RX + 24;
      const ryN = NEST_RY + 22;
      if (mdx * mdx * ryN * ryN + mdy * mdy * rxN * rxN < rxN * rxN * ryN * ryN) {
        const cross = (rx - CX) * (gy - CY) - (ry - CY) * (gx - CX);
        const tanSign = cross > 0 ? 1 : (cross < 0 ? -1 : fallbackDir);
        return trackTangentTargetQ(rxQ, ryQ, tanSign);
      }
      return [goalXQ, goalYQ];
    }

    // Seed 3 starter eggs around the oval so immediate racing begins!
    spawnEgg('white', (CX - 210) * Q, (CY + 16) * Q);
    spawnEgg('brown', (CX + 210) * Q, (CY + 24) * Q);
    spawnEgg('speckled', (CX + 12) * Q, (CY - 148) * Q);

    function step(rawInput) {
      events.length = 0;
      if (dead) return false;

      tick++;
      const rawMasked = (rawInput | 0) & 127;
      const cleanDir = (rawMasked & 31) <= 16 ? (rawMasked & 31) : 0;
      const inputByte = cleanDir | (rawMasked & 96);
      if (inputByte !== lastInputByte) {
        tape.push(tick - lastInputTick, inputByte);
        lastInputByte = inputByte;
        lastInputTick = tick;
      }

      const chaosPct = computeChaosPct();
      const chaosLevel = computeChaosLevel(chaosPct);
      if (chaosLevel > lastChaosLevel) {
        lastChaosLevel = chaosLevel;
        events.push({ type: 'chaos_up', chaosLevel: chaosLevel, chaosPct: chaosPct, x: pxQ >> 8, y: pyQ >> 8 });
      }
      if (nightTicks > 0) nightTicks--;

      // Advance bottom-right Radio Dish smooth up-and-down sweep (gives player a tailwind speed burst when crossing the beam!)
      dishPhaseQ = (dishPhaseQ + 42 + chaosLevel * 10) & 16383;
      const dishOff = (C.sinQ((dishPhaseQ >> 6) & 255) * 24) >> 8;
      dishLutAng = (160 + dishOff) & 255;
      const bxQ = C.cosQ(dishLutAng);
      const byQ = C.sinQ(dishLutAng);
      const rdx0 = (pxQ >> 8) - DISH_X;
      const rdy0 = (pyQ >> 8) - DISH_Y;
      const along = (rdx0 * bxQ + rdy0 * byQ) >> 8;
      const perp = Math.abs((rdx0 * (-byQ) + rdy0 * bxQ) >> 8);
      const halfBeam = 20 + (along >> 4);
      inDishBoost = along > 22 && along < 275 && perp <= halfBeam;

      // ---- 1. Player Scientist movement, Shift-Sprint & Jump-Vault (shared stamina + recovery) ----
      const dir = inputByte & 31;
      const wantDash = (inputByte & 32) !== 0;
      const wantSprint = (inputByte & 64) !== 0;
      if (dashCd > 0) dashCd--;
      if (wantDash && dashCd === 0 && dashTimer === 0 && !sprintRecovering && stamina >= JUMP_STAMINA_COST) {
        dashTimer = DASH_TICKS;
        dashCd = DASH_CD;
        vaultedWreckId = 0;
        dashDirAngle = dir >= 1 && dir <= 16 ? ((dir - 1) * 16) & 255 : pDirAngle;
        stamina -= JUMP_STAMINA_COST;
        events.push({ type: 'dash', x: pxQ >> 8, y: pyQ >> 8 });
        if (stamina === 0) {
          sprintRecovering = true;
          events.push({ type: 'sprint_tired', x: pxQ >> 8, y: pyQ >> 8 });
        }
      }

      // Brief Shift sprint while running in a direction -> drains stamina -> must recover!
      // Stamina pauses regeneration while airborne in a Jump-Vault (dashTimer > 0).
      if (dashTimer === 0 && wantSprint && dir >= 1 && dir <= 16 && !sprintRecovering && stamina > 0) {
        sprinting = true;
        stamina = Math.max(0, stamina - 2);
        if (stamina === 0) {
          sprintRecovering = true;
          events.push({ type: 'sprint_tired', x: pxQ >> 8, y: pyQ >> 8 });
        }
      } else {
        sprinting = false;
        if (dashTimer === 0 && stamina < SPRINT_MAX) {
          stamina = Math.min(SPRINT_MAX, stamina + 1);
          if (sprintRecovering && stamina >= SPRINT_RECOVER_AT) sprintRecovering = false;
        }
      }

      if (dashTimer > 0) {
        const prog = DASH_TICKS - dashTimer;
        const half = prog - (DASH_TICKS >> 1);
        const halfSq = (DASH_TICKS >> 1) * (DASH_TICKS >> 1);
        pZ = Math.max(0, C.divFloor((halfSq - half * half) * 36, halfSq));
        dashTimer--;
        const vxQ = (C.cosQ(dashDirAngle) * DASH_SPD_Q) >> 8;
        const vyQ = (C.sinQ(dashDirAngle) * DASH_SPD_Q) >> 8;
        pxQ += vxQ;
        pyQ += vyQ;
        if (vxQ < -40) pFace = -1;
        else if (vxQ > 40) pFace = 1;
        if (pZ >= 12) {
          const sx = pxQ >> 8, sy = pyQ >> 8;
          for (let w = 0; w < wrecks.length; w++) {
            const wk = wrecks[w];
            if (wk.id !== vaultedWreckId) {
              const vdx = sx - (wk.xQ >> 8), vdy = sy - (wk.yQ >> 8);
              if (vdx * vdx + vdy * vdy < (wk.r + 6) * (wk.r + 6)) {
                vaultedWreckId = wk.id;
                events.push({ type: 'vault', x: sx, y: sy });
              }
            }
          }
        }
      } else {
        pZ = 0;
        if (dir >= 1 && dir <= 16) {
          pDirAngle = ((dir - 1) * 16) & 255;
          const moveSpdQ = WALK_SPD_Q + (sprinting ? SPRINT_ADD_Q : 0) + (inDishBoost ? BOOST_ADD_Q : 0);
          const vxQ = (C.cosQ(pDirAngle) * moveSpdQ) >> 8;
          const vyQ = (C.sinQ(pDirAngle) * moveSpdQ) >> 8;
          pxQ += vxQ;
          pyQ += vyQ;
          if (vxQ < -40) pFace = -1;
          else if (vxQ > 40) pFace = 1;
        }
      }

      if (pZ < 10) {
        const pw = pushOutOfWrecks(pxQ, pyQ, PLAYER_R);
        pxQ = pw[0]; pyQ = pw[1];
      }
      // While airborne, allow jumping across the outer grassy shoulder of the nest island (up to the woven twig bowl)
      // so players can shave corners, while the central twig nest remains solid and landing eases smoothly back to the track!
      const nestInsetX = pZ > 0 ? C.divFloor(pZ * 64, 36) : 0;
      const nestInsetY = pZ > 0 ? C.divFloor(pZ * 50, 36) : 0;
      const pCl = clampToTrack(pxQ, pyQ, PLAYER_R, PLAYER_R, nestInsetX, nestInsetY);
      pxQ = pCl[0];
      pyQ = pCl[1];
      const px = pxQ >> 8, py = pyQ >> 8;

      // ---- 1b. Competing Rival Scientists AI (speed scales cleanly across the 6 tiers!) ----
      const aggTier = computeAggTier();
      const agg = AGG_TIERS[aggTier];
      const rivalSpdQ = agg.rivalSpd;
      const gxNow = gxQ >> 8, gyNow = gyQ >> 8;
      const rivalPrevX = [];
      for (let ri = 0; ri < rivals.length; ri++) {
        const r = rivals[ri];
        rivalPrevX.push(r.xQ);
        if (r.state !== 'alive') {
          if (r.koTimer > 0) r.koTimer--;
          continue;
        }
        if (r.panicTicks > 0) r.panicTicks--;
        if (r.faceHold > 0) r.faceHold--;
        if (r.targetHold > 0) r.targetHold--;
        const rx = r.xQ >> 8, ry = r.yQ >> 8;
        let txQ = r.xQ, tyQ = r.yQ;

        // Hysteresis flee check: enter flee at 84px, stay fleeing until clear past 112px (no 60Hz boundary wobble!)
        let threatX = 0, threatY = 0, hasThreat = false;
        const stompLim = r.fleeHold > 0 ? 110 : 84;
        if (gState === 'stomp_jump') {
          const stx = gTargetX_Q >> 8, sty = gTargetY_Q >> 8;
          const sdx = rx - stx, sdy = ry - sty;
          if (sdx * sdx + sdy * sdy < stompLim * stompLim) {
            threatX = stx; threatY = sty; hasThreat = true;
          }
        }
        const gooseLim = r.fleeHold > 0 ? 112 : 84;
        if (!hasThreat && gState !== 'dizzy') {
          const gdx = rx - gxNow, gdy = ry - gyNow;
          if (gdx * gdx + gdy * gdy < gooseLim * gooseLim) {
            threatX = gxNow; threatY = gyNow; hasThreat = true;
          }
        }

        if (hasThreat) {
          if (r.fleeHold === 0) {
            const cross = (rx - CX) * (threatY - CY) - (ry - CY) * (threatX - CX);
            r.fleeDir = cross >= 0 ? -1 : 1;
          }
          r.fleeHold = 28;
          if (r.panicTicks < 28) r.panicTicks = 28;
        }

        if (r.fleeHold > 0) {
          r.fleeHold--;
          r.targetEggId = 0;
          r.targetHold = 0;
          const esc = trackTangentTargetQ(r.xQ, r.yQ, r.fleeDir);
          txQ = esc[0];
          tyQ = esc[1];
        } else {
          // Otherwise race toward a committed target egg on the track (ignoring +1 Extra Flight!)
          let curEgg = null;
          if (r.targetEggId > 0) {
            for (let ei = 0; ei < eggs.length; ei++) {
              if (eggs[ei].id === r.targetEggId && !eggs[ei].extraFlight) {
                curEgg = eggs[ei];
                break;
              }
            }
          }
          let bestEgg = curEgg;
          if (!curEgg || r.targetHold === 0) {
            let bestScore = -999999;
            bestEgg = null;
            for (let ei = 0; ei < eggs.length; ei++) {
              const eg = eggs[ei];
              if (eg.extraFlight) continue;
              const edx = (eg.xQ >> 8) - rx, edy = (eg.yQ >> 8) - ry;
              const ed = isqrt(edx * edx + edy * edy);
              let scoreVal = eg.mult * 26 - ed;
              if (eg.id === r.targetEggId) scoreVal += 45; // stickiness prevents tie flip-flopping
              for (let oi = 0; oi < rivals.length; oi++) {
                if (oi !== ri && rivals[oi].state === 'alive' && rivals[oi].targetEggId === eg.id) {
                  scoreVal -= 90; // spread rivals across different eggs instead of stacking
                }
              }
              if (scoreVal > bestScore) { bestScore = scoreVal; bestEgg = eg; }
            }
            if (bestEgg) {
              if (bestEgg.id !== r.targetEggId) {
                r.targetEggId = bestEgg.id;
                r.targetHold = 26;
              } else {
                r.targetHold = 16;
              }
            } else {
              r.targetEggId = 0;
            }
          }
          if (bestEgg) {
            const steered = steerTowardAroundNestQ(r.xQ, r.yQ, bestEgg.xQ, bestEgg.yQ, r.orbitDir);
            txQ = steered[0];
            tyQ = steered[1];
          } else {
            const orb = trackTangentTargetQ(r.xQ, r.yQ, r.orbitDir);
            txQ = orb[0];
            tyQ = orb[1];
          }
        }
        const rmv = moveTowardQ(r.xQ, r.yQ, txQ, tyQ, rivalSpdQ);
        r.xQ += rmv[0];
        r.yQ += rmv[1];
        const rw = pushOutOfWrecks(r.xQ, r.yQ, PLAYER_R);
        const rcl = clampToTrack(rw[0], rw[1], PLAYER_R, PLAYER_R);
        r.xQ = rcl[0];
        r.yQ = rcl[1];
      }

      // Pairwise rival-to-rival separation so alive rivals never stack on top of each other
      const MIN_RIVAL_SEP = PLAYER_R * 2 + 2; // 28px center-to-center
      for (let pass = 0; pass < 2; pass++) {
        for (let i = 0; i < rivals.length; i++) {
          const r1 = rivals[i];
          if (r1.state !== 'alive') continue;
          for (let j = i + 1; j < rivals.length; j++) {
            const r2 = rivals[j];
            if (r2.state !== 'alive') continue;
            const dx = (r2.xQ >> 8) - (r1.xQ >> 8);
            const dy = (r2.yQ >> 8) - (r1.yQ >> 8);
            const d2 = dx * dx + dy * dy;
            if (d2 < MIN_RIVAL_SEP * MIN_RIVAL_SEP) {
              const d = isqrt(d2);
              const pushHalf = (MIN_RIVAL_SEP - d + 1) >> 1;
              const pxPush = d > 0 ? C.divFloor(dx * pushHalf * Q, d) : pushHalf * Q;
              const pyPush = d > 0 ? C.divFloor(dy * pushHalf * Q, d) : 0;
              const w1 = pushOutOfWrecks(r1.xQ - pxPush, r1.yQ - pyPush, PLAYER_R);
              const c1 = clampToTrack(w1[0], w1[1], PLAYER_R, PLAYER_R);
              r1.xQ = c1[0]; r1.yQ = c1[1];
              const w2 = pushOutOfWrecks(r2.xQ + pxPush, r2.yQ + pyPush, PLAYER_R);
              const c2 = clampToTrack(w2[0], w2[1], PLAYER_R, PLAYER_R);
              r2.xQ = c2[0]; r2.yQ = c2[1];
            }
          }
        }
      }

      for (let ri = 0; ri < rivals.length; ri++) {
        const r = rivals[ri];
        if (r.state !== 'alive') continue;
        const actualDx = r.xQ - rivalPrevX[ri];
        if (r.faceHold === 0) {
          if (actualDx <= -96 && r.face !== -1) {
            r.face = -1;
            r.faceHold = 12;
          } else if (actualDx >= 96 && r.face !== 1) {
            r.face = 1;
            r.faceHold = 12;
          }
        }
      }

      // ---- 2. Goose AI State Machine (6-tier aggressiveness curve matching Nest Sneak & Kessler Goose!) ----
      if (gState === 'dizzy') {
        gTimer--;
        gZ = 0;
        if (gTimer <= 0) {
          gState = 'patrol';
          gTimer = Math.max(60, agg.atkCd - 20);
        }
      } else if (gState === 'patrol') {
        gZ = 0;
        gAng = (gAng + 1) & 255;
        const orbitX = CX * Q + C.divFloor(C.cosQ(gAng) * 204 * Q, 256);
        const orbitY = CY * Q + C.divFloor(C.sinQ(gAng) * 142 * Q, 256);
        const tgt = nearestRunner(gxQ, gyQ);
        const pull = agg.pullPct;
        const aimX = C.divFloor(orbitX * (100 - pull) + tgt[0] * pull, 100);
        const aimY = C.divFloor(orbitY * (100 - pull) + tgt[1] * pull, 100);
        const mv = moveTowardQ(gxQ, gyQ, aimX, aimY, agg.patrolSpd);
        gxQ += mv[0];
        gyQ += mv[1];
        if (mv[0] < -20) gFace = -1;
        else if (mv[0] > 20) gFace = 1;

        gTimer--;
        if (gTimer <= 0) {
          const atkTgt = nearestRunner(gxQ, gyQ);
          const roll = rng.nextInt(0, 99);
          const dx = (atkTgt[0] >> 8) - (gxQ >> 8), dy = (atkTgt[1] >> 8) - (gyQ >> 8);
          const d2 = dx * dx + dy * dy;
          if (roll < 50 && d2 < 260 * 260) {
            gState = 'bite_windup';
            gTimer = agg.biteWindup;
            gTargetX_Q = atkTgt[0];
            gTargetY_Q = atkTgt[1];
            gFace = (atkTgt[0] >> 8) >= (gxQ >> 8) ? 1 : -1;
            events.push({ type: 'honk', angry: false, x: gxQ >> 8, y: gyQ >> 8 });
          } else {
            gState = 'stomp_jump';
            gStompDur = agg.stompDur;
            gStompR = agg.stompR;
            gTimer = gStompDur;
            gTargetX_Q = atkTgt[0];
            gTargetY_Q = atkTgt[1];
            events.push({ type: 'stomp_start', x: atkTgt[0] >> 8, y: atkTgt[1] >> 8 });
          }
        }
      } else if (gState === 'bite_windup') {
        if (gTimer > (agg.biteWindup >> 1)) {
          const atkTgt = nearestRunner(gxQ, gyQ);
          gTargetX_Q = atkTgt[0];
          gTargetY_Q = atkTgt[1];
          gFace = (atkTgt[0] >> 8) >= (gxQ >> 8) ? 1 : -1;
        }
        gTimer--;
        if (gTimer <= 0) {
          const mv = moveTowardQ(gxQ, gyQ, gTargetX_Q, gTargetY_Q, agg.biteSpd);
          gVxQ = mv[0];
          gVyQ = mv[1];
          gState = 'bite_lunge';
          gTimer = agg.biteDur;
          events.push({ type: 'honk', angry: true, x: gxQ >> 8, y: gyQ >> 8 });
        }
      } else if (gState === 'bite_lunge') {
        gxQ += gVxQ;
        gyQ += gVyQ;
        if (gTimer < 8) {
          gVxQ = (gVxQ * 220) >> 8;
          gVyQ = (gVyQ * 220) >> 8;
        }
        const gCl = clampToTrack(gxQ, gyQ, 28, 0);
        gxQ = gCl[0]; gyQ = gCl[1];
        const gw = pushOutOfWrecks(gxQ, gyQ, 20);
        gxQ = gw[0]; gyQ = gw[1];
        gTimer--;
        if (gTimer <= 0) {
          gState = 'patrol';
          gTimer = agg.atkCd;
        }
      } else if (gState === 'stomp_jump') {
        const trackCutoff = gStompDur - C.divFloor(gStompDur * 36, 100);
        if (gTimer > trackCutoff) {
          const atkTgt = nearestRunner(gTargetX_Q, gTargetY_Q);
          gTargetX_Q = C.divFloor(gTargetX_Q * 82 + atkTgt[0] * 18, 100);
          gTargetY_Q = C.divFloor(gTargetY_Q * 82 + atkTgt[1] * 18, 100);
        }
        const halfDur = gStompDur >> 1;
        const halfSq = halfDur * halfDur;
        const prog = gStompDur - gTimer;
        const half = prog - halfDur;
        gZ = Math.max(0, C.divFloor((halfSq - half * half) * 140, halfSq));
        gxQ = C.divFloor(gxQ * 88 + gTargetX_Q * 12, 100);
        gyQ = C.divFloor(gyQ * 88 + gTargetY_Q * 12, 100);
        gTimer--;
        if (gTimer <= 0) {
          gxQ = gTargetX_Q;
          gyQ = gTargetY_Q;
          gZ = 0;
          gState = 'stomp_slam';
          gTimer = 18;
          const slamX = gxQ >> 8, slamY = gyQ >> 8;
          const slamR = gStompR;
          events.push({ type: 'stomp_slam', x: slamX, y: slamY });
          // Mega Stomp smashes crashed space debris wrecks in landing zone!
          for (let wi = wrecks.length - 1; wi >= 0; wi--) {
            const wk = wrecks[wi];
            const wdx = (wk.xQ >> 8) - slamX, wdy = (wk.yQ >> 8) - slamY;
            if (wdx * wdx + wdy * wdy <= (slamR + 2 + wk.r) * (slamR + 2 + wk.r)) {
              events.push({ type: 'wreck_smash', x: wk.xQ >> 8, y: wk.yQ >> 8 });
              wrecks.splice(wi, 1);
            }
          }
          // Check stomp flattening on rival scientists -> OUT / DEAD!
          for (let ri = 0; ri < rivals.length; ri++) {
            const r = rivals[ri];
            if (r.state !== 'alive') continue;
            const rdx = (r.xQ >> 8) - slamX, rdy = (r.yQ >> 8) - slamY;
            if (rdx * rdx + rdy * rdy <= (slamR + 4) * (slamR + 4)) {
              eliminateRival(r, 'stomped');
            }
          }
          // Check stomp shockwave impact on player!
          const sdx = px - slamX, sdy = py - slamY;
          if (!dead && (sdx * sdx + sdy * sdy) <= slamR * slamR) {
            dead = true;
            deathReason = 'stomped';
            events.push({ type: 'caught', reason: 'stomped', x: px, y: py });
          }
        }
      } else if (gState === 'stomp_slam') {
        gZ = 0;
        gTimer--;
        if (gTimer <= 0) {
          gState = 'patrol';
          gTimer = agg.atkCd;
        }
      } else if (gState === 'rage') {
        gZ = 0;
        // Chase enraged target (rival who stole Silver/Golden, OR player!)
        let chaseXQ = pxQ, chaseYQ = pyQ;
        if (gRageTargetId > 0) {
          let foundRival = null;
          for (let ri = 0; ri < rivals.length; ri++) {
            if (rivals[ri].id === gRageTargetId && rivals[ri].state === 'alive') {
              foundRival = rivals[ri];
              break;
            }
          }
          if (foundRival) { chaseXQ = foundRival.xQ; chaseYQ = foundRival.yQ; }
          else { gRageTargetId = -1; }
        }
        const mv = moveTowardQ(gxQ, gyQ, chaseXQ, chaseYQ, agg.rageSpd);
        gxQ += mv[0];
        gyQ += mv[1];
        if (mv[0] < -20) gFace = -1;
        else if (mv[0] > 20) gFace = 1;
        const gCl = clampToTrack(gxQ, gyQ, 28, 0);
        gxQ = gCl[0]; gyQ = gCl[1];
        const gw = pushOutOfWrecks(gxQ, gyQ, 20);
        gxQ = gw[0]; gyQ = gw[1];
        gTimer--;
        if (gTimer <= 0) {
          const chasedPlayer = gRageTargetId === -1;
          gState = 'patrol';
          gTimer = agg.atkCd;
          gRageTargetId = -1;
          if (gRageWasActive && chasedPlayer && !dead) {
            gRageWasActive = false;
            rageEscapes++;
            const baseUnit = TIERS[tierForEggs(eggsCaught)].baseUnits;
            const bonus = baseUnit * config.escapeBonusMult;
            earnedUnits = Math.min(config.runCapUnits, earnedUnits + bonus);
            events.push({ type: 'rage_escape', units: bonus, x: px, y: py });
            if (earnedUnits >= config.runCapUnits) {
              dead = true;
              deathReason = 'golden_cap';
              events.push({ type: 'golden_win', x: px, y: py });
            }
          } else {
            gRageWasActive = false;
          }
        }
      }

      // Goose direct chomp/body collision against BOTH Player AND Rival Scientists!
      if (gState !== 'stomp_jump' && gState !== 'dizzy') {
        const gx = gxQ >> 8, gy = gyQ >> 8;
        const lethalR = (gState === 'bite_lunge' || gState === 'rage') ? agg.atkR : agg.bodyR;
        for (let ri = 0; ri < rivals.length; ri++) {
          const r = rivals[ri];
          if (r.state !== 'alive') continue;
          const rdx = (r.xQ >> 8) - gx, rdy = (r.yQ >> 8) - gy;
          if (rdx * rdx + rdy * rdy < lethalR * lethalR) {
            eliminateRival(r, gState === 'rage' ? 'eaten' : 'bitten');
          }
        }
        if (!dead && pZ < 10) {
          const dx = px - gx, dy = py - gy;
          if (dx * dx + dy * dy < lethalR * lethalR) {
            dead = true;
            deathReason = gState === 'rage' ? 'eaten' : 'bitten';
            events.push({ type: 'caught', reason: deathReason, x: px, y: py });
          }
        }
      }

      // ---- 3. Egg laying & racing (Player vs Rival Scientists!) ----
      if (gState !== 'dizzy') {
        eggSpawnCd--;
        if (eggSpawnCd <= 0) {
          if (config.canSpawnExtraFlight && !extraFlightSpawned && eggsCaught >= 4 && rng.nextInt(0, 99) < 12) {
            extraFlightSpawned = true;
            spawnEgg('extra_flight');
          } else {
            spawnEgg();
          }
          eggSpawnCd = rng.nextInt(54, 88);
        }
      }

      for (let i = eggs.length - 1; i >= 0; i--) {
        const eg = eggs[i];
        eg.life--;
        const ex = eg.xQ >> 8, ey = eg.yQ >> 8;
        const dx = px - ex, dy = py - ey;
        const scoopR = dashTimer > 0 ? 34 : 28;
        if (!dead && (dx * dx + dy * dy) <= scoopR * scoopR) {
          eggs.splice(i, 1);
          if (eg.extraFlight) {
            extraFlights++;
            events.push({ type: 'extra_flight', x: ex, y: ey, extraFlights: extraFlights });
          } else {
            eggsCaught++;
            if (eggsByKind[eg.kind] !== undefined) eggsByKind[eg.kind]++;
            const baseUnit = TIERS[tierForEggs(eggsCaught)].baseUnits;
            const add = baseUnit * eg.mult;
            earnedUnits = Math.min(config.runCapUnits, earnedUnits + add);
            events.push({ type: 'egg_catch', kind: eg.kind, x: ex, y: ey, units: add });
            if (earnedUnits >= config.runCapUnits) {
              dead = true;
              deathReason = 'golden_cap';
              events.push({ type: 'golden_win', x: px, y: py });
            } else if ((eg.kind === 'silver' || eg.kind === 'golden') && gState !== 'dizzy' && gState !== 'stomp_jump') {
              gState = 'rage';
              gTimer = agg.rageDur;
              gRageWasActive = true;
              gRageTargetId = -1;
              events.push({ type: 'rage_start', targetPlayer: true, x: gxQ >> 8, y: gyQ >> 8 });
            }
          }
          continue;
        }
        // Check if an alive rival scientist scoops this egg first! (rivals ignore +1 Extra Flight)
        let stolenByRival = false;
        if (!eg.extraFlight) {
          for (let ri = 0; ri < rivals.length; ri++) {
            const r = rivals[ri];
            if (r.state !== 'alive') continue;
            const rdx = (r.xQ >> 8) - ex, rdy = (r.yQ >> 8) - ey;
            if (rdx * rdx + rdy * rdy <= 24 * 24) {
              eggs.splice(i, 1);
              r.eggsStolen++;
              r.lastStolenKind = eg.kind;
              rivalsStole++;
              stolenByRival = true;
              events.push({ type: 'rival_steal', kind: eg.kind, rivalId: r.id, x: ex, y: ey });
              // Stealing Silver or Golden makes the Goose furiously chase THAT rival!
              if ((eg.kind === 'silver' || eg.kind === 'golden') && gState !== 'dizzy' && gState !== 'stomp_jump') {
                gState = 'rage';
                gTimer = Math.max(120, agg.rageDur - 25);
                gRageWasActive = true;
                gRageTargetId = r.id;
                events.push({ type: 'rage_start', targetPlayer: false, x: gxQ >> 8, y: gyQ >> 8 });
              }
              break;
            }
          }
        }
        if (stolenByRival) continue;
        if (eg.life <= 0) {
          eggs.splice(i, 1);
          events.push({ type: 'egg_expire', x: ex, y: ey });
        }
      }

      // ---- 4. Top-Right Rocket Truck -> Launchpad -> Orbit Hit -> Kessler Satellite Drops & Solid Wrecks ----
      for (let wi = wrecks.length - 1; wi >= 0; wi--) {
        wrecks[wi].life--;
        if (wrecks[wi].life <= 0) wrecks.splice(wi, 1);
      }

      stepBgRocket(chaosLevel);

      for (let i = drops.length - 1; i >= 0; i--) {
        const d = drops[i];
        if (d.warnTicks > 0) {
          d.warnTicks--;
          if (d.warnTicks === 0) {
            d.slamTicks = 18;
            const dx0 = d.xQ >> 8, dy0 = d.yQ >> 8;
            events.push({ type: 'junk_slam', x: dx0, y: dy0 });
            // Did it bonk the Goose?!
            const gdx = (gxQ >> 8) - dx0, gdy = (gyQ >> 8) - dy0;
            if (gState !== 'stomp_jump' && (gdx * gdx + gdy * gdy) <= ((d.r + 24) * (d.r + 24))) {
              gState = 'dizzy';
              gTimer = GOOSE_KO_TICKS;
              gRageWasActive = false;
              gRageTargetId = -1;
              gooseBonks++;
              events.push({ type: 'goose_bonk', x: gxQ >> 8, y: gyQ >> 8 });
              spawnEgg('golden', gxQ + 54 * Q, gyQ + 28 * Q);
            }
            // Did it bonk any rival scientist?
            for (let ri = 0; ri < rivals.length; ri++) {
              const r = rivals[ri];
              if (r.state !== 'alive') continue;
              const rdx = (r.xQ >> 8) - dx0, rdy = (r.yQ >> 8) - dy0;
              if (rdx * rdx + rdy * rdy <= (d.r + 2) * (d.r + 2)) {
                eliminateRival(r, 'falling_junk');
              }
            }
            // Did it hit the player?
            const pdx = px - dx0, pdy = py - dy0;
            if (!dead && (pdx * pdx + pdy * pdy) <= ((d.r - 6) * (d.r - 6))) {
              dead = true;
              deathReason = 'falling_junk';
              events.push({ type: 'caught', reason: 'falling_junk', x: px, y: py });
            }
            if (wrecks.length >= MAX_WRECKS) wrecks.shift();
            wrecks.push({
              id: nextId++,
              xQ: d.xQ,
              yQ: d.yQ,
              r: WRECK_R,
              variant: d.variant,
              rotQ: d.rotQ,
              life: WRECK_LIFE,
              maxLife: WRECK_LIFE,
            });
            // Immediately resolve grounded runners out of newly-landed wreck so no frame ends overlapped!
            if (!dead && pZ < 10) {
              const pw2 = pushOutOfWrecks(pxQ, pyQ, PLAYER_R);
              const cl2 = clampToTrack(pw2[0], pw2[1], PLAYER_R, PLAYER_R);
              pxQ = cl2[0]; pyQ = cl2[1];
            }
            for (let ri = 0; ri < rivals.length; ri++) {
              const r = rivals[ri];
              if (r.state !== 'alive') continue;
              const rw2 = pushOutOfWrecks(r.xQ, r.yQ, PLAYER_R);
              const rcl2 = clampToTrack(rw2[0], rw2[1], PLAYER_R, PLAYER_R);
              r.xQ = rcl2[0]; r.yQ = rcl2[1];
            }
          }
        } else {
          d.slamTicks--;
          if (d.slamTicks <= 0) drops.splice(i, 1);
        }
      }

      if (!dead && tick >= config.maxTicks) {
        dead = true;
        deathReason = 'max_time';
        events.push({ type: 'timeout', x: pxQ >> 8, y: pyQ >> 8 });
      }

      // Rolling deterministic checksum (covers player, Goose, rivals, rocket launches, chaos & earnings!)
      if ((tick & 7) === 0 || dead) {
        checksum = C.hashMix(checksum, pxQ);
        checksum = C.hashMix(checksum, pyQ);
        checksum = C.hashMix(checksum, gxQ);
        checksum = C.hashMix(checksum, gyQ);
        checksum = C.hashMix(checksum, earnedUnits);
        const r0 = rivals.length > 0 ? (rivals[0].xQ ^ rivals[0].yQ) : 0;
        checksum = C.hashMix(checksum, r0 ^ (rivalsEliminated << 16) ^ (rivalsStole << 8) ^ (rocketLaunches << 4) ^ (chaosLevel << 24) ^ (extraFlights & 3) ^ (stamina << 18));
      }

      return !dead;
    }

    function getTape() {
      return {
        seed: seed >>> 0,
        endTick: tick,
        canSpawnExtraFlight: Boolean(config.canSpawnExtraFlight),
        tape: tape.slice(),
      };
    }

    function snapshot() {
      const cPct = computeChaosPct();
      const cLvl = computeChaosLevel(cPct);
      const tIdx = tierForEggs(eggsCaught);
      return {
        W, H, CX, CY, OUTER_RX, OUTER_RY, NEST_RX, NEST_RY, PAD_X, PAD_Y, DISH_X, DISH_Y,
        tick, eggsCaught, eggsByKind: Object.assign({}, eggsByKind),
        extraFlights, gooseBonks, rageEscapes, rivalsEliminated, rivalsStole, rocketLaunches,
        tierIdx: tIdx, tier: TIERS[tIdx], baseUnit: TIERS[tIdx].baseUnits,
        chaosPct: cPct, chaosLevel: cLvl, nightTicks, dishLutAng, inDishBoost,
        earnedUnits, runCapUnits: config.runCapUnits,
        px: pxQ / Q, py: pyQ / Q, pZ, pFace, pDirAngle,
        dashTimer, dashCd, dashMaxCd: DASH_CD,
        stamina, staminaMax: SPRINT_MAX, jumpStaminaCost: JUMP_STAMINA_COST, sprinting, sprintRecovering,
        gx: gxQ / Q, gy: gyQ / Q, gFace, gState, gTimer, gStompDur, gStompR, gKoMaxTicks: GOOSE_KO_TICKS, aggTier: computeAggTier(), gZ,
        gTargetX: gTargetX_Q / Q, gTargetY: gTargetY_Q / Q,
        dead, deathReason, checksum,
        bgRocket, rivals, eggs, drops, wrecks, events,
      };
    }

    return { step, snapshot, getTape };
  }

  // Authoritative canonical replay verifier (exact mirror of Python scramble_sim.py)
  function replayScrambleTape(seed, config, endTick, tape) {
    const t0 = typeof performance !== 'undefined' ? performance.now() : Date.now();
    if (!validateSeed(seed)) {
      return { valid: false, error: 'bad_seed' };
    }
    const cv = validateConfig(config);
    if (!cv.ok) {
      return { valid: false, error: cv.error };
    }
    const cfg = cv.config;
    if (typeof endTick !== 'number' || !Number.isInteger(endTick) || endTick <= 0 || endTick > cfg.maxTicks) {
      return { valid: false, error: 'bad_end_tick' };
    }
    if (!Array.isArray(tape) || (tape.length & 1) !== 0 || tape.length > endTick * 2) {
      return { valid: false, error: 'bad_tape_shape' };
    }
    // Pre-validate strict canonical RLE before simulating: positive deltas within endTick, valid dir 0..16, strictly changing inputs
    let preTick = 0;
    let prevInp = 0;
    for (let pi = 0; pi < tape.length; pi += 2) {
      const dt = tape[pi];
      const v = tape[pi + 1];
      if (typeof dt !== 'number' || !Number.isInteger(dt) || dt <= 0) {
        return { valid: false, error: 'bad_delta_tick' };
      }
      preTick += dt;
      if (preTick > endTick) {
        return { valid: false, error: 'tape_past_end' };
      }
      if (typeof v !== 'number' || !Number.isInteger(v) || v < 0 || v > 127 || (v & 31) > 16) {
        return { valid: false, error: 'bad_input_byte' };
      }
      if (v === prevInp) {
        return { valid: false, error: 'non_canonical_rle' };
      }
      prevInp = v;
    }
    const sim = createScrambleSim(seed, cfg);
    let idx = 0;
    let curInput = 0;
    let nextChangeTick = tape.length >= 2 ? tape[0] : (endTick + 1);
    for (let tk = 1; tk <= endTick; tk++) {
      while (idx < tape.length && tk === nextChangeTick) {
        curInput = tape[idx + 1];
        idx += 2;
        if (idx < tape.length) {
          nextChangeTick += tape[idx];
        } else {
          nextChangeTick = endTick + 1;
        }
      }
      sim.step(curInput);
      if (sim.snapshot().dead) break;
    }
    const s = sim.snapshot();
    const t1 = typeof performance !== 'undefined' ? performance.now() : Date.now();
    if (!s.dead) {
      return { valid: false, error: 'non_terminal_tape' };
    }
    if (s.tick !== endTick || idx !== tape.length) {
      return { valid: false, error: 'non_canonical_end_tick' };
    }
    return {
      valid: true,
      eggsCaught: s.eggsCaught,
      eggsByKind: Object.assign({}, s.eggsByKind),
      extraFlights: s.extraFlights,
      gooseBonks: s.gooseBonks,
      rageEscapes: s.rageEscapes,
      rivalsEliminated: s.rivalsEliminated,
      rivalsStole: s.rivalsStole,
      rocketLaunches: s.rocketLaunches,
      earnedUnits: s.earnedUnits,
      endTick: s.tick,
      dead: s.dead,
      deathReason: s.deathReason,
      checksum: s.checksum >>> 0,
      replayMs: +(t1 - t0).toFixed(2),
    };
  }

  const api = {
    W, H, CX, CY, OUTER_RX, OUTER_RY, NEST_RX, NEST_RY, PAD_X, PAD_Y, DISH_X, DISH_Y, MAX_TICKS, GOOSE_KO_TICKS, JUMP_STAMINA_COST,
    TIERS, AGG_TIERS, EGG_TIERS, DEFAULT_CONFIG, tierForEggs, tierForUnits, validateSeed, validateConfig,
    createScrambleSim, replayScrambleTape,
  };
  if (typeof module !== 'undefined' && module.exports) module.exports = api;
  root.GOOSE_SCRAMBLE_ENGINE = api;
})(typeof globalThis !== 'undefined' ? globalThis : window);
