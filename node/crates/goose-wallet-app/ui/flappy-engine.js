/* Flappy Goose: Campus Escape — Pure 60Hz Fixed-Point Integer Simulation
   Zero DOM / zero network / zero floats in physics so JS client & Python server replay bit-for-bit. */
(function (root) {
  'use strict';

  const C = typeof module !== 'undefined' && module.exports
    ? require('./arcade-common.js')
    : root.GOOSE_ARCADE;

  const Q = C.Q; // 256 subpixels/px
  const W = 704, H = 594;
  const GROUND_Y = 518;
  const GOOSE_X = 186;
  const GOOSE_R = 14;          // forgiving torso circle radius (px)
  const MAX_TICKS = 10800;     // 180s max verified flight
  const FLAP_DEBOUNCE = 5;     // min ticks between flaps (~83ms)

  // Q8 per-tick physics constants (60 ticks/sec)
  const GRAVITY_Q = 104;       // ~1462 px/s^2
  const FLAP_VY_Q = -1760;     // ~-412 px/s upward impulse (~62px crisp hop)
  const MAX_VY_Q = 2400;       // ~562 px/s terminal fall
  const CEIL_Y_Q = 22 * Q;
  const GROUND_Y_Q = (GROUND_Y - GOOSE_R) * Q;

  // Frozen 6-tier difficulty & coin escalation schedule (server-rolled session ceiling enforces exact Nest Sneak 0.21 G EV / 1.5% 1.00 G parity!)
  const TIERS = Object.freeze([
    Object.freeze({ id: 'white',    label: 'White Goose Egg',    minGate: 0,  coinUnits: 200000,  range: '0.01 – 0.14 GOOSE', pct: '52%' }),
    Object.freeze({ id: 'brown',    label: 'Brown Goose Egg',    minGate: 15, coinUnits: 400000,  range: '0.15 – 0.30 GOOSE', pct: '28%' }),
    Object.freeze({ id: 'speckled', label: 'Speckled Goose Egg', minGate: 30, coinUnits: 800000,  range: '0.31 – 0.49 GOOSE', pct: '11%' }),
    Object.freeze({ id: 'bronze',   label: 'Bronze Goose Egg',   minGate: 45, coinUnits: 1400000, range: '0.50 – 0.69 GOOSE', pct: '5%' }),
    Object.freeze({ id: 'silver',   label: 'Silver Goose Egg',   minGate: 60, coinUnits: 2200000, range: '0.70 – 0.90 GOOSE', pct: '2.5%' }),
    Object.freeze({ id: 'golden',   label: 'Golden Goose Egg',   minGate: 75, coinUnits: 3500000, range: '1.00 GOOSE',        pct: '1.5%' }),
  ]);

  function tierForGate(g) {
    for (let i = TIERS.length - 1; i >= 0; i--) {
      if (g >= TIERS[i].minGate) return i;
    }
    return 0;
  }

  function tierForUnits(u) {
    if (u >= 100000000) return 'golden'; // exact 1.00 GOOSE only (matches Nest Sneak payout.py!)
    if (u >= 70000000) return 'silver';
    if (u >= 50000000) return 'bronze';
    if (u >= 31000000) return 'speckled';
    if (u >= 15000000) return 'brown';
    return 'white';
  }

  const ENGINE_VERSION = 2;
  const BONUS_MULT = Object.freeze({ speckled: 2, bronze: 3, silver: 4, golden: 5 });

  const DEFAULT_CONFIG = Object.freeze({
    runCapUnits: 100000000,    // server-pinned run/session remaining cap (0.01..1.00 GOOSE)
    startBasketUnits: 0,       // existing Nest balance at flight start (0..0.99 GOOSE) so campus chaos escalates continuously toward 1.00 G!
    canSpawnExtraFlight: false,// true only when player starts below 3 free flights AND hasn't claimed one this session
    maxTicks: MAX_TICKS,
    engineVersion: ENGINE_VERSION,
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
    const maxTicks = cfg.maxTicks === undefined ? DEFAULT_CONFIG.maxTicks : cfg.maxTicks;
    const engineVersion = cfg.engineVersion === undefined ? DEFAULT_CONFIG.engineVersion : cfg.engineVersion;
    if (typeof runCapUnits !== 'number' || !Number.isInteger(runCapUnits) || runCapUnits < 1 || runCapUnits > 100000000) {
      return { ok: false, error: 'bad_run_cap' };
    }
    if (typeof startBasketUnits !== 'number' || !Number.isInteger(startBasketUnits) || startBasketUnits < 0 || startBasketUnits > 99999999) {
      return { ok: false, error: 'bad_start_basket' };
    }
    if (typeof canSpawnExtraFlight !== 'boolean') {
      return { ok: false, error: 'bad_extra_flight_flag' };
    }
    if (typeof maxTicks !== 'number' || !Number.isInteger(maxTicks) || maxTicks < 1 || maxTicks > MAX_TICKS) {
      return { ok: false, error: 'bad_max_ticks' };
    }
    if (typeof engineVersion !== 'number' || !Number.isInteger(engineVersion) || (engineVersion !== 1 && engineVersion !== 2)) {
      return { ok: false, error: 'bad_engine_version' };
    }
    return { ok: true, config: Object.freeze({ runCapUnits, startBasketUnits, canSpawnExtraFlight, maxTicks, engineVersion }) };
  }

  function createFlappySim(seed, cfg) {
    if (!validateSeed(seed)) throw new TypeError('invalid_seed');
    const cv = validateConfig(cfg);
    if (!cv.ok) throw new TypeError(cv.error);
    const config = cv.config;
    const rng = C.createRng(seed);

    let tick = 0;
    let xQ = GOOSE_X * Q; // dynamic X so sweeping satellite dish can push goose forward or backward!
    let vxQ = 0;
    let yQ = 250 * Q;
    let vyQ = 0;
    let lastFlapTick = -99;
    let nextGateX_Q = 580 * Q;
    let gateIdx = 0;
    let lastDishGateIdx = -99; // prevents back-to-back satellite dishes!
    let lastBldgKind = '';     // prevents consecutive duplicate buildings!
    let prevGapCenter = 255;

    let score = 0;       // gates cleared
    let lastTierIdx = 0; // tracks live Nest Sneak tier milestones (0..5)
    let coins = 0;
    let bonusEggs = 0;
    const eggsByKind = { speckled: 0, bronze: 0, silver: 0, golden: 0 };
    let extraFlights = 0;
    let stolenBySci = 0;
    let rocketRides = 0;
    let extraFlightSpawned = false;
    let streak = 0;
    let bestStreak = 0;
    let earnedUnits = 0;
    let dead = false;
    let deathReason = '';
    let checksum = (0x811c9dc5 ^ (seed >>> 0)) >>> 0;

    // Active entities (all integer Q8 coordinates)
    const gates = [];      // { id, xQ, w, gapY, gapH, baseGapY, bobAmp, bobPhase, bobSpeed, passed, topKind, bldgKind, skinIdx }
    const pickups = [];    // { id, xQ, yQ, kind, bonus, collected }
    const junk = [];       // { id, xQ, yQ, vxQ, vyQ, gQ, r, warnTicks, variant, rotQ, rotV, active }
    const roadSci = [];    // { id, xQ, dir, koTicks, dodgeTicks, puntCd, skinIdx, airborne }
    const flyingSci = [];  // { id, roadIdx, xQ, yQ, vxQ, vyQ, gQ, rotQ, rotV, skinIdx }
    const events = [];     // visual/audio events emitted on the latest step (ignored by verifier)
    const flapTicks = [];  // absolute tick indices where flap was applied

    let nextEntityId = 1;

    // Seed 3 deterministic campus road scientists jogging along the road
    for (let i = 0; i < 3; i++) {
      roadSci.push({
        id: nextEntityId++,
        xQ: (110 + i * 195 + rng.nextInt(-30, 30)) * Q,
        dir: i % 2 === 0 ? 1 : -1,
        koTicks: 0,
        dodgeTicks: 0,
        puntCd: 0,
        skinIdx: i % 4,
        airborne: false,
      });
    }

    // Background Rocket Truck & Launchpad cycle (deterministic from seed!)
    // Truck drives LEFT -> RIGHT along the campus road (may punt road scientists into the sky!),
    // pulls up to the launchpad, hoists rocket upright, drives off right, and rocket fires into orbit!
    const PAD_X = 562;
    const bgRocket = {
      state: 'wait',      // wait | driving | hoisting | ignite | launching
      timer: 42,          // first truck drives in from the left right away (~0.7s into flight!)
      stateDur: 118,      // duration of active driving/hoisting/ignite phase for smooth interpolation
      truckX: -72,
      bedAngleQ: 123,     // ~0.48 rad * 256
      hasRocketOnTruck: true,
      rocketOnPad: false,
      rocketY: GROUND_Y - 10,
      rocketVy: 0,
      aimSun: false,      // ~28% deterministic daytime launch splits the Sun -> instant Kessler Midnight!
      canBlastGate: false,// rare lucky break (max 2 gate blasts per run)
    };
    let sunKoTicks = 0;   // >0 forces instant Kessler Midnight after the rocket splits the Sun!
    let junkBlastsUsed = 0; // cap upper gate clears at 2 per run so High Chaos never becomes an empty highway
    let roofBonksUsed = 0;  // cap rooftop scientist KOs at 2 per run

    function computeChaosPct() {
      const nestTotal = Math.min(100000000, config.startBasketUnits + earnedUnits);
      const nestPct = C.divFloor(nestTotal, 1000000);
      const gatePct = C.divFloor(score * 100, 80);
      return Math.min(100, Math.max(nestPct, gatePct));
    }
    function computeChaosLevel(pct) {
      return pct >= 85 ? 3 : pct >= 60 ? 2 : pct >= 30 ? 1 : 0;
    }
    let lastChaosLevel = computeChaosLevel(computeChaosPct());

    function scrollSpeedQ(chaosLvl) {
      // Smooth difficulty ramp across all 6 tiers (Gates 0 -> 82) + extra urgency as Nest approaches 1.00 G!
      const step = Math.min(82, score);
      const chaosSpd = chaosLvl >= 3 ? 136 : chaosLvl === 2 ? 78 : chaosLvl === 1 ? 32 : 0;
      return (746 + C.divFloor(step * 796, 82) + chaosSpd) | 0;
    }

    function spawnGate(chaosLvl) {
      gateIdx++;
      const gTier = tierForGate(gateIdx);
      const chaosSqueeze = chaosLvl >= 3 ? 14 : chaosLvl === 2 ? 8 : chaosLvl === 1 ? 3 : 0;
      // Corridor gap tightens from 176px (White) down to 116px at Panic/Golden (always passable, genuinely tense!)
      const gapH = Math.max(116, 176 - C.divFloor(Math.min(78, gateIdx) * 48, 78) - chaosSqueeze) | 0;
      const minCenter = 88 + (gapH >> 1);
      const maxCenter = GROUND_Y - 76 - (gapH >> 1);
      // Keep consecutive vertical delta reachable even at Golden turbo speed!
      const maxStep = gateIdx <= 4 ? 76 : (gateIdx >= 42 ? 96 : 116);
      const lo = Math.max(minCenter, prevGapCenter - maxStep);
      const hi = Math.min(maxCenter, prevGapCenter + maxStep);
      const gapY = rng.nextInt(lo, hi);
      prevGapCenter = gapY;

      // Scientist telescopic net bobbing ramps smoothly across the 6 Egg Tiers
      const bobMin = 10 + gTier * 4;  // 10..30px
      const bobMax = 16 + gTier * 5;  // 16..41px
      const bobAmp = rng.nextInt(bobMin, bobMax);
      const bobPhase = rng.nextInt(0, 255);
      const bobSpeed = gTier <= 0 ? 2 : gTier <= 2 ? rng.nextInt(2, 3) : gTier <= 4 ? rng.nextInt(3, 4) : rng.nextInt(4, 5);

      // Authentic wallet rooftop buildings ('lab' | 'obs' | 'dish') — rocket launchpad stays exclusively in the background!
      // Satellite dishes appear randomly (~38%) with at least 2 other buildings between dishes, and NO building repeats back-to-back.
      let bldgKind;
      if (gateIdx >= 2 && (gateIdx - lastDishGateIdx) >= 3 && rng.nextInt(0, 99) < 38) {
        bldgKind = 'dish';
        lastDishGateIdx = gateIdx;
      } else if (config.engineVersion >= 2 && lastBldgKind === 'lab') {
        bldgKind = 'obs';
      } else if (config.engineVersion >= 2 && lastBldgKind === 'obs') {
        bldgKind = 'lab';
      } else {
        bldgKind = rng.nextInt(0, 1) === 0 ? 'lab' : 'obs';
      }
      lastBldgKind = bldgKind;
      const dishPhaseQ = rng.nextInt(0, 16383);
      const dishSpeedQ = rng.nextInt(14, 22); // slow Nest Sneak radar pan (~0.32..0.50 rad/sec left <-> right)
      const dishAngInitQ = (C.sinQ((dishPhaseQ >> 6) & 255) * 145) >> 8;
      const paceAmp = bldgKind === 'lab' ? rng.nextInt(18, 28)
        : bldgKind === 'obs' ? rng.nextInt(12, 18)
        : rng.nextInt(10, 14);
      const pacePhase = rng.nextInt(0, 255);
      const paceSpeed = gTier <= 1 ? rng.nextInt(2, 3) : gTier <= 3 ? rng.nextInt(3, 4) : rng.nextInt(4, 5);

      // Single floating Kessler space junk piece tracking the corridor ceiling (so low gates really dip below the tan horizon!)
      // (Goose can fly either BELOW it for the main coin line OR ABOVE it when space allows!)
      const junkBaseY = Math.max(44, Math.min(268, gapY - (gapH >> 1) - rng.nextInt(14, 48)));
      const junkBobAmp = rng.nextInt(8 + gTier * 2, 14 + gTier * 2);
      const junkBobPhase = rng.nextInt(0, 255);
      const junkBobSpeed = gTier <= 2 ? rng.nextInt(2, 3) : rng.nextInt(3, 4);

      const gxQ = nextGateX_Q;
      const g = {
        id: nextEntityId++,
        idx: gateIdx,
        xQ: gxQ,
        w: 62,
        gapY: gapY,
        baseGapY: gapY,
        gapH: gapH,
        junkBaseY: junkBaseY,
        junkY: junkBaseY,
        junkBobAmp: junkBobAmp,
        junkBobPhase: junkBobPhase,
        junkBobSpeed: junkBobSpeed,
        junkKo: false,
        bobAmp: bobAmp,
        bobPhase: bobPhase,
        bobSpeed: bobSpeed,
        bobOffY: 0,
        paceAmp: paceAmp,
        pacePhase: pacePhase,
        paceSpeed: paceSpeed,
        sciOffX: 0,
        sciDir: 1,
        sciKo: false,
        dishPhaseQ: dishPhaseQ,
        dishSpeedQ: dishSpeedQ,
        dishAngQ: dishAngInitQ, // integer angle in 1/256 radians (-145..+145 => ~-0.57..+0.57 rad)
        passed: false,
        topKind: rng.nextInt(0, 2),
        bldgKind: bldgKind,
        skinIdx: rng.nextInt(0, 3),
        debrisSeed: rng.nextInt(0, 9999),
      };
      gates.push(g);

      // Compute the ACTUAL open corridor midpoint between floating space junk and bobbing scientist net!
      const initMinClear = Math.max(112, gapH - 10);
      const initBotTop = Math.max(junkBaseY + initMinClear, gapY + (gapH >> 1));
      const corridorMid = (junkBaseY + 14 + initBotTop) >> 1;
      const safeCoinLo = junkBaseY + 36;
      const safeCoinHi = Math.max(safeCoinLo, initBotTop - Math.max(24, bobAmp + 10));
      const coinY = rng.nextInt(safeCoinLo, safeCoinHi);

      // Guaranteed GOOSE coin distributed across the safe open corridor (including low dips below the tan line!)
      pickups.push({
        id: nextEntityId++,
        gateIdx: gateIdx,
        xQ: gxQ,
        yQ: coinY * Q,
        kind: 'coin',
        bonus: false,
        collected: false,
      });

      // Every 3rd gate (from gate 3+): place a risky Bonus Egg (Speckled 2x, Bronze 3x, Silver 4x, Golden 5x)
      if (gateIdx >= 3 && (gateIdx % 3 === 0)) {
        const tierRoll = rng.nextInt(0, 99);
        const eggKind = tierRoll < 12 ? 'golden' : tierRoll < 34 ? 'silver' : tierRoll < 64 ? 'bronze' : 'speckled';
        const overTop = junkBaseY >= 105 && rng.nextInt(0, 99) < 35;
        let riskyY;
        if (overTop) {
          riskyY = Math.max(42, junkBaseY - 56);
        } else if (rng.nextInt(0, 99) < 62) {
          // Tempting low swoop below the tan horizon line between buildings!
          riskyY = rng.nextInt(296, GROUND_Y - 76);
        } else {
          riskyY = Math.max(58, Math.min(GROUND_Y - 76, corridorMid + (rng.nextInt(0, 1) ? 1 : -1) * ((gapH >> 1) - 22)));
        }
        pickups.push({
          id: nextEntityId++,
          gateIdx: gateIdx,
          xQ: overTop ? gxQ : (gxQ + 116 * Q),
          yQ: riskyY * Q,
          kind: eggKind,
          bonus: true,
          collected: false,
        });
      } else if (config.canSpawnExtraFlight && !extraFlightSpawned && gateIdx >= 6 && rng.nextInt(0, 99) < 8) {
        // Rare Winged +1 Extra Flight medallion (only spawns when below 3 free flights & not yet used this session, max 1!)
        extraFlightSpawned = true;
        const efY = Math.max(66, Math.min(GROUND_Y - 96, corridorMid + (rng.nextInt(0, 1) ? -38 : 48)));
        pickups.push({
          id: nextEntityId++,
          gateIdx: gateIdx,
          xQ: gxQ + 118 * Q,
          yQ: efY * Q,
          kind: 'extra_flight',
          bonus: false,
          extraFlight: true,
          collected: false,
        });
      } else if (rng.nextInt(0, 99) < 45) {
        // Between-gate coin — frequently dips into the lower tan sky to reward swooping!
        const midY = rng.nextInt(0, 99) < 55
          ? rng.nextInt(296, GROUND_Y - 92)
          : Math.max(76, Math.min(GROUND_Y - 92, corridorMid + rng.nextInt(-48, 68)));
        pickups.push({
          id: nextEntityId++,
          gateIdx: gateIdx,
          xQ: gxQ + 122 * Q,
          yQ: midY * Q,
          kind: 'coin',
          bonus: false,
          collected: false,
        });
      }

      // Spacing between gates stays fair as speed scales up (278px White -> 244px mid -> 256px Golden turbo)
      const spacingPx = gateIdx <= 30
        ? Math.max(244, 278 - C.divFloor(gateIdx * 34, 30))
        : Math.min(262, 244 + C.divFloor((gateIdx - 30) * 18, 45));
      nextGateX_Q = gxQ + spacingPx * Q;
    }

    function spawnKnockedOutJunk(spdQ, chaosLvl) {
      // Rooftop drops are rare lucky breaks (capped at 2/run & dropping sharply at High Chaos); Goose-lane drops stay rare & telegraphed!
      const tierIdx = tierForGate(score);
      const gooseChance = score < 15 ? 0 : (2 + tierIdx * 2); // 0% in White tier, 4% Brown -> 12% Golden
      const roofCutoff = chaosLvl >= 2 ? 6 : chaosLvl === 1 ? 14 : 22;
      const randomCutoff = 100 - gooseChance;
      const roll = rng.nextInt(0, 99);
      const gQ = 24;
      const vy0Q = 500;

      if (roofBonksUsed < 2 && roll < roofCutoff) {
        const warnTicks = 38;
        const fallTicks = 54;
        const totalTicks = warnTicks + fallTicks;
        let chosen = null;
        for (let i = 0; i < gates.length; i++) {
          const g = gates[i];
          if (g.sciKo) continue;
          const predX = (g.xQ - spdQ * totalTicks) >> 8;
          if (predX >= GOOSE_X + 120 && predX <= W - 40) {
            chosen = g;
            break;
          }
        }
        if (chosen) {
          const predGateXQ = chosen.xQ - spdQ * totalTicks;
          const predPhase = (chosen.pacePhase + chosen.paceSpeed * totalTicks) & 255;
          const spreadPx = rng.nextInt(-34, 34); // natural inaccuracy so even aimed drops can narrowly miss!
          const rawNetXQ = predGateXQ + (((C.sinQ(predPhase) * chosen.paceAmp) >> 8) + spreadPx) * Q;
          const predNetXQ = Math.max((GOOSE_X + 115) * Q, Math.min((W - 36) * Q, rawNetXQ));
          const startXQ = Math.min((W - 28) * Q, Math.max((GOOSE_X + 145) * Q, predNetXQ + 44 * Q));
          const vxQ = C.divFloor(predNetXQ - startXQ, fallTicks);
          junk.push({
            id: nextEntityId++,
            xQ: startXQ | 0,
            yQ: 24 * Q,
            vxQ: Math.max(-780, Math.min(260, vxQ)),
            vyQ: vy0Q,
            gQ: gQ,
            r: 15,
            warnTicks: warnTicks,
            variant: rng.nextInt(0, 2),
            rotQ: rng.nextInt(0, 255),
            rotV: rng.nextInt(4, 7) * (rng.nextInt(0, 1) ? 1 : -1),
            active: true,
          });
          events.push({ type: 'radar', x: startXQ >> 8 });
          return;
        }
      }

      if (roll < randomCutoff) {
        // Random open-sky campus drop — naturally misses rooftops most of the time!
        const targetX = rng.nextInt(GOOSE_X + 290, W - 26);
        junk.push({
          id: nextEntityId++,
          xQ: targetX * Q,
          yQ: 24 * Q,
          vxQ: -((spdQ >> 3) + rng.nextInt(80, 210)),
          vyQ: rng.nextInt(480, 640),
          gQ: gQ,
          r: 15,
          warnTicks: 42,
          variant: rng.nextInt(0, 2),
          rotQ: rng.nextInt(0, 255),
          rotV: rng.nextInt(3, 6) * (rng.nextInt(0, 1) ? 1 : -1),
          active: true,
        });
        events.push({ type: 'radar', x: targetX });
        return;
      }

      // Rare (2% White -> 12% Golden after Gate 10): telegraphed debris streaks across the Goose's mid-air flight lane!
      const targetX = rng.nextInt(GOOSE_X + 125, GOOSE_X + 260);
      junk.push({
        id: nextEntityId++,
        xQ: targetX * Q,
        yQ: 24 * Q,
        vxQ: -((spdQ >> 2) + rng.nextInt(150, 240)),
        vyQ: rng.nextInt(380, 500),
        gQ: gQ,
        r: 15,
        warnTicks: 58,
        variant: rng.nextInt(0, 2),
        rotQ: rng.nextInt(0, 255),
        rotV: rng.nextInt(4, 7) * (rng.nextInt(0, 1) ? 1 : -1),
        active: true,
      });
      events.push({ type: 'radar', x: targetX });
    }

    function stepBgRocket(spdQ, chaosLevel) {
      if (bgRocket.state === 'wait') {
        bgRocket.timer--;
        if (bgRocket.timer <= 0) {
          const driveDur = chaosLevel >= 3 ? 62 : chaosLevel === 2 ? 78 : chaosLevel === 1 ? 96 : 118;
          bgRocket.state = 'driving';
          bgRocket.stateDur = driveDur;
          bgRocket.timer = driveDur;
          bgRocket.truckX = -72;
          bgRocket.bedAngleQ = 123; // 0.48 rad
          bgRocket.hasRocketOnTruck = true;
          bgRocket.rocketOnPad = false;
        }
      } else if (bgRocket.state === 'driving') {
        bgRocket.timer--;
        const prog = bgRocket.stateDur - bgRocket.timer;
        bgRocket.truckX = -72 + C.divFloor((582 + 72) * prog, bgRocket.stateDur);

        // Check if the truck's front bumper meets any road scientist (20%..38% hit chance escalating with chaos!)
        // When punted into the sky: 85% non-lethal (yoink loot or rocket ride); 15% block/hit the Goose!
        const bumperX = bgRocket.truckX + 26;
        const puntChance = 20 + chaosLevel * 6;
        for (let si = 0; si < roadSci.length; si++) {
          const rs = roadSci[si];
          if (rs.airborne || rs.koTicks > 0 || rs.puntCd > 0) continue;
          const sx = rs.xQ >> 8;
          if (Math.abs(sx - bumperX) <= 18) {
            rs.puntCd = 55;
            if (rng.nextInt(0, 99) < puntChance) {
              rs.airborne = true;
              // Fair flying-scientist rules:
              // - At 0.70+ GOOSE Nest total: 100% non-lethal (yoink sky loot or rocket ride only — zero late-game pop-up deaths!).
              // - Below 0.70 GOOSE: only allowed when punted well AHEAD of the Goose (sx >= GOOSE_X + 130),
              //   and scaled by 300/puntChance so Chaos only adds loot-yoinkers & rocket-riders, never extra lethal pop-ups!
              const liveNestUnits = Math.min(100000000, config.startBasketUnits + earnedUnits);
              const canBeLethal = liveNestUnits < 70000000 && sx >= (GOOSE_X + 130);
              const lethalCutoff = C.divFloor(300, puntChance);
              const aimGoose = canBeLethal && (rng.nextInt(0, 99) < lethalCutoff);
              const gFlyQ = 34;
              const startYQ = (GROUND_Y + 24) * Q;
              let vxFlyQ, vyFlyQ;
              let aimRocket = false;
              if (aimGoose) {
                const targetX = GOOSE_X + rng.nextInt(36, 128);
                vxFlyQ = Math.max(-920, Math.min(480, C.divFloor((targetX - sx) * Q, 54)));
                vyFlyQ = -rng.nextInt(2050, 2550);
              } else {
                // Chance to land right on a live floating spent rocket stage (topKind === 1) and ride it forward!
                let targetRocket = null;
                let rocketFlightT = 0;
                let bestRocketScore = -999999;
                for (let gi = 0; gi < gates.length; gi++) {
                  const g = gates[gi];
                  if (g.junkKo || g.topKind !== 1) continue;
                  for (let ti = 0; ti < 2; ti++) {
                    const tf = ti === 0 ? 58 : 38;
                    const predGxQ = g.xQ - spdQ * tf;
                    const predGx = predGxQ >> 8;
                    if (predGx >= 115 && predGx <= W - 195) {
                      const vxCand = C.divFloor(predGxQ - rs.xQ, tf);
                      if (vxCand >= -860 && vxCand <= 1080) {
                        const prio = (ti === 0 ? 200 : 120) - Math.abs(predGx - sx);
                        if (prio > bestRocketScore) {
                          bestRocketScore = prio;
                          targetRocket = g;
                          rocketFlightT = tf;
                        }
                      }
                    }
                  }
                }
                if (targetRocket && rng.nextInt(0, 99) < 35) {
                  aimRocket = true;
                  const predGxQ = targetRocket.xQ - spdQ * rocketFlightT;
                  const predPhase = (targetRocket.junkBobPhase + targetRocket.junkBobSpeed * rocketFlightT) & 255;
                  const predJunkY = Math.max(36, targetRocket.junkBaseY + ((C.sinQ(predPhase) * targetRocket.junkBobAmp) >> 8));
                  const dyQ = ((predJunkY - 6) * Q) - startYQ;
                  const gravSumQ = C.divFloor(gFlyQ * rocketFlightT * (rocketFlightT + 1), 2);
                  vxFlyQ = Math.max(-900, Math.min(1150, C.divFloor(predGxQ - rs.xQ, rocketFlightT)));
                  vyFlyQ = Math.max(-4100, Math.min(-1450, C.divFloor(dyQ - gravSumQ, rocketFlightT)));
                } else {
                  // YOINK mode: target an upcoming uncollected coin, metallic egg, or +1 Extra Flight!
                  const tFlight = 36;
                  let targetP = null;
                  let bestScore = -999999;
                  for (let pi = 0; pi < pickups.length; pi++) {
                    const p = pickups[pi];
                    if (p.collected) continue;
                    const predX = (p.xQ - spdQ * tFlight) >> 8;
                    if (predX >= GOOSE_X + 36 && predX <= W - 24) {
                      // Prefer bonus eggs / extra flights and closer pickups!
                      const prio = (p.extraFlight ? 400 : p.bonus ? 250 : 100) - Math.abs(predX - sx);
                      if (prio > bestScore) { bestScore = prio; targetP = p; }
                    }
                  }
                  if (targetP) {
                    const predXQ = targetP.xQ - spdQ * tFlight;
                    const dyQ = targetP.yQ - startYQ;
                    // Exact discrete parabola: y(t) = y0 + t*vy + (t*(t+1)/2)*g => vy = (dy - g*t*(t+1)/2) / t
                    const gravSumQ = C.divFloor(gFlyQ * tFlight * (tFlight + 1), 2);
                    vxFlyQ = Math.max(-900, Math.min(1150, C.divFloor(predXQ - rs.xQ, tFlight)));
                    vyFlyQ = Math.max(-3400, Math.min(-1450, C.divFloor(dyQ - gravSumQ, tFlight)));
                  } else {
                    vxFlyQ = rng.nextInt(260, 720);
                    vyFlyQ = -rng.nextInt(1950, 2680);
                  }
                }
              }
              flyingSci.push({
                id: nextEntityId++,
                roadIdx: si,
                xQ: rs.xQ,
                yQ: startYQ,
                vxQ: vxFlyQ,
                vyQ: vyFlyQ,
                gQ: gFlyQ,
                rotQ: 0,
                rotV: rng.nextInt(7, 12) * (vxFlyQ >= 0 ? 1 : -1),
                skinIdx: rs.skinIdx,
                lethal: aimGoose,
                aimRocket: aimRocket,
                checkedRocketId: 0,
                riding: false,
                rideTicks: 0,
                rideGateId: 0,
                dismounted: false,
                bonkedSomething: false,
                stolenKind: '',
              });
              events.push({ type: 'sci_punt', x: sx, y: GROUND_Y + 14, aimGoose: aimGoose, aimRocket: aimRocket });
            } else {
              // Narrow dodge! Scientist hops aside safely on the road
              rs.dodgeTicks = 30;
              events.push({ type: 'sci_dodge', x: sx, y: GROUND_Y + 14 });
            }
          }
        }

        if (bgRocket.timer <= 0) {
          const hoistDur = chaosLevel >= 3 ? 26 : chaosLevel === 2 ? 32 : chaosLevel === 1 ? 40 : 50;
          bgRocket.state = 'hoisting';
          bgRocket.stateDur = hoistDur;
          bgRocket.timer = hoistDur;
          bgRocket.truckX = 582;
        }
      } else if (bgRocket.state === 'hoisting') {
        bgRocket.timer--;
        const prog = bgRocket.stateDur - bgRocket.timer;
        bgRocket.bedAngleQ = 123 + C.divFloor((402 - 123) * prog, bgRocket.stateDur); // 0.48 -> 1.57 rad
        if (bgRocket.timer <= 0) {
          const ignDur = chaosLevel >= 3 ? 22 : chaosLevel === 2 ? 28 : chaosLevel === 1 ? 36 : 46;
          bgRocket.state = 'ignite';
          bgRocket.stateDur = ignDur;
          bgRocket.timer = ignDur;
          bgRocket.hasRocketOnTruck = false;
          bgRocket.rocketOnPad = true;
          bgRocket.rocketY = GROUND_Y - 12;
          bgRocket.rocketVy = 0;
          events.push({ type: 'rocket_ignite', x: PAD_X, y: GROUND_Y - 12 });
        }
      } else if (bgRocket.state === 'ignite') {
        bgRocket.timer--;
        // Empty truck lowers bed & rolls back off-screen while rocket shudders and ignites!
        const p = bgRocket.stateDur - bgRocket.timer;
        const lowerDur = Math.min(20, bgRocket.stateDur);
        bgRocket.bedAngleQ = Math.max(20, 402 - C.divFloor(382 * Math.min(lowerDur, p), lowerDur));
        if (p > (bgRocket.stateDur >> 2)) bgRocket.truckX = Math.min(770, bgRocket.truckX + 7);
        if (bgRocket.timer <= 0) {
          bgRocket.state = 'launching';
          bgRocket.timer = 54;
          bgRocket.rocketVy = 2;
          // During sunny/sunset sky (not already night/sun-KO), ~28% (+chaos) chance this rocket blasts the Sun!
          const isDay = sunKoTicks === 0 && (score % 30) < 18;
          bgRocket.aimSun = isDay && rng.nextInt(0, 99) < (28 + chaosLevel * 5);
          bgRocket.canBlastGate = junkBlastsUsed < 2 && rng.nextInt(0, 99) < (chaosLevel >= 2 ? 25 : 45);
          events.push({ type: 'rocket_launch', x: PAD_X, y: GROUND_Y - 12 });
        }
      } else if (bgRocket.state === 'launching') {
        bgRocket.timer--;
        if (bgRocket.truckX < 770) bgRocket.truckX += 7;
        bgRocket.rocketVy = Math.min(18, bgRocket.rocketVy + 1);
        bgRocket.rocketY -= bgRocket.rocketVy;

        const waitJitter = Math.max(20, 44 - chaosLevel * 6);
        const minWait = Math.max(24, 160 - C.divFloor(Math.min(75, score) * 100, 75) - chaosLevel * 18);

        // 1. Rare lucky break (max 2/run): ascending rocket smashes right through a floating foreground space-junk piece!
        if (bgRocket.canBlastGate && junkBlastsUsed < 2) {
          for (let gi = 0; gi < gates.length; gi++) {
            const g = gates[gi];
            if (g.junkKo) continue;
            const gx = g.xQ >> 8;
            if (Math.abs(gx - PAD_X) <= 38 && Math.abs(bgRocket.rocketY - g.junkY) <= 34) {
              g.junkKo = true;
              junkBlastsUsed++;
              bgRocket.canBlastGate = false;
              events.push({ type: 'junk_blasted', x: gx, y: g.junkY, variant: g.topKind });
              // Blasted piece tumbles downward from where it got hit (might even bonk a rooftop scientist!)
              junk.push({
                id: nextEntityId++,
                xQ: gx * Q,
                yQ: g.junkY * Q,
                vxQ: -((spdQ >> 2) + rng.nextInt(60, 180)),
                vyQ: rng.nextInt(260, 420),
                gQ: 24,
                r: 15,
                warnTicks: 0,
                variant: g.topKind,
                rotQ: rng.nextInt(0, 255),
                rotV: rng.nextInt(6, 10) * (rng.nextInt(0, 1) ? 1 : -1),
                active: true,
              });
              // Rocket itself detonates on impact with the floating junk!
              bgRocket.rocketOnPad = false;
              bgRocket.state = 'wait';
              bgRocket.timer = rng.nextInt(minWait, minWait + waitJitter);
              return;
            }
          }
        }

        // 2. Check if this rocket knocks out the Sun (Nest Sneak easter egg -> instant Kessler Midnight!)
        if (bgRocket.aimSun && bgRocket.rocketY <= 62) {
          sunKoTicks = 600; // 10 seconds of sudden midnight!
          bgRocket.aimSun = false;
          bgRocket.canBlastGate = false;
          bgRocket.rocketOnPad = false;
          bgRocket.state = 'wait';
          const sunWait = Math.max(30, minWait + 12);
          bgRocket.timer = rng.nextInt(sunWait, sunWait + waitJitter);
          events.push({ type: 'sun_ko', x: PAD_X + 12, y: 58 });
          return;
        }

        if (bgRocket.rocketY <= 12 || bgRocket.timer <= 0) {
          bgRocket.rocketOnPad = false;
          bgRocket.canBlastGate = false;
          bgRocket.state = 'wait';
          bgRocket.timer = rng.nextInt(minWait, minWait + waitJitter);
          events.push({ type: 'orbit_boom', x: PAD_X, y: 24 });
          spawnKnockedOutJunk(spdQ, chaosLevel);
          // Escalating Kessler Chaos: High Chaos (30%) / Panic (55%) knock loose a 2nd visual orbital piece (with full radar warnings)!
          if ((chaosLevel === 2 && rng.nextInt(0, 99) < 30) || (chaosLevel >= 3 && rng.nextInt(0, 99) < 55)) {
            spawnKnockedOutJunk(spdQ, chaosLevel);
          }
        }
      }
    }

    // Seed initial 3 gates
    for (let i = 0; i < 3; i++) spawnGate(lastChaosLevel);

    function circleRectHit(cx, cy, r, rx, ry, rw, rh) {
      const nearX = cx < rx ? rx : (cx > rx + rw ? rx + rw : cx);
      const nearY = cy < ry ? ry : (cy > ry + rh ? ry + rh : cy);
      const dx = cx - nearX;
      const dy = cy - nearY;
      return (dx * dx + dy * dy) < (r * r);
    }

    function step(wantFlap) {
      events.length = 0;
      if (dead) return false;

      tick++;

      // Apply flap with physical debounce
      if (wantFlap && (tick - lastFlapTick) >= FLAP_DEBOUNCE) {
        vyQ = FLAP_VY_Q;
        lastFlapTick = tick;
        flapTicks.push(tick);
        events.push({ type: 'flap', x: xQ >> 8, y: yQ >> 8 });
      }

      // Check if the Goose is inside any sweeping Satellite Dish radio beam!
      // Tight cone (halfBeam = 22 + along/16) matches the exact visual wave beam in flappy-scene.js!
      let beamPushXQ = 0;
      let beamLiftQ = 0;
      const chaosPct = computeChaosPct();
      const chaosLevel = computeChaosLevel(chaosPct);
      const spdQ = scrollSpeedQ(chaosLevel);
      if (chaosLevel > lastChaosLevel) {
        lastChaosLevel = chaosLevel;
        events.push({ type: 'chaos_up', chaosLevel: chaosLevel, chaosPct: chaosPct, x: xQ >> 8, y: yQ >> 8 });
      }
      const curGooseX = xQ >> 8;
      const curGooseY = yQ >> 8;
      for (let i = 0; i < gates.length; i++) {
        const g = gates[i];
        if (g.bldgKind !== 'dish') continue;
        // Advance deterministic dish sweep angle (ramps briskly at higher Kessler Chaos!)
        g.dishPhaseQ = (g.dishPhaseQ + g.dishSpeedQ + chaosLevel * 9) & 16383;
        g.dishAngQ = (C.sinQ((g.dishPhaseQ >> 6) & 255) * 145) >> 8;

        const dishX = (g.xQ >> 8) + 1;
        const dishY = GROUND_Y - 56;
        // Exact integer conversion from Q8 radians to 256-step LUT index (256 / 2pi ~= 40.743665 -> 4074/25600)
        const lutAng = C.divFloor(g.dishAngQ * 4074, 25600) & 255;
        const bxQ = C.sinQ(lutAng);     // -256..+256
        const byQ = -C.cosQ(lutAng);    // -256..0 (pointing upward)

        const rx = curGooseX - dishX;
        const ry = curGooseY - dishY;
        const along = (rx * bxQ + ry * byQ) >> 8; // distance out along the dish beam (px)
        const perp = Math.abs((rx * (-byQ) + ry * bxQ) >> 8); // distance from beam centerline (px)
        const halfBeam = 22 + (along >> 4); // exact match to drawn cone (23px near dish -> 48px at 420px!)
        if (along > 18 && along < 430 && perp <= halfBeam) {
          beamPushXQ += (bxQ * (38 + chaosLevel * 10)) >> 8;
          beamLiftQ += (-byQ * (44 + chaosLevel * 8)) >> 8;
        }
      }

      // Horizontal push from sweeping dish + smooth elastic return toward home GOOSE_X
      vxQ += beamPushXQ;
      const homePullQ = ((GOOSE_X * Q - xQ) >> 5); // gentle spring back to anchor X once out of beam
      vxQ = ((vxQ + homePullQ) * 224) >> 8;
      xQ += vxQ;
      if (xQ < (GOOSE_X - 48) * Q) { xQ = (GOOSE_X - 48) * Q; if (vxQ < 0) vxQ = 0; }
      if (xQ > (GOOSE_X + 52) * Q) { xQ = (GOOSE_X + 52) * Q; if (vxQ > 0) vxQ = 0; }

      vyQ += (GRAVITY_Q - beamLiftQ);
      if (vyQ > MAX_VY_Q) vyQ = MAX_VY_Q;
      yQ += vyQ;

      if (yQ < CEIL_Y_Q) {
        yQ = CEIL_Y_Q;
        if (vyQ < 0) vyQ = 0;
      }

      // Advance gate spawn cursor & spawn ahead
      nextGateX_Q -= spdQ;
      while ((nextGateX_Q >> 8) < W + 240) spawnGate(chaosLevel);

      const gooseX = xQ >> 8;
      const gooseY = yQ >> 8;
      const chaosAnimExtra = chaosLevel >= 3 ? 3 : chaosLevel === 2 ? 2 : chaosLevel === 1 ? 1 : 0;

      // Update gates & check collisions
      for (let i = gates.length - 1; i >= 0; i--) {
        const g = gates[i];
        g.xQ -= spdQ;
        if (g.bobAmp > 0) {
          g.bobPhase = (g.bobPhase + g.bobSpeed + chaosAnimExtra) & 255;
          g.bobOffY = (C.sinQ(g.bobPhase) * g.bobAmp) >> 8;
        }
        // Rooftop scientist pacing left-and-right on their building (stops if bonked by falling space junk!)
        if (!g.sciKo) {
          const prevSciX = g.sciOffX;
          g.pacePhase = (g.pacePhase + g.paceSpeed + chaosAnimExtra) & 255;
          g.sciOffX = (C.sinQ(g.pacePhase) * g.paceAmp) >> 8;
          if (g.sciOffX > prevSciX) g.sciDir = 1;
          else if (g.sciOffX < prevSciX) g.sciDir = -1;
        }

        // Single floating space-junk piece gently bobs around its fixed random height (goose can fly above OR below it!)
        g.junkBobPhase = (g.junkBobPhase + g.junkBobSpeed + (chaosLevel >= 3 ? 2 : chaosLevel === 2 ? 1 : 0)) & 255;
        g.junkY = Math.max(36, g.junkBaseY + ((C.sinQ(g.junkBobPhase) * g.junkBobAmp) >> 8));
        const minClear = Math.max(112, g.gapH - 10);
        const botTop = Math.max(g.junkY + minClear, g.baseGapY + (g.gapH >> 1) + g.bobOffY);
        g.gapY = (g.junkY + 14 + botTop) >> 1;

        const gx = g.xQ >> 8;
        const netX = gx + g.sciOffX;
        const halfW = (g.w >> 1) - 6; // forgiving inset width

        // Compact floating space-junk hitbox ONLY around the single piece itself (REMOVED if rocket blasted it!)
        if (!g.junkKo && circleRectHit(gooseX, gooseY, GOOSE_R, gx - 26, g.junkY - 12, 52, 24)) {
          dead = true;
          deathReason = 'space_junk_gate';
          events.push({ type: 'crash', reason: deathReason, x: gooseX, y: gooseY });
        }
        // Lower moving scientist telescopic net collision (accurate 3-part hitbox: elliptical hoop + narrow pole/scientist + roof body!)
        if (!dead && !g.sciKo) {
          const bldgH = g.bldgKind === 'lab' ? 46 : g.bldgKind === 'obs' ? 34 : 26;
          const hdx = gooseX - netX;
          const hdy = gooseY - (botTop + 18);
          const hitHoop = (hdx * hdx * 1024 + hdy * hdy * 1444) < 1478656; // ellipse (rx=38, ry=32) matching visible 27x18 hoop + GOOSE_R
          const hitPole = circleRectHit(gooseX, gooseY, GOOSE_R, netX - 4, botTop + 36, 8, Math.max(0, GROUND_Y - (botTop + 36)));
          const hitRoof = circleRectHit(gooseX, gooseY, GOOSE_R, gx - 26, GROUND_Y - bldgH, 52, bldgH);
          if (hitHoop || hitPole || hitRoof) {
            dead = true;
            deathReason = 'scientist_net';
            events.push({ type: 'crash', reason: deathReason, x: gooseX, y: gooseY });
          }
        }

        if (!g.passed && gx + (g.w >> 1) < gooseX) {
          g.passed = true;
          score++;
          events.push({ type: 'gate', score: score });
          const newTier = tierForGate(score);
          if (newTier > lastTierIdx) {
            lastTierIdx = newTier;
            events.push({ type: 'tier_up', tierIdx: newTier, tier: TIERS[newTier], x: gooseX, y: gooseY });
          }
        }
        if (gx < -110) gates.splice(i, 1);
      }

      // Update deterministic road scientists & any rocket-truck-punted flying scientists!
      const roadSpdQ = 145 + chaosLevel * 42;
      for (let i = 0; i < roadSci.length; i++) {
        const rs = roadSci[i];
        if (rs.puntCd > 0) rs.puntCd--;
        if (rs.dodgeTicks > 0) rs.dodgeTicks--;
        if (rs.airborne) continue;
        if (rs.koTicks > 0) {
          rs.koTicks--;
        } else {
          rs.xQ += rs.dir * roadSpdQ;
          if (rs.xQ < 44 * Q) { rs.xQ = 44 * Q; rs.dir = 1; }
          if (rs.xQ > (W - 44) * Q) { rs.xQ = (W - 44) * Q; rs.dir = -1; }
        }
      }

      // Background Rocket Truck (LEFT -> RIGHT) -> Launchpad -> Blast Junk / Split Sun / Orbit Hit!
      if (sunKoTicks > 0) sunKoTicks--;
      stepBgRocket(spdQ, chaosLevel);

      // Update sky-punted flying scientists (may yoink loot, block Goose, OR land on & ride a floating rocket!)
      for (let i = flyingSci.length - 1; i >= 0; i--) {
        const fs = flyingSci[i];

        if (fs.riding) {
          fs.rideTicks++;
          fs.xQ += fs.vxQ;
          fs.yQ += fs.vyQ;
          if (fs.yQ < 30 * Q) { fs.yQ = 30 * Q; if (fs.vyQ < 0) fs.vyQ = 0; }
          if (fs.yQ > (GROUND_Y - 52) * Q) { fs.yQ = (GROUND_Y - 52) * Q; if (fs.vyQ > 0) fs.vyQ = 0; }
          const fx = fs.xQ >> 8;
          const fy = fs.yQ >> 8;

          // Riding scientists still swipe any sky pickup they streak through!
          for (let pi = 0; pi < pickups.length; pi++) {
            const p = pickups[pi];
            if (p.collected) continue;
            const px = p.xQ >> 8;
            const py = p.yQ >> 8;
            const sdx = fx - px;
            const sdy = fy - py;
            if ((sdx * sdx + sdy * sdy) <= 34 * 34) {
              p.collected = true;
              stolenBySci++;
              fs.stolenKind = p.kind;
              events.push({ type: 'sci_steal', x: px, y: py, kind: p.kind, bonus: p.bonus, extraFlight: Boolean(p.extraFlight) });
            }
          }

          // Check if the ignited rocket smashes into the NEXT floating space-junk object!
          let smashed = false;
          for (let gi = 0; gi < gates.length; gi++) {
            const g = gates[gi];
            if (g.junkKo || g.id === fs.rideGateId) continue;
            const gx = g.xQ >> 8;
            if (Math.abs(fx - gx) <= 40 && Math.abs(fy - g.junkY) <= 32) {
              smashed = true;
              if (junkBlastsUsed < 2) {
                g.junkKo = true;
                junkBlastsUsed++;
                let smashVxQ = -((spdQ >> 2) + rng.nextInt(-220, 260));
                if (Math.abs(gx - gooseX) < 95) smashVxQ = Math.max(140, smashVxQ);
                junk.push({
                  id: nextEntityId++,
                  xQ: gx * Q,
                  yQ: g.junkY * Q,
                  vxQ: smashVxQ,
                  vyQ: rng.nextInt(140, 380),
                  gQ: 24,
                  r: 15,
                  warnTicks: 0,
                  variant: g.topKind,
                  rotQ: rng.nextInt(0, 255),
                  rotV: rng.nextInt(6, 11) * (rng.nextInt(0, 1) ? 1 : -1),
                  active: true,
                });
              }
              // Scientist dismounts from the blasted rocket & tumbles down toward the ground!
              fs.riding = false;
              fs.dismounted = true;
              fs.vxQ = rng.nextInt(-340, 380);
              fs.vyQ = -rng.nextInt(260, 560);
              fs.gQ = 30;
              fs.rotV = rng.nextInt(8, 13) * (fs.vxQ >= 0 ? 1 : -1);
              events.push({ type: 'rocket_ride_smash', x: gx, y: g.junkY, variant: g.topKind });
              break;
            }
          }
          // Or if the riding rocket intercepts an active falling debris chunk mid-air!
          if (!smashed) {
            for (let ji = junk.length - 1; ji >= 0; ji--) {
              const j = junk[ji];
              if (j.warnTicks > 0) continue;
              const jx = j.xQ >> 8;
              const jy = j.yQ >> 8;
              if (Math.abs(fx - jx) <= 34 && Math.abs(fy - jy) <= 30) {
                smashed = true;
                j.vxQ = rng.nextInt(-260, 320);
                j.vyQ = Math.max(j.vyQ, 280);
                fs.riding = false;
                fs.dismounted = true;
                fs.vxQ = rng.nextInt(-340, 380);
                fs.vyQ = -rng.nextInt(260, 560);
                fs.gQ = 30;
                fs.rotV = rng.nextInt(8, 13) * (fs.vxQ >= 0 ? 1 : -1);
                events.push({ type: 'rocket_ride_smash', x: jx, y: jy, variant: j.variant });
                break;
              }
            }
          }
          // Sputter out & fall if fuel expires or rocket reaches right edge without hitting an object
          if (!smashed && (fx >= W - 20 || fs.rideTicks >= 90)) {
            fs.riding = false;
            fs.dismounted = true;
            fs.vxQ = -140;
            fs.vyQ = 140;
            fs.gQ = 30;
            fs.rotV = 10;
            events.push({ type: 'rocket_ride_sputter', x: fx, y: fy });
          }
          continue;
        }

        fs.xQ += fs.vxQ;
        fs.vyQ += fs.gQ;
        fs.yQ += fs.vyQ;
        fs.rotQ = (fs.rotQ + fs.rotV) & 255;

        const fx = fs.xQ >> 8;
        const fy = fs.yQ >> 8;
        // Flying scientists swipe ANY sky pickup they tumble through (coins, metallic eggs, AND +1 Extra Flights!)
        for (let pi = 0; pi < pickups.length; pi++) {
          const p = pickups[pi];
          if (p.collected) continue;
          const px = p.xQ >> 8;
          const py = p.yQ >> 8;
          const sdx = fx - px;
          const sdy = fy - py;
          if ((sdx * sdx + sdy * sdy) <= 34 * 34) {
            p.collected = true;
            stolenBySci++;
            fs.stolenKind = p.kind;
            events.push({ type: 'sci_steal', x: px, y: py, kind: p.kind, bonus: p.bonus, extraFlight: Boolean(p.extraFlight) });
          }
        }

        // Chance for airborne non-lethal scientist to land on a live floating spent rocket (topKind === 1) & ride it forward!
        let mounted = false;
        if (!fs.lethal && !fs.dismounted && junkBlastsUsed < 2 && fx >= 40 && fx <= W - 110) {
          for (let gi = 0; gi < gates.length; gi++) {
            const g = gates[gi];
            if (g.junkKo || g.topKind !== 1) continue;
            const gx = g.xQ >> 8;
            if (Math.abs(fx - gx) <= 38 && Math.abs(fy - g.junkY) <= 30) {
              let doMount = fs.aimRocket;
              if (!doMount && fs.checkedRocketId !== g.id) {
                fs.checkedRocketId = g.id;
                doMount = rng.nextInt(0, 99) < 60;
              }
              if (doMount) {
                g.junkKo = true;
                junkBlastsUsed++;
                rocketRides++;
                fs.riding = true;
                fs.rideTicks = 0;
                fs.rideGateId = g.id;
                fs.xQ = g.xQ;
                fs.yQ = g.junkY * Q;
                fs.vxQ = 1380;
                fs.gQ = 0;
                // Steer rocket pitch toward the NEXT live floating object ahead so it knocks it out!
                let nextObj = null;
                let bestDx = 999999;
                for (let ni = 0; ni < gates.length; ni++) {
                  const g2 = gates[ni];
                  if (g2.junkKo || g2.id === g.id) continue;
                  const dx2 = (g2.xQ - fs.xQ) >> 8;
                  if (dx2 > 36 && dx2 < bestDx) {
                    bestDx = dx2;
                    nextObj = g2;
                  }
                }
                if (nextObj) {
                  const tHit = Math.max(10, C.divFloor(nextObj.xQ - fs.xQ, fs.vxQ + spdQ));
                  const predP2 = (nextObj.junkBobPhase + nextObj.junkBobSpeed * tHit) & 255;
                  const predY2 = Math.max(36, nextObj.junkBaseY + ((C.sinQ(predP2) * nextObj.junkBobAmp) >> 8));
                  fs.vyQ = Math.max(-560, Math.min(560, C.divFloor((predY2 * Q) - fs.yQ, tHit)));
                } else {
                  fs.vyQ = rng.nextInt(-110, 110);
                }
                fs.rotQ = Math.max(-22, Math.min(22, C.divFloor(fs.vyQ * 20, fs.vxQ))) & 255;
                fs.rotV = 0;
                events.push({ type: 'sci_rocket_ride', x: gx, y: g.junkY });
                mounted = true;
                break;
              }
            }
          }
        }
        if (mounted) continue;

        // Only the 15% Goose-block/hit punts are lethal to the Goose AND strictly below 0.70 GOOSE live Nest total!
        const liveNestNow = Math.min(100000000, config.startBasketUnits + earnedUnits);
        if (!dead && fs.lethal && liveNestNow < 70000000 && fy < GROUND_Y - 18) {
          const hitR = GOOSE_R + 12;
          const dx = gooseX - fx;
          const dy = gooseY - fy;
          if ((dx * dx + dy * dy) < (hitR * hitR)) {
            dead = true;
            deathReason = 'flying_scientist';
            events.push({ type: 'crash', reason: deathReason, x: gooseX, y: gooseY });
          }
        }

        // Falling dismounted scientist may bonk a rooftop scientist on the way down (max 2/run) or miss!
        if (fs.dismounted && !fs.bonkedSomething && roofBonksUsed < 2 && fs.vyQ > 0) {
          for (let gi = 0; gi < gates.length; gi++) {
            const g = gates[gi];
            if (g.sciKo) continue;
            const gNetX = (g.xQ >> 8) + g.sciOffX;
            const gMinClear = Math.max(112, g.gapH - 10);
            const gBotTop = Math.max(g.junkY + gMinClear, g.baseGapY + (g.gapH >> 1) + g.bobOffY);
            if (Math.abs(fx - gNetX) <= 36 && fy >= gBotTop - 8 && fy <= GROUND_Y - 8) {
              g.sciKo = true;
              roofBonksUsed++;
              fs.bonkedSomething = true;
              fs.vyQ = -380;
              fs.vxQ = -(fs.vxQ >> 1);
              events.push({ type: 'sci_roof_bonk', x: gNetX, y: gBotTop });
              break;
            }
          }
        }

        if ((fy >= GROUND_Y + 26 && fs.vyQ > 0) || fx < -80 || fx > W + 80) {
          // If dismounted from a rocket smash and landing on the road, may knock out another jogging road scientist!
          if (fs.dismounted && fy >= GROUND_Y + 26 && fs.vyQ > 0) {
            for (let si = 0; si < roadSci.length; si++) {
              if (si === fs.roadIdx) continue;
              const rs2 = roadSci[si];
              if (!rs2.airborne && rs2.koTicks === 0 && Math.abs((rs2.xQ >> 8) - fx) < 38) {
                rs2.koTicks = 175;
                events.push({ type: 'sci_road_bonk', x: rs2.xQ >> 8, y: GROUND_Y + 20 });
              }
            }
          }
          const rs = roadSci[fs.roadIdx];
          if (rs) {
            rs.airborne = false;
            rs.xQ = Math.max(48 * Q, Math.min((W - 48) * Q, fs.xQ));
            rs.koTicks = 175;
          }
          events.push({ type: 'sci_land', x: Math.max(40, Math.min(W - 40, fx)), y: GROUND_Y + 24 });
          flyingSci.splice(i, 1);
        }
      }

      for (let i = junk.length - 1; i >= 0; i--) {
        const j = junk[i];
        if (j.warnTicks > 0) {
          j.warnTicks--;
          continue;
        }
        j.xQ += j.vxQ;
        j.vyQ += j.gQ;
        j.yQ += j.vyQ;
        j.rotQ = (j.rotQ + j.rotV) & 255;

        const jx = j.xQ >> 8;
        const jy = j.yQ >> 8;
        const hitR = GOOSE_R + j.r - 3;
        const dx = gooseX - jx;
        const dy = gooseY - jy;
        if (!dead && (dx * dx + dy * dy) < (hitR * hitR)) {
          dead = true;
          deathReason = 'falling_junk';
          events.push({ type: 'crash', reason: deathReason, x: gooseX, y: gooseY });
        }
        // Check if knocked-out falling space junk knocks out a rooftop scientist (rare lucky break, capped at 2/run!)
        let bonkedRoof = false;
        if (roofBonksUsed < 2) {
          for (let gi = 0; gi < gates.length; gi++) {
            const g = gates[gi];
            if (g.sciKo) continue;
            const gNetX = (g.xQ >> 8) + g.sciOffX;
            const gMinClear = Math.max(112, g.gapH - 10);
            const gBotTop = Math.max(g.junkY + gMinClear, g.baseGapY + (g.gapH >> 1) + g.bobOffY);
            if (Math.abs(jx - gNetX) <= 44 && jy >= gBotTop - 12 && jy <= GROUND_Y - 8) {
              g.sciKo = true;
              roofBonksUsed++;
              bonkedRoof = true;
              events.push({ type: 'roof_bonk', x: gNetX, y: gBotTop });
              break;
            }
          }
        }
        if (bonkedRoof) {
          junk.splice(i, 1);
        } else if (jy >= GROUND_Y - 6) {
          for (let si = 0; si < roadSci.length; si++) {
            const rs = roadSci[si];
            if (!rs.airborne && Math.abs((rs.xQ >> 8) - jx) < 55) rs.koTicks = 175;
          }
          events.push({ type: 'junk_land', x: jx, y: GROUND_Y });
          junk.splice(i, 1);
        } else if (jx < -60) {
          junk.splice(i, 1);
        }
      }

      // Collectibles (GOOSE coins & risky 3x metallic eggs)
      for (let i = pickups.length - 1; i >= 0; i--) {
        const p = pickups[i];
        p.xQ -= spdQ;
        const px = p.xQ >> 8;
        const py = p.yQ >> 8;
        if (!p.collected && !dead) {
          const dx = gooseX - px;
          const dy = gooseY - py;
          const cr = (p.bonus || p.extraFlight) ? 31 : 28; // generous magnet-feel pickup radius
          if (dx * dx + dy * dy <= cr * cr) {
            p.collected = true;
            if (p.extraFlight) {
              extraFlights++;
              events.push({ type: 'extra_flight', x: px, y: py, extraFlights: extraFlights });
            } else {
              streak++;
              if (streak > bestStreak) bestStreak = streak;
              const effectiveGate = Math.max(score, p.gateIdx || 0);
              const tierCoin = TIERS[tierForGate(effectiveGate)].coinUnits;
              const mult = p.bonus ? (BONUS_MULT[p.kind] || 2) : 1;
              const add = tierCoin * mult;
              if (p.bonus) {
                bonusEggs++;
                if (eggsByKind[p.kind] !== undefined) eggsByKind[p.kind]++;
              } else {
                coins++;
              }
              earnedUnits = Math.min(config.runCapUnits, earnedUnits + add);
              events.push({ type: 'pickup', kind: p.kind, bonus: p.bonus, mult: mult, x: px, y: py, units: add, streak: streak });
              if (earnedUnits >= config.runCapUnits) {
                dead = true;
                deathReason = 'golden_cap';
                events.push({ type: 'golden_win', x: gooseX, y: gooseY });
              }
            }
          }
        }
        if (px < -40) {
          if (!p.collected && !p.extraFlight) streak = 0;
          pickups.splice(i, 1);
        }
      }

      // Ground check
      if (!dead && yQ >= GROUND_Y_Q) {
        yQ = GROUND_Y_Q;
        dead = true;
        deathReason = 'ground';
        events.push({ type: 'crash', reason: deathReason, x: gooseX, y: GROUND_Y - GOOSE_R });
      }

      // Max-time cap check (emits terminal timeout event on exact maxTicks so scene always finalizes!)
      if (!dead && tick >= config.maxTicks) {
        dead = true;
        deathReason = 'max_time';
        events.push({ type: 'timeout', x: gooseX, y: gooseY });
      }

      // Update rolling state checksum (includes dynamic junk/scientist velocities for strict JS <-> Python parity!)
      if ((tick & 7) === 0 || dead) {
        checksum = C.hashMix(checksum, xQ);
        checksum = C.hashMix(checksum, yQ);
        checksum = C.hashMix(checksum, vyQ);
        checksum = C.hashMix(checksum, earnedUnits);
        checksum = C.hashMix(checksum, (score << 6) | ((stolenBySci & 15) << 2) | (extraFlights & 3));
        const j0 = junk.length > 0 ? (junk[0].vxQ ^ junk[0].xQ) : 0;
        const f0 = flyingSci.length > 0
          ? (flyingSci[0].vxQ ^ flyingSci[0].vyQ ^ (flyingSci[0].riding ? 0x55aa : 0) ^ (flyingSci[0].dismounted ? 0xaa55 : 0))
          : 0;
        checksum = C.hashMix(checksum, j0 ^ f0 ^ (rocketRides << 16) ^ (chaosLevel << 24));
      }

      return !dead;
    }

    function getTape() {
      const deltas = [];
      let prev = 0;
      for (let i = 0; i < flapTicks.length; i++) {
        deltas.push(flapTicks[i] - prev);
        prev = flapTicks[i];
      }
      return {
        seed: seed >>> 0,
        endTick: tick,
        canSpawnExtraFlight: Boolean(config.canSpawnExtraFlight),
        flapDeltas: deltas,
      };
    }

    function snapshot() {
      const tIdx = tierForGate(score);
      const cPct = computeChaosPct();
      const cLvl = computeChaosLevel(cPct);
      return {
        W, H, GROUND_Y, GOOSE_X, GOOSE_R,
        tick, score, tierIdx: tIdx, tier: TIERS[tIdx],
        chaosPct: cPct, chaosLevel: cLvl,
        coins, bonusEggs, eggsByKind: Object.assign({}, eggsByKind), extraFlights, stolenBySci, rocketRides, streak, bestStreak,
        earnedUnits, runCapUnits: config.runCapUnits,
        coinValueUnits: TIERS[tIdx].coinUnits,
        x: xQ / Q,
        vx: vxQ / Q,
        y: yQ / Q,
        vy: vyQ / Q,
        dead, deathReason, checksum,
        PAD_X, bgRocket, sunKoTicks,
        gates, pickups, junk, roadSci, flyingSci, events,
      };
    }

    return { step, snapshot, getTape };
  }

  // Authoritative canonical replay verifier (exact mirror of Python kessler_sim.py verifier)
  function replayFlappyTape(seed, config, endTick, flapDeltas) {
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
    if (!Array.isArray(flapDeltas) || flapDeltas.length > Math.ceil(endTick / FLAP_DEBOUNCE) + 1) {
      return { valid: false, error: 'bad_flap_count' };
    }
    const flapSet = new Set();
    let acc = 0;
    for (let i = 0; i < flapDeltas.length; i++) {
      const d = flapDeltas[i];
      if (typeof d !== 'number' || !Number.isInteger(d) || d < (i === 0 ? 1 : FLAP_DEBOUNCE)) {
        return { valid: false, error: 'bad_flap_delta' };
      }
      acc += d;
      if (acc > endTick) return { valid: false, error: 'flap_past_end' };
      flapSet.add(acc);
    }

    const sim = createFlappySim(seed, cfg);
    for (let tk = 1; tk <= endTick; tk++) {
      sim.step(flapSet.has(tk));
      if (sim.snapshot().dead) break;
    }
    const s = sim.snapshot();
    const t1 = typeof performance !== 'undefined' ? performance.now() : Date.now();
    // Canonical terminal checks: must have ended (no living prefix credit) AND endTick must match exact terminal tick (no post-death flaps/inflation)!
    if (!s.dead) {
      return { valid: false, error: 'non_terminal_tape' };
    }
    if (s.tick !== endTick) {
      return { valid: false, error: 'non_canonical_end_tick' };
    }
    return {
      valid: true,
      score: s.score,
      coins: s.coins,
      bonusEggs: s.bonusEggs,
      eggsByKind: Object.assign({}, s.eggsByKind),
      extraFlights: s.extraFlights,
      stolenBySci: s.stolenBySci,
      earnedUnits: s.earnedUnits,
      endTick: s.tick,
      dead: s.dead,
      deathReason: s.deathReason,
      checksum: s.checksum >>> 0,
      replayMs: +(t1 - t0).toFixed(2),
    };
  }

  const api = {
    W, H, GROUND_Y, GOOSE_X, GOOSE_R, MAX_TICKS, ENGINE_VERSION, DEFAULT_CONFIG,
    TIERS, BONUS_MULT, tierForGate, tierForUnits, validateSeed, validateConfig,
    createFlappySim, replayFlappyTape,
  };
  if (typeof module !== 'undefined' && module.exports) module.exports = api;
  root.GOOSE_FLAPPY_ENGINE = api;
})(typeof globalThis !== 'undefined' ? globalThis : window);
