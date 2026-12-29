/* faucet-scene.js: full Campus Raid faucet mascot & canvas diorama for the desktop wallet.
   Visual diorama only; zero network, zero storage. */
'use strict';
const GOOSE_FAUCET_SCENE = (() => {
  const TR = s => (window.GOOSE_I18N ? window.GOOSE_I18N.t(s) : s);
  const FAUCET_MASCOT = (() => {
const TAU = Math.PI * 2;

/** His own colours, and his own noise. The scene's paper colours come in through `col` (white, shade, ink, mint, yolk, clay).
    shout is what bursts out of him when the chain finds a block; shouts is the verb the page uses for it. */
const MASCOT = { name: "goose", shout: "HONK!", shouts: "honks", beak: "#F08A24", beakDk: "#D96B12", mouth: "#7A2B12", size: 1.14 };

const mix = (a, b, t) => a + (b - a) * t;
function ell(c, x, y, rx, ry, r) { c.beginPath(); c.ellipse(x, y, Math.max(0.01, rx), Math.max(0.01, ry), r || 0, 0, TAU); c.fill(); }
function rr(c, x, y, w, h, r) { c.beginPath(); c.moveTo(x + r, y); c.arcTo(x + w, y, x + w, y + h, r); c.arcTo(x + w, y + h, x, y + h, r); c.arcTo(x, y + h, x, y, r); c.arcTo(x, y, x + w, y, r); c.closePath(); c.fill(); }
function tri(c, a, b, d, e, f, h) { c.beginPath(); c.moveTo(a, b); c.lineTo(d, e); c.lineTo(f, h); c.closePath(); c.fill(); }
function ln(c, p) { c.beginPath(); for (let n = 0; n < p.length; n += 2) { if (n) c.lineTo(p[n], p[n + 1]); else c.moveTo(p[n], p[n + 1]); } c.stroke(); }

/* the things he steals and carries in his mouth: a flask, a chip, a toy rocket, a dish, an atom */
function loot(g, col, kind, x, y, T) {
  g.save(); g.translate(x, y); g.rotate(0.35 + 0.16 * Math.sin(T * 9));
  if (kind === 0) { g.fillStyle = col.ink; g.fillRect(-3, -3, 6, 8); g.fillStyle = col.mint; g.beginPath(); g.moveTo(-3, 4); g.lineTo(3, 4); g.lineTo(11, 19); g.lineTo(-11, 19); g.closePath(); g.fill(); }
  else if (kind === 1) { g.fillStyle = col.ink; rr(g, -9, 0, 18, 18, 3); g.fillStyle = col.yolk; g.fillRect(-4, 5, 8, 8); g.strokeStyle = col.ink; g.lineWidth = 2; ln(g, [-13, 5, -9, 5]); ln(g, [-13, 13, -9, 13]); ln(g, [9, 5, 13, 5]); ln(g, [9, 13, 13, 13]); }
  else if (kind === 2) { g.fillStyle = col.white; rr(g, -5, 2, 10, 20, 5); g.fillStyle = col.clay; tri(g, -5, 7, 0, -5, 5, 7); tri(g, -5, 16, -10, 23, -5, 22); tri(g, 5, 16, 10, 23, 5, 22); }
  else if (kind === 3) { g.strokeStyle = col.ink; g.lineWidth = 3; ln(g, [0, 0, 0, 9]); g.fillStyle = col.white; ell(g, 0, 15, 12, 7, 0.3); g.fillStyle = col.shade; ell(g, 1, 16, 8, 4, 0.3); }
  else { g.strokeStyle = col.ink; g.lineWidth = 2; g.beginPath(); g.ellipse(0, 11, 12, 5, 0.6, 0, TAU); g.stroke(); g.beginPath(); g.ellipse(0, 11, 12, 5, -0.6, 0, TAU); g.stroke(); g.fillStyle = col.yolk; ell(g, 0, 11, 4, 4); }
  g.restore();
}
const LOOT_KINDS = 5;

/**
 * Draw the mascot.
 *   g      2D context, already in the scene's coordinates
 *   x, y   where his feet are
 *   pose   { T        scene time in seconds (for small wobbles)
 *            size     1 is normal
 *            dir      +1 or -1: the way he is heading
 *            face     -1..1: the same, smoothed, so a turn squashes through 0
 *            run      0..1: how fast he is going (0 stands still)
 *            stride   the phase of his steps
 *            rear     0..1: reared back before a honk
 *            honk     0..1: honking
 *            open     0..1: mouth open
 *            squat    0..1: the little squeeze when he lays an egg (1 at the start, fading to 0)
 *            squatT   seconds since that squeeze began
 *            bite     null, or { x, y, k }: a point in scene coordinates his neck stretches to, k 0..1
 *            loot     -1 for nothing, or 0..LOOT_KINDS-1: what he carries in his mouth }
 *   col    the scene's colours: { white, shade, ink, mint, yolk, clay, ground } (ground is the shadow under him)
 * Returns { x, y }: where his head is, in scene coordinates.
 */
function drawMascot(g, x, y, pose, col) {
  const S = MASCOT.size * (pose.size || 1), run = pose.run, T = pose.T;
  const f = Math.abs(pose.face) < 0.08 ? (pose.dir || 1) * 0.08 : pose.face;
  const ko = Math.max(0, Math.min(1, pose.ko || 0));
  const wake = Math.max(0, Math.min(1, pose.wakeShake || 0));
  const sad = Math.max(0, Math.min(1, pose.sad || 0)) * (1 - ko);
  const sigh = Math.sin(T * 2.4) * 2.2 * sad;
  const bob = -Math.abs(Math.sin(pose.stride)) * 5 * run * (1 - ko) * (1 - 0.55 * sad);
  const sq = pose.squat || 0, sqz = 1 - 0.16 * sq * Math.sin((pose.squatT || 0) * 24);
  g.fillStyle = col.ground; ell(g, x + ko * 10 * f * S, y + 2, (36 + ko * 16) * S, (9 + ko * 3) * S);
  g.save(); g.translate(x, y); g.scale(S * f, S * sqz);
  if (ko > 0.001) {
    // Tip the goose gently over onto his side/back on the meadow grass when knocked out!
    g.translate(0, -14);
    g.rotate(-1.34 * ko);
    g.translate(0, 14 + 16 * ko);
  }
  // legs (completely still once fully knocked out!)
  g.lineWidth = 6; g.lineCap = "round"; g.lineJoin = "round";
  for (let k = 0; k < 2; k++) {
    const p = pose.stride + k * Math.PI;
    const twitch = (ko > 0.2 && ko < 0.85) ? Math.sin(T * 5 + k * 2.4) * 3.5 * ko : 0;
    const fx = -4 + 15 * Math.cos(p) * run * (1 - ko) + (k ? 6 : -6) * (1 - run * (1 - ko)) + twitch;
    const fy = -Math.max(0, Math.sin(p)) * 9 * run * (1 - ko) - ko * (k ? 6 : 2);
    g.strokeStyle = k ? MASCOT.beak : MASCOT.beakDk; ln(g, [-4, -30 + bob, fx, fy, fx + 9, fy]);
  }
  // body, tail and wing
  const tilt = 0.1 * run * (1 - ko) - 0.3 * pose.rear * (1 - ko) + 0.12 * pose.honk * (1 - ko) + 0.13 * sad + Math.sin(T * 42) * 0.14 * wake;
  g.save(); g.translate(-4, -46 + bob + sigh * 0.5); g.rotate(tilt);
  g.fillStyle = col.white; tri(g, -28, -10, -54, -27 + 16 * sad + 5 * Math.sin(T * 18) * (pose.honk + sq) + Math.sin(T * 52) * 7 * wake, -20, -20 + 6 * sad);
  ell(g, 0, 0, 37, 24);
  g.save(); g.translate(-4, -1 + 3 * sad); g.rotate(-0.12 + 0.32 * Math.sin(pose.stride) * run * (1 - ko) - 0.9 * pose.rear * (1 - ko) + 0.25 * ko + 0.32 * sad + Math.sin(T * 48) * 0.52 * wake); g.fillStyle = col.shade; ell(g, -8, 2, 21, 12); g.restore();
  g.restore();
  // neck: a tube from the body to wherever the head is
  const nbx = 20, nby = -58 + bob + sigh * 0.5;
  let hx = 46, hy = -102 + bob * 0.6, ha = 0.08;
  hx += (22 - 46) * pose.rear * (1 - pose.honk) * (1 - ko) + (66 - 46) * pose.honk * (1 - ko) + 14 * ko + 10 * sad + Math.sin(T * 48) * 7.5 * wake;
  hy += (-134 + 102) * pose.rear * (1 - pose.honk) * (1 - ko) + (-108 + 102) * pose.honk * (1 - ko) + 22 * ko + 32 * sad + sigh + Math.cos(T * 48) * 2.5 * wake;
  ha += -0.5 * pose.rear * (1 - pose.honk) * (1 - ko) - 0.16 * pose.honk * (1 - ko) + 0.45 * ko + 0.40 * sad + Math.sin(T * 48) * 0.36 * wake;
  if (pose.bite && pose.bite.k > 0 && ko < 0.2) {
    const bx = (pose.bite.x - x) / (S * f), by = (pose.bite.y - y) / (S * sqz), k = pose.bite.k;
    ha = mix(ha, Math.atan2(by - nby, bx - nbx), k); hx = mix(hx, bx - 26 * Math.cos(ha), k); hy = mix(hy, by - 26 * Math.sin(ha), k);
  }
  g.strokeStyle = col.white; g.lineWidth = 16; g.beginPath(); g.moveTo(nbx, nby); g.quadraticCurveTo(nbx + (hx - nbx) * 0.2 - 3, nby + (hy - nby) * 0.72, hx, hy); g.stroke();
  // gold V-chain & visitor ID badge hanging around his neck (matches wallet art.js + goosecoin site — wraps behind neck, no bar across front)
  {
    const cpx = nbx + (hx - nbx) * 0.2 - 3, cpy = nby + (hy - nby) * 0.72;
    const t = 0.17, mt = 1 - t;
    const ncx = mt * mt * nbx + 2 * mt * t * cpx + t * t * hx;
    const ncy = mt * mt * nby + 2 * mt * t * cpy + t * t * hy;
    const tx = 2 * mt * (cpx - nbx) + 2 * t * (hx - cpx);
    const ty = 2 * mt * (cpy - nby) + 2 * t * (hy - cpy);
    const tlen = Math.hypot(tx, ty) || 1;
    // Right-hand normal across the neck width (neck lineWidth = 16 -> edges at +-7.4);
    // keep a minimum horizontal spread so the V-chain never collapses during horizontal reaches.
    let nx = -ty / tlen, ny = tx / tlen;
    if (nx < 0) { nx = -nx; ny = -ny; }
    const sepX = Math.max(4.8, nx * 7.4);
    const sepY = ny * 7.4 * (Math.abs(nx) < 0.5 ? 0.45 : 1);
    const lx = ncx - sepX, ly = ncy - sepY;
    const rx = ncx + sepX, ry = ncy + sepY;
    const sw = Math.sin(pose.stride * 0.5) * 4.0 * run - 4.0 * run;
    const bk = pose.bite ? Math.max(0, Math.min(1, pose.bite.k)) : 0;
    const bx = ncx + mix(3.2 + sw, sw * 0.35, bk);
    const by = ncy + mix(27.5, 25, bk);
    const yolkDk = col.yolkD || "#C98A0C";

    // Clean golden V-chain coming from both sides of the neck down to the badge (never crossing over the front of the neck)
    g.lineCap = "round"; g.lineJoin = "round";
    g.strokeStyle = col.yolk; g.lineWidth = 2.3;
    ln(g, [lx, ly, bx, by, rx, ry]);

    // Swinging gold VISITOR ID badge with miniature goose mugshot (exact art.js detail)
    g.save();
    g.translate(bx, by);
    g.rotate(0.07 - sw * 0.03);
    // Sleek card with subtle darker gold edge so it stays crisp on white feathers
    g.fillStyle = yolkDk; rr(g, -7.2, -0.6, 14.4, 18.4, 2.9);
    g.fillStyle = col.yolk; rr(g, -6.6, 0.0, 13.2, 17.2, 2.4);
    // Dark photo frame with mini goose portrait
    g.fillStyle = col.ink; g.fillRect(-4.4, 2.4, 8.8, 6.8);
    g.fillStyle = col.white; ell(g, -0.5, 5.9, 2.1, 2.1);
    g.fillStyle = MASCOT.beak; g.fillRect(1.0, 5.2, 2.8, 1.4);
    // Two ID text lines below photo
    g.fillStyle = col.ink;
    g.fillRect(-4.4, 11.0, 8.8, 1.4);
    g.fillRect(-4.4, 13.5, 5.6, 1.4);
    g.restore();
  }
  // head
  g.save(); g.translate(hx, hy); g.rotate(ha);
  const op = pose.open;
  g.save(); g.rotate(op * 0.5); g.fillStyle = MASCOT.beakDk; tri(g, 6, 1, 32, 3, 6, 10); g.restore();
  if (op > 0.08) { g.fillStyle = MASCOT.mouth; tri(g, 8, 0, 30, -3 - op * 8, 28, 4 + op * 11); }
  g.save(); g.rotate(-op * 0.45); g.fillStyle = MASCOT.beak; g.beginPath(); g.moveTo(6, -8); g.lineTo(26, -6); g.lineTo(37, 0); g.lineTo(6, 3); g.closePath(); g.fill();
  if (op > 0.3) { g.fillStyle = col.white; for (let k = 0; k < 4; k++) tri(g, 12 + k * 5, 2, 14.5 + k * 5, 6.5, 17 + k * 5, 2); }
  g.restore();
  g.fillStyle = col.white; ell(g, 0, 0, 13, 12.5);
  // Curved dark temple arm / strap hugging the back of his head into the pushed-up goggles (exact wallet art.js + site look)
  g.strokeStyle = col.ink; g.lineWidth = 2.8; g.lineCap = "round";
  g.beginPath(); g.arc(0, 0, 12.6, Math.PI * 1.07, Math.PI * 1.59); g.stroke();
  g.save(); g.translate(2.0, -13.2); g.rotate(-0.33 + ko * 0.24 + Math.sin(T * 48) * 0.18 * wake); g.fillStyle = col.ink; rr(g, -9.4, -5.8, 18.8, 11.4, 4.2); g.fillStyle = col.mint; rr(g, -7.1, -3.8, 14.2, 7.4, 3); g.restore();   // lab goggles, pushed up
  if (ko > 0.45) {
    // Cartoon dizzy X-eye when knocked out by a falling satellite!
    g.strokeStyle = col.ink; g.lineWidth = 2.4; g.lineCap = "round";
    ln(g, [1.8, -4.6, 7.2, 0.8]);
    ln(g, [7.2, -4.6, 1.8, 0.8]);
  } else {
    g.fillStyle = col.ink; ell(g, 4.5, -2, 2.3, 2.3);
    if (sad > 0.35) {
      // Tiny white glistening highlight + welled-up blue tear + puppy-dog sad brow!
      g.fillStyle = col.white; ell(g, 5.2, -2.8, 0.9, 0.9);
      g.fillStyle = "#74C7E5"; ell(g, 6.2, 0.8, 1.8 * sad, 1.4 * sad);
      g.strokeStyle = col.ink; g.lineWidth = 2.4; g.lineCap = "round";
      ln(g, [mix(-1, -1.2, sad), mix(-8.5, -4.2, sad), mix(10, 9.2, sad), mix(-4.5, -8.8, sad)]);
    } else {
      g.strokeStyle = col.ink; g.lineWidth = 2.6; ln(g, [-1, -8.5, 10, -4.5]);                                                                              // the brow that never relaxes
    }
  }
  if (pose.loot >= 0 && op < 0.5 && ko < 0.3) loot(g, col, pose.loot, 33, 6, T);
  g.restore();
  g.restore();

  // Compute upright world head position (accounting for KO tip-over) & draw spinning dizzy stars when KO'd!
  let wx = x + S * f * hx;
  let wy = y + S * sqz * hy;
  if (ko > 0.001) {
    const ang = -1.34 * ko;
    const lx = hx, ly = hy + 14 + 16 * ko;
    const rx = lx * Math.cos(ang) - ly * Math.sin(ang);
    const ry = lx * Math.sin(ang) + ly * Math.cos(ang) - 14;
    wx = x + S * f * rx;
    wy = y + S * sqz * ry;
    if (ko > 0.4) {
      g.save();
      g.globalAlpha = Math.min(1, (ko - 0.4) / 0.35);
      for (let i = 0; i < 3; i++) {
        const a = T * 4.4 + (i * TAU) / 3;
        const sx = wx + Math.cos(a) * 24 * S;
        const sy = wy - 16 * S + Math.sin(a) * 7 * S;
        const r = 4.6 * S;
        g.fillStyle = i % 2 === 0 ? col.yolk : col.white;
        g.strokeStyle = col.ink;
        g.lineWidth = 1.4;
        g.beginPath();
        g.moveTo(sx, sy - r); g.lineTo(sx + r, sy); g.lineTo(sx, sy + r); g.lineTo(sx - r, sy);
        g.closePath();
        g.fill(); g.stroke();
      }
      g.restore();
    }
  }
  return { x: wx, y: wy };
}
  return { drawMascot, LOOT_KINDS, MASCOT };
})();

  const COL = {
    paper: '#F6EAD7',
    paper2: '#EEDFC6',
    line: '#D9C6A8',
    lineD: '#CDB995',
    ink: '#2B2A3A',
    mute: '#5E5A66',
    clay: '#E07A4F',
    clayD: '#B9532B',
    mint: '#7FC8B2',
    mintD: '#2F7F6C',
    yolk: '#F4B728',
    yolkD: '#C98A0C',
    white: '#FFFDF7',
    shade: '#E6DCC8',
    sky: '#D5EBDD',
    skySh: '#B3D6C4',
    grass: '#6FBBA4',
    ground: 'rgba(47,127,108,0.34)',
  };

  const LOGICAL_W = 704;
  const LOGICAL_H = 594;
  const LOGICAL_SCALE = LOGICAL_W / 640;
  const NEST_X = 352;
  const NEST_Y = 166;
  const EGG_X = 352;
  const EGG_Y = 144;
  const EGG_GRAB_RADIUS = 48;
  const GOOSE_BASE_X = 492;
  const GOOSE_BASE_Y = 222;
  const PAD = { x: 168, y: 478, w: 368, h: 86 };
  const TOUCH_HAND_OFFSET_Y = 74;
  const TOUCH_HOLD_MS = 360;
  const BITE_SHOWCASE_SECS = 2.9;
  const PICKUP_REACT_DELAY_MS = 420;
  const PICKUP_RAMP_MS = 600;
  const PICKUP_DELAY_MAX_DIST = 65;
  const PICKUP_DELAY_TOUCH_MAX_DIST = 85;
  const METALLIC_EGGS = new Set(['bronze', 'silver', 'golden']);
  const EGG_ALERT_FLOOR = { white: 0.12, brown: 0.14, speckled: 0.17, bronze: 0.19, silver: 0.21, golden: 0.24 };
  const EGG_PICKUP_BUMP = { white: 0.30, brown: 0.30, speckled: 0.30, bronze: 0.30, silver: 0.31, golden: 0.32 };

  function mount(canvas, app, SENS, hooks) {
    let alive = true;
    let rafId = 0;

    const toast = (a, b, c) => hooks.toast && hooks.toast(a, b, c);
    const updateMeterUI = () => hooks.updateMeterUI && hooks.updateMeterUI();
    const updateRocketUi = () => hooks.updateRocketUi && hooks.updateRocketUi();
    const syncOverlayAndHud = () => hooks.syncOverlayAndHud && hooks.syncOverlayAndHud();
    const triggerBiteVisuals = (bx, by, report) => hooks.triggerBiteVisuals && hooks.triggerBiteVisuals(bx, by, report);
    const beginSneak = () => hooks.beginSneak && hooks.beginSneak();
    const disarmSneak = msg => hooks.disarmSneak && hooks.disarmSneak(msg);
    const hasActivePaidKo = () => Boolean(hooks.hasActivePaidKo && hooks.hasActivePaidKo());
    const isPendingPaidKoProtected = () => Boolean(hooks.isPendingPaidKoProtected && hooks.isPendingPaidKoProtected());
    const isReducedMotion = () => Boolean(hooks.isReducedMotion && hooks.isReducedMotion());
    const isTouchExperience = () => Boolean(app.pointerType === 'touch');
    const isNestVisuallyEmpty = () => Boolean(app.dailyPool && app.dailyPool.isEmpty);
    const cooldownRemainingSecs = () => {
      if (!app.cooldown.active) return 0;
      const rem = (app.cooldown.untilPerfMs - performance.now()) / 1000;
      if (rem <= 0) {
        if (hooks.onCooldownExpired) hooks.onCooldownExpired();
        return 0;
      }
      return rem;
    };

    function isAboveStartBox(hy = app.hand.y) {
      return hy < PAD.y;
    }

    function clearTransientGameplayVisuals(clearParticles = false) {
      app.hand.bandaged = false;
      app.biteImpactMs = 0;
      app.hand.grabAmt = 0;
      app.trail = [];
      app.speedWindow = [];
      app.goose.bite = null;
      if (clearParticles) app.particles = [];
    }

    function getPickupReactionState(nowMs) {
      if (app.phase !== 'carrying') return { inDelay: false, rampT: 0 };
      if (app.wakeGraceAtMs > 0) {
        const wakeElapsed = Math.max(0, nowMs - app.wakeGraceAtMs);
        if (wakeElapsed < PICKUP_REACT_DELAY_MS) return { inDelay: true, rampT: 0 };
        const wakeRamp = Math.min(1, (wakeElapsed - PICKUP_REACT_DELAY_MS) / PICKUP_RAMP_MS);
        if (wakeRamp < 1) return { inDelay: false, rampT: wakeRamp };
        app.wakeGraceAtMs = 0;
      }
      if (app.pickupAtMs <= 0) return { inDelay: false, rampT: 0 };
      const maxDist = app.pointerType === 'touch' ? PICKUP_DELAY_TOUCH_MAX_DIST : PICKUP_DELAY_MAX_DIST;
      const pullDist = Math.hypot(app.hand.x - EGG_X, app.hand.y - EGG_Y);
      if (app.pickupPending && pullDist <= maxDist) {
        return { inDelay: true, rampT: 0 };
      }
      const elapsed = Math.max(0, nowMs - app.pickupAtMs);
      if (elapsed < PICKUP_REACT_DELAY_MS && pullDist <= maxDist) {
        return { inDelay: true, rampT: 0 };
      }
      const distProgress = pullDist > maxDist
        ? Math.min(1, (pullDist - maxDist) / 140)
        : 0;
      const timeProgress = elapsed > PICKUP_REACT_DELAY_MS
        ? Math.min(1, (elapsed - PICKUP_REACT_DELAY_MS) / PICKUP_RAMP_MS)
        : 0;
      return { inDelay: false, rampT: Math.max(timeProgress, distProgress) };
    }

    function releaseTruckCrew() {
      app.scientists.forEach(s => {
        if (s && s.mode === 'crew') {
          s.mode = 'wander';
          s.pause = 0.25;
          pickScientistWaypoint(s, false);
        }
      });
      app.truck.crewIndices = [];
    }

    function resetRocket(animatePop = false, repairCampus = true) {
      const r = app.rocket;
      const padBrokenNow = !repairCampus && Boolean(app.damagedBuildings.launchpad || app.rocketPaid.padBroken);
      const keepBoughtOnPad = Boolean(
        !padBrokenNow && app.rocketPaid.creditsUsable > 0 && !hasActivePaidKo() && app.phase !== 'bitten'
      );
      r.state = keepBoughtOnPad ? 'idle' : 'gone';
      r.padOwner = keepBoughtOnPad ? 'paid' : 'empty';
      if (repairCampus) {
        r.hasLaunched = false;
        r.freeRocketUsed = false;
        r.lostDebris = false;
      }
      r.paidTriggered = false;
      r.pendingFreeLoad = false;
      r.pendingLuckyLaunch = false;
      r.waitLeft = 0.9 + Math.random() * 4.2;
      r.igniteLeft = 0;
      r.armRetract = keepBoughtOnPad ? 0 : 1;
      r.yOff = 0;
      r.vy = 0;
      r.smokeAcc = 0;
      r.popAnimMs = (animatePop && keepBoughtOnPad) ? performance.now() : 0;

      releaseTruckCrew();
      app.truck.state = 'idle';
      app.truck.autoLaunch = true;
      app.truck.pendingOutcome = null;

      const sat = app.satellite;
      sat.state = 'idle';
      sat.waitLeft = 0;
      sat.hitGoose = false;
      sat.forceTargetGoose = false;
      sat.targetKind = 'meadow';
      sat.targetBuilding = null;
      sat.targetSciIdx = -1;
      sat.ownerGen = 0;
      sat.demoTriggered = false;
      sat.paidOutcome = null;
      app.goose.koLeft = 0;
      app.goose.koAmt = 0;
      app.goose.koWakeLeft = 0;
      app.goose.koWakeRuffled = false;
      app.goose.koWasDown = false;
      app.goose.koOwnerGen = 0;
      app.goose.postWinNapUntilMs = 0;
      if (repairCampus) {
        app.crashedSatellites = [];
        app.damagedBuildings = { dish: false, obs: false, lab: false, mast: false, launchpad: false };
        app.rocketPaid.padBroken = false;
        app.rocketPaid.pendingLostRockets = 0;
        app.night.active = false;
        app.night.forceSunHit = false;
        app.night.rocketArc = null;
        app.night.sunHalf = null;
        app.night.flash = 0;
        app.night.obsAngle = -0.5;
        app.eggBroken = { active: false, stage: 'idle', layLeft: 0, laid: false, splatAtMs: 0 };
        app.scientists.forEach(s => { s.koLeft = 0; s.koAmt = 0; });
        updateMeterUI();
      }
    }

    function repairCampusIfNeeded() {
      if (
        app.truck.state !== 'idle' ||
        app.rocket.paidTriggered ||
        hasActivePaidKo() ||
        app.night.rocketArc ||
        app.satellite.state === 'pending' ||
        app.satellite.state === 'falling'
      ) {
        app.pendingCampusRepair = true;
        return;
      }
      app.pendingCampusRepair = false;
      const campusNeedsReset =
        app.rocket.hasLaunched ||
        app.rocket.freeRocketUsed ||
        app.rocket.pendingFreeLoad ||
        (app.rocket.state !== 'gone' && app.rocketPaid.creditsUsable <= 0) ||
        app.night.active ||
        app.crashedSatellites.length > 0 ||
        app.damagedBuildings.dish ||
        app.damagedBuildings.obs ||
        app.damagedBuildings.lab ||
        app.damagedBuildings.mast ||
        app.damagedBuildings.launchpad ||
        app.rocketPaid.padBroken ||
        app.scientists.some(s => s.koLeft > 0);
      if (campusNeedsReset) resetRocket(false, true);
    }

    function triggerEggRefillAnim() {
      app.eggPopAnimMs = performance.now();
      app.goose.squatLeft = 0.56;
      app.goose.idleHonkLeft = 0.46;
      app.goose.pauseLeft = 0.7;
      spawnEggCelebration(EGG_X, EGG_Y, false);
    }

    function triggerBlockHonk() {
      const g = app.goose;
      if (
        g.koLeft > 0 ||
        isNestVisuallyEmpty() ||
        app.eggBroken.active ||
        app.phase === 'sneaking' ||
        app.phase === 'carrying' ||
        app.phase === 'bitten' ||
        app.phase === 'grabbed' ||
        g.shooLeft > 0 ||
        g.shooChaseLeft > 0 ||
        app.alertness >= 0.35
      ) {
        return;
      }
      g.idleHonkLeft = 1.05;
      g.squatLeft = 0.42;
      g.pauseLeft = Math.max(g.pauseLeft, 0.85);
    }

    function dispatchRocketTruck({ paidOutcome = null, autoLaunch = true, silent = false, owner = 'free' } = {}) {
      releaseTruckCrew();
      app.rocket.state = 'gone';
      app.rocket.padOwner = 'empty';
      app.rocket.yOff = 0;
      app.rocket.vy = 0;
      app.rocket.armRetract = 1;
      app.rocket.paidTriggered = Boolean(autoLaunch && paidOutcome);
      const tr = app.truck;
      tr.state = 'backing';
      tr.x = 776;
      tr.y = campusRoadY(704) - 4;
      tr.wheelRot = 0;
      tr.t = 0;
      tr.hoistProg = 0;
      tr.bedAngle = 0.48;
      tr.hasRocket = true;
      tr.autoLaunch = Boolean(autoLaunch);
      tr.payloadOwner = owner === 'paid' ? 'paid' : 'free';
      tr.pendingOutcome = paidOutcome;
      tr.crewIndices = app.scientists
        .map((s, idx) => ({ s, idx }))
        .filter(({ s }) => s.koLeft <= 0)
        .sort((a, b) => Math.abs(a.s.x - 504) - Math.abs(b.s.x - 504))
        .slice(0, 2)
        .map(item => item.idx);
      tr.crewIndices.forEach((idx, slot) => {
        const s = app.scientists[idx];
        s.mode = 'crew';
        s.pause = 0;
        s.crewSlot = slot;
      });
      if (!silent) {
        toast('Rocket truck backing in!', 'Campus scientists are hoisting a fresh rocket onto the launchpad!');
      }
      updateRocketUi();
    }

    function maybeLoadBoughtRocket() {
      if (
        app.rocketPaid.creditsUsable > 0 &&
        !app.damagedBuildings.launchpad &&
        !app.rocketPaid.padBroken &&
        app.truck.state === 'idle' &&
        app.goose.koLeft <= 0 &&
        !hasActivePaidKo() &&
        !app.night.rocketArc &&
        app.satellite.state !== 'pending' &&
        app.satellite.state !== 'falling' &&
        app.phase !== 'bitten' &&
        app.phase !== 'grabbed'
      ) {
        if (app.rocket.state === 'idle' && app.rocket.padOwner === 'free' && app.phase === 'ready') {
          app.rocket.padOwner = 'paid';
          app.rocket.freeRocketUsed = false;
          updateRocketUi();
          return;
        }
        if (app.rocket.state === 'gone') {
          dispatchRocketTruck({ paidOutcome: null, autoLaunch: false, silent: true, owner: 'paid' });
        }
      }
    }

    function triggerPaidRocketLaunch(outcome) {
      const koStillActive = outcome && outcome.ko_still_active !== false;
      const rawRemKoSecs = (outcome && Number.isFinite(outcome.ko_remaining_secs)) ? Math.max(0, outcome.ko_remaining_secs) : 0;
      const koEffective = Boolean(outcome && outcome.ko_hit && koStillActive && rawRemKoSecs > 0);
      const nowPerf = performance.now();
      const grantUntilPerfMs = koEffective ? (nowPerf + rawRemKoSecs * 1000) : 0;
      if (koEffective) {
        app.rocketPaid.koExpiredLocal = false;
        app.rocketPaid.koExpiredGrantId = '';
        app.rocketPaid.koExpiredUntilPerfMs = 0;
        app.rocketPaid.koGrantUntilPerfMs = grantUntilPerfMs;
        app.rocketPaid.koGrantUpperPerfMs = grantUntilPerfMs;
        app.rocketPaid.koServerUntilPerfMs = grantUntilPerfMs;
      }
      const paidOutcome = {
        ko_hit: koEffective,
        grantId: koEffective ? ((outcome && outcome.grant_id) || '') : '',
        koGrantUntilPerfMs: grantUntilPerfMs,
        koUntilPerfMs: grantUntilPerfMs,
        target_kind: (outcome && outcome.target_kind) || 'meadow',
        target_building: (outcome && outcome.target_building) || null,
        target_sci_idx: Number.isFinite(outcome && outcome.target_sci_idx) ? outcome.target_sci_idx : -1,
        pad_broken: Boolean(outcome && (outcome.pad_broken || outcome.target_kind === 'launchpad')),
        lost_rockets: Math.max(0, Number(outcome && outcome.lost_rockets) || 0),
      };
      app.satellite.paidOutcome = paidOutcome;
      app.satellite.forceTargetGoose = paidOutcome.ko_hit;
      app.satellite.demoTriggered = false;
      app.satellite.ownerGen = app.attemptGen;
      if (app.satellite.state !== 'idle') {
        app.satellite.state = 'idle';
        app.satellite.waitLeft = 0;
      }
      if (app.rocket.state === 'idle' && app.truck.state === 'idle') {
        if (app.rocket.padOwner === 'free') app.rocket.freeRocketUsed = false;
        app.rocket.paidTriggered = true;
        app.rocket.padOwner = 'paid';
        app.rocket.state = 'ignite';
        app.rocket.igniteLeft = 0.85;
        app.rocket.smokeAcc = 0;
        toast('Rocket launched!', 'Incoming satellite — watch where it lands!');
        updateRocketUi();
      } else {
        dispatchRocketTruck({ paidOutcome, autoLaunch: true, silent: false, owner: 'paid' });
      }
    }

  function spawnFeatherBurst(x, y) {
    for (let i = 0; i < 18; i++) {
      const a = (Math.PI * 2 * i) / 18 + (Math.random() - 0.5) * 0.4;
      const spd = 85 + Math.random() * 170;
      app.particles.push({
        kind: i % 4 === 0 ? 'star' : 'feather',
        x,
        y,
        vx: Math.cos(a) * spd,
        vy: Math.sin(a) * spd - 45,
        rot: Math.random() * Math.PI * 2,
        vrot: (Math.random() - 0.5) * 9,
        size: 6 + Math.random() * 7,
        color: i % 4 === 0 ? COL.clay : COL.white,
        life: 1.0,
        decay: 0.9 + Math.random() * 0.6,
      });
    }
  }

  function spawnEggCelebration(x, y, isGold) {
    const palette = isGold
      ? [COL.yolk, COL.white, COL.yolkD, COL.clay]
      : [COL.mint, COL.yolk, COL.white, COL.clay];
    const count = isGold ? 34 : 18;
    for (let i = 0; i < count; i++) {
      const a = (Math.PI * 2 * i) / count + (Math.random() - 0.5) * 0.3;
      const spd = (isGold ? 110 : 75) + Math.random() * 155;
      app.particles.push({
        kind: 'diamond',
        x,
        y,
        vx: Math.cos(a) * spd,
        vy: Math.sin(a) * spd - 70,
        rot: Math.random() * Math.PI,
        vrot: (Math.random() - 0.5) * 6,
        size: (isGold ? 7 : 5) + Math.random() * 5,
        color: palette[i % palette.length],
        life: 1.0,
        decay: 0.65 + Math.random() * 0.5,
      });
    }
  }

  /* ============================================================================
   * 10. Flat Cut-Paper Canvas Renderer (60 FPS)
   * ========================================================================== */
  const ctx = canvas.getContext('2d');
  let lastFrameMs = performance.now();

  function rr(c, x, y, w, h, r) {
    c.beginPath();
    c.moveTo(x + r, y);
    c.arcTo(x + w, y, x + w, y + h, r);
    c.arcTo(x + w, y + h, x, y + h, r);
    c.arcTo(x, y + h, x, y, r);
    c.arcTo(x, y, x + w, y, r);
    c.closePath();
  }

  function drawDiamond(c, x, y, s, color) {
    c.fillStyle = color;
    c.beginPath();
    c.moveTo(x, y - s);
    c.lineTo(x + s, y);
    c.lineTo(x, y + s);
    c.lineTo(x - s, y);
    c.closePath();
    c.fill();
  }

  function ell(c, x, y, rx, ry, r = 0) {
    c.beginPath();
    c.ellipse(x, y, Math.max(0.01, rx), Math.max(0.01, ry), r, 0, Math.PI * 2);
    c.fill();
  }

  function tri(c, x1, y1, x2, y2, x3, y3) {
    c.beginPath();
    c.moveTo(x1, y1);
    c.lineTo(x2, y2);
    c.lineTo(x3, y3);
    c.closePath();
    c.fill();
  }

  function ln(c, pts) {
    c.beginPath();
    for (let i = 0; i < pts.length; i += 2) {
      if (i) c.lineTo(pts[i], pts[i + 1]);
      else c.moveTo(pts[i], pts[i + 1]);
    }
    c.stroke();
  }

  function outBack(t) {
    const u = Math.max(0, Math.min(1, t)) - 1;
    return 1 + 2.70158 * u * u * u + 1.70158 * u * u;
  }

  // Curved Science Campus loop road Y coordinate at a given canvas X (sweeps cleanly behind the nest basket)
  function campusRoadY(x) {
    const t = (x + 24) / (LOGICAL_W + 48);
    const mt = 1 - t;
    return mt * mt * 166 + 2 * mt * t * 88 + t * t * 166;
  }

  function lerpHex(hexA, hexB, t) {
    const k = Math.max(0, Math.min(1, t));
    if (k <= 0.001) return hexA;
    if (k >= 0.999) return hexB;
    const a = parseInt(hexA.slice(1), 16);
    const b = parseInt(hexB.slice(1), 16);
    const r = Math.round(((a >> 16) & 255) + (((b >> 16) & 255) - ((a >> 16) & 255)) * k);
    const g = Math.round(((a >> 8) & 255) + (((b >> 8) & 255) - ((a >> 8) & 255)) * k);
    const bl = Math.round((a & 255) + ((b & 255) - (a & 255)) * k);
    return `rgb(${r},${g},${bl})`;
  }

  // Deterministic twinkling diamond starfield & drifting orbital pieces matching the wallet sky.js night diorama
  const NIGHT_STARS = (() => {
    let s = 29;
    const rnd = () => { s = (s * 16807) % 2147483647; return (s - 1) / 2147483646; };
    const cols = ['white', 'white', 'white', 'yolk', 'mint', 'clay'];
    const out = [];
    for (let i = 0; i < 38; i++) {
      const x = 14 + rnd() * (LOGICAL_W - 28);
      const y = 7 + rnd() * 76;
      if (Math.hypot(x - 66, y - 30) < 32) continue;
      out.push({
        x,
        y,
        r: 1.5 + rnd() * 2.3,
        c: cols[i % cols.length],
        f: 0.9 + rnd() * 1.7,
        ph: rnd() * Math.PI * 2,
      });
    }
    return out;
  })();

  const NIGHT_SATS = [
    { kind: 'sat', bx: 158, y: 24, s: 0.62, sp: 11.5, rot: -0.18, vr: 0.24 },
    { kind: 'dish', bx: 356, y: 42, s: 0.56, sp: -8.4, rot: 0.28, vr: -0.40 },
    { kind: 'stage', bx: 518, y: 20, s: 0.54, sp: 9.2, rot: 0.85, vr: 0.34 },
    { kind: 'sat', bx: 646, y: 50, s: 0.52, sp: -13.2, rot: 0.22, vr: -0.26 },
  ];

  function drawNightOrbitalPiece(c, kind, x, y, rot, s, alpha) {
    c.save();
    c.globalAlpha = alpha;
    c.translate(x, y);
    c.rotate(rot);
    c.scale(s, s);
    if (kind === 'sat') {
      // Exact wallet sky.js solar-winged satellite with mint porthole & white antenna
      c.fillStyle = COL.yolk;
      c.fillRect(-23, -4.5, 13, 9);
      c.fillRect(10, -4.5, 13, 9);
      c.strokeStyle = COL.ink;
      c.lineWidth = 1.4;
      ln(c, [-16.5, -4.5, -16.5, 4.5]);
      ln(c, [16.5, -4.5, 16.5, 4.5]);
      c.fillStyle = COL.white;
      rr(c, -9, -7.5, 18, 15, 3);
      c.fill();
      c.fillStyle = COL.mint;
      ell(c, 0, 0, 3.4, 3.4);
      c.strokeStyle = COL.white;
      c.lineWidth = 2;
      ln(c, [0, -7, 0, -14]);
    } else if (kind === 'stage') {
      // Wallet sky.js spent rocket stage
      c.fillStyle = COL.white;
      rr(c, -7, -15, 14, 28, 6);
      c.fill();
      c.fillStyle = COL.shade;
      rr(c, 1, -12, 5, 23, 2.5);
      c.fill();
      c.fillStyle = COL.clay;
      c.fillRect(-7, -4, 14, 5);
      c.fillStyle = '#44435A';
      c.beginPath();
      c.moveTo(-5, 13);
      c.lineTo(5, 13);
      c.lineTo(8, 19);
      c.lineTo(-8, 19);
      c.closePath();
      c.fill();
    } else {
      // Wallet sky.js small drifting orbital dish
      c.strokeStyle = COL.white;
      c.lineWidth = 2.6;
      c.lineCap = 'round';
      ln(c, [0, 2, 0, 13]);
      c.fillStyle = COL.shade;
      ell(c, 0, 1.5, 14, 8, 0.3);
      c.fillStyle = COL.white;
      ell(c, 0, 0, 14, 7.5, 0.3);
      c.fillStyle = COL.shade;
      ell(c, 1, 1, 9, 4, 0.3);
      c.fillStyle = COL.yolk;
      ell(c, -3, -7, 2.6, 2.6);
    }
    c.restore();
  }

  function updateNightSky(dt, tSec) {
    const nt = app.night;
    const targetLvl = nt.active ? 1 : 0;
    if (nt.level !== targetLvl) {
      const rate = nt.active ? 0.92 : 1.35;
      nt.level = nt.active
        ? Math.min(1, nt.level + dt * rate)
        : Math.max(0, nt.level - dt * rate);
    }
    if (nt.flash > 0) {
      nt.flash = Math.max(0, nt.flash - dt * 2.6);
    }

    // Smoothly pan the observatory telescope left-to-right at night (frozen completely when damaged!)
    if (!app.damagedBuildings.obs) {
      const obsTarget = nt.level > 0.05
        ? Math.sin(tSec * 0.30) * 0.58
        : -0.5;
      nt.obsAngle += (obsTarget - nt.obsAngle) * Math.min(1, dt * 3.0);
    }

    // Animate the tumbling sheared-off half-sun disc after impact!
    if (nt.sunHalf) {
      const sh = nt.sunHalf;
      sh.x += sh.vx * dt;
      sh.y += sh.vy * dt;
      sh.vy += 170 * dt;
      sh.rot += sh.vrot * dt;
      sh.life -= dt * 0.55;
      if (Math.random() < dt * 16 && sh.life > 0.25) {
        app.particles.push({
          kind: 'diamond',
          x: sh.x + (Math.random() - 0.5) * 14,
          y: sh.y + (Math.random() - 0.5) * 14,
          vx: (Math.random() - 0.5) * 45,
          vy: (Math.random() - 0.5) * 35,
          rot: Math.random() * Math.PI,
          vrot: (Math.random() - 0.5) * 7,
          size: 3.2 + Math.random() * 2.8,
          color: Math.random() < 0.65 ? COL.yolk : COL.white,
          life: 0.75,
          decay: 1.4,
        });
      }
      if (sh.life <= 0 || sh.y > 165) {
        nt.sunHalf = null;
      }
    }

    // Incoming rocket overshoot streaking into the Sun!
    if (nt.rocketArc) {
      const arc = nt.rocketArc;
      if (arc.phase === 'wait') {
        arc.waitLeft -= dt;
        if (arc.waitLeft <= 0) {
          arc.phase = 'fly';
          arc.t = 0;
        }
      } else if (arc.phase === 'fly') {
        arc.t += dt;
        const p = Math.min(1, arc.t / arc.dur);
        const mt = 1 - p;
        const rx = mt * mt * arc.sx + 2 * mt * p * arc.cx + p * p * arc.ex;
        const ry = mt * mt * arc.sy + 2 * mt * p * arc.cy + p * p * arc.ey;
        if (Math.random() < dt * 34 && ry > -6) {
          spawnRocketSmoke(rx, ry, (Math.random() - 0.5) * 18, (Math.random() - 0.5) * 14, 2.8 + Math.random() * 2.2);
        }
        if (p >= 1) {
          nt.rocketArc = null;
          nt.active = true;
          nt.forceSunHit = false;
          nt.flash = 1.0;
          nt.sunHalf = {
            x: 66,
            y: 30,
            vx: 84,
            vy: -42,
            rot: 0,
            vrot: 5.2,
            life: 1.0,
          };
          app.campusJigMs = performance.now();
          app.shakeAmt = Math.max(app.shakeAmt, 5.5);
          app.satellite.paidOutcome = null;
          app.satellite.demoTriggered = false;
          spawnEggCelebration(66, 30, true);
          updateMeterUI();
          maybeLoadBoughtRocket();
          updateRocketUi();
          if (app.pendingCampusRepair) repairCampusIfNeeded();
          toast('LIGHTS OUT!! Sun bonked!', 'Night cover active — goose is 5% less alert in the dark!');
        }
      }
    }
  }

  function drawCampusCloud(c, x, y, s, nightLvl = 0, alpha = 1) {
    if (alpha <= 0.01) return;
    c.save();
    c.globalAlpha = alpha;
    c.fillStyle = lerpHex(COL.line, '#44435A', nightLvl);
    rr(c, x - 54 * s + 3.5, y - 12 * s + 4, 108 * s, 24 * s, 12 * s);
    c.fill();
    rr(c, x - 26 * s + 3.5, y - 28 * s + 4, 62 * s, 28 * s, 14 * s);
    c.fill();
    c.fillStyle = lerpHex(COL.white, '#696780', nightLvl);
    rr(c, x - 54 * s, y - 12 * s, 108 * s, 24 * s, 12 * s);
    c.fill();
    rr(c, x - 26 * s, y - 28 * s, 62 * s, 28 * s, 14 * s);
    c.fill();
    c.restore();
  }

  function drawCampusBuilding(c, kind, x, y, s, tSec, jigWob) {
    // Ground shadow
    const sw = kind === 'lab' ? 68 : kind === 'obs' ? 48 : kind === 'rocket' ? 46 : kind === 'dish' ? 34 : 18;
    c.fillStyle = COL.ground;
    ell(c, x + 5 * s, y + 1.5, sw * s, sw * 0.26 * s);

    c.save();
    c.translate(x, y);
    c.scale(s * (1 + jigWob), s * (1 - jigWob));

    if (kind === 'dish') {
      const dmg = Boolean(app.damagedBuildings.dish);
      // Radio Dish slowly scanning left-to-right across the sky (or snapped crooked & sparking when hit!)
      c.strokeStyle = COL.ink;
      c.lineWidth = 5;
      c.lineCap = 'round';
      c.lineJoin = 'round';
      ln(c, [-24, 0, 0, -56, 24, 0]);
      ln(c, [0, -56, 0, -6]);
      ln(c, [-14, -24, 14, -24]);
      c.fillStyle = COL.clayD;
      rr(c, -30, -7, 60, 9, 3);
      c.fill();
      const dishAng = dmg ? 0.82 : Math.sin(tSec * 0.36) * 0.62;
      c.save();
      c.translate(dmg ? 10 : 2, dmg ? -68 : -80);
      c.rotate(dishAng);
      c.fillStyle = COL.shade;
      ell(c, 0, 6, 52, 32);
      c.fillStyle = COL.white;
      ell(c, 0, 0, 52, 30);
      c.fillStyle = COL.shade;
      ell(c, 3, 3, 38, 20);
      if (dmg) {
        // Jagged impact crack across dish reflector + bent feed horn
        c.strokeStyle = COL.ink;
        c.lineWidth = 3.5;
        ln(c, [-16, -12, -4, 2, 12, -8, 22, 6]);
        ln(c, [0, 2, 16, -26]);
        c.fillStyle = COL.clayD;
        ell(c, 18, -28, 6, 6);
        if (Math.sin(tSec * 19) > 0.2) {
          drawDiamond(c, 22, -34, 6.5, COL.yolk);
          drawDiamond(c, 10, -20, 4.5, COL.clay);
        }
      } else {
        c.strokeStyle = COL.ink;
        c.lineWidth = 4;
        ln(c, [0, 2, 0, -38]);
        c.fillStyle = COL.clay;
        ell(c, 0, -40, 6.5, 6.5);
        // Animated expanding radar arcs sweeping along with the dish
        c.strokeStyle = COL.white;
        c.lineWidth = 3.6;
        c.lineCap = 'round';
        for (let n = 0; n < 3; n++) {
          const q = (tSec * 0.68 + n / 3) % 1;
          c.globalAlpha = 0.95 * (1 - q);
          c.beginPath();
          c.arc(0, -40, 14 + q * 36, -Math.PI / 2 - 0.62, -Math.PI / 2 + 0.62);
          c.stroke();
        }
        c.globalAlpha = 1;
      }
      c.restore();
    } else if (kind === 'obs') {
      const dmg = Boolean(app.damagedBuildings.obs);
      // Observatory Dome + Telescope (dented dome + bent telescope when hit by a satellite!)
      c.fillStyle = COL.white;
      rr(c, -46, -52, 92, 52, 4);
      c.fill();
      c.fillStyle = COL.shade;
      c.fillRect(18, -52, 28, 50);
      c.fillStyle = COL.clay;
      c.beginPath();
      c.arc(0, -52, 48, Math.PI, 0);
      c.closePath();
      c.fill();
      c.fillStyle = COL.clayD;
      c.beginPath();
      c.moveTo(0, -52);
      c.arc(0, -52, 48, -1.1, 0);
      c.closePath();
      c.fill();
      if (dmg) {
        // Jagged impact crater punched into the terracotta observatory dome!
        c.fillStyle = COL.ink;
        c.beginPath();
        c.moveTo(-20, -96);
        c.lineTo(-8, -74);
        c.lineTo(4, -84);
        c.lineTo(18, -68);
        c.lineTo(28, -86);
        c.lineTo(10, -98);
        c.closePath();
        c.fill();
        c.strokeStyle = COL.clayD;
        c.lineWidth = 3;
        ln(c, [-26, -78, -8, -74, 18, -68, 34, -72]);
        // Snapped, motionless broken telescope drooping sideways with dead lens (never moves day or night!)
        c.strokeStyle = COL.ink;
        c.lineWidth = 9.5;
        c.lineCap = 'round';
        ln(c, [-14, -76, -34, -82, -50, -74]);
        c.fillStyle = COL.mute;
        ell(c, -52, -73, 6.2, 6.2);
      } else {
        const obsAng = Number.isFinite(app.night.obsAngle) ? app.night.obsAngle : -0.5;
        const nl = app.night.level || 0;
        c.save();
        c.translate(0, -52);
        c.rotate(obsAng);
        // Subtle moonlit stargazing cone sweeping the sky as the observatory tracks stars at night!
        if (nl > 0.12) {
          c.save();
          c.globalAlpha = 0.16 * nl;
          c.fillStyle = COL.yolk;
          tri(c, -6, -72, 6, -72, 0, -142);
          c.globalAlpha = 0.08 * nl;
          tri(c, -18, -142, 18, -142, 0, -68);
          c.restore();
        }
        c.fillStyle = COL.ink;
        c.fillRect(-7, -49, 14, 36);
        c.strokeStyle = COL.ink;
        c.lineWidth = 9.5;
        c.lineCap = 'round';
        ln(c, [0, -28, 0, -68]);
        c.fillStyle = COL.yolk;
        ell(c, 0, -71, 6.5, 6.5);
        c.restore();
      }
      c.fillStyle = COL.ink;
      c.fillRect(-48, -56, 96, 5);
      rr(c, -9, -28, 18, 28, 8);
      c.fill();
    } else if (kind === 'rocket') {
      // Striped Rocket & Launchpad Gantry (or snapped, smoking rubble when hit by a falling satellite!)
      const r = app.rocket;
      const dmg = Boolean(app.damagedBuildings.launchpad);
      c.fillStyle = COL.paper2;
      rr(c, -52, -9, 104, 11, 4);
      c.fill();
      if (dmg) {
        // Blast crater + cracks across the smashed concrete pad
        c.fillStyle = COL.clayD;
        ell(c, 4, -4, 30, 7.5);
        c.fillStyle = COL.ink;
        ell(c, 4, -4, 21, 5);
        c.strokeStyle = COL.ink;
        c.lineWidth = 2.6;
        c.lineCap = 'round';
        ln(c, [-38, -8, -22, -2, -12, -7]);
        ln(c, [18, -8, 28, -1, 42, -6]);
        // Lower gantry stub still anchored to the slab
        c.lineWidth = 4;
        ln(c, [36, -8, 36, -46]);
        ln(c, [50, -8, 50, -46]);
        ln(c, [36, -18, 50, -42]);
        // Snapped upper gantry tower bent sharply over the pad with dangling fuel arms
        c.save();
        c.translate(42, -46);
        c.rotate(-1.02);
        ln(c, [-6, 0, -6, -86]);
        ln(c, [8, 0, 8, -86]);
        for (let gy = -10; gy > -78; gy -= 24) ln(c, [-6, gy, 8, gy - 24]);
        ln(c, [-6, -54, -28, -46]);
        ln(c, [-6, -18, -24, -10]);
        c.restore();
        // Crumpled red/white debris fin on the scorched slab when a spare rocket was wrecked
        if (r.lostDebris) {
          c.save();
          c.translate(-22, -10);
          c.rotate(-0.42);
          c.fillStyle = COL.white;
          rr(c, -11, -8, 22, 12, 5);
          c.fill();
          c.fillStyle = COL.clay;
          tri(c, -12, 4, -22, -4, -10, -6);
          c.strokeStyle = COL.ink;
          c.lineWidth = 2.2;
          ln(c, [-6, -6, 6, 3]);
          c.restore();
        }
        // Crackling electrical sparks at the snapped gantry joint
        if (Math.sin(tSec * 21) > 0.15) {
          drawDiamond(c, 36, -50, 7.5, COL.yolk);
          drawDiamond(c, 26, -40, 5.2, COL.clay);
        }
      } else {
        // Subtle blast pad scorch disc once a rocket has launched this round
        if (r.hasLaunched) {
          c.fillStyle = 'rgba(43,42,58,0.22)';
          ell(c, 0, -4, 18, 4.5);
        }
        c.strokeStyle = COL.ink;
        c.lineWidth = 4;
        c.lineCap = 'round';
        ln(c, [36, -8, 36, -132]);
        ln(c, [50, -8, 50, -132]);
        for (let gy = -18; gy > -120; gy -= 24) ln(c, [36, gy, 50, gy - 24]);
        // Retracting fuel arms pull back smoothly on ignition
        const armTipX = 16 + 19 * r.armRetract;
        ln(c, [36, -100, armTipX, -100]);
        ln(c, [36, -54, armTipX, -54]);
      }

      if (!dmg && r.state !== 'gone') {
        const preHoldShudder = (r.state === 'idle' && app.rocketPaid.holdActive)
          ? Math.sin(tSec * 60) * (0.65 + 1.45 * app.rocketPaid.holdProgress)
          : 0;
        const shudderX = r.state === 'ignite' ? Math.sin(tSec * 78) * 2.2 : preHoldShudder;
        let popS = 1;
        if (r.popAnimMs > 0) {
          const pt = (performance.now() - r.popAnimMs) / 480;
          if (pt >= 1) {
            r.popAnimMs = 0;
          } else {
            popS = Math.max(0.15, outBack(pt));
          }
        }
        c.save();
        c.translate(shudderX, -r.yOff);
        c.scale(popS, popS);

        // Flickering cut-paper flame jet on pre-ignition hold, ignition & liftoff
        const preHoldFlame = r.state === 'idle' && app.rocketPaid.holdActive && app.rocketPaid.holdProgress > 0.15;
        if (preHoldFlame || r.state === 'ignite' || r.state === 'launching') {
          const fFlick = 0.85 + 0.30 * Math.sin(tSec * 58);
          const fLen = (r.state === 'launching' ? 54 : r.state === 'ignite' ? 30 : (10 + 18 * app.rocketPaid.holdProgress)) * fFlick;
          c.fillStyle = COL.clay;
          tri(c, -13, -3, 13, -3, 0, fLen);
          c.fillStyle = COL.yolk;
          tri(c, -8.5, -3, 8.5, -3, 0, fLen * 0.72);
          c.fillStyle = COL.white;
          tri(c, -4.5, -3, 4.5, -3, 0, fLen * 0.40);
        }

        drawRocketFuselage(c, true);
        c.restore();
      }
    } else if (kind === 'lab') {
      const dmg = Boolean(app.damagedBuildings.lab);
      // Science Lab Building with glowing mint/yolk windows & rising chimney smoke puffs (or damaged roof!)
      c.fillStyle = COL.clayD;
      c.fillRect(-48, -108, 16, 34);
      c.fillStyle = COL.ink;
      c.fillRect(-51, -112, 22, 6);
      // Yellow rooftop tank (tilted crookedly when hit!)
      c.save();
      if (dmg) {
        c.translate(29, -86);
        c.rotate(0.42);
        c.translate(-29, 86);
      }
      c.fillStyle = COL.yolk;
      rr(c, 8, -100, 42, 22, 10);
      c.fill();
      c.fillStyle = COL.yolkD;
      c.fillRect(10, -90, 38, 3.5);
      c.fillStyle = COL.ink;
      c.fillRect(16, -80, 4, 6);
      c.fillRect(38, -80, 4, 6);
      c.restore();
      // Main building facade
      c.fillStyle = COL.white;
      c.fillRect(-64, -70, 128, 70);
      c.fillStyle = COL.shade;
      c.fillRect(32, -70, 32, 70);
      c.fillStyle = COL.ink;
      rr(c, -69, -77, 138, 9, 3);
      c.fill();
      if (dmg) {
        // Scorch dent + zigzag crack across roofline
        c.fillStyle = COL.ink;
        ell(c, 10, -74, 24, 7);
        c.strokeStyle = COL.ink;
        c.lineWidth = 3;
        ln(c, [4, -70, 14, -52, 6, -34, 18, -22]);
      }
      // Alternating mint & golden-yellow windows (broken dark windows when damaged; warm glow at night!)
      const labNight = app.night.level || 0;
      for (let r = 0; r < 2; r++) {
        for (let q = 0; q < 4; q++) {
          const broken = dmg && ((r === 0 && (q === 2 || q === 3)) || (r === 1 && q === 3));
          const isLit = (r === 0 && (q === 0 || q === 3)) || (r === 1 && q === 2);
          c.fillStyle = broken ? COL.ink : (isLit ? COL.yolk : COL.mint);
          c.fillRect(-54 + q * 21, -58 + r * 24, 13, 14);
          if (!broken && labNight > 0.15) {
            c.save();
            c.globalAlpha = (isLit ? 0.32 : 0.22) * labNight;
            c.fillStyle = isLit ? COL.yolk : COL.mint;
            c.fillRect(-57 + q * 21, -61 + r * 24, 19, 20);
            c.restore();
          }
        }
      }
      c.fillStyle = COL.clay;
      rr(c, 39, -28, 18, 28, 3);
      c.fill();
      c.fillStyle = COL.mintD;
      c.fillRect(39, -58, 18, 12);
      // Normal working chimney smoke when intact; only dark roof-crater smoke when damaged
      if (dmg) {
        for (let n = 0; n < 3; n++) {
          const p = (tSec * 0.44 + n / 3) % 1;
          c.globalAlpha = 0.85 * (1 - p);
          c.fillStyle = COL.mute;
          const sx = 10 + Math.sin(p * 4.5 + n) * 5 + p * 14;
          const sy = -84 - p * 48;
          ell(c, sx, sy, 5.5 + p * 9, 5.5 + p * 9);
        }
      } else {
        for (let n = 0; n < 3; n++) {
          const p = (tSec * 0.42 + n / 3) % 1;
          c.globalAlpha = 0.92 * (1 - p);
          c.fillStyle = COL.white;
          const sx = -40 + Math.sin(p * 5 + n) * 6 + p * 16;
          const sy = -118 - p * 56;
          ell(c, sx, sy, 6 + p * 10, 6 + p * 10);
        }
      }
      c.globalAlpha = 1;
    } else if (kind === 'mast') {
      const dmg = Boolean(app.damagedBuildings.mast);
      const mastNight = app.night.level || 0;
      // Radio Mast switches cleanly to pale COL.shade strokes at night (matching wallet sky.js!)
      c.strokeStyle = lerpHex(COL.ink, COL.shade, mastNight);
      c.lineWidth = 4.2;
      c.lineCap = 'round';
      c.lineJoin = 'round';
      ln(c, [-22, 0, 0, -72, 22, 0]);
      ln(c, [-12, -42, 12, -42]);
      if (dmg) {
        ln(c, [0, 0, 0, -64]);
        c.save();
        c.translate(0, -64);
        c.rotate(0.68);
        ln(c, [0, 0, 0, -58]);
        ln(c, [-15, -34, 15, -34]);
        ln(c, [-9, -46, 9, -46]);
        c.fillStyle = lerpHex(COL.ink, COL.shade, mastNight);
        ell(c, 0, -62, 5.5, 5.5);
        if (Math.sin(tSec * 23) > 0.1) {
          drawDiamond(c, 4, -64, 6, COL.yolk);
          drawDiamond(c, -6, -54, 4.5, COL.clay);
        }
        c.restore();
      } else {
        ln(c, [0, 0, 0, -122]);
        ln(c, [-15, -98, 15, -98]);
        ln(c, [-9, -110, 9, -110]);
        const on = (tSec * 1.5) % 1 < 0.5;
        c.fillStyle = on ? COL.clay : lerpHex(COL.ink, COL.white, mastNight);
        ell(c, 0, -126, on ? 8.5 : 5, on ? 8.5 : 5);
        if (on) {
          c.globalAlpha = 0.28 + 0.16 * mastNight;
          ell(c, 0, -126, 16, 16);
          c.globalAlpha = 1;
        }
      }
    }

    c.restore();
  }

  function spawnRocketSmoke(x, y, vx, vy, size) {
    app.particles.push({
      kind: 'smoke',
      x,
      y,
      vx,
      vy,
      rot: 0,
      vrot: 0,
      size,
      color: Math.random() < 0.72 ? COL.white : COL.paper2,
      life: 1.0,
      decay: 0.72 + Math.random() * 0.35,
    });
  }

  function updateRocket(dt) {
    const r = app.rocket;
    const rocketX = 504;
    const rocketBaseY = 108;
    const rocketScale = 0.40;

    if (r.state === 'idle') {
      if (app.rocketPaid.holdActive) {
        // Gentle pre-ignition steam vents from the gantry while holding down Launch (3... 2... 1...)
        r.smokeAcc += dt;
        if (r.smokeAcc >= 0.14) {
          r.smokeAcc = 0;
          const side = Math.random() < 0.5 ? -1 : 1;
          spawnRocketSmoke(
            rocketX + side * 6,
            rocketBaseY - 2,
            side * (16 + Math.random() * 18),
            -10 - Math.random() * 10,
            2.8 + Math.random() * 1.8
          );
        }
        return;
      }
      // Trigger randomly after the hand enters the field above the watch line (before OR after grabbing the egg),
      // and NEVER for an un-fired purchased rocket standing on the pad (`padOwner === 'paid'`)!
      // Wait cleanly if a previous rocket's satellite or sun-arc is still in flight or the goose is already KO'd.
      const handInField = (app.phase === 'sneaking' || app.phase === 'carrying') && isAboveStartBox();
      if (r.padOwner !== 'free' || !handInField || app.goose.koLeft > 0 || app.satellite.state !== 'idle' || app.night.rocketArc) return;
      r.waitLeft -= dt;
      if (r.waitLeft <= 0) {
        app.satellite.paidOutcome = null;
        app.satellite.demoTriggered = false;
        app.satellite.forceTargetGoose = false;
        r.state = 'ignite';
        r.igniteLeft = 1.15;
        r.smokeAcc = 0;
      }
    } else if (r.state === 'ignite') {
      r.igniteLeft -= dt;
      r.armRetract = Math.min(1, r.armRetract + dt * 1.4);
      r.smokeAcc += dt;
      while (r.smokeAcc >= 0.055) {
        r.smokeAcc -= 0.055;
        const side = Math.random() < 0.5 ? -1 : 1;
        spawnRocketSmoke(
          rocketX + (Math.random() - 0.5) * 10,
          rocketBaseY - 2,
          side * (26 + Math.random() * 38),
          -8 - Math.random() * 14,
          4.5 + Math.random() * 3.5
        );
      }
      if (r.igniteLeft <= 0) {
        // Free rockets lift off while the hand is actively in the field (before or after grabbing the egg).
        if (!app.satellite.demoTriggered && !r.paidTriggered && !((app.phase === 'sneaking' || app.phase === 'carrying') && isAboveStartBox())) {
          r.state = 'idle';
          r.armRetract = 0;
          r.waitLeft = 0.9 + Math.random() * 4.2;
          return;
        }
        r.state = 'launching';
        r.hasLaunched = true;
        r.vy = 28;
        r.armRetract = 1;
        // Startle any standing scientists hanging out right next to the launchpad (never bonked ones!)
        app.scientists.forEach(s => {
          if (s.koLeft <= 0 && Math.hypot(s.x - rocketX, s.y - rocketBaseY) < 135 && s.z <= 0.5) {
            s.vz = 110 + Math.random() * 45;
            spawnCampusPapers(s.x, s.y - 18, 1);
          }
        });
      }
    } else if (r.state === 'launching') {
      r.vy += 380 * dt;
      r.yOff += r.vy * dt;
      const nozzleY = rocketBaseY - r.yOff * rocketScale;
      r.smokeAcc += dt;
      while (r.smokeAcc >= 0.032) {
        r.smokeAcc -= 0.032;
        if (nozzleY > -18) {
          spawnRocketSmoke(
            rocketX + (Math.random() - 0.5) * 11,
            nozzleY + 2,
            (Math.random() - 0.5) * 24,
            10 + Math.random() * 18,
            5.5 + Math.random() * 4.5
          );
        }
      }
      if (r.yOff > 480) {
        r.state = 'gone';
        r.padOwner = 'empty';
        r.paidTriggered = false;
        const maybeLoadPendingFree = () => {
          if (
            r.pendingFreeLoad &&
            !r.freeRocketUsed &&
            !app.damagedBuildings.launchpad &&
            !app.rocketPaid.padBroken &&
            (app.phase === 'sneaking' || app.phase === 'carrying') &&
            app.truck.state === 'idle' &&
            app.goose.koLeft <= 0
          ) {
            r.pendingFreeLoad = false;
            r.freeRocketUsed = true;
            dispatchRocketTruck({ paidOutcome: null, autoLaunch: false, silent: true, owner: 'free' });
          }
        };
        const po = app.satellite.paidOutcome;
        const paidWantsSun = Boolean(po && !po.ko_hit && po.target_kind === 'sun');
        const demoWantsSun = Boolean(app.night.forceSunHit);
        const freeWantsSun = Boolean(
          !po && !app.satellite.demoTriggered && !app.satellite.forceTargetGoose &&
          !app.attemptKoLucky && !app.night.active && Math.random() < 0.22
        );
        // Slightly longer comic beat when the rocket misses satellites and arcs into the Sun!
        if (!app.night.active && !app.night.rocketArc && (demoWantsSun || paidWantsSun || freeWantsSun)) {
          app.night.rocketArc = {
            phase: 'wait',
            waitLeft: (demoWantsSun || paidWantsSun) ? 1.45 : (1.75 + Math.random() * 0.60),
            t: 0,
            dur: 0.72,
            sx: 582,
            sy: -14,
            cx: 312,
            cy: 6,
            ex: 72,
            ey: 28,
          };
          maybeLoadPendingFree();
          updateRocketUi();
          return;
        }
        if (paidWantsSun && app.night.active && po) {
          // Already night -> convert extra paid sun miss cleanly into a meadow satellite splash!
          po.target_kind = 'meadow';
        }
        // Queue a Goosecoin satellite to tumble down shortly after liftoff!
        if (app.satellite.state === 'idle' || app.satellite.state === 'landed') {
          app.satellite.state = 'pending';
          if (app.satellite.paidOutcome) {
            app.satellite.forceTargetGoose = Boolean(app.satellite.paidOutcome.ko_hit);
          } else if (app.attemptKoLucky && !app.attemptPaidKoBound && !app.satellite.demoTriggered && (app.phase === 'sneaking' || app.phase === 'carrying')) {
            app.satellite.forceTargetGoose = true;
            app.satellite.ownerGen = app.attemptGen;
          }
          app.satellite.waitLeft = app.satellite.paidOutcome
            ? 0.45
            : (app.satellite.forceTargetGoose ? 0.50 : (0.85 + Math.random() * 1.65));
        }
        maybeLoadPendingFree();
      }
    }
  }

  function drawRocketFuselage(c, withShade = false) {
    c.fillStyle = COL.clayD;
    tri(c, -16, -46, -34, -8, -16, -10);
    tri(c, 16, -46, 34, -8, 16, -10);
    c.fillStyle = COL.ink;
    c.beginPath();
    c.moveTo(-10, -12);
    c.lineTo(10, -12);
    c.lineTo(14, -2);
    c.lineTo(-14, -2);
    c.closePath();
    c.fill();
    c.fillStyle = COL.white;
    rr(c, -18, -140, 36, 130, 16);
    c.fill();
    if (withShade) {
      c.fillStyle = COL.shade;
      rr(c, 5, -128, 13, 112, 6);
      c.fill();
    }
    c.fillStyle = COL.clay;
    c.fillRect(-18, -112, 36, 10);
    c.fillRect(-18, -68, 36, 10);
    c.beginPath();
    c.moveTo(-18, -122);
    c.quadraticCurveTo(-16, -158, 0, -172);
    c.quadraticCurveTo(16, -158, 18, -122);
    c.closePath();
    c.fill();
    c.fillStyle = COL.ink;
    ell(c, 0, -88, 10, 10);
    c.fillStyle = COL.mint;
    ell(c, 0, -88, 6.5, 6.5);
  }

  function updateRocketTruck(dt) {
    const tr = app.truck;
    if (tr.state === 'idle') return;
    tr.t += dt;

    const restTilt = 0.48; // ~27.5° upward angle cleanly above the cab roof & beacon
    const easeInOut = u => (u < 0.5 ? 2 * u * u : 1 - Math.pow(-2 * u + 2, 2) / 2);

    if (tr.state === 'backing') {
      const stopX = 532;
      const speed = 152;
      const prevX = tr.x;
      tr.x = Math.max(stopX, tr.x - speed * dt);
      tr.y = campusRoadY(Math.min(LOGICAL_W, tr.x)) - 4;
      tr.wheelRot -= (prevX - tr.x) * 0.14;
      tr.bedAngle = restTilt;
      if (tr.x <= stopX + 0.5) {
        tr.state = 'hoisting';
        tr.t = 0;
        tr.hoistProg = 0;
      }
    } else if (tr.state === 'hoisting') {
      // 3-stage Transporter-Erector animation (2.1s total):
      // 0.00..0.54: Hydraulic piston extends & rear erector bed tilts rocket from 27.5° -> 90° vertical
      // 0.54..0.76: Upright rocket seats onto gantry (504, 108) as gantry clamps swing shut
      // 0.76..1.00: Empty hydraulic erector bed lowers cleanly back down onto flatbed before truck departs
      tr.hoistProg = Math.min(1, tr.t / 2.10);
      if (tr.hoistProg < 0.54) {
        const u = easeInOut(tr.hoistProg / 0.54);
        tr.bedAngle = restTilt + (Math.PI / 2 - restTilt) * u;
        app.rocket.armRetract = 1;
        // Subtle hydraulic steam puffs while raising the erector bed
        if (Math.random() < dt * 7) {
          spawnRocketSmoke(tr.x - 16, tr.y - 12, (Math.random() - 0.5) * 16, -16 - Math.random() * 14, 2.4 + Math.random() * 1.6);
        }
      } else if (tr.hoistProg < 0.76) {
        tr.bedAngle = Math.PI / 2;
        const u = easeInOut((tr.hoistProg - 0.54) / 0.22);
        app.rocket.armRetract = Math.max(0, 1 - u);
      } else {
        tr.hasRocket = false;
        app.rocket.armRetract = 0;
        const u = easeInOut((tr.hoistProg - 0.76) / 0.24);
        tr.bedAngle = Math.PI / 2 * (1 - u) + 0.04 * u;
      }

      if (tr.hoistProg >= 1) {
        tr.hasRocket = false;
        tr.bedAngle = 0.04;
        tr.state = 'leaving';
        tr.t = 0;
        app.rocket.yOff = 0;
        app.rocket.vy = 0;
        app.rocket.armRetract = 0;
        app.rocket.smokeAcc = 0;
        if (tr.autoLaunch) {
          // Paid reload: rocket is seated & clamped on the gantry -> begin ignition immediately!
          app.rocket.state = 'ignite';
          app.rocket.padOwner = 'paid';
          app.rocket.igniteLeft = 0.90;
          app.rocket.paidTriggered = true;
        } else {
          // Standing rocket on pad: preserve explicit 'paid' vs 'free' ownership, promoting cleanly
          // if the user already has a usable paid rocket ready on the pad while idle.
          app.rocket.state = 'idle';
          const promotePaid = app.rocketPaid.creditsUsable > 0 && app.phase === 'ready' && !hasActivePaidKo();
          if (tr.payloadOwner === 'free' && promotePaid) app.rocket.freeRocketUsed = false;
          app.rocket.padOwner = (tr.payloadOwner === 'paid' || promotePaid) ? 'paid' : 'free';
          app.rocket.paidTriggered = false;
          app.rocket.waitLeft = (app.rocket.padOwner === 'free' && app.rocket.pendingLuckyLaunch)
            ? (0.25 + Math.random() * 0.35)
            : (0.65 + Math.random() * 2.8);
          app.rocket.pendingLuckyLaunch = false;
        }
        releaseTruckCrew();
        updateRocketUi();
      }
    } else if (tr.state === 'leaving') {
      const speed = 190;
      const prevX = tr.x;
      tr.x += speed * dt;
      tr.y = campusRoadY(Math.min(LOGICAL_W, tr.x)) - 4;
      tr.wheelRot += (tr.x - prevX) * 0.14;
      tr.bedAngle = 0.04;
      if (tr.x > LOGICAL_W + 96) {
        tr.state = 'idle';
        tr.pendingOutcome = null;
        if (
          app.rocket.pendingFreeLoad &&
          !app.rocket.freeRocketUsed &&
          !app.damagedBuildings.launchpad &&
          !app.rocketPaid.padBroken &&
          (app.phase === 'sneaking' || app.phase === 'carrying') &&
          app.rocket.state === 'gone' &&
          app.goose.koLeft <= 0
        ) {
          app.rocket.pendingFreeLoad = false;
          app.rocket.freeRocketUsed = true;
          dispatchRocketTruck({ paidOutcome: null, autoLaunch: false, silent: true, owner: 'free' });
        } else {
          maybeLoadBoughtRocket();
          updateRocketUi();
          if (app.pendingCampusRepair) repairCampusIfNeeded();
        }
      }
    }
  }

  function drawRocketTruck(c, tSec) {
    const tr = app.truck;
    if (tr.state === 'idle') return;
    const x = tr.x;
    const y = tr.y;
    const bedAngle = Number.isFinite(tr.bedAngle) ? tr.bedAngle : 0.48;
    const easeInOut = u => (u < 0.5 ? 2 * u * u : 1 - Math.pow(-2 * u + 2, 2) / 2);

    // Rear erector pivot in truck-local coords
    const pivX = -26;
    const pivY = -10;
    const boomLen = 46;
    const cosA = Math.cos(bedAngle);
    const sinA = Math.sin(bedAngle);

    c.save();
    c.translate(x, y);

    // Ground shadow
    c.fillStyle = 'rgba(43,42,58,0.18)';
    ell(c, 4, 4, 34, 6);

    // Extending hydraulic lift cylinder (anchored on flatbed at x=0, y=-8 -> mid-boom at dist=24 along erector!)
    const cylBaseX = 2;
    const cylBaseY = -8;
    const attachDist = 25;
    const attX = pivX + cosA * attachDist;
    const attY = pivY - sinA * attachDist;
    const midX = cylBaseX + (attX - cylBaseX) * 0.52;
    const midY = cylBaseY + (attY - cylBaseY) * 0.52;
    // Outer hydraulic sleeve
    c.strokeStyle = COL.ink;
    c.lineWidth = 4.6;
    c.lineCap = 'round';
    ln(c, [cylBaseX, cylBaseY, midX, midY]);
    c.strokeStyle = COL.yolk;
    c.lineWidth = 2.4;
    ln(c, [cylBaseX, cylBaseY, midX, midY]);
    // Inner silver telescoping piston rod
    c.strokeStyle = COL.ink;
    c.lineWidth = 3.2;
    ln(c, [midX, midY, attX, attY]);
    c.strokeStyle = '#DCE4EC';
    c.lineWidth = 1.6;
    ln(c, [midX, midY, attX, attY]);

    // Hinged cut-paper erector bed/cradle lifting from rear pivot!
    c.save();
    c.translate(pivX, pivY);
    c.rotate(-bedAngle);
    // Main lifting boom beam
    c.fillStyle = COL.ink;
    rr(c, -2, -3.5, boomLen + 2, 5.5, 2.2);
    c.fill();
    c.fillStyle = COL.yolk;
    c.fillRect(1, -2.1, boomLen - 4, 2.2);
    // Two cradle saddle brackets supporting the rocket body
    c.fillStyle = COL.clay;
    c.strokeStyle = COL.ink;
    c.lineWidth = 1.2;
    c.fillRect(8, -7, 4, 4);
    c.strokeRect(8, -7, 4, 4);
    c.fillRect(31, -7, 4, 4);
    c.strokeRect(31, -7, 4, 4);
    c.restore();

    // Flatbed trailer chassis (lower deck)
    c.fillStyle = COL.ink;
    rr(c, -28, -9, 44, 7, 2.5);
    c.fill();
    c.fillStyle = COL.clay;
    c.fillRect(-26, -7, 38, 2.2);
    // Rear hinge pin rivet
    c.fillStyle = COL.paper2;
    c.strokeStyle = COL.ink;
    c.lineWidth = 1.2;
    c.beginPath();
    c.arc(pivX, pivY + 1, 2.6, 0, Math.PI * 2);
    c.fill();
    c.stroke();

    // Cab (facing right so it backs up in reverse — fully visible cleanly BELOW the angled rocket!)
    c.fillStyle = COL.mint;
    c.strokeStyle = COL.ink;
    c.lineWidth = 2;
    c.beginPath();
    c.roundRect(14, -22, 22, 20, [5, 8, 3, 3]);
    c.fill();
    c.stroke();

    // Cab windshield
    c.fillStyle = COL.white;
    c.beginPath();
    c.roundRect(22, -19, 11, 8, [2, 5, 2, 2]);
    c.fill();
    c.stroke();

    // Flashing amber beacon on cab roof while backing or hoisting
    const flash = Math.sin(tSec * 16) > 0;
    if (tr.state !== 'leaving') {
      if (flash) {
        c.fillStyle = 'rgba(244, 183, 40, 0.34)';
        ell(c, 22, -25, 8, 8);
      }
      c.fillStyle = flash ? COL.yolk : COL.yolkD;
      c.strokeStyle = COL.ink;
      c.lineWidth = 1.4;
      c.beginPath();
      c.arc(22, -24, 3.2, 0, Math.PI * 2);
      c.fill();
      c.stroke();
    }
    // Reverse white taillight on rear left while backing
    if (tr.state === 'backing') {
      c.fillStyle = flash ? COL.white : COL.yolk;
      c.fillRect(-29, -8, 3, 4);
    }

    // Two spinning cut-paper wheels
    [-16, 22].forEach(wx => {
      c.save();
      c.translate(wx, 0);
      c.rotate(tr.wheelRot);
      c.fillStyle = COL.ink;
      c.beginPath();
      c.arc(0, 0, 6.2, 0, Math.PI * 2);
      c.fill();
      c.fillStyle = COL.paper2;
      c.beginPath();
      c.arc(0, 0, 2.8, 0, Math.PI * 2);
      c.fill();
      c.strokeStyle = COL.ink;
      c.lineWidth = 1.1;
      ln(c, [-2.4, 0, 2.4, 0]);
      ln(c, [0, -2.4, 0, 2.4]);
      c.restore();
    });

    c.restore();

    // Draw the cargo rocket riding on the lifting erector cradle -> sliding smoothly onto gantry (504, 108)!
    if (tr.state === 'backing' || tr.state === 'hoisting') {
      // Base of rocket on the hinged erector cradle (offset 9px perpendicular above the boom so it clears the cab!)
      const cradleBaseX = x + pivX + cosA * 2 - sinA * 9;
      const cradleBaseY = y + pivY - sinA * 2 - cosA * 9;

      let rx = cradleBaseX;
      let ry = cradleBaseY;
      let rot = Math.PI / 2 - bedAngle; // 0 = straight up when bedAngle == PI/2; ~62.5° tilted up-right when backing!
      let sc = 0.34;

      if (tr.state === 'hoisting' && tr.hoistProg >= 0.54) {
        const seatU = tr.hoistProg >= 0.76 ? 1 : easeInOut((tr.hoistProg - 0.54) / 0.22);
        rx = cradleBaseX + (504 - cradleBaseX) * seatU;
        ry = cradleBaseY + (108 - cradleBaseY) * seatU;
        rot = 0;
        sc = 0.34 + (0.40 - 0.34) * seatU;
      }

      c.save();
      c.translate(rx, ry);
      c.rotate(rot);
      c.scale(sc, sc);
      drawRocketFuselage(c);
      c.restore();
    }
  }

  const CAMPUS_BUILDING_TARGETS = [
    { kind: 'dish', x: 66, y: 100, label: 'radio dish' },
    { kind: 'obs', x: 176, y: 84, label: 'observatory' },
    { kind: 'lab', x: 606, y: 90, label: 'science lab' },
    { kind: 'mast', x: 676, y: 100, label: 'radio tower' },
  ];

  function launchFallingSatellite(targetGoose = false) {
    const sat = app.satellite;
    const g = app.goose;
    sat.state = 'falling';
    sat.hitGoose = false;
    sat.forceTargetGoose = Boolean(targetGoose);
    sat.targetSciIdx = -1;
    sat.targetBuilding = null;
    sat.targetKind = 'meadow';

    const insideNest = (x, y) => {
      const nx = (x - NEST_X) / 96;
      const ny = (y - NEST_Y) / 48;
      return nx * nx + ny * ny < 1.0;
    };
    const eggInNest =
      !app.eggBroken.active &&
      app.phase !== 'carrying' &&
      app.phase !== 'grabbed' &&
      app.phase !== 'bitten' &&
      !(app.cooldown.active && app.cooldown.reason === 'claim');

    const po = sat.paidOutcome;
    if (po) {
      if (po.ko_hit) {
        sat.targetKind = 'goose';
        sat.forceTargetGoose = true;
        sat.landX = Math.max(108, Math.min(LOGICAL_W - 108, g.x));
        sat.landY = Math.max(222, Math.min(PAD.y - 22, g.y - 14));
      } else if (po.target_kind === 'launchpad') {
        sat.targetKind = 'launchpad';
        sat.landX = 504 + (Math.random() - 0.5) * 10;
        sat.landY = 98 + (Math.random() - 0.5) * 6;
      } else if (po.target_kind === 'building') {
        const bMatch = CAMPUS_BUILDING_TARGETS.find(b => b.kind === po.target_building) || CAMPUS_BUILDING_TARGETS[0];
        sat.targetKind = 'building';
        sat.targetBuilding = bMatch.kind;
        sat.landX = bMatch.x + (Math.random() - 0.5) * 12;
        sat.landY = bMatch.y + (Math.random() - 0.5) * 8;
      } else if (po.target_kind === 'scientist') {
        sat.targetKind = 'scientist';
        const sIdx = po.target_sci_idx >= 0 && po.target_sci_idx < app.scientists.length ? po.target_sci_idx : 0;
        const sc = app.scientists[sIdx];
        sat.targetSciIdx = sIdx;
        sat.landX = Math.max(54, Math.min(LOGICAL_W - 54, sc ? sc.x : 220));
        sat.landY = Math.max(132, Math.min(198, sc ? sc.y : 156));
      } else {
        sat.targetKind = 'meadow';
        let lx = 96 + Math.random() * (LOGICAL_W - 192);
        let ly = 222 + Math.random() * (PAD.y - 248);
        for (let tries = 0; tries < 16; tries++) {
          if (Math.hypot(lx - g.x, ly - (g.y - 24)) >= 115 && !insideNest(lx, ly)) break;
          lx = 96 + Math.random() * (LOGICAL_W - 192);
          ly = 222 + Math.random() * (PAD.y - 248);
        }
        sat.landX = lx;
        sat.landY = ly;
      }
    } else if (targetGoose) {
      sat.targetKind = 'goose';
      sat.landX = Math.max(108, Math.min(LOGICAL_W - 108, g.x));
      sat.landY = Math.max(222, Math.min(PAD.y - 22, g.y - 14));
    } else {
      const roll = Math.random();
      const eggSmashChance = sat.demoTriggered ? 0.10 : 0.025;
      const demoRareGooseChance = sat.demoTriggered ? 0.03 : 0.0;
      const padSmashChance = (!app.damagedBuildings.launchpad && !app.rocketPaid.padBroken && !app.rocketPaid.invoice && app.rocketPaid.creditsUsable <= 0) ? 0.05 : 0.0;
      const buildingChance = 0.26;
      const scientistChance = 0.24;

      if (eggInNest && roll < eggSmashChance) {
        // Rare hilarious twist: plummet straight onto the egg in the nest and crack it open!
        sat.targetKind = 'egg';
        sat.landX = EGG_X;
        sat.landY = EGG_Y + 4;
      } else if (demoRareGooseChance > 0 && roll < eggSmashChance + demoRareGooseChance) {
        // Rare (~3%) lucky goose bonk during random demo preview
        sat.targetKind = 'goose';
        sat.forceTargetGoose = true;
        sat.landX = Math.max(108, Math.min(LOGICAL_W - 108, g.x));
        sat.landY = Math.max(222, Math.min(PAD.y - 22, g.y - 14));
      } else if (padSmashChance > 0 && roll < eggSmashChance + demoRareGooseChance + padSmashChance) {
        // Rare (~5%) launchpad smash — slightly more common than a free-rocket goose KO!
        sat.targetKind = 'launchpad';
        sat.landX = 504 + (Math.random() - 0.5) * 10;
        sat.landY = 98 + (Math.random() - 0.5) * 6;
      } else if (roll < eggSmashChance + demoRareGooseChance + padSmashChance + buildingChance) {
        // Crash into one of the four Science Campus buildings (preferring undamaged ones first!)
        const intact = CAMPUS_BUILDING_TARGETS.filter(b => !app.damagedBuildings[b.kind]);
        const pool = intact.length > 0 ? intact : CAMPUS_BUILDING_TARGETS;
        const pick = pool[Math.floor(Math.random() * pool.length)];
        sat.targetKind = 'building';
        sat.targetBuilding = pick.kind;
        sat.landX = pick.x + (Math.random() - 0.5) * 14;
        sat.landY = pick.y + (Math.random() - 0.5) * 8;
      } else if (roll < eggSmashChance + demoRareGooseChance + padSmashChance + buildingChance + scientistChance) {
        // Drop along the upper campus road near or onto one of the background scientists!
        sat.targetKind = 'scientist';
        const sciCandidates = app.scientists
          .map((s, idx) => ({ s, idx }))
          .filter(({ s }) => s.koLeft <= 0 && !insideNest(s.x, s.y));
        if (sciCandidates.length > 0 && Math.random() < 0.78) {
          const pick = sciCandidates[Math.floor(Math.random() * sciCandidates.length)];
          sat.targetSciIdx = pick.idx;
          sat.landX = Math.max(54, Math.min(LOGICAL_W - 54, pick.s.x + (Math.random() - 0.5) * 22));
          sat.landY = Math.max(132, Math.min(198, pick.s.y + (Math.random() - 0.5) * 8));
        } else {
          let lx = 64 + Math.random() * (LOGICAL_W - 128);
          let ly = campusRoadY(lx) + (Math.random() - 0.5) * 18;
          for (let tries = 0; tries < 10 && insideNest(lx, ly); tries++) {
            lx = 64 + Math.random() * (LOGICAL_W - 128);
            ly = campusRoadY(lx) + (Math.random() - 0.5) * 18;
          }
          sat.landX = lx;
          sat.landY = Math.max(132, Math.min(198, ly));
        }
      } else {
        // Random meadow impact clear of the goose so goose KO stays truly rare (~4% server-rolled)
        sat.targetKind = 'meadow';
        let lx = 96 + Math.random() * (LOGICAL_W - 192);
        let ly = 222 + Math.random() * (PAD.y - 248);
        for (let tries = 0; tries < 16; tries++) {
          if (Math.hypot(lx - g.x, ly - (g.y - 24)) >= 110 && !insideNest(lx, ly)) break;
          lx = 96 + Math.random() * (LOGICAL_W - 192);
          ly = 222 + Math.random() * (PAD.y - 248);
        }
        sat.landX = lx;
        sat.landY = ly;
      }
    }
    const side = sat.landX > LOGICAL_W / 2 ? -1 : 1;
    sat.startX = Math.max(54, Math.min(LOGICAL_W - 54, sat.landX + side * (60 + Math.random() * 65)));
    sat.startY = -44;
    sat.x = sat.startX;
    sat.y = sat.startY;
    sat.t = 0;
    sat.dur = 1.32;
    sat.rot = Math.random() * Math.PI * 2;
    sat.vrot = (Math.random() < 0.5 ? -1 : 1) * (5.2 + Math.random() * 2.8);
    sat.smokeAcc = 0;
  }

  function updateSatellite(dt) {
    const sat = app.satellite;
    const g = app.goose;
    if (sat.state === 'pending') {
      sat.waitLeft -= dt;
      if (sat.waitLeft <= 0) {
        launchFallingSatellite(sat.forceTargetGoose);
      }
      return;
    }
    if (sat.state === 'falling') {
      sat.t += dt;
      const p = Math.min(1, sat.t / sat.dur);
      // Track moving goose lightly when aimed at him, and let him pause & glance up right before impact!
      if (sat.forceTargetGoose && p < 0.82) {
        sat.landX += (g.x - sat.landX) * Math.min(1, dt * 6.5);
        sat.landY += ((g.y - 14) - sat.landY) * Math.min(1, dt * 6.5);
      }
      if (sat.forceTargetGoose && p > 0.58 && g.koLeft <= 0 && app.phase !== 'bitten') {
        g.pauseLeft = Math.max(g.pauseLeft, 0.55);
        g.speech = 'HUH?!';
      }
      // Track targeted background scientist gently during the early fall so bonks land squarely!
      if (!sat.forceTargetGoose && sat.targetSciIdx >= 0 && p < 0.65) {
        const ts = app.scientists[sat.targetSciIdx];
        if (ts) {
          const nx = (ts.x - NEST_X) / 96;
          const ny = (ts.y - NEST_Y) / 48;
          if (nx * nx + ny * ny >= 1.0) {
            sat.landX += (ts.x - sat.landX) * Math.min(1, dt * 4.5);
            sat.landY += (ts.y - sat.landY) * Math.min(1, dt * 4.5);
          }
        }
      }
      sat.x = sat.startX + (sat.landX - sat.startX) * p;
      sat.y = sat.startY + (sat.landY - sat.startY) * (p * p);
      sat.rot += sat.vrot * dt;

      // Trailing re-entry smoke & terracotta sparks
      sat.smokeAcc += dt;
      while (sat.smokeAcc >= 0.036) {
        sat.smokeAcc -= 0.036;
        spawnRocketSmoke(
          sat.x + (Math.random() - 0.5) * 8,
          sat.y - 4,
          (Math.random() - 0.5) * 20,
          -14 - Math.random() * 14,
          3.8 + Math.random() * 2.6
        );
        if (Math.random() < 0.45) {
          app.particles.push({
            kind: 'diamond',
            x: sat.x,
            y: sat.y,
            vx: (Math.random() - 0.5) * 65,
            vy: -40 - Math.random() * 45,
            rot: Math.random() * Math.PI,
            vrot: (Math.random() - 0.5) * 7,
            size: 3.5 + Math.random() * 2.5,
            color: Math.random() < 0.55 ? COL.clay : COL.yolk,
            life: 0.7,
            decay: 1.8,
          });
        }
      }

      if (p >= 1) {
        sat.state = 'landed';
        sat.x = sat.landX;
        sat.y = sat.landY;
        sat.landRot = (Math.random() < 0.5 ? -1 : 1) * (0.42 + Math.random() * 0.25);
        sat.smokeAcc = 0;
        app.shakeAmt = Math.max(app.shakeAmt, 12);
        app.campusJigMs = performance.now();

        // Cut-paper dust cloud + spark burst on impact
        for (let i = 0; i < 8; i++) {
          const a = (Math.PI * 2 * i) / 8 + (Math.random() - 0.5) * 0.3;
          spawnRocketSmoke(
            sat.landX + Math.cos(a) * 10,
            sat.landY,
            Math.cos(a) * (35 + Math.random() * 45),
            -16 - Math.random() * 26,
            5.5 + Math.random() * 3.5
          );
        }

        // Check launchpad smash -> wreck the gantry & destroy any leftover rocket for this round!
        if (sat.targetKind === 'launchpad') {
          const lostRockets = Math.max(0, Number(sat.paidOutcome && sat.paidOutcome.lost_rockets) || 0);
          const hadStandingRocket = app.rocket.state === 'idle';
          app.damagedBuildings.launchpad = true;
          app.rocketPaid.pendingLostRockets = 0;
          app.rocket.state = 'gone';
          app.rocket.padOwner = 'empty';
          app.rocket.pendingFreeLoad = false;
          if (lostRockets > 0 || hadStandingRocket) app.rocket.lostDebris = true;
          if (app.truck.state === 'backing' || app.truck.state === 'hoisting') {
            releaseTruckCrew();
            app.truck.hasRocket = false;
            app.truck.state = 'leaving';
            app.truck.t = 0;
            app.truck.bedAngle = 0.04;
          }
          app.shakeAmt = Math.max(app.shakeAmt, 15);
          for (let k = 0; k < 14; k++) {
            const ang = Math.random() * Math.PI * 2;
            app.particles.push({
              kind: 'diamond',
              x: 504 + (Math.random() - 0.5) * 16,
              y: 96 + (Math.random() - 0.5) * 10,
              vx: Math.cos(ang) * (55 + Math.random() * 105),
              vy: -60 - Math.random() * 85,
              rot: Math.random() * Math.PI,
              vrot: (Math.random() - 0.5) * 11,
              size: 4 + Math.random() * 3.4,
              color: k % 3 === 0 ? COL.yolk : (k % 3 === 1 ? COL.clay : COL.white),
              life: 0.95,
              decay: 1.35,
            });
          }
          const crashSub = lostRockets > 0
            ? (lostRockets === 1
              ? 'Your spare rocket was lost in the rubble — donated to the pool.'
              : `${lostRockets} spare rockets were lost in the rubble — donated to the pool.`)
            : 'The satellite flattened the launcher — repairs start next round!';
          toast('CRASH!! Launchpad wrecked!', crashSub, true);
        }

        // Check building crash impact -> damage campus building!
        if (sat.targetKind === 'building' && sat.targetBuilding) {
          app.damagedBuildings[sat.targetBuilding] = true;
          for (let k = 0; k < 10; k++) {
            const ang = Math.random() * Math.PI * 2;
            app.particles.push({
              kind: 'diamond',
              x: sat.landX,
              y: sat.landY - 6,
              vx: Math.cos(ang) * (50 + Math.random() * 90),
              vy: -55 - Math.random() * 75,
              rot: Math.random() * Math.PI,
              vrot: (Math.random() - 0.5) * 10,
              size: 4 + Math.random() * 3,
              color: k % 2 === 0 ? COL.yolk : COL.clay,
              life: 0.9,
              decay: 1.4,
            });
          }
          const bInfo = CAMPUS_BUILDING_TARGETS.find(b => b.kind === sat.targetBuilding);
          toast('CRASH!!', `The rogue satellite smashed right into the ${bInfo ? bInfo.label : 'campus'}!`, true);
        }

        // Check rare nest egg smash -> crack egg open & goose lays a fresh one (NO cooldown penalty!)
        // Mutually exclusive with goose KO so the goose always stays awake to immediately lay a fresh egg!
        const eggStillInNest =
          sat.targetKind === 'egg' &&
          !app.eggBroken.active &&
          g.koLeft <= 0 &&
          app.phase !== 'carrying' &&
          app.phase !== 'grabbed' &&
          app.phase !== 'bitten' &&
          !(app.cooldown.active && app.cooldown.reason === 'claim');
        if (eggStillInNest) {
          app.eggBroken = { active: true, stage: 'walk', layLeft: 0, laid: false, splatAtMs: performance.now() };
          // Yolk + eggshell shard splat burst!
          for (let k = 0; k < 14; k++) {
            const ang = -Math.PI + Math.random() * Math.PI;
            const spd = 45 + Math.random() * 110;
            app.particles.push({
              kind: 'diamond',
              x: EGG_X,
              y: EGG_Y,
              vx: Math.cos(ang) * spd,
              vy: Math.sin(ang) * spd - 35,
              rot: Math.random() * Math.PI,
              vrot: (Math.random() - 0.5) * 12,
              size: 4 + Math.random() * 3.5,
              color: k % 2 === 0 ? COL.yolk : COL.white,
              life: 1.0,
              decay: 1.25,
            });
          }
          // Move embedded satellite neatly beside the nest rim so the cracked yolk shows clearly
          sat.x = NEST_X + (sat.startX < NEST_X ? -68 : 68);
          sat.y = NEST_Y + 8;
          sat.landX = sat.x;
          sat.landY = sat.y;
          if (app.phase === 'sneaking' || app.phase === 'holding') {
            app.activePointerId = null;
            disarmSneak(false);
          }
          g.nestCheckX = Math.max(88, Math.min(LOGICAL_W - 88, NEST_X + (g.x >= NEST_X ? 74 : -74)));
          g.nestCheckY = NEST_Y + 54;
          g.nestCheckLeft = 2.5;
          g.nestCheckLookLeft = 1.2;
          g.speech = 'MY EGG?!';
          toast('SPLAT!! Satellite broke the egg!', 'No cooldown — the goose is laying a fresh egg right now!', true);
        }

        // Archive crashed satellite so multiple rockets can leave persistent wrecks until round reset!
        app.crashedSatellites.push({
          x: sat.x,
          y: sat.y,
          landRot: sat.landRot,
          smokeAcc: Math.random() * 0.25,
        });
        if (app.crashedSatellites.length > 12) {
          app.crashedSatellites.shift();
        }
        sat.state = 'idle';

        let bonkedScientist = false;
        app.scientists.forEach((s, idx) => {
          const dSci = Math.hypot(s.x - sat.landX, s.y - sat.landY);
          if (dSci < 44) {
            bonkedScientist = true;
            // Stay knocked down on the road until the round ends (cooldown reset / page refresh)
            s.koLeft = 1;
            s.vz = 95;
            spawnCampusPapers(s.x, s.y - 16, 4);
            if (g.shooIdx === idx) {
              g.shooIdx = -1;
              g.shooLeft = 0;
              g.shooChaseLeft = 0;
            }
          } else if (dSci < 220 && s.z <= 0.5 && s.koLeft <= 0) {
            s.vz = 120 + Math.random() * 45;
            if (dSci < 145) {
              triggerScientistFlee(s, sat.landX, sat.landY);
            }
          }
        });
        if (bonkedScientist && sat.targetKind !== 'building' && !eggStillInNest) {
        }

        // Rare direct hit check on the goose -> KNOCKED OUT for an easy win!
        // Scoped strictly to owning attempt, live non-expired paid grant, or demo preview!
        const distGoose = Math.hypot(sat.landX - g.x, sat.landY - (g.y - 30));
        const activeGameplay = app.phase === 'sneaking' || app.phase === 'carrying';
        const nowPerf = performance.now();
        const poSnap = sat.paidOutcome;
        const isPaidKo = Boolean(poSnap && poSnap.ko_hit);
        const isPaidMiss = Boolean(poSnap && !poSnap.ko_hit && !poSnap.retired);
        const poDeadline = poSnap ? Math.max(poSnap.koGrantUntilPerfMs || 0, poSnap.koUntilPerfMs || 0) : 0;
        const sameGrant = Boolean(poSnap && (!poSnap.grantId || !app.rocketPaid.koGrantId || poSnap.grantId === app.rocketPaid.koGrantId));
        let effectiveDeadline = poDeadline;
        if (sameGrant && app.rocketPaid.koGrantUntilPerfMs > 0) {
          effectiveDeadline = effectiveDeadline > 0
            ? Math.min(effectiveDeadline, app.rocketPaid.koGrantUntilPerfMs)
            : app.rocketPaid.koGrantUntilPerfMs;
        }
        if (activeGameplay && app.attemptPaidKoBound && app.attemptPaidKoExpiresPerfMs > 0) {
          effectiveDeadline = effectiveDeadline > 0
            ? Math.min(effectiveDeadline, app.attemptPaidKoExpiresPerfMs)
            : app.attemptPaidKoExpiresPerfMs;
        }
        const grantRemSecs = Math.max(0, (effectiveDeadline - nowPerf) / 1000);
        const paidGrantLive = Boolean(
          isPaidKo &&
          grantRemSecs > 0 &&
          (!poSnap.grantId || poSnap.grantId === app.rocketPaid.koGrantId) &&
          app.rocketPaid.koActive
        );
        const validOwner = sat.demoTriggered || paidGrantLive || (activeGameplay && sat.ownerGen === app.attemptGen && app.attemptKoLucky && !app.attemptPaidKoBound);
        const canKoPhase = (sat.demoTriggered || paidGrantLive)
          ? (app.phase !== 'bitten' && app.phase !== 'grabbed')
          : activeGameplay;
        sat.paidOutcome = null;
        if (!eggStillInNest && validOwner && canKoPhase && (sat.forceTargetGoose || distGoose < 62)) {
          sat.hitGoose = true;
          const koSecs = paidGrantLive ? Math.min(10.0, grantRemSecs) : 10.0;
          g.koLeft = koSecs;
          g.koWasDown = true;
          g.koWakeLeft = 0;
          g.koWakeRuffled = false;
          g.koSource = paidGrantLive ? 'paid' : 'free';
          g.postWinNapUntilMs = 0;
          g.koBonkUntilMs = nowPerf + 1400;
          g.koOwnerGen = activeGameplay ? app.attemptGen : 0;
          if (paidGrantLive) {
            app.rocketPaid.koActive = true;
            app.rocketPaid.koExpiredLocal = false;
            app.rocketPaid.koExpiredGrantId = '';
            app.rocketPaid.koExpiredUntilPerfMs = 0;
            app.rocketPaid.koUntilPerfMs = nowPerf + koSecs * 1000;
            app.rocketPaid.koGrantUntilPerfMs = effectiveDeadline;
            app.rocketPaid.koGrantUpperPerfMs = Math.max(app.rocketPaid.koGrantUpperPerfMs || 0, effectiveDeadline);
            app.rocketPaid.koServerUntilPerfMs = effectiveDeadline;
            app.rocketPaid.koRemainingSecs = koSecs;
          }
          if (activeGameplay) {
            app.koOccurredThisAttempt = true;
          }
          g.bite = null;
          g.shooIdx = -1;
          g.shooLeft = 0;
          g.shooChaseLeft = 0;
          g.investigateLeft = 0;
          g.investigateLookLeft = 0;
          g.nestCheckLeft = 0;
          g.nestCheckLookLeft = 0;
          app.alertness = 0;
          app.gooseProximity = 0;
          spawnFeatherBurst(g.x, g.y - 46);
          spawnEggCelebration(g.x, g.y - 54, true);
          updateMeterUI();
          syncOverlayAndHud();
          updateRocketUi();
          toast(
            'BONK!! Goose knocked out!',
            isTouchExperience()
              ? 'Easy win — touch & hold the Start Here box and grab the egg!'
              : 'Easy win — left-click the Start Here box and grab the egg!'
          );
        } else if (isPaidMiss) {
          maybeLoadBoughtRocket();
          updateRocketUi();
          if (app.pendingCampusRepair) repairCampusIfNeeded();
          if (sat.targetKind !== 'building' && sat.targetKind !== 'launchpad') {
            toast(
              'Missed the goose!',
              app.rocketPaid.creditsReady > 0
                ? 'Reload truck is bringing your next rocket — launch again or sneak in!'
                : (app.rocketPaid.launchesRemaining > 0
                  ? 'Buy another rocket to load the pad — or sneak in now!'
                  : 'No reloads left — sneak carefully to grab your egg!'),
              true
            );
          }
        } else if (app.pendingCampusRepair) {
          repairCampusIfNeeded();
        }
        sat.demoTriggered = false;
        updateRocketUi();
      }
      return;
    }
    if (app.crashedSatellites.length > 0) {
      // Occasional tiny wisps of smoke rising from each crashed satellite wreck until round reset
      for (let i = 0; i < app.crashedSatellites.length; i++) {
        const w = app.crashedSatellites[i];
        w.smokeAcc += dt;
        if (w.smokeAcc >= 0.48) {
          w.smokeAcc = 0;
          spawnRocketSmoke(
            w.x + (Math.random() - 0.5) * 10,
            w.y - 10,
            (Math.random() - 0.5) * 12,
            -18 - Math.random() * 14,
            3.2 + Math.random() * 2.0
          );
        }
      }
    }
    // Gentle rising smoke wisps from any damaged campus buildings (including smashed launchpad)
    const anyDamaged =
      app.damagedBuildings.dish ||
      app.damagedBuildings.obs ||
      app.damagedBuildings.lab ||
      app.damagedBuildings.mast ||
      app.damagedBuildings.launchpad;
    if (anyDamaged) {
      app.buildingSmokeAcc += dt;
      if (app.buildingSmokeAcc >= 0.52) {
        app.buildingSmokeAcc = 0;
        CAMPUS_BUILDING_TARGETS.forEach(b => {
          if (app.damagedBuildings[b.kind] && Math.random() < 0.65) {
            spawnRocketSmoke(
              b.x + (Math.random() - 0.5) * 14,
              b.y - 8,
              (Math.random() - 0.5) * 10,
              -16 - Math.random() * 14,
              3.2 + Math.random() * 2.2
            );
          }
        });
        if (app.damagedBuildings.launchpad && Math.random() < 0.78) {
          spawnRocketSmoke(
            504 + (Math.random() - 0.5) * 14,
            94,
            (Math.random() - 0.5) * 10,
            -18 - Math.random() * 16,
            3.6 + Math.random() * 2.4
          );
        }
      }
    }
  }

  function drawSatelliteSprite(c, x, y, rot, scale = 1.0) {
    // Authentic Goosecoin flat cut-paper satellite (adapted from wallet art.js)
    c.save();
    c.translate(x, y);
    c.rotate(rot);
    c.scale(scale, scale);
    // Top antenna mast + tip
    c.strokeStyle = COL.ink;
    c.lineWidth = 2.4;
    c.lineCap = 'round';
    ln(c, [0, -16, 0, -2]);
    c.fillStyle = COL.clay;
    ell(c, 0, -17, 3.2, 3.2);
    // Golden solar panel wings with ink frame lines
    c.fillStyle = COL.yolk;
    c.strokeStyle = COL.ink;
    c.lineWidth = 2;
    rr(c, -30, -3.5, 18, 9.5, 2);
    c.fill();
    c.stroke();
    rr(c, 12, -3.5, 18, 9.5, 2);
    c.fill();
    c.stroke();
    c.lineWidth = 1.4;
    ln(c, [-21, -3.5, -21, 6]);
    ln(c, [21, -3.5, 21, 6]);
    // Dark ink chassis + mint core
    c.fillStyle = COL.ink;
    rr(c, -11, -7, 22, 16, 3.5);
    c.fill();
    c.fillStyle = COL.mint;
    ell(c, 0, 1, 3.6, 3.6);
    c.restore();
  }

  function drawCrashedSatelliteWreck(c, w) {
    const depthScale = 0.72 + 0.28 * Math.max(0, Math.min(1, (w.y - 140) / 140));
    c.save();
    c.fillStyle = COL.ground;
    ell(c, w.x + 2 * depthScale, w.y + 6 * depthScale, 26 * depthScale, 9 * depthScale);
    c.fillStyle = COL.clayD;
    ell(c, w.x, w.y + 3 * depthScale, 20 * depthScale, 7 * depthScale);
    c.fillStyle = COL.ink;
    ell(c, w.x, w.y + 3 * depthScale, 13 * depthScale, 4.5 * depthScale);
    c.restore();
    drawSatelliteSprite(c, w.x, w.y - 6 * depthScale, w.landRot, depthScale);
  }

  function drawSatellite(c, layer) {
    const sat = app.satellite;
    if (sat.state !== 'falling') return;
    const depthScale = 0.72 + 0.28 * Math.max(0, Math.min(1, (sat.landY - 140) / 140));

    if (layer === 'ground') {
      // Growing dark target shadow telegraphing where it will hit!
      const p = Math.min(1, sat.t / sat.dur);
      c.save();
      c.fillStyle = `rgba(43, 42, 58, ${(0.08 + p * 0.28).toFixed(2)})`;
      ell(c, sat.landX, sat.landY + 4, (8 + p * 22) * depthScale, (3 + p * 8) * depthScale);
      c.restore();
    } else if (layer === 'sky') {
      // Re-entry orange glow ring behind tumbling satellite
      const p = Math.min(1, sat.t / sat.dur);
      const flyScale = 1.08 + (depthScale - 1.08) * p;
      c.save();
      c.fillStyle = 'rgba(224, 122, 79, 0.28)';
      ell(c, sat.x, sat.y, 26 * flyScale, 26 * flyScale);
      c.restore();
      drawSatelliteSprite(c, sat.x, sat.y, sat.rot, flyScale);
    }
  }

  function spawnCampusPapers(x, y, count = 4) {
    const colors = [COL.white, COL.white, COL.yolk, COL.paper2];
    for (let i = 0; i < count; i++) {
      const a = Math.random() * Math.PI * 2;
      const spd = 45 + Math.random() * 85;
      app.particles.push({
        kind: 'paper',
        x,
        y,
        vx: Math.cos(a) * spd,
        vy: -75 - Math.random() * 75,
        rot: Math.random() * Math.PI * 2,
        vrot: (Math.random() - 0.5) * 11,
        size: 4.5 + Math.random() * 2,
        color: colors[i % colors.length],
        life: 1.0,
        decay: 0.55 + Math.random() * 0.3,
        flutter: Math.random() * Math.PI * 2,
      });
    }
  }

  function triggerScientistFlee(s, awayFromX, awayFromY) {
    if (s.koLeft > 0) return;
    if (s.mode === 'flee' && s.fleeCooldown > 2.2) return;
    s.mode = 'flee';
    s.pause = 0;
    s.fleeCooldown = 4.2 + Math.random() * 2.5;
    if (s.z <= 0.5) {
      s.vz = 142 + Math.random() * 48;
    }
    spawnCampusPapers(s.x, s.y - 20, 2);
    const awaySign = s.x >= awayFromX ? 1 : -1;
    let fx = s.x + awaySign * (170 + Math.random() * 90);
    if (fx < 48 || fx > LOGICAL_W - 48) {
      fx = s.x - awaySign * (160 + Math.random() * 80);
    }
    s.tx = Math.max(48, Math.min(LOGICAL_W - 48, fx));
    s.ty = campusRoadY(s.tx) - 4 + (Math.random() - 0.5) * 10;
  }

  function startleCampusScientists() {
    app.scientists.forEach(s => {
      triggerScientistFlee(s, app.biteTarget.x, app.biteTarget.y);
    });
  }

  function pickScientistWaypoint(s, allowNearNest) {
    // ~28% chance (when not recently scared off) to wander boldly beside the nest to peek at the egg!
    if (allowNearNest && s.fleeCooldown <= 0 && Math.random() < 0.28) {
      const side = (s.x < NEST_X ? -1 : 1) * (Math.random() < 0.75 ? 1 : -1);
      s.tx = Math.max(54, Math.min(LOGICAL_W - 54, NEST_X + side * (94 + Math.random() * 34)));
      s.ty = NEST_Y + 4 + Math.random() * 26;
      return;
    }
    // Otherwise pick an organic upper-campus spot along the road or upper mint lawn
    for (let tries = 0; tries < 6; tries++) {
      const rx = 48 + Math.random() * (LOGICAL_W - 96);
      const roadY = campusRoadY(rx);
      const ry = Math.min(204, roadY - 6 + Math.random() * 34);
      // Avoid picking inside the nest basket footprint
      const nx = (rx - NEST_X) / 86;
      const ny = (ry - NEST_Y) / 34;
      if (nx * nx + ny * ny < 1.05) continue;
      // Prefer spots reasonably spaced from other scientists
      const crowded = app.scientists.some(o => o !== s && Math.hypot(o.tx - rx, o.ty - ry) < 48);
      if (!crowded || tries === 5) {
        s.tx = rx;
        s.ty = ry;
        return;
      }
    }
  }

  function updateScientists(nowMs, dt) {
    const angry = app.angryUntilMs > nowMs || app.phase === 'grabbed';
    const bitten = app.phase === 'bitten';
    const playerNearNest = app.phase === 'sneaking' && isAboveStartBox() && app.hand.y < 320;
    const carryingMetallic = (
      app.phase === 'carrying' &&
      !getPickupReactionState(nowMs).inDelay &&
      METALLIC_EGGS.has(app.heldEggType) &&
      isAboveStartBox() &&
      !bitten &&
      !angry &&
      app.goose.koLeft <= 0
    );
    const maxLure = app.heldEggType === 'golden' ? 2 : 1;
    const lurePace = app.heldEggType === 'golden' ? 58 : app.heldEggType === 'silver' ? 54 : 48;
    const g = app.goose;

    // 1. When carrying a top metallic egg (Bronze/Silver/Golden), draw 1-2 curious scientists down toward the user's hand!
    //    They stay at a polite ~94px flank (never biting/blocking) and tempt the goose to run over & shoo them away.
    if (carryingMetallic) {
      let lureList = app.scientists.filter(s => s.mode === 'lure' && s.koLeft <= 0);
      // Trim excess lured scientists if needed
      while (lureList.length > maxLure) {
        const extra = lureList.pop();
        extra.mode = 'wander';
        pickScientistWaypoint(extra, false);
      }
      if (lureList.length < maxLure) {
        const usedSides = new Set(lureList.map(s => s.lureSide || 1));
        const candidates = app.scientists
          .filter(s => (s.mode === 'wander' || s.mode === 'curious') && s.fleeCooldown <= 0 && s.koLeft <= 0)
          .sort((a, b) => Math.hypot(a.x - app.hand.x, a.y - app.hand.y) - Math.hypot(b.x - app.hand.x, b.y - app.hand.y));
        for (let i = 0; i < candidates.length && lureList.length < maxLure; i++) {
          const s = candidates[i];
          s.mode = 'lure';
          s.pause = 0;
          let side = s.x <= app.hand.x ? -1 : 1;
          if (usedSides.has(side)) side = -side;
          s.lureSide = side;
          usedSides.add(side);
          lureList.push(s);
        }
      }
      lureList.forEach(s => {
        const side = s.lureSide || (s.x <= app.hand.x ? -1 : 1);
        let lx = app.hand.x + side * 96;
        if (lx < 54 || lx > LOGICAL_W - 54) {
          lx = app.hand.x - side * 96;
        }
        s.tx = Math.max(52, Math.min(LOGICAL_W - 52, lx));
        const minLureY = Math.max(campusRoadY(s.tx) + 22, NEST_Y + 12);
        s.ty = Math.max(minLureY, Math.min(PAD.y - 38, app.hand.y + 8));
      });
    } else {
      app.scientists.forEach(s => {
        if (s.mode === 'lure') {
          s.mode = 'wander';
          pickScientistWaypoint(s, false);
        }
      });
    }

    // 2. When the player sneaks close to the upper half before grabbing, gently draw 1–2 nearby curious scientists toward the nest flanks!
    let curiousCount = 0;
    if (playerNearNest && !bitten && !angry) {
      app.scientists.forEach(s => {
        if (s.mode === 'curious') curiousCount += 1;
      });
      if (curiousCount < 2) {
        const candidates = app.scientists
          .filter(s => s.mode === 'wander' && s.fleeCooldown <= 0 && s.koLeft <= 0)
          .sort((a, b) => Math.hypot(a.x - NEST_X, a.y - NEST_Y) - Math.hypot(b.x - NEST_X, b.y - NEST_Y));
        for (let i = 0; i < candidates.length && curiousCount < 2; i++) {
          const s = candidates[i];
          s.mode = 'curious';
          s.pause = 0;
          const side = s.x <= NEST_X ? -1 : 1;
          s.tx = Math.max(54, Math.min(LOGICAL_W - 54, NEST_X + side * (94 + Math.random() * 24)));
          s.ty = NEST_Y + 8 + Math.random() * 22;
          curiousCount += 1;
        }
      }
    } else {
      app.scientists.forEach(s => {
        if (s.mode === 'curious') {
          s.mode = 'wander';
          pickScientistWaypoint(s, false);
        }
      });
    }

    app.scientists.forEach((s, idx) => {
      if (s.fleeCooldown > 0) s.fleeCooldown = Math.max(0, s.fleeCooldown - dt);

      // Knocked-out scientist animation when bonked by a falling satellite (stays down until round ends!)
      if (s.koLeft > 0) {
        s.koAmt += (1 - s.koAmt) * Math.min(1, dt * 11);
      } else if (s.koAmt > 0.001) {
        s.koAmt = Math.max(0, s.koAmt - dt * 4.2);
      }

      // Smooth damped startle hop
      if (s.z > 0 || s.vz > 0) {
        s.z += s.vz * dt;
        s.vz -= 620 * dt;
        if (s.z <= 0) {
          s.z = 0;
          s.vz = 0;
        }
      }

      if (s.koLeft > 0) {
        s.run += (0 - s.run) * Math.min(1, dt * 10);
        return;
      }

      // If the goose gets close (or is actively shooing this scientist), panic and flee back up to the road!
      const distGoose = Math.hypot(s.x - g.x, s.y - (g.y - 26));
      const beingShooed = g.shooIdx === idx && g.shooLeft > 0;
      if ((distGoose < 96 && s.y > campusRoadY(s.x) + 2) || (beingShooed && distGoose < 142)) {
        const fleeFromX = s.mode === 'lure' ? app.hand.x : g.x;
        const fleeFromY = s.mode === 'lure' ? app.hand.y : (g.y - 24);
        triggerScientistFlee(s, fleeFromX, fleeFromY);
      }

      let movedDist = 0;
      let wantRun = 0;
      let targetDir = s.dir;

      if (angry) {
        // Excitedly hop/scurry in place along the upper campus watching the frantic goose!
        targetDir = g.x >= s.x ? 1 : -1;
        wantRun = 1.0;
        s.stride = (s.stride + dt * 15.5) % (Math.PI * 2);
      } else if (s.mode === 'crew') {
        const slot = s.crewSlot || 0;
        const cx = slot === 0 ? 476 : 532;
        const cy = campusRoadY(cx) - 8;
        const dx = cx - s.x;
        const dy = cy - s.y;
        const dist = Math.hypot(dx, dy);
        if (dist > 6) {
          const step = Math.min(dist, 92 * dt);
          s.x += (dx / dist) * step;
          s.y += (dy / dist) * step;
          movedDist = step;
          wantRun = 1.05;
          if (Math.abs(dx) > 2) targetDir = dx > 0 ? 1 : -1;
        } else {
          targetDir = 504 >= s.x ? 1 : -1;
          wantRun = app.truck.state === 'hoisting' ? 0.55 : 0;
          if (app.truck.state === 'hoisting' && s.z <= 0.5 && Math.random() < dt * 3.8) {
            s.vz = 72 + Math.random() * 28;
          }
        }
      } else if (s.mode === 'flee') {
        const dx = s.tx - s.x;
        const dy = s.ty - s.y;
        const dist = Math.hypot(dx, dy);
        if (dist > 10) {
          const fleePace = 112;
          const step = Math.min(dist, fleePace * dt);
          s.x += (dx / dist) * step;
          s.y += (dy / dist) * step;
          movedDist = step;
          wantRun = 1.1;
          if (Math.abs(dx) > 3) targetDir = dx > 0 ? 1 : -1;
        } else {
          s.mode = 'wander';
          s.pause = 0.9 + Math.random() * 1.4;
          pickScientistWaypoint(s, false);
        }
      } else if (s.pause > 0 && s.mode !== 'curious' && s.mode !== 'lure') {
        s.pause -= dt;
        wantRun = 0;
        // Calmly glance toward the nest or goose while paused (hysteresis prevents flickering)
        const lookX = bitten ? app.biteTarget.x : NEST_X;
        if (Math.abs(lookX - s.x) > 24) {
          targetDir = lookX >= s.x ? 1 : -1;
        }
        if (s.pause <= 0) {
          pickScientistWaypoint(s, true);
        }
      } else {
        const dx = s.tx - s.x;
        const dy = s.ty - s.y;
        const dist = Math.hypot(dx, dy);
        if (dist > 8) {
          const pace = s.mode === 'lure' ? lurePace : s.mode === 'curious' ? 50 : s.speed;
          const step = Math.min(dist, pace * dt);
          s.x += (dx / dist) * step;
          s.y += (dy / dist) * step;
          movedDist = step;
          wantRun = s.mode === 'lure' ? 0.96 : s.mode === 'curious' ? 0.92 : 0.72;
          if (Math.abs(dx) > 3) targetDir = dx > 0 ? 1 : -1;
        } else {
          wantRun = 0;
          if (s.mode === 'lure') {
            // Eye the shiny metallic egg in the player's hand until the goose shoos them off!
            if (Math.abs(app.hand.x - s.x) > 12) targetDir = app.hand.x >= s.x ? 1 : -1;
          } else if (s.mode === 'curious') {
            // Stand curiously peering at the nest until player moves away or goose chases them off!
            if (Math.abs(NEST_X - s.x) > 16) targetDir = NEST_X >= s.x ? 1 : -1;
          } else {
            s.pause = 1.2 + Math.random() * 2.2;
          }
        }
      }

      // Soft pairwise separation so scientists never stack into overlapping blobs
      for (let j = 0; j < app.scientists.length; j++) {
        if (j === idx) continue;
        const o = app.scientists[j];
        const sx = s.x - o.x;
        const sy = s.y - o.y;
        const sd = Math.hypot(sx, sy);
        if (sd > 0.1 && sd < 36) {
          const push = ((36 - sd) / 36) * 28 * dt;
          s.x += (sx / sd) * push;
          s.y += (sy / sd) * push * 0.45;
        }
      }

      // Soft push outside the nest basket ellipse so they walk *beside* the nest, never *through* it
      const enx = (s.x - NEST_X) / 84;
      const eny = (s.y - NEST_Y) / 30;
      const ed = Math.hypot(enx, eny);
      if (ed > 0.01 && ed < 1.0) {
        s.x = NEST_X + (enx / ed) * 84;
        s.y = NEST_Y + (eny / ed) * 30;
      }

      // Keep lured/fleeing scientists out of the Start Here box; normal wanderers stay in upper campus
      s.x = Math.max(38, Math.min(LOGICAL_W - 38, s.x));
      const roadY = campusRoadY(s.x);
      const maxSciY = (s.mode === 'lure' || s.mode === 'flee' || s.y > 212) ? (PAD.y - 32) : 208;
      s.y = Math.max(roadY - 12, Math.min(maxSciY, s.y));

      // Smoothly ease run & facing, and advance leg stride strictly proportional to ground distance walked (zero foot slide!)
      s.run += (wantRun - s.run) * Math.min(1, dt * 8);
      if (movedDist > 0) {
        s.stride = (s.stride + movedDist * 0.44) % (Math.PI * 2);
      }
      s.dir = targetDir;
      s.face += (targetDir - s.face) * Math.min(1, dt * 8);
    });
  }

  function drawScientist(c, s, angry) {
    const sc = 0.78;
    const f = Math.abs(s.face) < 0.14 ? (s.dir >= 0 ? 0.14 : -0.14) : s.face;
    const x = s.x;
    const y = s.y;
    const p = s.stride;
    const strideAmp = Math.min(1, s.run);
    const fleeing = s.mode === 'flee';
    const hop = -Math.abs(Math.sin(p)) * (angry || fleeing ? 3.2 : 2.0) * strideAmp;
    const armBob = Math.sin(p) * (angry || fleeing ? 3.2 : 1.5) * strideAmp;
    const lean = (fleeing ? 0.15 : 0.07) * strideAmp;

    // Ground shadow
    if (s.z < 44) {
      const shScale = Math.max(0.45, 1 - s.z / 70);
      c.fillStyle = COL.ground;
      ell(c, x, y + 1.5, 7.6 * sc * shScale, 2.5 * sc * shScale);
    }

    c.save();
    c.translate(x, y - s.z);
    if (s.koAmt > 0.01) {
      c.translate(0, s.koAmt * 3);
      c.rotate(s.koAmt * (s.dir >= 0 ? -1.48 : 1.48));
    }
    c.scale(f * sc, sc);

    // Distance-matched jogging legs (settle cleanly to a relaxed stance when standing still)
    c.strokeStyle = COL.ink;
    c.lineWidth = 2.8;
    c.lineCap = 'round';
    const legSwing = 5.6 * Math.sin(p) * strideAmp;
    const backLift = Math.max(0, -Math.cos(p)) * 2.2 * strideAmp;
    const frontLift = Math.max(0, Math.cos(p)) * 2.2 * strideAmp;
    ln(c, [-2.2, -10 + hop, -2.2 - legSwing, -backLift]);
    ln(c, [2.2, -10 + hop, 2.2 + legSwing, -frontLift]);

    // Body & head gently leaning into the walk/run
    c.save();
    c.translate(0, -10 + hop);
    c.rotate(lean);
    c.translate(0, 10 - hop);

    // Back arm reaching forward slightly behind the coat
    c.strokeStyle = COL.shade;
    c.lineWidth = 2.8;
    ln(c, [2, -20.5 + hop, 10.5, -24.5 + hop - armBob * 0.6]);

    // Crisp clean white lab coat
    c.fillStyle = COL.white;
    c.beginPath();
    c.moveTo(-4.8, -24.5 + hop);
    c.lineTo(4.8, -24.5 + hop);
    c.lineTo(6.4, -9.5 + hop);
    c.lineTo(-6.4, -9.5 + hop);
    c.closePath();
    c.fill();

    // Front arm reaching forward carrying the butterfly net
    c.strokeStyle = COL.white;
    c.lineWidth = 3.0;
    const handX = fleeing ? 12.5 : 11.5;
    const handY = (fleeing ? -28.0 : -25.5) + hop + armBob;
    ln(c, [3, -20.5 + hop, handX, handY]);

    c.strokeStyle = COL.ink;
    c.lineWidth = 1.8;
    const rimX = handX + 10.5;
    const rimY = handY - 15.5;
    ln(c, [handX - 1, handY + 1, rimX - 3.2, rimY + 4.8]);
    c.fillStyle = 'rgba(127, 200, 178, 0.30)';
    c.beginPath();
    c.arc(rimX, rimY, 6.6, 0, Math.PI * 2);
    c.fill();
    c.stroke();
    c.strokeStyle = COL.mintD;
    c.lineWidth = 0.95;
    ln(c, [rimX - 4.6, rimY, rimX + 4.6, rimY]);
    ln(c, [rimX, rimY - 4.6, rimX, rimY + 4.6]);

    // Head, hair cap, and crisp forward-facing lab goggles
    c.fillStyle = s.skin;
    ell(c, 0.5, -29.8 + hop, 5.5, 5.5);
    c.fillStyle = s.hair;
    c.beginPath();
    c.arc(0.5, -31.0 + hop, 5.8, Math.PI * 1.04, Math.PI * 1.96);
    c.closePath();
    c.fill();
    c.strokeStyle = COL.ink;
    c.lineWidth = 1.6;
    ln(c, [-4.8, -30.2 + hop, 1.5, -30.2 + hop]);
    c.fillStyle = COL.ink;
    rr(c, 0.5, -32.2 + hop, 5.8, 3.8, 1.6);
    c.fill();
    c.fillStyle = COL.white;
    rr(c, 1.7, -31.4 + hop, 3.6, 2.2, 0.9);
    c.fill();

    c.restore();
    c.restore();

    // Twinkling metallic gleam above a curious scientist drawn toward a Bronze / Silver / Golden egg!
    if (s.mode === 'lure' && s.koAmt <= 0.1) {
      const tNow = performance.now() / 1000;
      const bob = Math.sin(tNow * 7.5) * 2.5;
      const col = app.heldEggType === 'golden' ? COL.yolk : app.heldEggType === 'silver' ? '#D6E0EB' : '#D0864E';
      drawDiamond(c, x, y - 36 - s.z + bob, 4.1, col);
      drawDiamond(c, x, y - 36 - s.z + bob, 1.9, COL.white);
    }

    // Little orbiting golden stars above a scientist who got bonked by the falling satellite!
    // s.dir >= 0 rotates -1.48 rad (head falls left); s.dir < 0 rotates +1.48 rad (head falls right).
    if (s.koAmt > 0.45) {
      const tNow = performance.now() / 1000;
      const sx = x + (s.dir >= 0 ? -19 : 19) * s.koAmt;
      const sy = y - 10;
      for (let i = 0; i < 3; i++) {
        const ang = tNow * 4.4 + (i * Math.PI * 2) / 3;
        drawDiamond(c, sx + Math.cos(ang) * 9, sy + Math.sin(ang) * 3.5, 2.7, i % 2 === 0 ? COL.yolk : COL.white);
      }
    }
  }

  function drawCampusScientistsLayer(c, nowMs, frontOfNest, includeSat = false) {
    const angry = app.angryUntilMs > nowMs || app.phase === 'grabbed';
    const splitY = NEST_Y + 6;
    const entities = app.scientists
      .filter(s => (frontOfNest ? s.y > splitY : s.y <= splitY))
      .map(s => ({ y: s.y, draw: () => drawScientist(c, s, angry) }));
    if (includeSat && !frontOfNest && app.crashedSatellites.length > 0) {
      app.crashedSatellites.forEach(w => {
        if (w.y <= splitY) {
          entities.push({ y: w.y, draw: () => drawCrashedSatelliteWreck(c, w) });
        }
      });
    }
    entities.sort((a, b) => a.y - b.y);
    entities.forEach(item => item.draw());
  }

  function drawBackdrop(c, nowMs, tSec) {
    const nl = app.night.level || 0;
    const skyCol = lerpHex(COL.paper, COL.ink, nl);

    // 1. Cut-paper sky smoothly transitioning from warm paper daytime to wallet sky.js midnight (#2B2A3A)!
    c.fillStyle = skyCol;
    c.fillRect(0, 0, LOGICAL_W, LOGICAL_H);

    // 1b. Wallet sky.js night sky elements: twinkling 4-color diamond stars, faint orbital arcs & drifting satellites!
    if (nl > 0.02) {
      c.save();
      // Subtle curved orbital rings arching across the night sky
      c.strokeStyle = '#44435A';
      c.globalAlpha = 0.65 * nl;
      c.lineWidth = 2;
      c.beginPath();
      c.ellipse(NEST_X, 138, 360, 108, -0.05, Math.PI, Math.PI * 2);
      c.stroke();
      c.beginPath();
      c.ellipse(NEST_X, 146, 286, 86, 0.04, Math.PI, Math.PI * 2);
      c.stroke();

      c.strokeStyle = COL.white;
      c.globalAlpha = 0.24 * nl;
      c.lineWidth = 1.8;
      c.setLineDash([5, 24]);
      c.lineDashOffset = -tSec * 12;
      c.beginPath();
      c.ellipse(NEST_X, 138, 360, 108, -0.05, Math.PI, Math.PI * 2);
      c.stroke();
      c.lineDashOffset = tSec * 9;
      c.beginPath();
      c.ellipse(NEST_X, 146, 286, 86, 0.04, Math.PI, Math.PI * 2);
      c.stroke();
      c.setLineDash([]);

      // Twinkling cut-paper diamond stars
      NIGHT_STARS.forEach(st => {
        const a = nl * (0.45 + 0.45 * Math.sin(tSec * st.f + st.ph));
        c.globalAlpha = a;
        drawDiamond(c, st.x, st.y, st.r, COL[st.c]);
      });
      c.restore();

      // Floating wallet sky.js satellites & orbital hardware cruising peacefully across the night sky
      NIGHT_SATS.forEach(ns => {
        const span = LOGICAL_W + 120;
        const sx = (((ns.bx + tSec * ns.sp) % span) + span) % span - 60;
        const sy = ns.y + Math.sin(tSec * 0.6 + ns.bx) * 3.5;
        drawNightOrbitalPiece(c, ns.kind, sx, sy, ns.rot + tSec * ns.vr, ns.s, nl * 0.94);
      });
    }

    // 2. Glowing cut-paper Sun (daytime) -> bonked into Goosecoin wallet Crescent Moon (nighttime)!
    const sunX = 66;
    const sunY = 30;
    const haloR = (app.night.active ? 25 : 26) + 1.8 * Math.sin(tSec * 1.3);
    c.fillStyle = app.night.active ? 'rgba(244, 183, 40, 0.20)' : 'rgba(244, 183, 40, 0.24)';
    ell(c, sunX, sunY, haloR, haloR);
    if (app.night.active) {
      // Exact wallet sky.js crescent moon left behind after half the sun ripped off!
      c.save();
      c.beginPath();
      c.arc(sunX, sunY, 17, 0, Math.PI * 2);
      c.clip();
      c.fillStyle = COL.yolk;
      c.fillRect(sunX - 20, sunY - 20, 40, 40);
      c.fillStyle = skyCol;
      ell(c, sunX + 8.5, sunY - 5.2, 15, 15);
      c.restore();
    } else {
      c.fillStyle = COL.yolk;
      ell(c, sunX, sunY, 17, 17);
    }

    // Impact flash burst right when rocket clips the sun
    if (app.night.flash > 0.01) {
      c.save();
      c.globalAlpha = app.night.flash * 0.72;
      c.fillStyle = COL.white;
      ell(c, sunX, sunY, 22 + (1 - app.night.flash) * 34, 22 + (1 - app.night.flash) * 34);
      c.restore();
    }

    // Sheared-off half-sun disc tumbling away!
    if (app.night.sunHalf) {
      const sh = app.night.sunHalf;
      c.save();
      c.globalAlpha = Math.max(0, Math.min(1, sh.life * 1.4));
      c.translate(sh.x, sh.y);
      c.rotate(sh.rot);
      c.beginPath();
      c.arc(0, 0, 17, 0, Math.PI * 2);
      c.clip();
      c.fillStyle = COL.yolk;
      ell(c, 8.5, -5.2, 15, 15);
      c.strokeStyle = COL.white;
      c.lineWidth = 1.6;
      c.beginPath();
      c.arc(8.5, -5.2, 14.2, 1.3, 3.2);
      c.stroke();
      c.restore();
    }

    // Incoming runaway rocket streaking across the sky to smack the Sun!
    if (app.night.rocketArc && app.night.rocketArc.phase === 'fly') {
      const arc = app.night.rocketArc;
      const p = Math.min(1, arc.t / arc.dur);
      const mt = 1 - p;
      const rx = mt * mt * arc.sx + 2 * mt * p * arc.cx + p * p * arc.ex;
      const ry = mt * mt * arc.sy + 2 * mt * p * arc.cy + p * p * arc.ey;
      const dx = 2 * mt * (arc.cx - arc.sx) + 2 * p * (arc.ex - arc.cx);
      const dy = 2 * mt * (arc.cy - arc.sy) + 2 * p * (arc.ey - arc.cy);
      const ang = Math.atan2(dy, dx) + Math.PI / 2;
      c.save();
      c.translate(rx, ry);
      c.rotate(ang);
      c.scale(0.22, 0.22);
      c.fillStyle = COL.clay;
      tri(c, -12, -3, 12, -3, 0, 46);
      c.fillStyle = COL.yolk;
      tri(c, -7, -3, 7, -3, 0, 32);
      drawRocketFuselage(c, false);
      c.restore();
    }

    // Subtle sky wobble when the goose snaps/honks or sun gets bonked
    const jigAge = app.campusJigMs > 0 ? (nowMs - app.campusJigMs) / 1000 : 9;
    const cloudJig = jigAge >= 0 && jigAge < 0.45 ? Math.sin(jigAge * 44) * 3 * (1 - jigAge / 0.45) : 0;

    // 3. Drifting fluffy cut-paper clouds (4 in daytime -> fades cleanly down to only 2 dim clouds at night!)
    const clouds = [
      { bx: 170, y: 20, s: 0.54, sp: 5.2, keepAtNight: true },
      { bx: 440, y: 19, s: 0.60, sp: 4.1, keepAtNight: false },
      { bx: 618, y: 38, s: 0.48, sp: 6.4, keepAtNight: true },
      { bx: 28, y: 48, s: 0.44, sp: 7.1, keepAtNight: false },
    ];
    clouds.forEach(cl => {
      const alpha = cl.keepAtNight ? (1 - 0.34 * nl) : (1 - nl);
      if (alpha <= 0.01) return;
      const cx = ((cl.bx + tSec * cl.sp) % (LOGICAL_W + 160)) - 80;
      drawCampusCloud(c, cx + cloudJig, cl.y, cl.s, nl, alpha);
    });

    // 4. Scalloped cut-paper sea horizon (blends smoothly to moonlit twilight blue at night)
    c.fillStyle = lerpHex(COL.sky, '#37485B', nl);
    c.beginPath();
    c.moveTo(-20, LOGICAL_H);
    c.lineTo(-20, 74);
    for (let sx = -20; sx < LOGICAL_W + 40; sx += 44) {
      c.quadraticCurveTo(sx + 22, 66, sx + 44, 74);
    }
    c.lineTo(LOGICAL_W + 40, LOGICAL_H);
    c.closePath();
    c.fill();

    // Gentle animated paper wave ripples on the visible left & right sea flanks
    c.strokeStyle = lerpHex(COL.white, COL.mint, nl * 0.7);
    c.lineWidth = 2.2;
    c.lineCap = 'round';
    const waves = [
      [26, 88], [92, 84], [164, 82], [52, 104],
      [544, 82], [614, 85], [674, 92], [648, 106],
    ];
    waves.forEach(([wx, wy], i) => {
      const ox = wx + Math.sin(tSec * 0.65 + i * 1.3) * 5;
      c.beginPath();
      c.arc(ox, wy, 8, Math.PI * 0.18, Math.PI * 0.82);
      c.stroke();
    });

    // 5. Curved Science Campus Island shoreline & lush mint turf (subtle night tint keeps nest/egg/goose vivid!)
    c.fillStyle = lerpHex(COL.skySh, '#2C3D4D', nl);
    c.beginPath();
    c.moveTo(-10, 129);
    c.quadraticCurveTo(NEST_X, 55, LOGICAL_W + 10, 129);
    c.lineTo(LOGICAL_W + 10, LOGICAL_H);
    c.lineTo(-10, LOGICAL_H);
    c.closePath();
    c.fill();

    // Main mint Science Island lawn
    c.fillStyle = lerpHex(COL.mint, '#529483', nl);
    c.beginPath();
    c.moveTo(-10, 134);
    c.quadraticCurveTo(NEST_X, 60, LOGICAL_W + 10, 134);
    c.lineTo(LOGICAL_W + 10, LOGICAL_H);
    c.lineTo(-10, LOGICAL_H);
    c.closePath();
    c.fill();

    // Organic campus lawn turf patches (raid.js style)
    const meadowDark = lerpHex(COL.grass, '#458373', nl);
    c.fillStyle = meadowDark;
    ell(c, 108, 266, 62, 17);
    ell(c, 594, 272, 64, 17);
    ell(c, NEST_X, 184, 118, 22);

    // 6. Curved dashed campus loop road sweeping cleanly BEHIND the nest basket
    c.save();
    c.lineCap = 'round';
    c.strokeStyle = lerpHex(COL.paper2, '#C7BA9F', nl);
    c.lineWidth = 20;
    c.beginPath();
    c.moveTo(-24, 166);
    c.quadraticCurveTo(NEST_X, 88, LOGICAL_W + 24, 166);
    c.stroke();
    c.strokeStyle = lerpHex(COL.white, COL.paper, nl);
    c.lineWidth = 2.1;
    c.setLineDash([10, 14]);
    c.beginPath();
    c.moveTo(-24, 166);
    c.quadraticCurveTo(NEST_X, 88, LOGICAL_W + 24, 166);
    c.stroke();
    c.setLineDash([]);
    c.restore();

    // 7. Foreground meadow mound
    c.fillStyle = meadowDark;
    c.beginPath();
    c.moveTo(0, 358);
    c.quadraticCurveTo(NEST_X, 318, LOGICAL_W, 368);
    c.lineTo(LOGICAL_W, LOGICAL_H);
    c.lineTo(0, LOGICAL_H);
    c.closePath();
    c.fill();

    // 8. Five iconic animated Goosecoin Science Campus buildings along the upper ridge behind the road
    const jigDecay = Math.max(0, 1 - jigAge / 0.45);
    const jigWob = jigDecay > 0 ? Math.sin(jigAge * 42) * 0.065 * jigDecay : 0;
    drawCampusBuilding(c, 'obs', 176, 109, 0.48, tSec, jigWob);
    drawCampusBuilding(c, 'rocket', 504, 108, 0.40, tSec, jigWob);
    drawCampusBuilding(c, 'lab', 606, 120, 0.44, tSec, jigWob);
    drawCampusBuilding(c, 'dish', 66, 124, 0.42, tSec, jigWob);
    drawCampusBuilding(c, 'mast', 676, 132, 0.42, tSec, jigWob);
    drawRocketTruck(c, tSec);

    // 9. Cut-paper sandy sneak trail connecting bottom pad up to the front of the basket (stopping cleanly before the road!)
    c.fillStyle = COL.paper2;
    c.beginPath();
    c.moveTo(288, 496);
    c.quadraticCurveTo(310, 338, 328, 186);
    c.lineTo(376, 186);
    c.quadraticCurveTo(394, 338, 416, 496);
    c.closePath();
    c.fill();

    // Soft dashed guide chevrons along the sneak path (flip downward when carrying egg back!)
    c.save();
    const goingBack = app.phase === 'carrying';
    c.lineWidth = 3;
    c.lineCap = 'round';
    c.lineJoin = 'round';
    for (let i = 0; i < 4; i++) {
      const cy = goingBack
        ? 226 + i * 62 + ((tSec * 26) % 24)
        : 438 - i * 62 - ((tSec * 22) % 24);
      const alpha = (goingBack ? 0.24 : 0.14) + 0.18 * Math.sin(tSec * 3 - i * 0.9);
      c.strokeStyle = goingBack
        ? `rgba(201,138,12,${Math.max(0.14, alpha).toFixed(2)})`
        : `rgba(43,42,58,${Math.max(0.08, alpha).toFixed(2)})`;
      c.beginPath();
      if (goingBack) {
        c.moveTo(NEST_X - 16, cy - 8);
        c.lineTo(NEST_X, cy + 4);
        c.lineTo(NEST_X + 16, cy - 8);
      } else {
        c.moveTo(NEST_X - 16, cy + 8);
        c.lineTo(NEST_X, cy - 4);
        c.lineTo(NEST_X + 16, cy + 8);
      }
      c.stroke();
    }
    c.restore();

    // Small cut-paper grass tufts
    const tufts = [[88, 294], [148, 378], [574, 312], [622, 412], [102, 502], [608, 512]];
    c.strokeStyle = COL.mintD;
    c.lineWidth = 3;
    c.lineCap = 'round';
    tufts.forEach(([tx, ty]) => {
      c.beginPath();
      c.moveTo(tx, ty);
      c.lineTo(tx - 6, ty - 11);
      c.moveTo(tx, ty);
      c.lineTo(tx + 1, ty - 14);
      c.moveTo(tx, ty);
      c.lineTo(tx + 7, ty - 10);
      c.stroke();
    });
  }

  function drawEggShape(c, x, y, scale, kind) {
    c.save();
    c.translate(x, y);
    c.scale(scale, scale);

    let fill = COL.white;
    let shade = COL.line;
    if (kind === 'golden') {
      fill = COL.yolk;
      shade = COL.yolkD;
    } else if (kind === 'silver') {
      fill = '#D6E0EB';
      shade = '#8E9FB2';
    } else if (kind === 'bronze') {
      fill = '#D0864E';
      shade = '#9E5625';
    } else if (kind === 'brown') {
      fill = '#D59467';
      shade = COL.clayD;
    } else if (kind === 'speckled') {
      fill = '#E6C59C';
      shade = '#C99F72';
    }

    // Offset shadow egg body
    c.fillStyle = shade;
    c.beginPath();
    c.moveTo(3, -24);
    c.bezierCurveTo(-15, -24, -22, -1, -22, 12);
    c.bezierCurveTo(-22, 26, -12, 32, 3, 32);
    c.bezierCurveTo(18, 32, 26, 26, 26, 12);
    c.bezierCurveTo(26, -1, 19, -24, 3, -24);
    c.closePath();
    c.fill();

    // Main egg body
    c.fillStyle = fill;
    c.strokeStyle = COL.ink;
    c.lineWidth = 3;
    c.beginPath();
    c.moveTo(0, -27);
    c.bezierCurveTo(-18, -27, -25, -4, -25, 9);
    c.bezierCurveTo(-25, 23, -15, 29, 0, 29);
    c.bezierCurveTo(15, 29, 25, 23, 25, 9);
    c.bezierCurveTo(25, -4, 18, -27, 0, -27);
    c.closePath();
    c.fill();
    c.stroke();

    // Crisp cut-paper glint
    c.strokeStyle = (kind === 'golden' || kind === 'silver') ? COL.white : kind === 'bronze' ? '#FBE7D0' : 'rgba(255,253,247,0.85)';
    c.lineWidth = (kind === 'golden' || kind === 'silver' || kind === 'bronze') ? 4.4 : 4;
    c.lineCap = 'round';
    c.beginPath();
    c.moveTo(-10, -10);
    c.quadraticCurveTo(-13, 0, -11, 7);
    c.stroke();
    if (kind === 'golden' || kind === 'silver' || kind === 'bronze') {
      c.fillStyle = kind === 'bronze' ? '#FBE7D0' : COL.white;
      c.beginPath();
      c.arc(-8, 13, 2.2, 0, Math.PI * 2);
      c.fill();
    }

    if (kind === 'speckled' || kind === 'brown') {
      c.fillStyle = COL.clayD;
      c.beginPath();
      c.arc(8, -4, 2.5, 0, Math.PI * 2);
      c.arc(12, 8, 2.2, 0, Math.PI * 2);
      c.arc(2, 14, 2.5, 0, Math.PI * 2);
      c.fill();
    } else if (kind === 'mystery') {
      // Subtle mystery sheen on the ungrabbed nest egg (doesn't spoil what tier it is!)
      c.fillStyle = 'rgba(43,42,58,0.14)';
      c.font = '700 18px "Bricolage Grotesque", sans-serif';
      c.textAlign = 'center';
      c.textBaseline = 'middle';
      c.fillText('?', 1, 4);
    }
    c.restore();
  }

  function drawEmptyNestSign(c, tSec) {
    // Lonely loose white feather resting in the empty straw + crooked cut-paper "OUT OF EGGS" cardboard sign!
    c.save();
    c.translate(NEST_X, NEST_Y + 2);
    // Tiny lonely feather lying in the straw
    c.save();
    c.translate(-22, 6);
    c.rotate(-0.28 + Math.sin(tSec * 2.1) * 0.05);
    c.fillStyle = COL.white;
    c.strokeStyle = COL.ink;
    c.lineWidth = 1.6;
    c.beginPath();
    c.ellipse(0, 0, 10, 4.2, 0, 0, Math.PI * 2);
    c.fill();
    c.stroke();
    c.restore();

    // Crooked wooden stake + hand-lettered "OUT OF EGGS" sign poked into the empty straw nest
    c.translate(10, -2);
    c.rotate(0.09 + Math.sin(tSec * 1.4) * 0.015);
    c.fillStyle = '#9E5625';
    c.strokeStyle = COL.ink;
    c.lineWidth = 2.2;
    rr(c, -4, -22, 8, 32, 2);
    c.fill();
    c.stroke();
    // Sign offset shadow
    c.fillStyle = COL.ink;
    rr(c, -36 + 3, -46 + 3, 72, 30, 7);
    c.fill();
    // Cardboard sign face
    c.fillStyle = COL.paper;
    c.strokeStyle = COL.ink;
    c.lineWidth = 2.4;
    rr(c, -36, -46, 72, 30, 7);
    c.fill();
    c.stroke();
    // Tiny terracotta pin
    c.fillStyle = COL.clay;
    ell(c, 0, -40, 2.6, 2.6);
    c.fillStyle = COL.clayD;
    c.font = '800 10.5px "Bricolage Grotesque", sans-serif';
    c.textAlign = 'center';
    c.textBaseline = 'middle';
    c.fillText(TR('OUT OF'), 0, -33, 64);
    c.fillStyle = COL.ink;
    c.font = '800 11.5px "Bricolage Grotesque", sans-serif';
    c.fillText(TR('EGGS :('), 0, -22, 64);
    c.restore();
  }

  function drawNestAndEgg(c, tSec) {
    // Shadow under nest
    c.fillStyle = COL.ground;
    c.beginPath();
    c.ellipse(NEST_X + 4, NEST_Y + 26, 78, 22, 0, 0, Math.PI * 2);
    c.fill();

    // Back half of straw nest
    c.fillStyle = COL.clayD;
    c.beginPath();
    c.ellipse(NEST_X, NEST_Y + 2, 72, 26, 0, 0, Math.PI * 2);
    c.fill();
    c.fillStyle = COL.ink;
    c.beginPath();
    c.ellipse(NEST_X, NEST_Y + 2, 56, 17, 0, 0, Math.PI * 2);
    c.fill();

    // Target halo when sneaking close to the egg
    if (app.phase === 'sneaking') {
      const dist = Math.hypot(app.hand.x - EGG_X, app.hand.y - EGG_Y);
      const proximity = Math.max(0, 1 - dist / 220);
      if (proximity > 0.05) {
        c.save();
        c.strokeStyle = `rgba(244, 183, 40, ${(0.35 + proximity * 0.55).toFixed(2)})`;
        c.lineWidth = 3.5;
        c.setLineDash([8, 6]);
        c.beginPath();
        c.arc(EGG_X, EGG_Y, EGG_GRAB_RADIUS + Math.sin(tSec * 7) * 3, 0, Math.PI * 2);
        c.stroke();
        c.restore();
      }
    }

    // Egg tucked inside nest (hidden while carrying, securing, or during post-win cooldown!)
    const eggStolen = app.phase === 'carrying' || app.phase === 'grabbed' || (app.cooldown.active && app.cooldown.reason === 'claim');
    if (isNestVisuallyEmpty() && !eggStolen) {
      drawEmptyNestSign(c, tSec);
    } else if (!eggStolen) {
      if (app.eggBroken.active && !app.eggBroken.laid) {
        // SPLAT!! Cracked cut-paper eggshell halves + runny golden yolk in the nest while goose lays a fresh one!
        c.save();
        c.translate(EGG_X, EGG_Y + 6);
        // Runny egg white & yolk puddle spilling onto the straw rim
        c.fillStyle = COL.white;
        c.strokeStyle = COL.ink;
        c.lineWidth = 2.4;
        c.beginPath();
        c.ellipse(0, 6, 36, 13, 0, 0, Math.PI * 2);
        c.fill();
        c.stroke();
        c.fillStyle = COL.yolk;
        c.beginPath();
        c.ellipse(2, 4, 14, 9.5, -0.1, 0, Math.PI * 2);
        c.fill();
        c.stroke();
        c.fillStyle = COL.white;
        ell(c, -3, 1, 4.2, 2.4);
        // Left cracked shell half
        c.fillStyle = COL.white;
        c.beginPath();
        c.moveTo(-34, 4);
        c.quadraticCurveTo(-36, -16, -14, -14);
        c.lineTo(-18, -5);
        c.lineTo(-10, 0);
        c.lineTo(-16, 8);
        c.closePath();
        c.fill();
        c.stroke();
        // Right cracked shell half
        c.beginPath();
        c.moveTo(34, 3);
        c.quadraticCurveTo(36, -15, 16, -13);
        c.lineTo(20, -4);
        c.lineTo(13, 2);
        c.lineTo(20, 8);
        c.closePath();
        c.fill();
        c.stroke();
        c.restore();
      } else {
        const wobble = app.phase === 'sneaking' ? Math.sin(tSec * 9) * 0.04 * (1 - Math.min(1, Math.hypot(app.hand.x - EGG_X, app.hand.y - EGG_Y) / 260)) : 0;
        let popScale = 0.96;
        let popDy = 0;
        if (app.eggPopAnimMs > 0) {
          const popT = (performance.now() - app.eggPopAnimMs) / 480;
          if (popT >= 1) {
            app.eggPopAnimMs = 0;
          } else {
            const u = Math.max(0, Math.min(1, popT)) - 1;
            const outBack = 1 + 2.70158 * u * u * u + 1.70158 * u * u;
            popScale = 0.96 * Math.max(0.15, outBack);
            popDy = (1 - Math.min(1, popT * 1.4)) * 18;
          }
        }
        c.save();
        c.translate(EGG_X, EGG_Y + popDy);
        c.rotate(wobble);
        drawEggShape(c, 0, 0, popScale, 'mystery');
        c.restore();
      }
    }

    // Front woven straw rim overlapping bottom of egg
    c.fillStyle = COL.yolkD;
    c.beginPath();
    c.ellipse(NEST_X, NEST_Y + 12, 70, 22, 0, 0, Math.PI);
    c.fill();

    c.strokeStyle = COL.ink;
    c.lineWidth = 3;
    c.beginPath();
    c.ellipse(NEST_X, NEST_Y + 8, 70, 22, 0, 0.12, Math.PI - 0.12);
    c.stroke();

    // Individual cut-paper straw twigs
    const twigs = [
      [-64, 4, -22, 22, COL.yolk],
      [-48, 18, 6, 26, COL.clay],
      [-14, 14, 44, 24, COL.yolk],
      [14, 22, 66, 6, COL.clay],
      [-58, 12, -4, 16, COL.yolk],
      [4, 16, 56, 16, COL.yolk],
    ];
    c.lineCap = 'round';
    twigs.forEach(([x1, y1, x2, y2, color]) => {
      c.strokeStyle = COL.ink;
      c.lineWidth = 8;
      c.beginPath();
      c.moveTo(NEST_X + x1, NEST_Y + y1);
      c.lineTo(NEST_X + x2, NEST_Y + y2);
      c.stroke();
      c.strokeStyle = color;
      c.lineWidth = 4.5;
      c.beginPath();
      c.moveTo(NEST_X + x1, NEST_Y + y1);
      c.lineTo(NEST_X + x2, NEST_Y + y2);
      c.stroke();
    });
  }

  function drawStartPad(c, tSec) {
    const touchMode = isTouchExperience();
    const isSneaking = app.phase === 'sneaking';
    const isCarrying = app.phase === 'carrying';
    const isHolding = app.phase === 'holding';
    const isBitten = app.phase === 'bitten';
    const isGrabbed = app.phase === 'grabbed';
    const isActive = isSneaking || isCarrying;
    const watched = isActive && isAboveStartBox();

    // Subtle watch-line extending across the meadow at the top edge of the Start Here box
    c.save();
    c.strokeStyle = isActive ? 'rgba(43,42,58,0.34)' : 'rgba(43,42,58,0.16)';
    c.lineWidth = 2;
    c.setLineDash([7, 7]);
    c.beginPath();
    c.moveTo(18, PAD.y);
    c.lineTo(PAD.x - 8, PAD.y);
    c.moveTo(PAD.x + PAD.w + 8, PAD.y);
    c.lineTo(LOGICAL_W - 18, PAD.y);
    c.stroke();
    c.setLineDash([]);
    c.fillStyle = isActive ? 'rgba(43,42,58,0.52)' : 'rgba(43,42,58,0.34)';
    c.font = '500 10.5px "DM Mono", monospace';
    c.textAlign = 'left';
    c.textBaseline = 'bottom';
    c.fillText(TR('GOOSE WATCHES ↑'), 20, PAD.y - 5, PAD.x - 32);
    c.textAlign = 'right';
    c.fillText(TR(isCarrying ? 'SAFE BELOW ↓' : '↑ WATCH LINE'), LOGICAL_W - 20, PAD.y - 5, LOGICAL_W - (PAD.x + PAD.w) - 32);
    c.restore();

    // When the foreground overlay (timer / locked / verifying / empty) is showing, its own foreground
    // status pad renders above the dark backdrop — never draw a dimmed duplicate box underneath!
    if (hooks.isOverlayOpen && hooks.isOverlayOpen()) {
      return;
    }

    // Pick big live alert style, color, text, and playful distraction jiggle right inside the main box!
    let fill = (!isActive && !touchMode && app.padHover) ? COL.white : COL.paper;
    let shadow = (!isActive && !touchMode && app.padHover) ? COL.yolk : COL.mintD;
    let textColor = COL.ink;
    let subColor = COL.mute;
    let headline = 'CLICK TO START';
    let subline = 'Left-click inside this box, then glide slowly up ↑';
    let headSize = 19;
    let jiggleX = 0;
    let jiggleY = 0;
    let pulseScale = (!isActive && !touchMode && app.padHover) ? 1.012 : 1;

    if (isBitten) {
      fill = COL.clay;
      shadow = COL.clayD;
      textColor = COL.white;
      subColor = COL.paper;
      headline = 'HONK!! HE BIT YOU!';
      subline = 'Too fast — better luck next time!';
      headSize = 23;
      jiggleX = Math.sin(tSec * 45) * 3;
    } else if (isGrabbed) {
      fill = COL.yolk;
      shadow = COL.yolkD;
      subColor = COL.ink;
      headline = app.pickupPending ? 'LIFTING EGG…' : 'SECURING EGG…';
      subline = app.pickupPending ? 'Hold steady — revealing egg color!' : 'Confirming your GOOSE payout';
      headSize = 20;
    } else if (cooldownRemainingSecs() > 0 || app.pendingVerification || app.verifyingClaim || app.dailyPool.isEmpty || !app.addressReady) {
      fill = COL.paper;
      shadow = COL.lineD;
      subColor = COL.mute;
      headline = app.dailyPool.isEmpty ? 'DAILY POOL EMPTY' : (cooldownRemainingSecs() > 0 ? 'NEST REFILLING' : 'LOCKED');
      subline = 'Wait for the status above to unlock';
      headSize = 19;
    } else if (app.mode === 'demo' && app.demoEmptyNest) {
      fill = COL.paper;
      shadow = COL.lineD;
      subColor = COL.mute;
      headline = 'TODAY’S NEST IS EMPTY · 0 EGGS';
      subline = 'Poor goose is all out — feed the nest!';
      headSize = 18.5;
    } else if (app.eggBroken.active) {
      fill = COL.yolk;
      shadow = COL.yolkD;
      subColor = COL.ink;
      headline = 'SPLAT!! EGG BROKEN!';
      subline = 'No cooldown — goose is laying a fresh egg…';
      headSize = 21;
    } else if (app.goose.koLeft > 0) {
      fill = COL.yolk;
      shadow = COL.yolkD;
      subColor = COL.ink;
      headline = 'GOOSE KNOCKED OUT!!';
      subline = isCarrying
        ? (app.mode === 'live'
          ? 'Easy win — glide smoothly back into this box ↓'
          : 'Easy win — bring the egg back into this box ↓')
        : isActive
          ? 'Easy win — grab the egg while he sees stars ↑'
          : (touchMode
            ? 'Easy win — touch & hold here & grab the egg ↑'
            : 'Easy win — left-click here & grab the egg now ↑');
      headSize = 22;
      pulseScale = 1 + 0.015 * Math.sin(tSec * 8);
    } else if (isActive) {
      if (!watched) {
        fill = COL.mint;
        shadow = COL.mintD;
        subColor = COL.ink;
        headline = 'SAFE ZONE · SLIDE UP ↑';
        subline = 'Cross above the watch line nice and slow';
        headSize = 20;
      } else if (app.alertness > 0.72) {
        // Big startling terracotta danger flash + jiggle to rattle nervous hands!
        const flash = Math.sin(tSec * 22) > 0;
        fill = flash ? COL.clay : COL.yolk;
        shadow = COL.clayD;
        textColor = flash ? COL.white : COL.ink;
        subColor = flash ? COL.paper : COL.ink;
        headline = 'CAREFUL!! FREEZE!!';
        subline = isCarrying ? 'DON’T MOVE — YOU’LL LOSE THE EGG!' : 'HE’S REARING BACK — STOP MOVING!';
        headSize = 24;
        jiggleX = Math.sin(tSec * 52) * 3.8;
        jiggleY = Math.cos(tSec * 46) * 1.8;
        pulseScale = 1.02 + 0.015 * Math.sin(tSec * 24);
      } else if (app.gooseProximity > 0.28 && !app.handIsStill) {
        const flash = Math.sin(tSec * 14) > 0;
        fill = flash ? COL.yolk : COL.clay;
        shadow = COL.clayD;
        textColor = flash ? COL.ink : COL.white;
        subColor = flash ? COL.ink : COL.paper;
        headline = 'GOOSE IS RIGHT THERE!!';
        subline = 'HOLD STILL UNTIL HE WALKS PAST!';
        headSize = 22;
        jiggleX = Math.sin(tSec * 36) * 2.2;
      } else if (app.gooseProximity > 0.28 && app.handIsStill) {
        fill = COL.mint;
        shadow = COL.mintD;
        subColor = COL.ink;
        headline = 'HOLDING STILL · SAFE';
        subline = 'Stay frozen — let him waddle past, then go!';
        headSize = 20;
      } else if (app.alertness > 0.40) {
        fill = COL.yolk;
        shadow = COL.yolkD;
        subColor = COL.ink;
        headline = 'SUSPICIOUS… SLOW DOWN!';
        subline = isCarrying ? 'Easy does it… he’s staring right at you!' : 'Easy does it… he’s starting to notice!';
        headSize = 21;
        jiggleX = Math.sin(tSec * 28) * 1.3;
      } else if (isCarrying) {
        const eggT = app.heldEggType;
        fill = eggT === 'golden' ? COL.yolk : eggT === 'silver' ? '#D6E0EB' : eggT === 'bronze' ? '#E5A879' : eggT === 'speckled' ? COL.paper : COL.mint;
        shadow = eggT === 'golden' ? COL.yolkD : eggT === 'silver' ? '#8E9FB2' : eggT === 'bronze' ? '#9E5625' : eggT === 'speckled' ? COL.clayD : COL.mintD;
        subColor = COL.ink;
        if (eggT === 'golden') {
          headline = 'GOLDEN EGG!! CREEP BACK ↓';
          subline = 'Watch scientists — freeze while he shoos them!';
          headSize = 21;
          pulseScale = 1 + 0.018 * Math.sin(tSec * 9);
        } else if (eggT === 'silver') {
          headline = 'SILVER EGG! STAY STEADY ↓';
          subline = 'Scientists are eyeing it — freeze if he sweeps by!';
          headSize = 20;
          pulseScale = 1 + 0.012 * Math.sin(tSec * 7.5);
        } else if (eggT === 'bronze') {
          headline = 'BRONZE EGG! EASE BACK ↓';
          subline = 'Shiny egg draws scientists — let him shoo them!';
          headSize = 20;
        } else if (eggT === 'speckled') {
          headline = 'SPECKLED EGG! GO SLOW ↓';
          subline = 'Goose is extra alert — ease back into this box!';
          headSize = 20;
        } else if (eggT === 'brown') {
          headline = 'BROWN EGG! BRING BACK ↓';
          subline = 'Slide slowly back into this box to claim!';
          headSize = 20;
        } else if (app.pickupPending) {
          headline = 'LIFTING EGG…';
          subline = 'Hold steady — revealing egg color!';
          headSize = 20;
        } else {
          headline = eggT === 'white' ? 'WHITE EGG! BRING BACK ↓' : 'GOT EGG! BRING BACK ↓';
          subline = 'Slide slowly back into this box to claim!';
          headSize = 20;
        }
      } else {
        fill = COL.mint;
        shadow = COL.mintD;
        subColor = COL.ink;
        headline = 'SLIDE SLOWLY UP ↑';
        subline = 'Nice and slow — grab the egg & bring it back!';
        headSize = 20;
      }
    } else if (isHolding) {
      fill = COL.yolk;
      shadow = COL.yolkD;
      subColor = COL.ink;
    }

    const cx = PAD.x + PAD.w / 2;
    const cy = PAD.y + PAD.h / 2;

    c.save();
    c.translate(cx + jiggleX, cy + jiggleY);
    c.scale(pulseScale, pulseScale);
    c.translate(-cx, -cy);

    // Pad hard shadow
    c.fillStyle = shadow;
    rr(c, PAD.x + 5, PAD.y + 5, PAD.w, PAD.h, 22);
    c.fill();

    // Pad body
    c.fillStyle = fill;
    rr(c, PAD.x, PAD.y, PAD.w, PAD.h, 22);
    c.fill();

    // Dashed or solid outline
    c.save();
    c.strokeStyle = COL.ink;
    c.lineWidth = (isActive || isBitten) ? 3.5 : 3;
    if (!isActive && !isHolding && !isBitten) c.setLineDash([8, 6]);
    rr(c, PAD.x, PAD.y, PAD.w, PAD.h, 22);
    c.stroke();
    c.restore();

    c.fillStyle = textColor;
    c.textAlign = 'center';
    c.textBaseline = 'middle';

    if (isHolding) {
      c.font = '800 19px "Bricolage Grotesque", sans-serif';
      c.fillText(TR('HOLD STEADY…'), cx, cy - 9, PAD.w - 36);
      c.font = '500 13px "DM Sans", sans-serif';
      c.fillStyle = COL.ink;
      c.fillText(TR('Locking onto the nest'), cx, cy + 13, PAD.w - 36);
    } else if (!isActive && !isBitten && !isGrabbed && !app.eggBroken.active && app.goose.koLeft <= 0 && touchMode) {
      // Touch pulse ring on left
      const pulse = 18 + Math.sin(tSec * 4) * 3;
      c.strokeStyle = COL.clay;
      c.lineWidth = 3;
      c.beginPath();
      c.arc(cx - 122, cy, pulse, 0, Math.PI * 2);
      c.stroke();
      c.fillStyle = COL.clay;
      c.beginPath();
      c.arc(cx - 122, cy, 8, 0, Math.PI * 2);
      c.fill();

      c.fillStyle = COL.ink;
      c.font = '800 19px "Bricolage Grotesque", sans-serif';
      c.fillText(TR('TOUCH & HOLD HERE'), cx + 16, cy - 9, PAD.w - 92);
      c.font = '500 13px "DM Sans", sans-serif';
      c.fillStyle = COL.mute;
      c.fillText(TR('Hold briefly, then slide slowly up ↑'), cx + 16, cy + 13, PAD.w - 92);
    } else {
      c.font = `800 ${headSize}px "Bricolage Grotesque", sans-serif`;
      c.fillText(TR(headline), cx, cy - 10, PAD.w - 36);
      c.font = '600 13px "DM Sans", sans-serif';
      c.fillStyle = subColor;
      c.fillText(TR(subline), cx, cy + 14, PAD.w - 36);
    }

    c.restore();
  }

  function drawTrail(c) {
    if (app.trail.length < 2) return;
    c.save();
    c.strokeStyle = app.alertness > 0.72 ? 'rgba(185,83,43,0.45)' : 'rgba(47,127,108,0.38)';
    c.lineWidth = 4;
    c.lineCap = 'round';
    c.lineJoin = 'round';
    c.setLineDash([4, 8]);
    c.beginPath();
    for (let i = 0; i < app.trail.length; i++) {
      const p = app.trail[i];
      if (i === 0) c.moveTo(p.x, p.y);
      else c.lineTo(p.x, p.y);
    }
    c.stroke();
    c.restore();
  }

  function drawSpeechBubble(c, hx, hy, text, isAngry) {
    if (!text) return;
    text = TR(text);
    c.save();
    c.font = '800 15px "Bricolage Grotesque", sans-serif';
    const tw = c.measureText(text).width;
    const bw = Math.min(LOGICAL_W - 32, Math.max(54, tw + 24));
    const bh = 32;
    const bx = Math.max(16, Math.min(LOGICAL_W - bw - 16, hx - bw / 2));
    const by = Math.max(12, hy - 54);

    // Offset shadow
    c.fillStyle = isAngry ? COL.clayD : COL.ink;
    rr(c, bx + 4, by + 4, bw, bh, 12);
    c.fill();

    // Bubble fill
    c.fillStyle = isAngry ? COL.yolk : COL.white;
    c.strokeStyle = COL.ink;
    c.lineWidth = 2.6;
    rr(c, bx, by, bw, bh, 12);
    c.fill();
    c.stroke();

    // Pointer tail
    c.fillStyle = isAngry ? COL.yolk : COL.white;
    c.beginPath();
    c.moveTo(bx + bw * 0.44, by + bh - 1);
    c.lineTo(bx + bw * 0.52, by + bh + 9);
    c.lineTo(bx + bw * 0.6, by + bh - 1);
    c.closePath();
    c.fill();
    c.stroke();

    c.fillStyle = COL.ink;
    c.textAlign = 'center';
    c.textBaseline = 'middle';
    c.fillText(text, bx + bw / 2, by + bh / 2 + 1, bw - 16);
    c.restore();
  }

  function drawHand(c, tSec) {
    if (!app.hand.visible) return;

    const isTouchDragging = (app.pointerType === 'touch' || app.previewMobilePad) && app.activePointerId !== null;
    const jitterX = (app.phase === 'sneaking' || app.phase === 'carrying') && app.alertness > 0.68
      ? Math.sin(tSec * 48) * 2.2
      : (app.hand.bandaged && app.phase === 'bitten' ? Math.sin(tSec * 34) * 2.1 : 0);
    const jitterY = app.phase === 'bitten' ? Math.sin(tSec * 40) * (app.hand.bandaged ? 2.4 : 3) : 0;
    const hx = app.hand.x + jitterX;
    const hy = app.hand.y + jitterY;
    const tilt = Math.max(-0.28, Math.min(0.28, (EGG_X - hx) * 0.0012));

    // In mobile/touch mode, keep the hand cleanly above the finger with a subtle thumb touch ring + short tether
    if (isTouchDragging) {
      const tx = app.rawTouch.x;
      const ty = app.rawTouch.y;
      c.save();
      c.strokeStyle = 'rgba(43, 42, 58, 0.24)';
      c.lineWidth = 2.2;
      c.setLineDash([4, 5]);
      c.beginPath();
      c.moveTo(tx, ty - 16);
      c.lineTo(hx, hy + 46);
      c.stroke();
      c.setLineDash([]);
      if (app.phase === 'holding') {
        c.fillStyle = 'rgba(244, 183, 40, 0.18)';
        c.beginPath();
        c.arc(tx, ty, 22, 0, Math.PI * 2);
        c.fill();
        c.strokeStyle = 'rgba(43, 42, 58, 0.20)';
        c.lineWidth = 4.5;
        c.beginPath();
        c.arc(tx, ty, 22, 0, Math.PI * 2);
        c.stroke();
        c.strokeStyle = COL.ink;
        c.lineWidth = 4.5;
        c.lineCap = 'round';
        c.beginPath();
        c.arc(tx, ty, 22, -Math.PI / 2, -Math.PI / 2 + Math.PI * 2 * app.holdProgress);
        c.stroke();
      } else {
        c.strokeStyle = app.alertness > 0.65 ? 'rgba(224, 122, 79, 0.55)' : 'rgba(43, 42, 58, 0.32)';
        c.lineWidth = 2.4;
        c.beginPath();
        c.arc(tx, ty, 16, 0, Math.PI * 2);
        c.stroke();
      }
      c.restore();
    }

    // Pulsing comic pain rings behind the bandaged bitten hand so the bite reads immediately
    if (app.hand.bandaged && app.biteImpactMs > 0) {
      const impactAge = Math.max(0, (performance.now() - app.biteImpactMs) / 1000);
      c.save();
      for (let r = 0; r < 2; r++) {
        const p = (impactAge * 1.15 + r * 0.5) % 1;
        c.strokeStyle = `rgba(224, 122, 79, ${(0.72 * (1 - p)).toFixed(2)})`;
        c.lineWidth = 3.5 * (1 - p * 0.45);
        c.beginPath();
        c.arc(hx, hy + 2, 26 + p * 34, 0, Math.PI * 2);
        c.stroke();
      }
      c.restore();
    }

    c.save();
    c.translate(hx, hy);
    c.rotate(tilt);

    // Draw the egg nested inside the hand while carrying it back (actual rolled color!) or once secured!
    if (app.phase === 'carrying' || app.phase === 'grabbed') {
      const heldEggKind = app.phase === 'grabbed'
        ? (app.wonEggType || app.heldEggType || 'white')
        : (app.heldEggType || 'mystery');
      drawEggShape(c, 0, -14, 0.84, heldEggKind);
    }

    const skin = app.hand.bandaged ? '#F3B497' : '#F6C9A5';
    const skinShadow = '#D89E77';
    const curl = app.hand.grabAmt;

    // Hard offset paper shadow under hand
    c.save();
    c.translate(4, 5);
    c.fillStyle = 'rgba(43,42,58,0.22)';
    rr(c, -18, 22, 36, 26, 9);
    c.fill();
    c.beginPath();
    c.ellipse(0, 8, 20, 19, 0, 0, Math.PI * 2);
    c.fill();
    c.restore();

    // Wrist & mint sleeve cuff (matches Goosecoin palette!)
    c.fillStyle = COL.mint;
    c.strokeStyle = COL.ink;
    c.lineWidth = 2.8;
    rr(c, -18, 22, 36, 28, 9);
    c.fill();
    c.stroke();
    // Cuff stripe
    c.fillStyle = COL.white;
    c.fillRect(-15, 25, 30, 5);

    // Four reaching fingers
    const fingers = [
      { x: -13, h: 21 - curl * 7, w: 8.5, rot: -0.14 + curl * 0.14 },
      { x: -4.5, h: 26 - curl * 8, w: 8.5, rot: -0.04 + curl * 0.04 },
      { x: 4.5, h: 25 - curl * 8, w: 8.5, rot: 0.05 - curl * 0.04 },
      { x: 13, h: 20 - curl * 7, w: 8, rot: 0.16 - curl * 0.12 },
    ];
    c.fillStyle = skin;
    c.strokeStyle = COL.ink;
    c.lineWidth = 2.6;
    fingers.forEach(f => {
      c.save();
      c.translate(f.x, -4);
      c.rotate(f.rot);
      rr(c, -f.w / 2, -f.h, f.w, f.h + 8, f.w / 2);
      c.fill();
      c.stroke();
      c.restore();
    });

    // Palm
    c.fillStyle = skin;
    c.beginPath();
    c.ellipse(0, 7, 19.5, 17.5, 0, 0, Math.PI * 2);
    c.fill();
    c.stroke();

    // Soft palm crease
    c.strokeStyle = skinShadow;
    c.lineWidth = 2.2;
    c.lineCap = 'round';
    c.beginPath();
    c.arc(0, 8, 9, 0.3, 2.4);
    c.stroke();

    // Thumb
    c.save();
    c.translate(-17, 7);
    c.rotate(-0.62 + curl * 0.45);
    c.fillStyle = skin;
    c.strokeStyle = COL.ink;
    c.lineWidth = 2.6;
    rr(c, -5, -18, 10, 22, 5);
    c.fill();
    c.stroke();
    c.restore();

    // Bandage wrap + comic ouch stars & "OUCH!" pill when bitten!
    if (app.hand.bandaged) {
      c.save();
      c.rotate(-0.18);
      c.fillStyle = COL.white;
      c.strokeStyle = COL.ink;
      c.lineWidth = 2.6;
      rr(c, -22, -3, 44, 14, 4.5);
      c.fill();
      c.stroke();
      // Little red cross
      c.fillStyle = COL.clay;
      c.fillRect(-2.2, 0.4, 4.4, 7.6);
      c.fillRect(-4.0, 2.2, 8.0, 4.0);
      c.restore();
    }

    c.restore();

    // Upright orbiting comic impact stars + crisp cut-paper "OUCH!" badge above the bitten hand
    if (app.hand.bandaged && app.biteImpactMs > 0) {
      const impactAge = Math.max(0, (performance.now() - app.biteImpactMs) / 1000);
      const pop = impactAge < 0.24 ? outBack(impactAge / 0.24) : 1 + 0.035 * Math.sin(tSec * 14);
      // 3 spinning stars orbiting above fingertips
      for (let i = 0; i < 3; i++) {
        const ang = tSec * 3.8 + (i * Math.PI * 2) / 3;
        const sx = hx + Math.cos(ang) * 30;
        const sy = hy - 22 + Math.sin(ang) * 9;
        drawDiamond(c, sx, sy, 5.2, i % 2 === 0 ? COL.yolk : COL.clay);
      }
      // Crisp cut-paper "OUCH!" callout badge
      const bx = Math.max(46, Math.min(LOGICAL_W - 46, hx));
      const by = Math.max(30, hy - 56);
      c.save();
      c.translate(bx, by);
      c.scale(pop, pop);
      c.fillStyle = COL.ink;
      rr(c, -35 + 3, -14 + 3, 70, 28, 10);
      c.fill();
      c.fillStyle = COL.clay;
      c.strokeStyle = COL.ink;
      c.lineWidth = 2.6;
      rr(c, -35, -14, 70, 28, 10);
      c.fill();
      c.stroke();
      c.fillStyle = COL.white;
      c.font = '800 14.5px "Bricolage Grotesque", sans-serif';
      c.textAlign = 'center';
      c.textBaseline = 'middle';
      c.fillText(TR('OUCH!'), 0, 1, 60);
      c.restore();
    }
  }

  function drawParticles(c, dt) {
    for (let i = app.particles.length - 1; i >= 0; i--) {
      const p = app.particles[i];
      p.life -= p.decay * dt;
      if (p.life <= 0) {
        app.particles.splice(i, 1);
        continue;
      }
      p.x += p.vx * dt;
      p.y += p.vy * dt;
      if (p.kind === 'smoke') {
        p.vx *= 1 - 1.6 * dt;
        p.vy -= 14 * dt;
      } else if (p.kind === 'paper') {
        p.vy = Math.min(72, p.vy + 185 * dt);
        p.vx *= 1 - 1.3 * dt;
        p.x += Math.sin(performance.now() * 0.005 + (p.flutter || 0)) * 34 * dt;
      } else {
        p.vy += 260 * dt;
      }
      p.rot += p.vrot * dt;

      c.save();
      c.globalAlpha = Math.max(0, Math.min(1, p.life));
      c.translate(p.x, p.y);
      c.rotate(p.rot);
      if (p.kind === 'smoke') {
        const rad = p.size * (1.85 - p.life * 0.85);
        c.fillStyle = p.color;
        ell(c, 0, 0, rad, rad * 0.88);
      } else if (p.kind === 'paper') {
        c.scale(1, Math.cos(performance.now() * 0.007 + (p.flutter || 0)));
        c.fillStyle = p.color;
        c.fillRect(-p.size * 0.75, -p.size, p.size * 1.5, p.size * 2);
      } else if (p.kind === 'tear') {
        c.fillStyle = '#74C7E5';
        c.strokeStyle = COL.ink;
        c.lineWidth = 1.4;
        c.beginPath();
        c.moveTo(0, -p.size * 1.25);
        c.quadraticCurveTo(p.size * 0.95, 0, 0, p.size);
        c.quadraticCurveTo(-p.size * 0.95, 0, 0, -p.size * 1.25);
        c.closePath();
        c.fill();
        c.stroke();
        c.fillStyle = COL.white;
        ell(c, -p.size * 0.22, p.size * 0.1, p.size * 0.24, p.size * 0.3);
      } else if (p.kind === 'feather') {
        c.fillStyle = p.color;
        c.strokeStyle = COL.ink;
        c.lineWidth = 1.6;
        c.beginPath();
        c.ellipse(0, 0, p.size, p.size * 0.42, 0, 0, Math.PI * 2);
        c.fill();
        c.stroke();
      } else {
        drawDiamond(c, 0, 0, p.size, p.color);
      }
      c.restore();
    }
  }

  const PATROL_SPOTS = [
    // Upper meadow near nest (cleanly below the basket & road)
    { x: 524, y: 222 },
    { x: 176, y: 226 },
    { x: 488, y: 214 },
    { x: 218, y: 216 },
    // Mid meadow across the path
    { x: 576, y: 310 },
    { x: 134, y: 312 },
    { x: 352, y: 326 },
    { x: 478, y: 368 },
    { x: 226, y: 370 },
    // Lower meadow all the way down to the watch line right above Start Here!
    { x: 352, y: 458 },
    { x: 174, y: 460 },
    { x: 532, y: 460 },
    { x: 274, y: 444 },
    { x: 432, y: 444 },
  ];

  function pickNextPatrolSpot(avoidHand = false) {
    const g = app.goose;
    let pick = PATROL_SPOTS[Math.floor(Math.random() * PATROL_SPOTS.length)];
    for (let tries = 0; tries < 8; tries++) {
      const farFromSelf = Math.hypot(pick.x - g.x, pick.y - g.y) > 115;
      const farFromHand = !avoidHand || Math.hypot(pick.x - app.hand.x, pick.y - app.hand.y) > 185;
      if (farFromSelf && farFromHand) break;
      pick = PATROL_SPOTS[Math.floor(Math.random() * PATROL_SPOTS.length)];
    }
    g.targetX = Math.max(88, Math.min(LOGICAL_W - 88, pick.x + (Math.random() - 0.5) * 28));
    // Clamp between basket foreground and the watch line just above Start Here!
    g.targetY = Math.max(208, Math.min(PAD.y - 6, pick.y + (Math.random() - 0.5) * 16));
  }

  function updateSimulation(nowMs, dt) {
    // Safety fallback so a broken egg can never stay stuck if something interrupted the goose
    if (app.eggBroken.active && app.eggBroken.splatAtMs > 0 && (nowMs - app.eggBroken.splatAtMs) > 12000) {
      app.eggBroken = { active: false, stage: 'idle', layLeft: 0, laid: false, splatAtMs: 0 };
      triggerEggRefillAnim();
    }

    // Handle mobile touch hold-to-arm progress
    if (app.phase === 'holding') {
      const elapsed = nowMs - app.holdStartMs;
      app.holdProgress = Math.min(1, elapsed / TOUCH_HOLD_MS);
      if (app.holdProgress >= 1) {
        beginSneak(app.hand.x, app.hand.y);
      }
    }

    // Update speed decay & goose alertness during sneaking & carrying back (strictly above the Start Here box!)
    const inActivePlay = app.phase === 'sneaking' || app.phase === 'carrying';
    const activelyWatched = inActivePlay && isAboveStartBox();
    const g = app.goose;

    if (inActivePlay) {
      const koProtected = g.koLeft > 0 || g.koWakeLeft > 0 || g.koWasDown || isPendingPaidKoProtected();
      if (!activelyWatched || koProtected) {
        app.currentSpeedPx = koProtected ? app.currentSpeedPx : 0;
        app.gooseProximity = 0;
        app.handIsStill = !koProtected;
        app.alertness = Math.max(0, app.alertness - 2.6 * dt);
        updateMeterUI();
        syncOverlayAndHud();
      } else {
        // If pointer hasn't moved recently, drop speed smoothly toward 0
        const idleMs = nowMs - app.lastSampleMs;
        if (idleMs > 110) {
          app.currentSpeedPx = Math.max(0, app.currentSpeedPx - 520 * dt);
        }

        // Goose proximity & reward-scaled escape sensitivity:
        // After grabbing the egg, give a brief reaction beat before the goose notices,
        // then smoothly ramp in tier alertness & sensitivity so slight pickup/reversal motion feels fair!
        const { inDelay: inPickupDelay, rampT: pickupRampT } = getPickupReactionState(nowMs);
        if (app.phase === 'carrying' && !app.pickupPending && !inPickupDelay && !app.pickupReacted) {
          app.pickupReacted = true;
          if (g.koLeft <= 0) {
            const nestSide = g.x >= NEST_X ? 1 : -1;
            g.nestCheckX = Math.abs(g.x - NEST_X) <= 84
              ? Math.max(88, Math.min(LOGICAL_W - 88, g.x))
              : Math.max(88, Math.min(LOGICAL_W - 88, NEST_X + nestSide * 78));
            g.nestCheckY = NEST_Y + 52;
            g.nestCheckLeft = 4.2;
            g.nestCheckLookLeft = 0;
            g.investigateLeft = 0;
            g.investigateLookLeft = 0;
            g.shooIdx = -1;
            g.shooLeft = 0;
            g.shooChaseLeft = 0;
            g.pauseLeft = 0;
            g.idleHonkLeft = 0;
          }
        }
        const rawTierMult = app.phase === 'carrying' ? (app.heldEscapeMult || 1.0) : 1.0;
        const tierMult = app.phase === 'carrying'
          ? (inPickupDelay ? 1.0 : 1 + (rawTierMult - 1) * pickupRampT)
          : 1.0;
        const alertFloor = app.phase === 'carrying'
          ? (inPickupDelay ? 0 : (EGG_ALERT_FLOOR[app.heldEggType] || 0) * pickupRampT)
          : 0;
        const tierProxRadius = SENS.proximityRadiusPx * (1 + (tierMult - 1) * 0.32);

        const gooseDist = Math.hypot(app.hand.x - g.x, app.hand.y - (g.y - 52)) / LOGICAL_SCALE;
        const prox = Math.max(0, Math.min(1, 1 - (gooseDist - 75) / Math.max(40, tierProxRadius - 75)));
        const handStill = app.currentSpeedPx < 18 || idleMs > 135;
        app.gooseProximity = prox;
        app.handIsStill = handStill;

        // Shimmering sparkles trailing off carried metallic eggs (Bronze / Silver / Golden)!
        const sparkleInterval = app.heldEggType === 'golden' ? 135 : app.heldEggType === 'silver' ? 175 : app.heldEggType === 'bronze' ? 215 : 0;
        if (app.phase === 'carrying' && sparkleInterval > 0 && nowMs - app.lastSparkleMs > sparkleInterval) {
          app.lastSparkleMs = nowMs;
          const spCol = app.heldEggType === 'golden'
            ? (Math.random() < 0.6 ? COL.yolk : COL.white)
            : app.heldEggType === 'silver'
              ? (Math.random() < 0.55 ? '#D6E0EB' : COL.white)
              : (Math.random() < 0.55 ? '#D0864E' : '#FBE7D0');
          app.particles.push({
            kind: 'diamond',
            x: app.hand.x + (Math.random() - 0.5) * 32,
            y: app.hand.y - 16 + (Math.random() - 0.5) * 24,
            vx: (Math.random() - 0.5) * 35,
            vy: -35 - Math.random() * 30,
            rot: Math.random() * Math.PI,
            vrot: (Math.random() - 0.5) * 5,
            size: 3.6 + Math.random() * 3.2,
            color: spCol,
            life: 0.85,
            decay: 1.5,
          });
        }

        if (inPickupDelay && app.currentSpeedPx <= SENS.safeSpeedPx) {
          // Brief settling grace right at the nest so natural hand reversal doesn't spike alert;
          // bolting away from the egg (> safeSpeedPx or outside the nest halo) wakes the goose immediately.
          app.alertness = Math.max(0, app.alertness - 0.35 * dt);
        } else {
          if (app.phase === 'carrying' && pickupRampT < 1 && g.koLeft <= 0) {
            const targetBump = (EGG_PICKUP_BUMP[app.heldEggType] || 0.16) * pickupRampT;
            if (targetBump > app.alertness) {
              app.alertness = targetBump;
            }
          }
          if (handStill) {
            // Holding still while the goose walks by is SAFE — alert calms back down to the egg's baseline floor!
            app.alertness -= 0.72 * dt;
          } else {
            // Moving while the goose is close OR carrying a rarer egg tightens safe speed & amplifies alert rise.
            // When the goose briefly chases a scientist ~25% up-and-away from your hand, give a modest opening (still Golden speed!)
            // Gate relief strictly on increasing 2D separation using the same (g.x, g.y - 52) reference as proximity.
            const moveX = g.shooAwayX - g.x;
            const moveY = g.shooAwayY - g.y;
            const sepX = g.x - app.hand.x;
            const sepY = (g.y - 52) - app.hand.y;
            const chasingAway = g.shooChaseLeft > 0 && (moveX * sepX + moveY * sepY) > 0;
            const effProx = chasingAway ? prox * 0.60 : prox;
            // Night cover reduces goose noticing & alert buildup by 5%!
            const nightStealth = app.night.active ? 0.95 : 1.0;
            const tierSpeedDiv = Math.pow(tierMult, 0.85);
            const baseSafe = (SENS.safeSpeedPx / tierSpeedDiv) / nightStealth;
            const baseDanger = (SENS.dangerSpeedPx / tierSpeedDiv) / nightStealth;
            const effSafe = baseSafe * (1 - 0.66 * effProx);
            const effDanger = baseDanger * (1 - 0.54 * effProx);
            const alertBoost = app.phase !== 'carrying'
              ? 1.02
              : app.heldEggType === 'white'
                ? 1.08
                : app.heldEggType === 'brown'
                  ? 1.06
                  : !METALLIC_EGGS.has(app.heldEggType)
                    ? 1.04
                    : 1.02;
            const proxMult = (1 + (SENS.proximityBoost - 1) * effProx) * Math.sqrt(tierMult) * nightStealth * alertBoost;

            if (app.currentSpeedPx > effDanger) {
              const span = Math.max(10, ((SENS.biteSpeedPx / Math.sqrt(tierMult)) / nightStealth) - effDanger);
              const excess = Math.min(1.5, (app.currentSpeedPx - effDanger) / span);
              app.alertness += (0.70 + excess * 1.15) * proxMult * dt;
            } else if (app.currentSpeedPx > effSafe) {
              const span = Math.max(10, effDanger - effSafe);
              const ratio = (app.currentSpeedPx - effSafe) / span;
              app.alertness += (0.16 + ratio * 0.44) * proxMult * dt;
            } else if (effProx > 0.44 && app.currentSpeedPx > 34) {
              // Very close & still creeping noticeably: gentle alert nudge so player knows to pause!
              app.alertness += 0.16 * effProx * Math.sqrt(tierMult) * nightStealth * alertBoost * dt;
            } else {
              // Slow glide at safe distance calms the goose down smoothly
              app.alertness -= (0.29 * (1 - 0.45 * effProx)) * dt;
            }
          }
        }
        app.alertness = Math.max(alertFloor, Math.min(1, app.alertness));

        if (app.alertness >= 1) {
          triggerBiteVisuals(app.hand.x, app.hand.y, true);
        }
        updateMeterUI();
        syncOverlayAndHud();
      }
    } else if (app.phase === 'ready' || app.phase === 'locked') {
      app.gooseProximity = 0;
      app.handIsStill = true;
      app.alertness = Math.max(0, app.alertness - 0.9 * dt);
      updateMeterUI();
    }

    let targetDir = g.dir;
    let targetRun = 0;

    const angryAfterWin = app.angryUntilMs > nowMs;
    const proudAfterBite = app.proudUntilMs > nowMs;
    const emptyNestSad = isNestVisuallyEmpty() && app.phase !== 'bitten' && app.phase !== 'grabbed' && !app.eggBroken.active;
    const ANGRY_LINES = ['HEY! MY EGG!', 'HONK!!', 'GIVE IT BACK!', 'MY EGG!!'];
    const PROUD_LINES = ['GOTCHA!', 'HEH! TOO SLOW!', 'MY NEST!', 'HONK! NICE TRY!'];
    const SAD_LINES = ['*honk…* (sad)', 'no more eggs…', '*sniff* empty nest', 'feed the goose pls…'];
    const POOF_LINES = ['…just a feather?!', 'nope. all dry…', 'not even a white egg…'];

    // Smoothly animate knocked-out tip-over pose when hit by a falling satellite!
    // Hidden 10-second KO timer; when it ends, the goose stands up, shakes it off, and resumes patrolling.
    if (g.koLeft > 0) {
      g.koWasDown = true;
    }
    if (g.postWinNapUntilMs > 0) {
      const napRem = Math.max(0, (g.postWinNapUntilMs - Date.now()) / 1000);
      g.koLeft = napRem;
      if (napRem <= 0) {
        g.postWinNapUntilMs = 0;
      } else {
        g.koAmt += (1 - g.koAmt) * Math.min(1, dt * 11);
      }
    } else if (app.rocketPaid.koActive && app.rocketPaid.koUntilPerfMs > 0 && g.koLeft > 0) {
      const wallRem = Math.max(0, (app.rocketPaid.koUntilPerfMs - performance.now()) / 1000);
      g.koLeft = wallRem;
      if (wallRem <= 0) {
        const prevGrantEnd = Math.max(app.rocketPaid.koExpiredUntilPerfMs || 0, app.rocketPaid.koGrantUpperPerfMs || 0, app.rocketPaid.koGrantUntilPerfMs || 0, app.rocketPaid.koUntilPerfMs || 0);
        app.rocketPaid.koActive = false;
        app.rocketPaid.koExpiredLocal = true;
        app.rocketPaid.koExpiredGrantId = app.rocketPaid.koGrantId || app.rocketPaid.koExpiredGrantId || '';
        app.rocketPaid.koExpiredUntilPerfMs = prevGrantEnd;
        app.rocketPaid.koGrantId = '';
        app.rocketPaid.koUntilMs = 0;
        app.rocketPaid.koUntilPerfMs = 0;
        app.rocketPaid.koGrantUntilPerfMs = 0;
        app.rocketPaid.koGrantUpperPerfMs = 0;
        app.rocketPaid.koRemainingSecs = 0;
        updateRocketUi();
      } else {
        g.koAmt += (1 - g.koAmt) * Math.min(1, dt * 11);
      }
    } else if (g.koLeft > 0) {
      g.koLeft = Math.max(0, g.koLeft - dt);
      g.koAmt += (1 - g.koAmt) * Math.min(1, dt * 11);
      if (g.koLeft === 0 && app.rocketPaid.koActive) {
        const prevGrantEnd = Math.max(app.rocketPaid.koExpiredUntilPerfMs || 0, app.rocketPaid.koGrantUpperPerfMs || 0, app.rocketPaid.koGrantUntilPerfMs || 0, app.rocketPaid.koUntilPerfMs || 0);
        app.rocketPaid.koActive = false;
        app.rocketPaid.koExpiredLocal = true;
        app.rocketPaid.koExpiredGrantId = app.rocketPaid.koGrantId || app.rocketPaid.koExpiredGrantId || '';
        app.rocketPaid.koExpiredUntilPerfMs = prevGrantEnd;
        app.rocketPaid.koGrantId = '';
        app.rocketPaid.koUntilMs = 0;
        app.rocketPaid.koUntilPerfMs = 0;
        app.rocketPaid.koGrantUntilPerfMs = 0;
        app.rocketPaid.koGrantUpperPerfMs = 0;
        app.rocketPaid.koRemainingSecs = 0;
        updateRocketUi();
      }
    } else if (g.koWasDown && app.phase !== 'bitten') {
      g.koWasDown = false;
      g.koWakeLeft = 0.95;
      g.koWakeRuffled = false;
      updateRocketUi();
      updateMeterUI();
      syncOverlayAndHud();
    } else if (g.koWakeLeft > 0 && app.phase !== 'bitten') {
      g.koAmt = Math.max(0, g.koAmt - dt * 5.2);
      g.koWakeLeft = Math.max(0, g.koWakeLeft - dt);
      if (!g.koWakeRuffled && g.koAmt < 0.25) {
        g.koWakeRuffled = true;
        for (let i = 0; i < 6; i++) {
          const ang = (Math.PI * 2 * i) / 6 + (Math.random() - 0.5) * 0.5;
          app.particles.push({
            kind: 'feather',
            x: g.x + (Math.random() - 0.5) * 24,
            y: g.y - 54 + (Math.random() - 0.5) * 14,
            vx: Math.cos(ang) * (55 + Math.random() * 55),
            vy: Math.sin(ang) * 35 - 45,
            rot: Math.random() * Math.PI * 2,
            vrot: (Math.random() - 0.5) * 9,
            size: 5 + Math.random() * 3,
            life: 0,
            maxLife: 0.7 + Math.random() * 0.35,
            color: i % 2 === 0 ? COL.white : COL.paper,
          });
        }
      }
      if (g.koWakeLeft <= 0) {
        g.koAmt = 0;
        g.koSource = null;
        g.koOwnerGen = 0;
        g.speech = '';
        g.pauseLeft = 0;
        g.investigateLeft = 0;
        g.investigateLookLeft = 0;
        g.nestCheckLeft = 0;
        g.nestCheckLookLeft = 0;
        app.alertness = 0;
        app.currentSpeedPx = 0;
        app.watchEnterMs = nowMs;
        app.lastSampleMs = nowMs;
        if (app.phase === 'sneaking' || app.phase === 'carrying') {
          app.speedWindow = [{ x: app.hand.x, y: app.hand.y, t: nowMs }];
          app.trail = [{ x: app.hand.x, y: app.hand.y, t: nowMs }];
          if (app.phase === 'carrying') {
            if (!app.pickupPending) app.pickupReacted = true;
            app.wakeGraceAtMs = nowMs;
          }
        }
        pickNextPatrolSpot(false);
        updateMeterUI();
        syncOverlayAndHud();
      }
    } else if (g.koAmt > 0.001) {
      g.koAmt = Math.max(0, g.koAmt - dt * 4.5);
    }

    let targetSad = 0;

    // Goose movement & playful animated patrol (stays completely still while knocked out, then stands up and shakes it off!)
    if ((g.koLeft > 0 || g.koWakeLeft > 0 || g.koAmt > 0.15) && app.phase !== 'bitten') {
      // Knocked out cold on the meadow grass or standing up to shake off the bonk before resuming patrol
      g.bite = null;
      g.squatLeft = 0;
      g.shooIdx = -1;
      g.shooLeft = 0;
      g.shooChaseLeft = 0;
      targetRun = 0;
      g.rear += (0 - g.rear) * Math.min(1, dt * 10);
      g.honk += (0 - g.honk) * Math.min(1, dt * 10);
      g.open += (0.12 - g.open) * Math.min(1, dt * 10);
      if (g.koLeft > 0) {
        const inBonkFlash = g.koBonkUntilMs ? (nowMs < g.koBonkUntilMs) : (g.koLeft > 8.6);
        g.speech = inBonkFlash ? '*BONK!!*' : 'Zzz…';
      } else if (g.koWakeLeft > 0) {
        g.speech = g.koAmt > 0.25 ? '' : '*shake*';
      } else {
        g.speech = '';
      }
    } else if (app.phase === 'bitten') {
      const elapsed = (nowMs - app.biteAnimStartMs) / 1000;
      const bc = app.biteCharge;
      const chargeDur = bc.dur || 0;
      g.squatLeft = 0;

      if (elapsed < chargeDur) {
        // Sprint angrily toward the hand before lunging!
        const p = elapsed / chargeDur;
        const eased = 1 - Math.pow(1 - p, 2);
        g.x = bc.startX + (bc.endX - bc.startX) * eased;
        g.y = bc.startY + (bc.endY - bc.startY) * eased;
        targetDir = app.biteTarget.x >= g.x ? 1 : -1;
        targetRun = 1;
        g.stride -= 26 * dt;
        g.rear = 0.42;
        g.open = 0.82;
        g.honk = 0.55;
        const preK = p > 0.62 ? ((p - 0.62) / 0.38) * 0.45 : 0;
        g.bite = preK > 0 ? { x: app.biteTarget.x, y: app.biteTarget.y, k: preK } : null;
      } else {
        const biteT = elapsed - chargeDur;
        // Keep bandaged hand pinned where the goose chomped it throughout the full showcase
        app.hand.x = app.biteTarget.x;
        app.hand.y = app.biteTarget.y;
        app.hand.visible = true;

        let k = 0;
        if (biteT < 0.065) k = 0.45 + (biteT / 0.065) * 0.55;
        else if (biteT < 0.40) k = 1;
        else if (biteT < 0.82) k = Math.max(0, 1 - (biteT - 0.40) / 0.42);
        g.bite = k > 0 ? { x: app.biteTarget.x, y: app.biteTarget.y, k } : null;

        if (!bc.impacted && biteT >= 0.05) {
          bc.impacted = true;
          // If the tab was backgrounded through the entire showcase, skip stale impact burst & vibration
          if (biteT < BITE_SHOWCASE_SECS) {
            app.hand.bandaged = true;
            app.biteImpactMs = nowMs;
            app.campusJigMs = nowMs;
            app.shakeAmt = 15;
            spawnFeatherBurst(app.biteTarget.x, app.biteTarget.y);
            startleCampusScientists();
          }
        }

        if (biteT < 0.92) {
          g.x = bc.endX;
          g.y = bc.endY;
          targetDir = app.biteTarget.x >= g.x ? 1 : -1;
          targetRun = 0;
          g.open = biteT < 0.14 ? 0.95 : biteT < 0.34 ? 0.25 : biteT < 0.54 ? 0.75 : Math.max(0, 0.75 - (biteT - 0.54) * 3);
          g.honk = biteT < 0.62 ? 0.85 : 0;
          g.rear = biteT > 0.52 ? 0.38 : 0;
        } else {
          // Step slightly back/aside and puff up proudly beside the bandaged hand so the user clearly sees the bite before the overlay pops up!
          const awaySign = bc.endX >= app.biteTarget.x ? 1 : -1;
          const strutX = Math.max(92, Math.min(LOGICAL_W - 92, bc.endX + awaySign * 56));
          const strutY = Math.max(210, Math.min(PAD.y - 16, bc.endY - 12));
          const sdx = strutX - g.x;
          const sdy = strutY - g.y;
          const sdist = Math.hypot(sdx, sdy);
          if (sdist > 8) {
            const step = Math.min(sdist, 92 * dt);
            g.x += (sdx / sdist) * step;
            g.y += (sdy / sdist) * step;
            targetDir = sdx >= 0 ? 1 : -1;
            targetRun = 0.68;
            g.stride -= 10.5 * dt;
          } else {
            targetRun = 0;
            targetDir = app.biteTarget.x >= g.x ? 1 : -1;
          }
          const tSec = nowMs / 1000;
          const swagger = 0.5 + 0.5 * Math.sin(tSec * 6.5);
          const honkPulse = ((biteT - 0.92) % 1.35) < 0.35 ? Math.sin((((biteT - 0.92) % 1.35) / 0.35) * Math.PI) : 0;
          g.rear += (0.56 + swagger * 0.14 - g.rear) * Math.min(1, dt * 10);
          g.honk += (honkPulse * 0.45 - g.honk) * Math.min(1, dt * 10);
          g.open += (honkPulse * 0.52 - g.open) * Math.min(1, dt * 12);
          g.speech = biteT < 1.85 ? 'GOTCHA!' : 'HEH! TOO SLOW!';

          if (nowMs - app.lastSparkleMs > 380) {
            app.lastSparkleMs = nowMs;
            app.particles.push({
              kind: 'diamond',
              x: g.x + (Math.random() - 0.5) * 40,
              y: g.y - 78 + (Math.random() - 0.5) * 28,
              vx: (Math.random() - 0.5) * 24,
              vy: -30 - Math.random() * 20,
              rot: Math.random() * Math.PI,
              vrot: (Math.random() - 0.5) * 4,
              size: 4 + Math.random() * 2.4,
              color: Math.random() < 0.65 ? COL.yolk : COL.white,
              life: 0.85,
              decay: 1.25,
            });
          }
        }

        if (biteT >= BITE_SHOWCASE_SECS) {
          clearTransientGameplayVisuals(false);
          app.proudUntilMs = nowMs + 8000;
          const lockedNow = app.bitePending || cooldownRemainingSecs() > 0 || app.pendingVerification || app.dailyPool.isEmpty || !app.addressReady;
          app.phase = lockedNow ? 'locked' : 'ready';
          if (lockedNow || !app.pointerInside) {
            app.hand.visible = false;
          }
          g.pauseLeft = 0;
          pickNextPatrolSpot();
          syncOverlayAndHud();
        }
      }
    } else if (app.eggBroken.active) {
      // Satellite smashed the egg! Goose trots right up to the nest, squats, and lays a brand-new egg!
      g.bite = null;
      g.shooIdx = -1;
      g.shooLeft = 0;
      g.shooChaseLeft = 0;
      g.investigateLeft = 0;
      g.nestCheckLeft = 0;
      const laySpotX = NEST_X;
      const laySpotY = NEST_Y + 32;
      if (app.eggBroken.stage === 'walk') {
        const dx = laySpotX - g.x;
        const dy = laySpotY - g.y;
        const dist = Math.hypot(dx, dy);
        if (dist > 12) {
          const step = Math.min(dist, 165 * dt);
          g.x += (dx / dist) * step;
          g.y += (dy / dist) * step;
          if (Math.abs(dx) > 4) targetDir = dx >= 0 ? 1 : -1;
          targetRun = 0.92;
          g.stride -= 16.5 * dt;
          g.rear += (0.28 - g.rear) * Math.min(1, dt * 10);
          g.honk += (0.22 - g.honk) * Math.min(1, dt * 10);
          g.open += (0.42 - g.open) * Math.min(1, dt * 10);
          g.speech = 'MY EGG?!';
        } else {
          app.eggBroken.stage = 'laying';
          app.eggBroken.layLeft = 1.05;
          app.eggBroken.laid = false;
          g.squatLeft = 0.56;
          g.pauseLeft = 0;
          targetRun = 0;
        }
      } else {
        app.eggBroken.layLeft = Math.max(0, app.eggBroken.layLeft - dt);
        // Count squatLeft smoothly down 0.56 -> 0 so mascot squatT visibly squashes right as *PLOP!* happens!
        g.squatLeft = Math.min(0.56, app.eggBroken.layLeft * 0.54);
        targetRun = 0;
        g.rear += (0.14 - g.rear) * Math.min(1, dt * 10);
        g.honk += (0.34 - g.honk) * Math.min(1, dt * 10);
        g.open += (0.52 - g.open) * Math.min(1, dt * 10);
        g.speech = app.eggBroken.laid ? '*PLOP!*' : 'HMPH!';
        if (!app.eggBroken.laid && app.eggBroken.layLeft <= 0.44) {
          app.eggBroken.laid = true;
          app.eggPopAnimMs = performance.now();
          spawnEggCelebration(EGG_X, EGG_Y, false);
        }
        if (app.eggBroken.layLeft <= 0) {
          app.eggBroken = { active: false, stage: 'idle', layLeft: 0, laid: false, splatAtMs: 0 };
          g.squatLeft = 0;
          g.speech = 'honk!';
          g.idleHonkLeft = 0.45;
          pickNextPatrolSpot();
          toast('Fresh egg ready!', 'The goose laid a new egg — sneak back in whenever you’re ready!');
        }
      }
    } else if (proudAfterBite) {
      // Smug victory strut for 10 seconds after biting the user's hand!
      g.bite = null;
      const tSec = nowMs / 1000;
      if (g.pauseLeft > 0) {
        g.pauseLeft -= dt;
        targetRun = 0.2;
        g.stride -= 6 * dt;
        if (g.pauseLeft <= 0) {
          pickNextPatrolSpot();
          g.squatLeft = 0.34;
        }
      } else {
        const dx = g.targetX - g.x;
        const dy = g.targetY - g.y;
        const dist = Math.hypot(dx, dy);
        if (dist < 14) {
          g.pauseLeft = 0.45 + Math.random() * 0.45;
        } else {
          const pace = 128;
          const step = Math.min(dist, pace * dt);
          g.x += (dx / dist) * step;
          g.y += (dy / dist) * step;
          if (Math.abs(dx) > 4) targetDir = dx > 0 ? 1 : -1;
          targetRun = 0.88;
          g.stride -= 11.8 * dt;
        }
      }
      if (g.squatLeft > 0) g.squatLeft = Math.max(0, g.squatLeft - dt);

      // Chest puffed up high, swaggering wing lift, periodic smug honks & little gold sparkles
      const swagger = 0.5 + 0.5 * Math.sin(tSec * 6.5);
      const honkPulse = (tSec % 2.4) < 0.45 ? Math.sin(((tSec % 2.4) / 0.45) * Math.PI) : 0;
      g.rear += (0.56 + swagger * 0.16 - g.rear) * Math.min(1, dt * 9);
      g.honk += (honkPulse * 0.48 - g.honk) * Math.min(1, dt * 10);
      g.open += (honkPulse * 0.56 - g.open) * Math.min(1, dt * 12);
      g.speech = PROUD_LINES[Math.floor(tSec / 2.4) % PROUD_LINES.length];

      if (nowMs - app.lastSparkleMs > 360) {
        app.lastSparkleMs = nowMs;
        app.particles.push({
          kind: 'diamond',
          x: g.x + (Math.random() - 0.5) * 44,
          y: g.y - 78 + (Math.random() - 0.5) * 32,
          vx: (Math.random() - 0.5) * 28,
          vy: -32 - Math.random() * 24,
          rot: Math.random() * Math.PI,
          vrot: (Math.random() - 0.5) * 4,
          size: 4 + Math.random() * 2.5,
          color: Math.random() < 0.65 ? COL.yolk : COL.white,
          life: 0.85,
          decay: 1.25,
        });
      }
    } else if (angryAfterWin) {
      // Furious goose stomping around the empty nest after you stole the egg!
      g.bite = null;
      g.squatLeft = 0;
      const tSec = nowMs / 1000;
      if (g.pauseLeft > 0) {
        g.pauseLeft -= dt;
        targetRun = 0.35;
        g.stride -= 12 * dt;
        targetDir = Math.sin(tSec * 5) >= 0 ? 1 : -1;
        if (g.pauseLeft <= 0) {
          pickNextPatrolSpot();
        }
      } else {
        const dx = g.targetX - g.x;
        const dy = g.targetY - g.y;
        const dist = Math.hypot(dx, dy);
        if (dist < 14) {
          g.pauseLeft = 0.22 + Math.random() * 0.28;
          // Pop a couple annoyed feathers when stomping to a turn
          if (Math.random() < 0.6) {
            app.particles.push({
              kind: 'feather',
              x: g.x + (Math.random() - 0.5) * 26,
              y: g.y - 46 + (Math.random() - 0.5) * 18,
              vx: (Math.random() - 0.5) * 90,
              vy: -55 - Math.random() * 55,
              rot: Math.random() * Math.PI * 2,
              vrot: (Math.random() - 0.5) * 8,
              size: 5 + Math.random() * 4,
              color: COL.white,
              life: 0.9,
              decay: 1.1,
            });
          }
        } else {
          const pace = 192;
          const step = Math.min(dist, pace * dt);
          g.x += (dx / dist) * step;
          g.y += (dy / dist) * step;
          if (Math.abs(dx) > 4) targetDir = dx > 0 ? 1 : -1;
          targetRun = 1;
          g.stride -= 18.5 * dt;
        }
      }
      // Flapping wings, snapping toothed beak, angry honking!
      const flap = 0.5 + 0.5 * Math.sin(tSec * 14);
      const chatter = 0.5 + 0.5 * Math.sin(tSec * 18);
      g.rear += (0.55 + flap * 0.35 - g.rear) * Math.min(1, dt * 12);
      g.honk += (0.52 + flap * 0.36 - g.honk) * Math.min(1, dt * 12);
      g.open += (0.48 + chatter * 0.48 - g.open) * Math.min(1, dt * 14);
      g.speech = ANGRY_LINES[Math.floor(tSec / 2.2) % ANGRY_LINES.length];
    } else if (emptyNestSad) {
      // Hilarious sad empty-nest routine: trudges beside the empty nest, sheds cut-paper teardrops,
      // tries desperately to squeeze out an egg ("HNNNNGH!!"), only pops out 2 pathetic feathers ("…just a feather?!"),
      // and shuffles off with a heavy sigh!
      const en = app.emptyNest;
      g.bite = null;
      g.shooIdx = -1;
      g.shooLeft = 0;
      g.shooChaseLeft = 0;
      g.investigateLeft = 0;
      g.nestCheckLeft = 0;
      targetSad = 1;

      const spawnTear = () => {
        const eyeX = g.x + (g.face >= 0 ? 54 : -54);
        const eyeY = g.y - 68;
        app.particles.push({
          kind: 'tear',
          x: eyeX + (Math.random() - 0.5) * 4,
          y: eyeY,
          vx: (g.face >= 0 ? 12 : -12) + (Math.random() - 0.5) * 8,
          vy: -12,
          rot: 0,
          vrot: 0,
          size: 4.2 + Math.random() * 1.4,
          color: '#74C7E5',
          life: 1.0,
          decay: 1.15,
        });
      };

      if (en.stage === 'walk_nest') {
        const tx = NEST_X + 82;
        const ty = NEST_Y + 52;
        const dx = tx - g.x;
        const dy = ty - g.y;
        const dist = Math.hypot(dx, dy);
        g.squatLeft = 0;
        if (dist > 10) {
          const step = Math.min(dist, 56 * dt);
          g.x += (dx / dist) * step;
          g.y += (dy / dist) * step;
          if (Math.abs(dx) > 4) targetDir = dx >= 0 ? 1 : -1;
          targetRun = 0.36;
          g.stride -= 5.4 * dt;
          g.speech = '*trudge…*';
        } else {
          en.stage = 'mope';
          en.timer = 3.6;
          en.tearAcc = 0.25;
          targetDir = -1;
          targetRun = 0;
        }
      } else if (en.stage === 'mope') {
        targetDir = -1;
        targetRun = 0;
        g.squatLeft = 0;
        en.timer -= dt;
        en.tearAcc -= dt;
        if (en.tearAcc <= 0) {
          en.tearAcc = 0.78 + Math.random() * 0.4;
          spawnTear();
        }
        g.speech = SAD_LINES[en.sighIdx % SAD_LINES.length];
        if (en.timer <= 0) {
          en.stage = 'walk_lay';
          en.featherPopped = false;
        }
      } else if (en.stage === 'walk_lay') {
        const tx = NEST_X + 6;
        const ty = NEST_Y + 34;
        const dx = tx - g.x;
        const dy = ty - g.y;
        const dist = Math.hypot(dx, dy);
        if (dist > 10) {
          const step = Math.min(dist, 68 * dt);
          g.x += (dx / dist) * step;
          g.y += (dy / dist) * step;
          if (Math.abs(dx) > 4) targetDir = dx >= 0 ? 1 : -1;
          targetRun = 0.45;
          g.stride -= 6.8 * dt;
          g.speech = 'wait… maybe one left?';
        } else {
          en.stage = 'try_lay';
          en.timer = 2.4;
          en.featherPopped = false;
          g.squatLeft = 0.56;
          targetDir = 1;
          targetRun = 0;
        }
      } else if (en.stage === 'try_lay') {
        targetDir = 1;
        targetRun = 0;
        en.timer -= dt;
        if (en.timer > 1.35) {
          // Straining hard to squeeze out an egg!
          targetSad = 0.15;
          g.squatLeft = 0.42;
          g.rear += (0.22 - g.rear) * Math.min(1, dt * 10);
          g.open += (0.62 - g.open) * Math.min(1, dt * 12);
          g.speech = 'HNNNNGH!!';
        } else {
          if (!en.featherPopped) {
            en.featherPopped = true;
            g.squatLeft = 0;
            // Anticlimactic poof: 2 pathetic little feathers + tiny smoke puff instead of an egg!
            for (let k = 0; k < 2; k++) {
              app.particles.push({
                kind: 'feather',
                x: NEST_X - 10 + (Math.random() - 0.5) * 14,
                y: EGG_Y + 2,
                vx: -48 - Math.random() * 45,
                vy: -80 - Math.random() * 40,
                rot: Math.random() * Math.PI * 2,
                vrot: (Math.random() - 0.5) * 8,
                size: 6 + Math.random() * 3,
                color: COL.white,
                life: 1.0,
                decay: 0.72,
              });
            }
            spawnRocketSmoke(NEST_X - 8, EGG_Y + 4, -22, -26, 4.5);
          }
          targetSad = 1;
          g.squatLeft = 0;
          en.tearAcc -= dt;
          if (en.tearAcc <= 0) {
            en.tearAcc = 0.65;
            spawnTear();
          }
          g.speech = POOF_LINES[en.sighIdx % POOF_LINES.length];
        }
        if (en.timer <= 0) {
          en.stage = 'pace';
          en.timer = 3.2;
          en.sighIdx = (en.sighIdx + 1) % 12;
          en.paceTargetX = NEST_X + (en.sighIdx % 2 === 0 ? -96 : 96);
          en.paceTargetY = NEST_Y + 56 + (en.sighIdx % 3) * 18;
        }
      } else {
        // Slow sad shuffle away, pausing with a sigh before trudging back to check the empty nest again
        const dx = en.paceTargetX - g.x;
        const dy = en.paceTargetY - g.y;
        const dist = Math.hypot(dx, dy);
        g.squatLeft = 0;
        if (dist > 10) {
          const step = Math.min(dist, 48 * dt);
          g.x += (dx / dist) * step;
          g.y += (dy / dist) * step;
          if (Math.abs(dx) > 4) targetDir = dx >= 0 ? 1 : -1;
          targetRun = 0.30;
          g.stride -= 4.6 * dt;
          g.speech = '*sigh* so empty…';
        } else {
          targetRun = 0;
          targetDir = NEST_X >= g.x ? 1 : -1;
          en.timer -= dt;
          en.tearAcc -= dt;
          if (en.tearAcc <= 0) {
            en.tearAcc = 0.95;
            spawnTear();
          }
          g.speech = en.timer > 1.5 ? 'feed the goose pls…' : '*sniff*';
          if (en.timer <= 0) {
            en.stage = 'walk_nest';
          }
        }
      }

      if (en.stage !== 'try_lay' || en.timer <= 1.35) {
        g.rear += (0 - g.rear) * Math.min(1, dt * 8);
        g.honk += (0 - g.honk) * Math.min(1, dt * 8);
        g.open += (0.06 - g.open) * Math.min(1, dt * 8);
      }
    } else {
      g.bite = null;
      // Smooth stealth-linked movement: 1.0 = carefree energetic waddle, slowing as he starts noticing you
      const stealth = activelyWatched ? Math.max(0, 1 - app.alertness) : 1;
      const moveFactor = Math.max(0, Math.min(1, (stealth - 0.35) / 0.65));

      // If the goose notices movement (alert >= 30%, not a bite yet), lock onto that spot and walk over to investigate!
      // While slowly walking back to check the nest right after egg pickup, let that play out unless the player moves recklessly (>= 50% alert).
      if (!activelyWatched) {
        g.investigateLeft = 0;
        g.investigateLookLeft = 0;
        g.nestCheckLeft = 0;
        g.nestCheckLookLeft = 0;
      } else {
        if (app.phase !== 'carrying') {
          g.nestCheckLeft = 0;
          g.nestCheckLookLeft = 0;
        }
        const invThreshold = g.shooChaseLeft > 0 ? 0.55 : (g.nestCheckLeft > 0 ? 0.50 : 0.30);
        if (app.alertness >= invThreshold && !app.handIsStill) {
          const side = g.x >= app.hand.x ? 1 : -1;
          g.investigateX = Math.max(82, Math.min(LOGICAL_W - 82, app.hand.x + side * 62));
          g.investigateY = Math.max(208, Math.min(PAD.y - 8, app.hand.y + 42));
          g.investigateLeft = 3.6;
          g.investigateLookLeft = 0;
          g.nestCheckLeft = 0;
          g.nestCheckLookLeft = 0;
          g.pauseLeft = 0;
        }
      }

      if (g.shooCooldown > 0) g.shooCooldown = Math.max(0, g.shooCooldown - dt);
      const userHasEgg = app.phase === 'carrying' || app.phase === 'grabbed';
      const carryingMetallicEgg = app.phase === 'carrying' && METALLIC_EGGS.has(app.heldEggType) && isAboveStartBox();

      // On normal eggs (White/Brown/Speckled), ignore scientists once the egg is picked up.
      // On top metallic eggs (Bronze/Silver/Golden), curious scientists gravitate toward your shiny egg —
      // tempting the goose to run over (freeze!) and shoo them back up toward the road (opening an escape lane!).
      const cancelShoo = (
        (!carryingMetallicEgg && userHasEgg) ||
        (activelyWatched && (
          app.alertness >= (carryingMetallicEgg ? 0.72 : 0.36) ||
          g.investigateLeft > 0 ||
          g.nestCheckLeft > 0
        ))
      );
      if (cancelShoo) {
        g.shooIdx = -1;
        g.shooLeft = 0;
        g.shooChaseLeft = 0;
      } else if (carryingMetallicEgg && g.shooLeft <= 0 && g.shooChaseLeft <= 0 && g.shooCooldown <= 0 && app.alertness < 0.66) {
        // Stay focused on the metallic/golden egg while scientists are up above the nest;
        // only charge over to shoo a scientist once they actually creep down around the egg/hand!
        let luredIdx = -1;
        let bestDist = 155;
        for (let i = 0; i < app.scientists.length; i++) {
          const s = app.scientists[i];
          if (s.mode !== 'lure' || s.koLeft > 0) continue;
          const dHand = Math.hypot(s.x - app.hand.x, s.y - app.hand.y);
          if (dHand < bestDist && s.y >= NEST_Y + 4) {
            bestDist = dHand;
            luredIdx = i;
          }
        }
        if (luredIdx >= 0) {
          g.shooIdx = luredIdx;
          g.shooLeft = 2.6;
          g.shooChaseLeft = 0;
          g.shooCooldown = 5.4 + Math.random() * 1.6;
          g.pauseLeft = 0;
          g.idleHonkLeft = 0;
        }
      } else if (!userHasEgg && g.shooLeft <= 0 && g.shooChaseLeft <= 0 && g.shooCooldown <= 0 && (!activelyWatched || app.alertness < 0.30)) {
        // Spot any bold scientist creeping right next to the nest and chase them back up to the road!
        let boldIdx = -1;
        let bestDist = 148;
        for (let i = 0; i < app.scientists.length; i++) {
          const s = app.scientists[i];
          if (s.mode === 'flee' || s.koLeft > 0) continue;
          const dNest = Math.hypot(s.x - NEST_X, s.y - NEST_Y);
          if (dNest < bestDist && s.y > campusRoadY(s.x) + 4) {
            bestDist = dNest;
            boldIdx = i;
          }
        }
        if (boldIdx >= 0) {
          g.shooIdx = boldIdx;
          g.shooLeft = 1.85;
          g.shooChaseLeft = 0;
          g.shooCooldown = 8.5 + Math.random() * 5.0;
          g.pauseLeft = 0;
          g.idleHonkLeft = 0;
        }
      }

      if (activelyWatched && app.alertness >= 0.74) {
        // Red alert! Freezes in place, rears back, and glares straight at your hand
        targetDir = app.hand.x >= g.x ? 1 : -1;
        targetRun = 0;
        g.idleHonkLeft = 0;
      } else if (activelyWatched && g.investigateLeft > 0) {
        // Suspicious investigation: cautiously walks right toward the spot where he noticed movement!
        g.idleHonkLeft = 0;
        g.investigateLeft = Math.max(0, g.investigateLeft - dt);
        const dx = g.investigateX - g.x;
        const dy = g.investigateY - g.y;
        const dist = Math.hypot(dx, dy);

        if (dist > 16 && g.investigateLookLeft <= 0) {
          const stalkPace = 84;
          const step = Math.min(dist, stalkPace * dt);
          g.x += (dx / dist) * step;
          g.y += (dy / dist) * step;
          targetDir = (Math.abs(app.hand.x - g.x) > 8 ? (app.hand.x >= g.x ? 1 : -1) : (dx >= 0 ? 1 : -1));
          targetRun = 0.62;
          g.stride -= 9.2 * dt;
          if (g.investigateLeft <= 0) {
            g.investigateLookLeft = 0;
            pickNextPatrolSpot(true);
          }
        } else {
          // Arrived at the suspicious spot — quick sniff/look around, then wander away if hand stayed still!
          targetRun = 0;
          targetDir = app.hand.x >= g.x ? 1 : -1;
          if (g.investigateLookLeft <= 0) {
            g.investigateLookLeft = 0.72;
          } else {
            g.investigateLookLeft -= dt;
            if (g.investigateLookLeft <= 0 || g.investigateLeft <= 0) {
              g.investigateLeft = 0;
              g.investigateLookLeft = 0;
              g.pauseLeft = 0;
              pickNextPatrolSpot(true);
            }
          }
        }
      } else if (activelyWatched && g.nestCheckLeft > 0) {
        // Right after the player grabs the egg: goose perks up, faces the nest, and walks slowly back to check on it!
        g.idleHonkLeft = 0;
        g.nestCheckLeft = Math.max(0, g.nestCheckLeft - dt);
        const dx = g.nestCheckX - g.x;
        const dy = g.nestCheckY - g.y;
        const dist = Math.hypot(dx, dy);
        targetDir = NEST_X >= g.x ? 1 : -1;

        if (dist > 16 && g.nestCheckLookLeft <= 0) {
          const checkPace = 66;
          const step = Math.min(dist, checkPace * dt);
          g.x += (dx / dist) * step;
          g.y += (dy / dist) * step;
          targetRun = 0.48;
          g.stride -= 7.2 * dt;
          if (g.nestCheckLeft <= 0) {
            g.nestCheckLookLeft = 0;
            pickNextPatrolSpot(false);
          }
        } else {
          // Reached the nest — peers into the empty nest briefly, then starts patrolling/scanning!
          targetRun = 0;
          if (g.nestCheckLookLeft <= 0) {
            g.nestCheckLookLeft = 0.9;
          } else {
            g.nestCheckLookLeft -= dt;
            if (g.nestCheckLookLeft <= 0 || g.nestCheckLeft <= 0) {
              g.nestCheckLeft = 0;
              g.nestCheckLookLeft = 0;
              g.pauseLeft = 0;
              pickNextPatrolSpot(false);
            }
          }
        }
      } else if (g.shooChaseLeft > 0) {
        // After startling a scientist, chase them AWAY from the player's hand toward the upper side — opening a fair escape window!
        g.shooChaseLeft = Math.max(0, g.shooChaseLeft - dt);
        const dx = g.shooAwayX - g.x;
        const dy = g.shooAwayY - g.y;
        const dist = Math.hypot(dx, dy);
        if (dist > 14) {
          const pace = 156;
          const step = Math.min(dist, pace * dt);
          g.x += (dx / dist) * step;
          g.y += (dy / dist) * step;
          if (Math.abs(dx) > 4) targetDir = dx >= 0 ? 1 : -1;
          targetRun = 0.92;
          g.stride -= 15.2 * dt;
        } else {
          targetRun = 0;
        }
        if (g.shooChaseLeft <= 0) {
          g.shooIdx = -1;
          g.shooLeft = 0;
          pickNextPatrolSpot(true);
        }
      } else if (g.shooLeft > 0 && g.shooIdx >= 0 && g.shooIdx < app.scientists.length) {
        // Charge toward a bold/curious scientist to shoo them off!
        g.shooLeft = Math.max(0, g.shooLeft - dt);
        const sci = app.scientists[g.shooIdx];
        const sx = Math.max(88, Math.min(LOGICAL_W - 88, sci.x));
        const sy = Math.max(206, Math.min(PAD.y - 16, sci.y + 34));
        const dx = sx - g.x;
        const dy = sy - g.y;
        const dist = Math.hypot(dx, dy);
        if (Math.abs(sci.x - g.x) > 4) targetDir = sci.x >= g.x ? 1 : -1;
        if (dist > 34 && sci.mode !== 'flee') {
          const pace = carryingMetallicEgg ? 164 : 178;
          const step = Math.min(dist, pace * dt);
          g.x += (dx / dist) * step;
          g.y += (dy / dist) * step;
          targetRun = 1.0;
          g.stride -= 16.5 * dt;
        } else {
          // Close enough — scare the scientist away from the player's hand & briefly chase them off!
          const awayX = carryingMetallicEgg ? app.hand.x : g.x;
          const awayY = carryingMetallicEgg ? app.hand.y : (g.y - 24);
          triggerScientistFlee(sci, awayX, awayY);
          if (carryingMetallicEgg) {
            const awayDir = g.x >= app.hand.x ? 1 : -1;
            const rawHopX = g.x + awayDir * 82;
            const clampedX = Math.max(84, Math.min(LOGICAL_W - 84, rawHopX));
            const blockedHoriz = Math.abs(rawHopX - clampedX);
            const topY = campusRoadY(clampedX) + 28;
            const refY = g.y - 52;
            // Redirect upward only when it increases separation from the player's hand;
            // if the hand sits above the goose head, step slightly down/away instead of into the hand.
            let candY;
            if (app.hand.y >= refY) {
              const upStep = Math.max(40, (g.y - topY) * 0.30) + blockedHoriz * 0.6;
              candY = Math.max(topY, g.y - upStep);
            } else {
              const downStep = 28 + blockedHoriz * 0.45;
              candY = Math.min(PAD.y - 24, g.y + downStep);
            }
            const curSep = Math.hypot(g.x - app.hand.x, refY - app.hand.y);
            const nextSep = Math.hypot(clampedX - app.hand.x, (candY - 52) - app.hand.y);
            const stepDot = (clampedX - g.x) * (g.x - app.hand.x) + (candY - g.y) * (refY - app.hand.y);
            if (nextSep > curSep + 8 && stepDot > 0) {
              g.shooAwayX = clampedX;
              g.shooAwayY = candY;
              g.shooChaseLeft = 0.65;
            } else {
              g.shooChaseLeft = 0;
            }
            g.shooLeft = 0;
          } else {
            targetRun = 0;
            if (g.shooLeft > 0.45) g.shooLeft = 0.45;
          }
        }
        if (g.shooLeft <= 0 && g.shooChaseLeft <= 0) {
          g.shooIdx = -1;
          pickNextPatrolSpot(carryingMetallicEgg);
        }
      } else {
        // Carefree meadow patrol; pace scales smoothly with your stealth!
        if (g.pauseLeft > 0) {
          g.pauseLeft -= dt * (0.45 + 0.85 * moveFactor);
          targetRun = 0;
          if (activelyWatched && app.alertness >= 0.25) {
            targetDir = app.hand.x >= g.x ? 1 : -1;
          }
          if (g.pauseLeft <= 0) {
            pickNextPatrolSpot();
          }
        } else {
          const dx = g.targetX - g.x;
          const dy = g.targetY - g.y;
          const dist = Math.hypot(dx, dy);
          if (dist < 10) {
            // If player is frozen still right nearby, don't camp on their hand — keep walking past!
            g.pauseLeft = (activelyWatched && app.gooseProximity > 0.35 && app.handIsStill)
              ? 0.22
              : (0.55 + Math.random() * 1.15);
            targetRun = 0;
          } else {
            const pace = 142 * moveFactor;
            const step = Math.min(dist, pace * dt);
            g.x += (dx / dist) * step;
            g.y += (dy / dist) * step;
            if (activelyWatched && app.alertness >= 0.42) {
              // Starts glancing suspiciously toward your hand while slowing down
              targetDir = app.hand.x >= g.x ? 1 : -1;
            } else if (Math.abs(dx) > 4) {
              targetDir = dx > 0 ? 1 : -1;
            }
            targetRun = moveFactor;
            // Decrease stride phase so feet swing forward in the air and push backward on the ground!
            g.stride -= (13.8 * moveFactor) * dt;
          }
        }
      }

      if (g.idleHonkLeft > 0) g.idleHonkLeft = Math.max(0, g.idleHonkLeft - dt);
      if (g.squatLeft > 0) g.squatLeft = Math.max(0, g.squatLeft - dt);

      const idleHonkAmt = g.idleHonkLeft > 0.42 ? Math.sin(((g.idleHonkLeft - 0.42) / 0.63) * Math.PI) : 0;
      const alertRear = activelyWatched ? Math.max(0, (app.alertness - 0.36) / 0.64) : 0;
      const alertOpen = activelyWatched ? Math.max(0, (app.alertness - 0.54) / 0.46) : 0;
      const nestCheckRear = (activelyWatched && g.nestCheckLeft > 0) ? (g.nestCheckLookLeft > 0 ? 0.34 : 0.22) : 0;
      const nestCheckOpen = (activelyWatched && g.nestCheckLookLeft > 0) ? 0.26 : 0;

      const shooing = (g.shooLeft > 0 && g.shooIdx >= 0) || g.shooChaseLeft > 0;
      const targetRear = Math.max(alertRear, nestCheckRear, shooing ? 0.36 : 0, idleHonkAmt * 0.32);
      const targetOpen = Math.max(alertOpen, nestCheckOpen, shooing ? 0.72 : 0, idleHonkAmt * 0.52);
      const targetHonk = Math.max(shooing ? 0.58 : 0, idleHonkAmt * 0.65);

      g.rear += (targetRear - g.rear) * Math.min(1, dt * 9);
      g.open += (targetOpen - g.open) * Math.min(1, dt * 11);
      g.honk += (targetHonk - g.honk) * Math.min(1, dt * 9);

      if (shooing) {
        g.speech = (g.shooLeft > 0.5 || g.shooChaseLeft > 0.4) ? 'SHOO! HONK!' : 'BACK OFF!';
      } else if (activelyWatched) {
        if (app.alertness > 0.72) g.speech = 'HISS! I SEE YOU!';
        else if (g.nestCheckLookLeft > 0) g.speech = 'MY EGG?!';
        else if (app.alertness > 0.36 || g.investigateLeft > 0 || g.nestCheckLeft > 0) g.speech = '…?';
        else if (g.idleHonkLeft > 0.12) g.speech = 'HONK!';
        else g.speech = '';
      } else if (g.idleHonkLeft > 0.12) {
        g.speech = 'HONK!';
      } else {
        g.speech = '';
      }
    }

    g.sadAmt += (targetSad - g.sadAmt) * Math.min(1, dt * 6.5);
    g.run += (targetRun - g.run) * Math.min(1, dt * 9);
    g.dir = targetDir;
    g.face += (targetDir - g.face) * Math.min(1, dt * 10);
    if (Math.abs(g.face) < 0.08) g.face = targetDir * 0.08;

    if (app.shakeAmt > 0.1) {
      app.shakeAmt *= Math.pow(0.02, dt);
    } else {
      app.shakeAmt = 0;
    }
  }

  function isSceneActivelyMoving() {
    return (
      app.phase === 'holding' ||
      app.phase === 'sneaking' ||
      app.phase === 'carrying' ||
      app.phase === 'bitten' ||
      app.truck.state !== 'idle' ||
      app.rocket.state === 'ignite' ||
      app.rocket.state === 'launching' ||
      app.satellite.state === 'pending' ||
      app.satellite.state === 'falling' ||
      Boolean(app.night.rocketArc) ||
      Boolean(app.night.sunHalf) ||
      app.rocketPaid.holdActive ||
      app.eggBroken.active ||
      app.goose.koLeft > 0 ||
      app.goose.koWakeLeft > 0 ||
      app.goose.koAmt > 0.001 ||
      app.particles.length > 0
    );
  }

  function scheduleNext() {
    if (!alive || document.hidden || rafId) return;
    if (isReducedMotion() && !isSceneActivelyMoving()) return;
    rafId = requestAnimationFrame(renderFrame);
  }

  function requestRender() {
    if (!alive || document.hidden || rafId) return;
    lastFrameMs = performance.now();
    rafId = requestAnimationFrame(renderFrame);
  }

  function onVisibilityChange() {
    if (!alive) return;
    if (document.hidden) {
      cancelAnimationFrame(rafId);
      rafId = 0;
    } else {
      requestRender();
    }
  }

  function renderFrame(nowMs) {
    rafId = 0;
    if (!alive || document.hidden) return;
    const rm = isReducedMotion();
    const dt = rm && !isSceneActivelyMoving()
      ? 0.001
      : Math.min(0.05, Math.max(0.001, (nowMs - lastFrameMs) / 1000));
    lastFrameMs = nowMs;
    const tSec = nowMs / 1000;

    if (rm) {
      app.shakeAmt = 0;
      app.night.flash = 0;
    }

    updateSimulation(nowMs, dt);

    // Maintain crisp HiDPI canvas resolution
    const dpr = Math.min(2, window.devicePixelRatio || 1);
    const targetW = Math.round(LOGICAL_W * dpr);
    const targetH = Math.round(LOGICAL_H * dpr);
    if (canvas.width !== targetW || canvas.height !== targetH) {
      canvas.width = targetW;
      canvas.height = targetH;
    }

    ctx.save();
    ctx.scale(dpr, dpr);

    if (!rm && app.shakeAmt > 0) {
      ctx.translate((Math.random() - 0.5) * app.shakeAmt, (Math.random() - 0.5) * app.shakeAmt);
    }

    updateRocketTruck(dt);
    updateRocket(dt);
    updateNightSky(dt, tSec);
    updateSatellite(dt);
    updateScientists(nowMs, dt);
    const satInBack = app.satellite.state === 'falling' && app.satellite.landY <= NEST_Y + 6;
    const splitY = NEST_Y + 6;
    const fgWrecksBehind = app.crashedSatellites
      .filter(w => w.y > splitY && w.y < app.goose.y)
      .sort((a, b) => a.y - b.y);
    const fgWrecksFront = app.crashedSatellites
      .filter(w => w.y > splitY && w.y >= app.goose.y)
      .sort((a, b) => a.y - b.y);
    drawBackdrop(ctx, nowMs, tSec);
    if (satInBack) {
      drawSatellite(ctx, 'ground');
    }
    drawCampusScientistsLayer(ctx, nowMs, false, true);
    drawNestAndEgg(ctx, tSec);
    drawCampusScientistsLayer(ctx, nowMs, true, false);
    drawStartPad(ctx, tSec);
    drawTrail(ctx);
    if (!satInBack) {
      drawSatellite(ctx, 'ground');
    }
    for (let i = 0; i < fgWrecksBehind.length; i++) {
      drawCrashedSatelliteWreck(ctx, fgWrecksBehind[i]);
    }

    // Subtle proximity awareness ring on the grass when the goose walks close to your hand
    if ((app.phase === 'sneaking' || app.phase === 'carrying') && isAboveStartBox() && app.gooseProximity > 0.16) {
      ctx.save();
      const ringAlpha = (0.16 + app.gooseProximity * 0.36).toFixed(2);
      ctx.strokeStyle = app.handIsStill
        ? `rgba(47, 127, 108, ${ringAlpha})`
        : `rgba(224, 122, 79, ${(0.28 + app.gooseProximity * 0.45).toFixed(2)})`;
      ctx.lineWidth = app.handIsStill ? 2.5 : 3.5;
      ctx.setLineDash([7, 6]);
      ctx.beginPath();
      ctx.ellipse(app.goose.x, app.goose.y - 6, 76 + app.gooseProximity * 18, 30 + app.gooseProximity * 8, 0, 0, Math.PI * 2);
      ctx.stroke();
      ctx.restore();
    }

    // While the beak is actively clamping down, render the hand underneath so the snapping beak visibly bites over it!
    const beakClampingHand = app.phase === 'bitten' && app.goose.bite && app.goose.bite.k > 0.45;
    if (beakClampingHand) {
      drawHand(ctx, tSec);
    }

    // Draw the official Goosecoin mascot goose patrolling & guarding the nest!
    const headPos = FAUCET_MASCOT.drawMascot(
      ctx,
      app.goose.x,
      app.goose.y,
      {
        T: tSec,
        size: 0.96,
        dir: app.goose.dir,
        face: app.goose.face,
        run: app.goose.run,
        stride: app.goose.stride,
        rear: app.goose.rear,
        honk: app.goose.honk,
        open: app.goose.open,
        squat: app.goose.squatLeft > 0 ? Math.min(1, app.goose.squatLeft / 0.45) : 0,
        squatT: Math.max(0, 0.56 - app.goose.squatLeft),
        bite: app.goose.bite,
        ko: app.goose.koAmt,
        wakeShake: (app.goose.koWakeLeft > 0 && app.goose.koAmt < 0.35) ? Math.min(1, app.goose.koWakeLeft / 0.65) : 0,
        sad: app.goose.sadAmt,
        loot: -1,
      },
      COL
    );

    for (let i = 0; i < fgWrecksFront.length; i++) {
      drawCrashedSatelliteWreck(ctx, fgWrecksFront[i]);
    }

    if (app.goose.speech) {
      const bubbleAngry =
        app.goose.koLeft <= 0 && (
          app.phase === 'bitten' ||
          app.angryUntilMs > nowMs ||
          app.alertness > 0.72
        );
      drawSpeechBubble(ctx, headPos.x, headPos.y, app.goose.speech, bubbleAngry);
    }

    drawSatellite(ctx, 'sky');

    if (!beakClampingHand) {
      drawHand(ctx, tSec);
    }
    drawParticles(ctx, dt);

    ctx.restore();
    scheduleNext();
  }

    document.addEventListener('visibilitychange', onVisibilityChange);
    requestRender();

    return {
      stop() {
        alive = false;
        document.removeEventListener('visibilitychange', onVisibilityChange);
        cancelAnimationFrame(rafId);
        rafId = 0;
      },
      requestRender,
      dispatchRocketTruck,
      triggerPaidRocketLaunch,
      maybeLoadBoughtRocket,
      resetRocket,
      repairCampusIfNeeded,
      triggerEggRefillAnim,
      triggerBlockHonk,
      clearTransientGameplayVisuals,
      spawnFeatherBurst,
      spawnEggCelebration,
      startleCampusScientists,
      getPickupReactionState,
      isAboveStartBox,
    };
  }

  const api = { mount, drawMascot: FAUCET_MASCOT.drawMascot, MASCOT: FAUCET_MASCOT.MASCOT, COL, LOGICAL_W, LOGICAL_H, LOGICAL_SCALE, NEST_X, NEST_Y, EGG_X, EGG_Y, EGG_GRAB_RADIUS, GOOSE_BASE_X, GOOSE_BASE_Y, PAD, TOUCH_HAND_OFFSET_Y, TOUCH_HOLD_MS, BITE_SHOWCASE_SECS, PICKUP_REACT_DELAY_MS, PICKUP_RAMP_MS, PICKUP_DELAY_MAX_DIST, PICKUP_DELAY_TOUCH_MAX_DIST };
  window.GOOSE_FAUCET_SCENE = api;
  return api;
})();
