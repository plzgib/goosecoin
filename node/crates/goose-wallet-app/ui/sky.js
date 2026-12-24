'use strict';
// Science: the sky watch. A paper diorama on one canvas, in the same cut-paper style as the Mine tab's raid
// (raid.js) and with the same shape of contract: the goose stands by a radar dish on a small island, the dish
// picks pieces of orbital debris out of the night sky and he eats them.
//
// What is real and what is theatre:
//   - How many pieces are gone is the Kessler@Home task's progress: 20 pieces, one for every 5%. 0% is a full
//     sky, 100% is an empty one; a new task brings a fresh sky.
//   - taskDone(credit) pops "+N credit" over him: the task finished and Kessler granted that credit
//     ("Task finished" while the wallet does not know the credit).
//   - It moves only while science runs. Off or paused: one still picture, no loop. Motion "still": the same.
//   - Which piece he eats next, the stars, the moon and the clouds are theatre.
// The mascot himself is drawn by mascot.js (drawMascot), the same one the raid uses.

const GOOSE_SKY = (() => {
const { drawMascot } = GOOSE_MASCOT;
const TAU = Math.PI * 2;
const clamp = (x, a, b) => (x < a ? a : x > b ? b : x);
const ease = (t) => { t = clamp(t, 0, 1); return t * t * (3 - 2 * t); };
const outBack = (t) => { t = clamp(t, 0, 1) - 1; return 1 + 2.70158 * t * t * t + 1.70158 * t * t; };
function ell(c, x, y, rx, ry, r) { c.beginPath(); c.ellipse(x, y, Math.max(0.01, rx), Math.max(0.01, ry), r || 0, 0, TAU); c.fill(); }
function rr(c, x, y, w, h, r) { c.beginPath(); c.moveTo(x + r, y); c.arcTo(x + w, y, x + w, y + h, r); c.arcTo(x + w, y + h, x, y + h, r); c.arcTo(x, y + h, x, y, r); c.arcTo(x, y, x + w, y, r); c.closePath(); c.fill(); }
function tri(c, a, b, d, e, f, h) { c.beginPath(); c.moveTo(a, b); c.lineTo(d, e); c.lineTo(f, h); c.closePath(); c.fill(); }
function ln(c, p) { c.beginPath(); for (let n = 0; n < p.length; n += 2) { if (n) c.lineTo(p[n], p[n + 1]); else c.moveTo(p[n], p[n + 1]); } c.stroke(); }
function dia(c, x, y, r) { c.beginPath(); c.moveTo(x, y - r); c.lineTo(x + r, y); c.lineTo(x, y + r); c.lineTo(x - r, y); c.closePath(); c.fill(); }

/* the same tokens and scene-only colours as the raid */
const TOKENS = { paper: "--paper", paper2: "--paper2", shadow: "--line", ink: "--ink", mute: "--mute", clay: "--clay", clayDk: "--clay-d",
                 mint: "--mint", mintDk: "--mint-d", yolk: "--yolk", yolkDk: "--yolk-d", white: "--white" };
const SCENE_ONLY = { sea: "#D5EBDD", seaSh: "#B3D6C4", grass: "#6FBBA4", shade: "#E6DCC8", server: "#44435A", ground: "rgba(47,127,108,0.38)" };
const FALLBACK = { paper: "#F6EAD7", paper2: "#EEDFC6", shadow: "#D9C6A8", ink: "#2B2A3A", mute: "#5E5A66", clay: "#E07A4F", clayDk: "#B9532B",
                   mint: "#7FC8B2", mintDk: "#2F7F6C", yolk: "#F4B728", yolkDk: "#C98A0C", white: "#FFFDF7" };

/* composed for 640 x 400, the origin at the bottom centre (y runs up as it gets smaller) */
const REF_W = 640, REF_H = 400;
const SKY = { x: 0, y: -112, r: 310 };                       // the night: one cut-out disc behind the island
const ORB = { x: 0, y: -224, tilt: -0.12 };
const RINGS = [{ rx: 118, ry: 50, w: 0.16, n: 5 }, { rx: 190, ry: 86, w: -0.11, n: 7 }, { rx: 262, ry: 120, w: 0.075, n: 8 }];
const ISL = { x: 0, y: -78, rx: 268, ry: 44, cliff: 20 };
const DISH = { u: -72, v: 0, s: 1.2 }, GOOSE = { u: 78, v: 14, size: 0.7 }, OBS = { u: 204, v: -12, s: 0.74 }, MAST = { u: 252, v: 6, s: 0.6 }, SIGN = { u: -214, v: 17 };
const EAT_ORDER = [3, 11, 16, 0, 8, 19, 6, 13, 2, 17, 10, 5, 14, 1, 18, 9, 4, 12, 7, 15];

function createSky(canvas) {
  const g = canvas.getContext("2d");
  const COL = { ...FALLBACK, ...SCENE_ONLY };
  let raf = 0, shown = false, onScreen = true, level = "full", last = 0, T = 0, TO = 0;
  let W = 2, H = 2, K = 1, KC = 1, VW = REF_W, VH = REF_H, OY = 0, grain = null, seed = 23;
  let data = { running: false, progress: 0, paused: "", on: false };
  let first = true, want = 0, freshAt = -1, nextCatch = 0.9, C = null, aim = -0.55;
  const rnd = () => { seed = (seed * 16807) % 2147483647; return (seed - 1) / 2147483646; };

  /* ---------- the debris: 20 pieces on three rings ---------- */
  const PCS = [];
  RINGS.forEach((r, ri) => { for (let i = 0; i < r.n; i++) PCS.push({ ring: ri, a: i / r.n * TAU + ri * 0.9 + (rnd() - 0.5) * 0.3, kind: PCS.length % 6, rot: rnd() * TAU, vr: (rnd() - 0.5) * 1.1, s: 0.95 + rnd() * 0.3, gone: false, fly: false, pop: -9, x: 0, y: 0 }); });
  const TOTAL = PCS.length;
  const eaten = () => PCS.reduce((n, p) => n + (p.gone ? 1 : 0), 0);
  const CT = Math.cos(ORB.tilt), ST = Math.sin(ORB.tilt);
  function place(p) { const r = RINGS[p.ring], a = p.a + r.w * TO, cx = r.rx * Math.cos(a), cy = r.ry * Math.sin(a); p.x = ORB.x + cx * CT - cy * ST; p.y = ORB.y + cx * ST + cy * CT; }
  function piece(kind, x, y, rot, s) {
    g.save(); g.translate(x, y); g.rotate(rot); g.scale(s, s);
    if (kind === 0) {           // a dead satellite
      g.fillStyle = COL.yolk; g.fillRect(-23, -4.5, 13, 9); g.fillRect(10, -4.5, 13, 9);
      g.strokeStyle = COL.ink; g.lineWidth = 1.4; ln(g, [-16.5, -4.5, -16.5, 4.5]); ln(g, [16.5, -4.5, 16.5, 4.5]);
      g.fillStyle = COL.white; rr(g, -9, -7.5, 18, 15, 3); g.fillStyle = COL.mint; ell(g, 0, 0, 3.4, 3.4);
      g.strokeStyle = COL.white; g.lineWidth = 2; ln(g, [0, -7, 0, -14]);
    } else if (kind === 1) {    // a shard of solar panel
      g.fillStyle = COL.yolkDk; g.beginPath(); g.moveTo(-12, -7); g.lineTo(14, -9); g.lineTo(11, 9); g.lineTo(-4, 11); g.lineTo(-9, 3); g.closePath(); g.fill();
      g.fillStyle = COL.yolk; g.beginPath(); g.moveTo(-13, -9); g.lineTo(13, -11); g.lineTo(10, 7); g.lineTo(-5, 9); g.lineTo(-10, 1); g.closePath(); g.fill();
      g.strokeStyle = COL.ink; g.lineWidth = 1.4; ln(g, [-4, -10, -6, 8]); ln(g, [5, -10.5, 3, 8]); ln(g, [-12, -2, 12, -3]);
    } else if (kind === 2) {    // a spent rocket stage
      g.fillStyle = COL.white; rr(g, -7, -15, 14, 28, 6); g.fillStyle = COL.shade; rr(g, 1, -12, 5, 23, 2.5);
      g.fillStyle = COL.clay; g.fillRect(-7, -4, 14, 5);
      g.fillStyle = COL.server; g.beginPath(); g.moveTo(-5, 13); g.lineTo(5, 13); g.lineTo(8, 19); g.lineTo(-8, 19); g.closePath(); g.fill();
    } else if (kind === 3) {    // a lost nut
      g.fillStyle = COL.clayDk; g.beginPath(); for (let k = 0; k < 6; k++) { const a = k / 6 * TAU; if (k) g.lineTo(1.5 + Math.cos(a) * 11, 1.5 + Math.sin(a) * 11); else g.moveTo(12.5, 1.5); } g.closePath(); g.fill();
      g.fillStyle = COL.clay; g.beginPath(); for (let k = 0; k < 6; k++) { const a = k / 6 * TAU; if (k) g.lineTo(Math.cos(a) * 11, Math.sin(a) * 11); else g.moveTo(11, 0); } g.closePath(); g.fill();
      g.fillStyle = COL.ink; ell(g, 0, 0, 4.4, 4.4);
    } else if (kind === 4) {    // a torn sheet of hull
      g.fillStyle = COL.shade; tri(g, -11, 9, 13, 6, 2, -12); g.fillStyle = COL.white; tri(g, -12, 7, 11, 4, 0, -13);
      g.fillStyle = COL.mintDk; ell(g, -1, 1, 2, 2); ell(g, 3, -3, 1.5, 1.5);
    } else {                    // a small dish, snapped off
      g.strokeStyle = COL.white; g.lineWidth = 2.6; g.lineCap = "round"; ln(g, [0, 2, 0, 13]);
      g.fillStyle = COL.shade; ell(g, 0, 1.5, 14, 8, 0.3); g.fillStyle = COL.white; ell(g, 0, 0, 14, 7.5, 0.3); g.fillStyle = COL.shade; ell(g, 1, 1, 9, 4, 0.3);
      g.fillStyle = COL.yolk; ell(g, -3, -7, 2.6, 2.6);
    }
    g.restore();
  }
  const STARS = []; for (let i = 0; i < 44; i++) STARS.push({ x: (rnd() - 0.5) * 600, y: -40 - rnd() * 380, r: 1.6 + rnd() * 2.6, c: i % 7 === 0 ? "yolk" : i % 9 === 0 ? "mint" : i % 11 === 0 ? "clay" : "white", f: 0.8 + rnd() * 1.6, ph: rnd() * TAU });

  /* ---------- the mascot's state, and the loose bits ---------- */
  const G = { rear: 0, open: 0, bite: null, biteK: 0, squat: -9, head: { x: 0, y: 0 } };
  const P = [], tags = [];
  const gooseAt = () => [ISL.x + GOOSE.u, ISL.y + GOOSE.v], mouth = () => { const [x, y] = gooseAt(); return [x + 70, y - 124]; };
  function crumbs(x, y, col, n) { for (let i = 0; i < n; i++) P.push({ k: 1, x, y, vx: (rnd() - 0.5) * 190, vy: -60 - rnd() * 150, col: i % 3 ? col : COL.yolk, life: 0.55 + rnd() * 0.35, r: 1.4 + rnd() * 2.4 }); }
  function sparkle(x, y, n) { for (let i = 0; i < n; i++) { const a = rnd() * TAU, s = 60 + rnd() * 130; P.push({ k: 3, x, y, vx: Math.cos(a) * s, vy: Math.sin(a) * s * 0.7 - 40, col: [COL.yolk, COL.mint, COL.white, COL.clay][i % 4], life: 0.7 + rnd() * 0.6, r: 3 + rnd() * 3 }); } }
  function tag(x, y, text, col, big) { tags.push({ x, y, text: TR(text), t0: T, col: col || COL.ink, big: !!big }); }

  /* ---------- what happens ---------- */
  function fresh(quiet) {
    PCS.forEach((p, i) => { p.gone = false; p.fly = false; p.pop = quiet ? -9 : T + i * 0.035; });
    C = null; if (!quiet) tag(0, -300, "fresh task", COL.mintDk);
  }
  function mark(n) { for (const i of EAT_ORDER) { if (n <= 0) break; if (!PCS[i].gone && !PCS[i].fly) { PCS[i].gone = true; n--; } } }
  /** Bring the sky in line with the task's progress. quiet: no acting it out (first paint, off, or motion is off). */
  function sync(quiet) {
    const target = Math.round(clamp(data.progress || 0, 0, 1) * TOTAL);
    if (target < eaten()) { if (quiet || freshAt < 0) { freshAt = -1; fresh(quiet); } }
    want = target;
    if (freshAt >= 0) return;
    const behind = want - eaten();
    if (quiet) mark(behind); else if (behind > 5) mark(behind - 2);
  }
  function pick() {
    let best = null, bd = 1e9;
    for (const p of PCS) { if (p.gone || T < p.pop + 0.4) continue; const d = Math.abs(p.x + 20) + Math.abs(p.y + 300) * 1.4 + (p.y > -150 ? 500 : 0); if (d < bd) { bd = d; best = p; } }
    return best;
  }
  function step(dt) {
    TO += dt;
    for (const p of PCS) place(p);
    if (freshAt >= 0 && T >= freshAt) { freshAt = -1; fresh(false); sync(false); }
    if (!C && freshAt < 0 && T >= nextCatch && eaten() < want) { const p = pick(); if (p) C = { p, t0: T, x: p.x, y: p.y, from: null, bit: false }; else nextCatch = T + 0.3; }
    const [mx, my] = mouth();
    if (C) {
      const t = T - C.t0, p = C.p;
      if (t < 0.55) { C.x = p.x; C.y = p.y; }
      else {
        if (!C.from) { C.from = [p.x, p.y]; p.fly = true; }
        const k = ease((t - 0.55) / 0.8), x0 = C.from[0], y0 = C.from[1], qx = (x0 + mx) / 2, qy = Math.min(y0, my) - 46;
        C.x = (1 - k) * (1 - k) * x0 + 2 * k * (1 - k) * qx + k * k * mx; C.y = (1 - k) * (1 - k) * y0 + 2 * k * (1 - k) * qy + k * k * my;
      }
      if (!C.bit && t >= 1.22) { C.bit = true; G.bite = { t: T, x: mx, y: my }; }
      if (t >= 1.35) {
        p.gone = true; p.fly = false; crumbs(mx, my, COL.white, 9);
        tag(mx + 6, my - 26, `task ${Math.round(eaten() / TOTAL * 100)}%`, COL.ink);
        C = null; nextCatch = T + 0.5 + rnd() * 0.6;
      }
    }
    G.rear += ((G.bite ? 0 : 0.3 + 0.07 * Math.sin(T * 0.9)) - G.rear) * Math.min(1, dt * 6);
    G.open = 0;
    if (G.bite) {
      const bt = T - G.bite.t;
      G.biteK = bt < 0.13 ? ease(bt / 0.13) : bt < 0.2 ? 1 : 1 - ease((bt - 0.2) / 0.28);
      G.open = bt < 0.11 ? bt / 0.11 : bt < 0.15 ? 1 - (bt - 0.11) / 0.04 : 0;
      if (bt > 0.5) { G.bite = null; G.biteK = 0; }
    }
    // the dish follows the piece it has locked on to, and sweeps the sky between pieces
    const dc = dishCentre(), to = C ? Math.atan2(C.x - dc[0], -(C.y - dc[1])) : -0.15 + 0.5 * Math.sin(T * 0.42);
    aim += (clamp(to, -1.25, 1.25) - aim) * Math.min(1, dt * (C ? 7 : 2.4));
    for (let i = P.length - 1; i >= 0; i--) { const p = P[i]; p.life -= dt; if (p.life <= 0) { P.splice(i, 1); continue; } p.x += p.vx * dt; p.y += p.vy * dt; p.vy += (p.k === 1 ? 520 : 90) * dt; }
    for (let i = tags.length - 1; i >= 0; i--) if (T - tags[i].t0 > (tags[i].big ? 2.2 : 1.4)) tags.splice(i, 1);
    for (const c of clouds) { c.x += c.sp * dt; if (c.x > VW / 2 + 90) c.x = -VW / 2 - 90; }
  }

  /* ---------- drawing ---------- */
  const clouds = [{ x: 236, y: 50, s: 0.5, sp: 3 }, { x: -150, y: 26, s: 0.36, sp: 4.4 }];
  function cloud(x, y, s) { g.fillStyle = COL.shadow; rr(g, x - 60 * s + 3, y - 14 * s + 4, 120 * s, 28 * s, 14 * s); rr(g, x - 30 * s + 3, y - 34 * s + 4, 70 * s, 34 * s, 17 * s); g.fillStyle = COL.white; rr(g, x - 60 * s, y - 14 * s, 120 * s, 28 * s, 14 * s); rr(g, x - 30 * s, y - 34 * s, 70 * s, 34 * s, 17 * s); }
  const dishCentre = () => [ISL.x + DISH.u + 2 * DISH.s, ISL.y + DISH.v - 80 * DISH.s];
  const dishTip = () => { const c = dishCentre(); return [c[0] + Math.sin(aim) * 40 * DISH.s, c[1] - Math.cos(aim) * 40 * DISH.s]; };
  function drawDish() {
    const x = ISL.x + DISH.u, y = ISL.y + DISH.v, s = DISH.s;
    g.fillStyle = COL.ground; ell(g, x + 6, y + 2, 36 * s, 9 * s);
    g.save(); g.translate(x, y); g.scale(s, s);
    g.strokeStyle = COL.ink; g.lineWidth = 5; g.lineCap = "round"; g.lineJoin = "round";
    ln(g, [-24, 0, 0, -56, 24, 0]); ln(g, [0, -56, 0, -6]);
    g.fillStyle = COL.clayDk; rr(g, -30, -7, 60, 9, 3);
    g.translate(2, -80); g.rotate(aim);
    g.fillStyle = COL.shade; ell(g, 0, 6, 54, 34);
    g.fillStyle = COL.white; ell(g, 0, 0, 54, 32);
    g.fillStyle = COL.shade; ell(g, 3, 3, 40, 21);
    g.strokeStyle = COL.ink; g.lineWidth = 4; ln(g, [0, 2, 0, -38]);
    g.fillStyle = COL.yolk; ell(g, 0, -40, 6, 6);
    if (data.running) { g.strokeStyle = COL.white; g.lineWidth = 3; for (let n = 0; n < 3; n++) { const q = ((T * 0.7 + n / 3) % 1); g.globalAlpha = 1 - q; g.beginPath(); g.arc(0, -40, 14 + q * 34, -Math.PI / 2 - 0.62, -Math.PI / 2 + 0.62); g.stroke(); } g.globalAlpha = 1; }
    g.restore();
  }
  function drawObs() {
    const x = ISL.x + OBS.u, y = ISL.y + OBS.v, s = OBS.s;
    g.fillStyle = COL.ground; ell(g, x + 6, y + 2, 50 * s, 13 * s);
    g.save(); g.translate(x, y); g.scale(s, s);
    g.fillStyle = COL.white; rr(g, -46, -52, 92, 52, 4);
    g.fillStyle = COL.shade; g.fillRect(18, -52, 28, 50);
    g.fillStyle = COL.clay; g.beginPath(); g.arc(0, -52, 48, Math.PI, 0); g.closePath(); g.fill();
    g.fillStyle = COL.clayDk; g.beginPath(); g.moveTo(0, -52); g.arc(0, -52, 48, -1.1, 0); g.closePath(); g.fill();
    g.save(); g.translate(0, -52); g.rotate(0.5); g.fillStyle = COL.ink; g.fillRect(-7, -49, 14, 36); g.restore();
    g.strokeStyle = COL.ink; g.lineWidth = 9; g.lineCap = "round"; ln(g, [14, -76, 36, -112]);
    g.fillStyle = COL.yolk; ell(g, 38, -115, 6, 6);
    g.fillStyle = COL.ink; g.fillRect(-48, -56, 96, 5); rr(g, -9, -28, 18, 28, 8);
    g.restore();
  }
  function drawMast() {
    const x = ISL.x + MAST.u, y = ISL.y + MAST.v, s = MAST.s;
    g.fillStyle = COL.ground; ell(g, x + 4, y + 1, 18 * s, 5 * s);
    g.save(); g.translate(x, y); g.scale(s, s);
    g.strokeStyle = COL.shade; g.lineWidth = 4;   // pale, so it reads against the night
    g.lineCap = "round"; g.lineJoin = "round";
    ln(g, [0, 0, 0, -122]); ln(g, [-22, 0, 0, -72, 22, 0]); ln(g, [-12, -42, 12, -42]); ln(g, [-15, -98, 15, -98]); ln(g, [-9, -110, 9, -110]);
    const on = data.running && (T * 1.5) % 1 < 0.5; g.fillStyle = on ? COL.clay : COL.white; ell(g, 0, -126, on ? 8 : 5, on ? 8 : 5); if (on) { g.globalAlpha = 0.28; ell(g, 0, -126, 15, 15); g.globalAlpha = 1; }
    g.restore();
  }
  function drawGoose() {
    const [x, y] = gooseAt(), sq = T - G.squat;
    G.head = drawMascot(g, x, y, { T, size: GOOSE.size, dir: 1, face: 1, run: 0, stride: 0, rear: G.rear, honk: 0, open: G.open,
      squat: Math.max(0, 1 - sq / 0.4), squatT: sq, bite: G.bite ? { x: G.bite.x, y: G.bite.y, k: G.biteK } : null, loot: -1 }, COL);
  }
  // the sign and the tags are drawn, not text on the page, so they ask the language pack (lang/i18n.js) for their words
  const TR = s => (window.GOOSE_I18N ? window.GOOSE_I18N.t(s) : s);
  function signLines() {
    const pct = Math.round(clamp(data.progress || 0, 0, 1) * 100);
    if (data.running) return [TR(`Kessler task · ${pct}% eaten`).toUpperCase(), TR("one piece of debris every 5%")];
    if (data.paused) return [TR(`Paused until ${data.paused}`).toUpperCase(), TR("stays off until you turn it on")];
    if (data.on) return [TR("Science is on").toUpperCase(), TR("no science task on the GPU now")];   // on, but no task has come (#103)
    return [TR("Science is off").toUpperCase(), TR("he waits for your click")];
  }
  function drawSign() {
    if (KC < 0.7) return;                                    // too small to read on a phone: the page says the same in words
    const x = ISL.x + SIGN.u, y = ISL.y + SIGN.v, [top, sub] = signLines();
    g.font = '500 10.5px "DM Mono", Consolas, monospace'; const w1 = g.measureText(top).width;
    g.font = '400 9.5px "DM Mono", Consolas, monospace'; const w2 = g.measureText(sub).width;
    const sw = Math.max(114, Math.ceil(Math.max(w1, w2)) + 20), sx = Math.max(-VW / 2 + 8, x - sw / 2), mx = sx + sw / 2;
    g.strokeStyle = COL.ink; g.lineWidth = 3; g.lineCap = "round"; ln(g, [x, y + 2, x, y - 44]);
    g.fillStyle = "rgba(0,0,0,0.22)"; rr(g, sx + 3, y - 71, sw, 34, 6); g.fillStyle = COL.white; rr(g, sx, y - 74, sw, 34, 6);
    g.textAlign = "center"; g.textBaseline = "middle";
    g.fillStyle = COL.ink; g.font = '500 10.5px "DM Mono", Consolas, monospace'; g.fillText(top, mx, y - 63);
    g.fillStyle = COL.mute; g.font = '400 9.5px "DM Mono", Consolas, monospace'; g.fillText(sub, mx, y - 50);
  }
  function draw() {
    const top = -VH + OY, lf = -VW / 2;
    g.setTransform(1, 0, 0, 1, 0, 0); g.fillStyle = COL.paper; g.fillRect(0, 0, W, H);
    g.setTransform(K, 0, 0, K, W / 2, H - OY * K);
    // on the paper: a crescent moon and two small clouds
    const mx = lf + 56, my = top + 52;
    g.fillStyle = "rgba(244,183,40,0.22)"; ell(g, mx, my, 40, 40);
    g.save(); g.beginPath(); g.arc(mx, my, 26, 0, TAU); g.clip(); g.fillStyle = COL.yolk; g.fillRect(mx - 30, my - 30, 60, 60); g.fillStyle = COL.paper; ell(g, mx + 13, my - 8, 23, 23); g.restore();
    for (const c of clouds) cloud(c.x, top + c.y, c.s);
    // the night: one cut-out disc, its stars, the rings and what is still up there
    g.fillStyle = COL.shadow; ell(g, SKY.x + 7, SKY.y + 7, SKY.r, SKY.r);
    g.fillStyle = COL.ink; ell(g, SKY.x, SKY.y, SKY.r, SKY.r);
    g.save(); g.beginPath(); g.arc(SKY.x, SKY.y, SKY.r, 0, TAU); g.clip();
    for (const s of STARS) { g.fillStyle = COL[s.c]; g.globalAlpha = 0.5 + 0.4 * Math.sin(TO * s.f + s.ph); dia(g, s.x, s.y, s.r); } g.globalAlpha = 1;
    g.save(); g.translate(ORB.x, ORB.y); g.rotate(ORB.tilt);
    for (const r of RINGS) {
      g.strokeStyle = COL.server; g.lineWidth = 2.4; g.beginPath(); g.ellipse(0, 0, r.rx, r.ry, 0, 0, TAU); g.stroke();
      g.strokeStyle = COL.white; g.globalAlpha = 0.34; g.lineWidth = 2.4; g.setLineDash([5, 27]); g.lineDashOffset = -TO * r.w * r.rx; g.beginPath(); g.ellipse(0, 0, r.rx, r.ry, 0, 0, TAU); g.stroke(); g.setLineDash([]); g.globalAlpha = 1;
    }
    g.restore();
    for (const p of PCS) {
      if (p.fly) continue;
      if (p.gone) { g.strokeStyle = COL.white; g.globalAlpha = 0.22; g.lineWidth = 1.6; g.setLineDash([3, 4]); g.beginPath(); g.arc(p.x, p.y, 8, 0, TAU); g.stroke(); g.setLineDash([]); g.globalAlpha = 1; continue; }
      const k = T < p.pop ? 0 : outBack((T - p.pop) / 0.4); if (k > 0) piece(p.kind, p.x, p.y, p.rot + p.vr * TO, p.s * k);
    }
    g.restore();
    // the lock: a beam from the dish and a ring round the piece
    if (C) {
      const tp = dishTip(), t = T - C.t0, a = Math.min(1, t / 0.2) * (t > 1.2 ? Math.max(0, 1 - (t - 1.2) / 0.15) : 1);
      g.globalAlpha = 0.9 * a; g.strokeStyle = COL.mint; g.lineWidth = 3; g.lineCap = "round"; g.setLineDash([6, 9]); g.lineDashOffset = -T * 70; ln(g, [tp[0], tp[1], C.x, C.y]); g.setLineDash([]);
      const rs = 19 * outBack(t / 0.25); g.strokeStyle = COL.yolk; g.lineWidth = 2.6; g.beginPath(); g.arc(C.x, C.y, rs, 0, TAU); g.stroke();
      for (let n = 0; n < 4; n++) { const an = n / 4 * TAU + T * 1.6; ln(g, [C.x + Math.cos(an) * (rs - 4), C.y + Math.sin(an) * (rs - 4), C.x + Math.cos(an) * (rs + 5), C.y + Math.sin(an) * (rs + 5)]); }
      g.globalAlpha = 1;
    }
    // the paper sea and the island
    g.fillStyle = COL.sea; g.beginPath(); g.moveTo(lf - 40, OY + 10); g.lineTo(lf - 40, -40);
    for (let x = lf - 40; x < VW / 2 + 40; x += 40) g.quadraticCurveTo(x + 20, -49, x + 40, -40);
    g.lineTo(VW / 2 + 60, OY + 10); g.closePath(); g.fill();
    g.strokeStyle = COL.white; g.lineWidth = 2.4; g.lineCap = "round";
    for (let n = 0; n < 9 + Math.round(OY / 9); n++) { const wx = ((n * 173.3 + Math.sin(TO * 0.5 + n) * 6) % VW) - VW / 2, wy = n < 9 ? -30 + (n * 37 % 26) : 6 + (n * 53 % Math.max(1, OY - 14)); g.beginPath(); g.arc(wx, wy, 9, Math.PI * 0.18, Math.PI * 0.82); g.stroke(); }
    g.fillStyle = COL.seaSh; ell(g, ISL.x + 10, ISL.y + ISL.cliff + 14, ISL.rx * 1.03, ISL.ry * 1.04);
    g.fillStyle = COL.clayDk; ell(g, ISL.x, ISL.y + ISL.cliff, ISL.rx, ISL.ry); g.fillRect(ISL.x - ISL.rx, ISL.y, ISL.rx * 2, ISL.cliff);
    g.fillStyle = COL.clay; ell(g, ISL.x, ISL.y + ISL.cliff - 7, ISL.rx, ISL.ry); g.fillRect(ISL.x - ISL.rx, ISL.y, ISL.rx * 2, ISL.cliff - 7);
    g.fillStyle = COL.mint; ell(g, ISL.x, ISL.y, ISL.rx, ISL.ry);
    g.fillStyle = COL.grass; ell(g, ISL.x - 170, ISL.y - 12, 60, 11); ell(g, ISL.x + 180, ISL.y + 18, 52, 9); ell(g, ISL.x + 20, ISL.y + 6, 110, 18);
    // what stands on it, back to front
    drawObs(); drawDish(); drawMast(); drawGoose(); drawSign();
    // the piece on its way down, and the loose bits
    if (C && C.p.fly) { const t = T - C.t0, k = clamp((t - 0.55) / 0.8, 0, 1); piece(C.p.kind, C.x, C.y, C.p.rot + C.p.vr * TO + k * 5, C.p.s * (1 - 0.25 * k)); }
    for (const p of P) {
      if (p.k === 1) { g.fillStyle = p.col; g.fillRect(p.x - p.r, p.y - p.r, p.r * 2, p.r * 2); }
      else { g.globalAlpha = Math.min(1, p.life * 2); g.fillStyle = p.col; dia(g, p.x, p.y, p.r); g.globalAlpha = 1; }
    }
    g.textAlign = "center"; g.textBaseline = "middle";
    const ts0 = Math.max(1.15, 0.9 / KC);
    for (const tg of tags) {
      const tt = T - tg.t0, life = tg.big ? 2.2 : 1.4, sc = (tg.big ? 1.5 : 1) * ts0 * outBack(tt / 0.18), ty = tg.y - (tg.big ? 44 : 30) * ease(tt / 0.5);
      g.font = (tg.big ? '700' : '500') + ' 11.5px "DM Mono", Consolas, monospace'; const tw = g.measureText(tg.text).width + 16;
      g.globalAlpha = tt > life - 0.3 ? Math.max(0, (life - tt) / 0.3) : 1; g.save(); g.translate(clamp(tg.x, lf + tw * sc / 2 + 4, VW / 2 - tw * sc / 2 - 4), ty); g.scale(sc, sc);
      g.fillStyle = tg.big ? COL.mintDk : "rgba(0,0,0,0.22)"; rr(g, -tw / 2 + 2, -9, tw, 22, 7); g.fillStyle = tg.big ? COL.mint : COL.white; rr(g, -tw / 2, -11, tw, 22, 7);
      g.fillStyle = tg.col; g.fillText(tg.text, 0, 0.5); g.restore(); g.globalAlpha = 1;
    }
    g.setTransform(1, 0, 0, 1, 0, 0);
    if (grain) { g.globalAlpha = 0.5; g.fillStyle = grain; g.fillRect(0, 0, W, H); g.globalAlpha = 1; }
  }

  /* ---------- size, time, the loop ---------- */
  function size() {
    const cw = canvas.clientWidth || 2, ch = canvas.clientHeight || 2, dpr = Math.min(window.devicePixelRatio || 1, 2);
    KC = Math.min(cw / REF_W, ch / REF_H); K = KC * dpr; VW = cw / KC; VH = ch / KC; OY = Math.max(0, (VH - REF_H) * 0.42);   // a tall frame (Full view): the island moves up and the sea fills in below
    const w = Math.max(2, Math.round(cw * dpr)), h = Math.max(2, Math.round(ch * dpr));
    if (canvas.width !== w || canvas.height !== h) { canvas.width = w; canvas.height = h; grain = null; }
    W = w; H = h;
    if (!grain) {
      const t = document.createElement("canvas"); t.width = t.height = 160;
      const tg = t.getContext("2d"), id = tg.createImageData(160, 160);
      for (let i = 0; i < id.data.length; i += 4) { const v = Math.random(); id.data[i] = id.data[i + 1] = id.data[i + 2] = v < 0.5 ? 60 : 255; id.data[i + 3] = Math.random() * 20; }
      tg.putImageData(id, 0, 0); grain = g.createPattern(t, "repeat");
    }
  }
  function frame(now) {
    raf = requestAnimationFrame(frame);
    const dt = Math.min(0.033, (now - last) / 1000); last = now;
    size(); T += dt; step(dt); draw();
  }
  const moving = () => level !== "still" && !!data.running;
  /** One settled picture: science is off or paused, motion is "still", or the first paint. */
  function still() {
    size(); if (C) { C.p.fly = false; C = null; } G.bite = null; G.biteK = 0; G.open = 0; G.rear = data.running ? 0.3 : 0; P.length = 0; tags.length = 0;
    if (freshAt >= 0) { freshAt = -1; fresh(true); } sync(true); if (!data.running) aim = -0.55;
    for (const p of PCS) { p.pop = -9; place(p); } draw();
  }
  function wake() {
    if (!shown || !onScreen) return;
    if (!moving()) { sleep(); still(); return; }
    if (raf) return;
    last = performance.now(); raf = requestAnimationFrame(frame);
  }
  function sleep() { cancelAnimationFrame(raf); raf = 0; }
  new IntersectionObserver((es) => { onScreen = es[es.length - 1].isIntersecting; if (onScreen) wake(); else sleep(); }).observe(canvas);
  if (document.fonts && document.fonts.load) document.fonts.load('500 11px "DM Mono"').then(() => { if (shown && !raf) still(); });

  return {
    /** d: { running, progress 0..1, paused: "" or the time the pause ends, on: science is switched on (a task or not) } */
    setData(d) {
      data = { ...data, ...d };
      sync(first || !moving() || !shown || !raf); first = false;
      wake();
    },
    /** "full" | "still" */
    setLevel(l) { level = l === "still" ? "still" : "full"; sleep(); wake(); },
    setShown(on) { shown = !!on; if (shown) wake(); else sleep(); },
    resize() { size(); if (!raf && shown) still(); },
    readColors() { const cs = getComputedStyle(document.documentElement); for (const k in TOKENS) { const v = cs.getPropertyValue(TOKENS[k]).trim(); COL[k] = v || FALLBACK[k]; } },
    /** The Kessler task finished (and granted this much credit, or null when not known): the pop, then a fresh sky. */
    taskDone(credit) {
      if (!raf) return;
      const [x, y] = gooseAt();
      for (const p of PCS) if (!p.gone) { p.gone = true; p.fly = false; crumbs(p.x, p.y, COL.white, 3); }
      C = null; G.squat = T; sparkle(x + 30, y - 120, 16);
      tag(x + 30, y - 146, credit == null ? "Task finished" : `+${Number(credit).toLocaleString("en-US")} credit`, COL.ink, true);
      freshAt = T + 1.5;
    },
    /** For UI tests. */
    peek() { return { T, eaten: eaten(), total: TOTAL, want, level, running: !!raf, catching: !!C, tags: tags.map((t) => t.text) }; },
  };
}
return { createSky };
})();
