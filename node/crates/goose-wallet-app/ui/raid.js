'use strict';
// Ported 1 for 1 from the old wallet (wallet/wallet/ui/js/raid.js). What changed, and why:
//   - a classic script that sets GOOSE_RAID (the old file was an ES module); the mascot comes from GOOSE_MASCOT
//   - TOKENS names this wallet's colour tokens (the colours are the same)
//   - the sign by the science vault shows only what the wallet knows: what is held for this wallet, and the words
//     the page passes in (data.vault.note). It never prints a rule number.
//
// Mine: the campus raid. A paper diorama on one canvas: a research campus on an island, the mascot running
// laps around it with stolen equipment in his mouth, a crowd of tiny scientists chasing him.
//
// What is real and what is theatre:
//   - How much of the campus is eaten is the Kessler@Home task's progress (science.status progress). 0% is a fresh
//     campus, 100% is every bite taken; a new task brings a fresh campus. No progress known: no bite stays.
//   - He runs while this PC is mining and strolls while only Kessler is working. He stands still when both stop.
//   - Every block the chain finds: he stops, honks, the scientists scatter, and an egg goes to the science vault.
//   - The scientists, the crumbs, the papers and what he carries are theatre.
//
// Ground points are (u, v) around the island's centre, and v doubles as depth (bigger v is nearer).
// The mascot himself is drawn by mascot.js, which is the one file to replace when the mascot changes.

const GOOSE_RAID = (() => {
const { drawMascot, LOOT_KINDS, MASCOT } = GOOSE_MASCOT;
const TAU = Math.PI * 2;
const clamp = (x, a, b) => (x < a ? a : x > b ? b : x);
const mix = (a, b, t) => a + (b - a) * t;
const ease = (t) => { t = clamp(t, 0, 1); return t * t * (3 - 2 * t); };
const outBack = (t) => { t = clamp(t, 0, 1) - 1; return 1 + 2.70158 * t * t * t + 1.70158 * t * t; };
function ell(c, x, y, rx, ry, r) { c.beginPath(); c.ellipse(x, y, Math.max(0.01, rx), Math.max(0.01, ry), r || 0, 0, TAU); c.fill(); }
function rr(c, x, y, w, h, r) { c.beginPath(); c.moveTo(x + r, y); c.arcTo(x + w, y, x + w, y + h, r); c.arcTo(x + w, y + h, x, y + h, r); c.arcTo(x, y + h, x, y, r); c.arcTo(x, y, x + w, y, r); c.closePath(); c.fill(); }
function tri(c, a, b, d, e, f, h) { c.beginPath(); c.moveTo(a, b); c.lineTo(d, e); c.lineTo(f, h); c.closePath(); c.fill(); }
function ln(c, p) { c.beginPath(); for (let n = 0; n < p.length; n += 2) { if (n) c.lineTo(p[n], p[n + 1]); else c.moveTo(p[n], p[n + 1]); } c.stroke(); }

/* the page's tokens the scene uses, and the few colours only the scene has (sea, grass, paper shade) */
const TOKENS = { paper: "--paper", paper2: "--paper2", shadow: "--line", ink: "--ink", mute: "--mute", clay: "--clay", clayDk: "--clay-d",
                 mint: "--mint", mintDk: "--mint-d", yolk: "--yolk", yolkDk: "--yolk-d", white: "--white" };
const SCENE_ONLY = { sea: "#D5EBDD", seaSh: "#B3D6C4", grass: "#6FBBA4", shade: "#E6DCC8", server: "#44435A", ground: "rgba(47,127,108,0.38)" };
const FALLBACK = { paper: "#F6EAD7", paper2: "#EEDFC6", shadow: "#D9C6A8", ink: "#2B2A3A", mute: "#5E5A66", clay: "#E07A4F", clayDk: "#B9532B",
                   mint: "#7FC8B2", mintDk: "#2F7F6C", yolk: "#F4B728", yolkDk: "#C98A0C", white: "#FFFDF7" };
const SKIN = ["#F2C9A0", "#D9A066", "#8D5B3E", "#F7DDBE", "#B97A4E"];

const REF_W = 1340, REF_H = 700;                     // the scene is composed for 1340 x 700
const RX = 400, RY = 180, CLIFF = 50, PX = 300, PY = 128, OMEGA = 0.8;
const VAULT_SPOT = { u: -236, v: 120 };
/* what the page's cards must never cover: his path (and the crowd on it), the science vault and its sign */
const KEEP = [[VAULT_SPOT.u - 46, VAULT_SPOT.v], [VAULT_SPOT.u - 58 - 98, VAULT_SPOT.v - 42]];
for (let a = 0; a < 24; a++) KEEP.push([(PX + 48) * Math.cos(a / 24 * TAU), (PY + 14) * Math.sin(a / 24 * TAU)]);

function createRaid(canvas) {
  const g = canvas.getContext("2d");
  const COL = { ...FALLBACK, ...SCENE_ONLY };
  let HAIR = [COL.ink, COL.clayDk, COL.yolk, COL.mute, COL.ink];
  let raf = 0, shown = false, onScreen = true, level = "full", last = 0, T = 0, freeze = 0, shake = 0, shakeT = 9, honkT = -9;
  let W = 2, H = 2, K = 1, KC = 1, VW = REF_W, VH = REF_H, CX = 0, CY = -96, OY = 75, centre = 0, clear = null, sprK = 0, grain = null, seed = 11;
  let data = { ein: { running: false, progress: 0 }, hash: { on: false, rate: 0 }, vault: { total: 0, held: 0 }, unit: "GOOSE" };
  let first = true, wantBites = 0, pendingBlocks = 0, pendingShares = 0, waitedForFront = 0, laid = 0;
  const rnd = () => { seed = (seed * 16807) % 2147483647; return (seed - 1) / 2147483646; };

  /* ---------- the campus: each building is drawn once into its own sprite, and bites are cut out of the sprite ---------- */
  const B = [
    { id: "dish", u: -184, v: -4, w: 150, h: 150, sw: 34, spots: [[-44, -96, 18], [40, -52, 17], [34, -104, 16], [-30, -58, 14], [4, -112, 15], [52, -80, 13]], draw(c) {
      c.strokeStyle = COL.ink; c.lineWidth = 5; c.lineCap = "round"; c.lineJoin = "round";
      ln(c, [-24, 0, 0, -56, 24, 0]); ln(c, [0, -56, 0, -6]);
      c.fillStyle = COL.clayDk; rr(c, -30, -7, 60, 9, 3);
      c.save(); c.translate(2, -80); c.rotate(-0.55);
      c.fillStyle = COL.shade; ell(c, 0, 6, 54, 34);
      c.fillStyle = COL.white; ell(c, 0, 0, 54, 32);
      c.fillStyle = COL.shade; ell(c, 3, 3, 40, 21);
      c.strokeStyle = COL.ink; c.lineWidth = 4; ln(c, [0, 2, 0, -38]);
      c.fillStyle = COL.yolk; ell(c, 0, -40, 6, 6);
      c.restore();
    } },
    { id: "obs", u: -88, v: -58, w: 130, h: 140, sw: 50, spots: [[-44, -80, 19], [32, -92, 18], [48, -30, 16], [-50, -20, 15], [2, -102, 16], [-20, -48, 13]], draw(c) {
      c.fillStyle = COL.white; rr(c, -46, -52, 92, 52, 4);
      c.fillStyle = COL.shade; c.fillRect(18, -52, 28, 50);
      c.fillStyle = COL.clay; c.beginPath(); c.arc(0, -52, 48, Math.PI, 0); c.closePath(); c.fill();
      c.fillStyle = COL.clayDk; c.beginPath(); c.moveTo(0, -52); c.arc(0, -52, 48, -1.1, 0); c.closePath(); c.fill();
      c.save(); c.translate(0, -52); c.rotate(-0.5); c.fillStyle = COL.ink; c.fillRect(-7, -49, 14, 36); c.restore();
      c.strokeStyle = COL.ink; c.lineWidth = 9; c.lineCap = "round"; ln(c, [-14, -76, -36, -112]);
      c.fillStyle = COL.yolk; ell(c, -38, -115, 6, 6);
      c.fillStyle = COL.ink; c.fillRect(-48, -56, 96, 5); rr(c, -9, -28, 18, 28, 8);
    } },
    { id: "rocket", u: 8, v: -72, w: 140, h: 186, sw: 52, spots: [[-18, -120, 15], [20, -84, 14], [-22, -50, 14], [4, -166, 14], [20, -30, 13], [-16, -92, 12]], draw(c) {
      c.fillStyle = COL.paper2; rr(c, -54, -9, 108, 11, 4);
      c.strokeStyle = COL.ink; c.lineWidth = 4; c.lineCap = "round";
      ln(c, [38, -8, 38, -132]); ln(c, [52, -8, 52, -132]);
      for (let y = -18; y > -120; y -= 24) ln(c, [38, y, 52, y - 24]);
      ln(c, [38, -100, 16, -100]); ln(c, [38, -54, 16, -54]);
      c.fillStyle = COL.clayDk; tri(c, -16, -46, -36, -8, -16, -10); tri(c, 16, -46, 36, -8, 16, -10);
      c.fillStyle = COL.ink; c.beginPath(); c.moveTo(-10, -12); c.lineTo(10, -12); c.lineTo(14, -2); c.lineTo(-14, -2); c.closePath(); c.fill();
      c.fillStyle = COL.white; rr(c, -18, -140, 36, 130, 16);
      c.fillStyle = COL.shade; rr(c, 5, -128, 13, 112, 6);
      c.fillStyle = COL.clay; c.beginPath(); c.moveTo(-18, -122); c.quadraticCurveTo(-16, -160, 0, -174); c.quadraticCurveTo(16, -160, 18, -122); c.closePath(); c.fill();
      c.fillStyle = COL.ink; c.fillRect(-18, -66, 36, 7); ell(c, 0, -98, 10, 10);
      c.fillStyle = COL.mint; ell(c, 0, -98, 6.5, 6.5);
    } },
    { id: "lab", u: 130, v: -44, w: 170, h: 130, sw: 70, spots: [[-64, -64, 20], [60, -70, 18], [0, -78, 17], [-66, -14, 15], [62, -22, 15], [-22, -40, 13]], draw(c) {
      c.fillStyle = COL.clayDk; c.fillRect(-48, -108, 16, 34); c.fillStyle = COL.ink; c.fillRect(-51, -112, 22, 6);
      c.fillStyle = COL.yolk; rr(c, 8, -100, 42, 22, 10); c.fillStyle = COL.ink; c.fillRect(16, -80, 4, 6); c.fillRect(38, -80, 4, 6);
      c.fillStyle = COL.white; c.fillRect(-64, -70, 128, 70);
      c.fillStyle = COL.shade; c.fillRect(32, -70, 32, 70);
      c.fillStyle = COL.ink; rr(c, -69, -77, 138, 9, 3);
      c.fillStyle = COL.mint; for (let r = 0; r < 2; r++) for (let q = 0; q < 4; q++) c.fillRect(-54 + q * 21, -58 + r * 24, 13, 14);
      c.fillStyle = COL.clay; rr(c, 39, -28, 18, 28, 3);
      c.fillStyle = COL.mintDk; c.fillRect(39, -58, 18, 12);
    } },
    { id: "mast", u: 216, v: 8, w: 70, h: 140, sw: 20, spots: [], draw(c) {
      c.strokeStyle = COL.ink; c.lineWidth = 4; c.lineCap = "round"; c.lineJoin = "round";
      ln(c, [0, 0, 0, -122]); ln(c, [-22, 0, 0, -72, 22, 0]); ln(c, [-12, -42, 12, -42]); ln(c, [-15, -98, 15, -98]); ln(c, [-9, -110, 9, -110]);
    } },
    { id: "ring", u: -58, v: 46, w: 180, h: 74, sw: 74, spots: [[-64, -28, 17], [60, -32, 16], [0, -50, 15], [-32, -2, 14], [36, 0, 14], [2, 4, 12]], draw(c) {
      c.fillStyle = COL.mintDk; rr(c, -14, -64, 28, 22, 4); c.fillStyle = COL.yolk; c.fillRect(-8, -58, 6, 6);
      c.lineWidth = 18; c.strokeStyle = COL.yolkDk; c.beginPath(); c.ellipse(0, -19, 66, 25, 0, 0, TAU); c.stroke();
      c.strokeStyle = COL.yolk; c.beginPath(); c.ellipse(0, -24, 66, 25, 0, 0, TAU); c.stroke();
      c.strokeStyle = COL.ink; c.setLineDash([7, 30]); c.beginPath(); c.ellipse(0, -24, 66, 25, 0, 0, TAU); c.stroke(); c.setLineDash([]);
    } },
    { id: "srv", u: 86, v: 48, w: 120, h: 84, sw: 50, spots: [[-44, -52, 17], [42, -58, 16], [0, -64, 14], [-46, -10, 13], [46, -12, 13], [10, -30, 11]], draw(c) {
      c.fillStyle = COL.ink; rr(c, -44, -56, 88, 56, 5);
      c.fillStyle = COL.server; c.fillRect(22, -52, 22, 50);
      c.fillStyle = COL.clay; rr(c, -49, -64, 98, 11, 4);
      for (let r = 0; r < 3; r++) for (let q = 0; q < 5; q++) { c.fillStyle = (r * 5 + q) % 4 === 1 ? COL.yolk : COL.mint; c.fillRect(-36 + q * 11, -44 + r * 13, 6, 4); }
    } },
  ];
  B.forEach((b) => { b.n = 0; b.pop = -9; b.jig = -9; b.spr = null; });
  const EDIBLE = B.filter((b) => b.spots.length), TOTAL = EDIBLE.reduce((n, b) => n + b.spots.length, 0);
  const eaten = () => EDIBLE.reduce((n, b) => n + b.n, 0);

  function scallop(c, x, y, r) { c.beginPath(); c.arc(x, y, r, 0, TAU); c.fill(); for (let k = 0; k < 7; k++) { const a = k / 7 * TAU + x; c.beginPath(); c.arc(x + Math.cos(a) * r * 0.86, y + Math.sin(a) * r * 0.86, r * 0.36, 0, TAU); c.fill(); } }
  function renderB(b) {
    if (!b.spr) b.spr = document.createElement("canvas");
    b.spr.width = Math.max(1, Math.ceil(b.w * K)); b.spr.height = Math.max(1, Math.ceil((b.h + 16) * K));
    const c = b.spr.getContext("2d"); c.setTransform(K, 0, 0, K, b.w / 2 * K, b.h * K);
    b.draw(c);
    for (let i = 0; i < b.n; i++) {
      const s = b.spots[i];
      c.globalCompositeOperation = "source-atop"; c.fillStyle = "rgba(43,42,58,0.3)"; scallop(c, s[0], s[1], s[2] * 0.82 + 3.5);
      c.globalCompositeOperation = "destination-out"; c.fillStyle = "#000"; scallop(c, s[0], s[1], s[2] * 0.82);
    }
    c.globalCompositeOperation = "source-over";
  }
  function drawB(b) {
    const x = CX + b.u, y = CY + b.v, age = T - b.pop, j = Math.max(0, 1 - (T - b.jig) / 0.45), wob = Math.sin((T - b.jig) * 42) * 0.07 * j;
    let s = 1, dy = 0;
    if (age < 0.5) { s = outBack(age / 0.5); dy = -(1 - ease(age / 0.5)) * 70; }
    g.fillStyle = COL.ground; ell(g, x + 7, y + 2, b.sw * s, b.sw * 0.27 * s);
    g.save(); g.translate(x, y + dy); g.scale(s * (1 + wob), s * (1 - wob)); g.drawImage(b.spr, -b.w / 2, -b.h, b.w, b.h + 16);
    if (b.id === "lab" && b.n < 4) { for (let n = 0; n < 3; n++) { const p = ((T * 0.42 + n / 3) % 1); g.globalAlpha = 0.9 * (1 - p); g.fillStyle = COL.white; ell(g, -40 + Math.sin(p * 5 + n) * 6 + p * 16, -118 - p * 58, 6 + p * 9, 6 + p * 9); } g.globalAlpha = 1; }
    if (b.id === "mast") { const on = (T * 1.5) % 1 < 0.5; g.fillStyle = on ? COL.clay : COL.ink; ell(g, 0, -126, on ? 8 : 5, on ? 8 : 5); if (on) { g.globalAlpha = 0.28; ell(g, 0, -126, 15, 15); g.globalAlpha = 1; } }
    if (b.id === "dish") { g.strokeStyle = COL.white; g.lineWidth = 3; g.lineCap = "round"; for (let n = 0; n < 3; n++) { const q2 = ((T * 0.7 + n / 3) % 1); g.globalAlpha = 1 - q2; g.beginPath(); g.arc(-18, -112, 14 + q2 * 34, -2.5, -1.25); g.stroke(); } g.globalAlpha = 1; }
    g.restore();
  }

  /* ---------- the mascot's state (js/mascot.js draws him from it) ---------- */
  const G = { ang: Math.PI / 2 + 3.0, sp: 0, u: 0, v: 0, face: 1, fs: 1, ph: 0, rear: 0, honk: 0, open: 0, item: 1, has: true, lagK: 1, bite: null, biteK: 0, squat: -9, head: { x: 0, y: 0 } };
  function drawGoose() {
    const sqT = T - G.squat;
    G.head = drawMascot(g, CX + G.u, CY + G.v, {
      T, size: 1, dir: G.face, face: G.fs, run: G.sp, stride: G.ph, rear: G.rear, honk: G.honk, open: G.open,
      squat: Math.max(0, 1 - sqT / 0.4), squatT: sqT, bite: G.bite ? { x: G.bite.x, y: G.bite.y, k: G.biteK } : null, loot: G.has ? G.item : -1,
    }, COL);
  }

  /* ---------- the crowd ---------- */
  const sci = [], q = [0, 0, 0];
  function crowd() {
    const n = level === "full" ? 28 : 16;
    while (sci.length < n) { const i = sci.length; sci.push({ lag: 0.3 + i * 0.033 + rnd() * 0.02, off: (rnd() - 0.5) * 0.2, sk: SKIN[i % 5], hair: (i * 3 + 1) % 5, prop: i % 4, ph: rnd() * TAU, b: 0, x: 0, y: 0, z: 0, vx: 0, vy: 0, vz: 0, rot: 0, vr: 0, landed: true, landT: 0, daze: 0, px: 0, py: 0, face: 1 }); }
    sci.length = n;
  }
  function slot(s) { const th = G.ang + s.lag * G.lagK; q[0] = PX * (1 + s.off) * Math.cos(th); q[1] = PY * (1 + s.off) * Math.sin(th); q[2] = Math.sin(th) >= 0 ? 1 : -1; }
  function scatter() {
    for (const s of sci) {
      const dx = s.px - G.u, dy = (s.py - G.v) * 2, d = Math.sqrt(dx * dx + dy * dy) + 1, k = clamp(1.5 - d / 300, 0.3, 1.25), sp = (240 + rnd() * 380) * k;
      s.x = s.px; s.y = s.py; s.z = 0; s.vx = dx / d * sp + (rnd() - 0.5) * 120; s.vy = dy / d * sp * 0.45 + (rnd() - 0.5) * 70; s.vz = (400 + rnd() * 460) * k; s.vr = (rnd() - 0.5) * 24; s.b = 1; s.landed = false; s.daze = 0.5 + rnd() * 1.0;
    }
  }
  function drawSci(s) {
    const x = CX + s.px, y = CY + s.py, run = s.b > 0 ? (s.landed ? 0.35 : 0) : Math.max(0.22, G.sp), p = T * 17 + s.ph, hop = -Math.abs(Math.sin(p)) * 2.6 * run, wv = Math.sin(p * 0.7) * 3;
    if (s.z < 70) { g.fillStyle = COL.ground; ell(g, x, y + 1, 8, 2.6); }
    g.save(); g.translate(x, y - s.z - 15); g.rotate(s.rot); g.scale(s.face, 1); g.translate(0, 15);
    g.strokeStyle = COL.ink; g.lineWidth = 2.8; g.lineCap = "round";
    ln(g, [-2, -10 + hop, -2 + 5 * Math.sin(p) * run, 0]); ln(g, [2, -10 + hop, 2 - 5 * Math.sin(p) * run, 0]);
    g.fillStyle = COL.white; rr(g, -6.5, -25 + hop, 13, 17, 5);
    g.strokeStyle = COL.white; g.lineWidth = 3; ln(g, [5, -21 + hop, 10, -31 + hop + wv]); ln(g, [-5, -21 + hop, -9, -30 + hop - wv]);
    if (s.prop === 1) { g.fillStyle = COL.yolk; g.fillRect(7, -40 + hop + wv, 7, 9); }
    else if (s.prop === 2) { g.strokeStyle = COL.ink; g.lineWidth = 1.8; ln(g, [10, -31 + hop + wv, 19, -44 + hop + wv]); g.beginPath(); g.arc(22, -49 + hop + wv, 6, 0, TAU); g.stroke(); }
    else if (s.prop === 3) { g.fillStyle = COL.clay; ell(g, 11, -34 + hop + wv, 3.8, 3.8); }
    g.fillStyle = s.sk; ell(g, 0.5, -30 + hop, 5.6, 5.6);
    g.fillStyle = HAIR[s.hair]; g.beginPath(); g.arc(0.5, -31 + hop, 5.9, Math.PI * 1.02, TAU * 0.99); g.closePath(); g.fill();
    g.restore();
  }

  /* ---------- loose bits: paper, crumbs, dust, tags, the egg, the science vault ---------- */
  const P = [], tags = [], burst = { x: 0, y: 0, hx: 0, hy: 0, gx: 0, gy: 0 };
  let egg = null, vaultKick = -9, dustT = 0, paperT = 0;
  function paper(x, y, n, pow) { for (let i = 0; i < n; i++) { const a = rnd() * TAU, s = pow * (0.3 + rnd()); P.push({ k: 0, x, y, vx: Math.cos(a) * s, vy: Math.sin(a) * s * 0.6 - pow * 0.7, rot: rnd() * TAU, vr: (rnd() - 0.5) * 14, col: [COL.white, COL.white, COL.yolk, COL.clay, COL.paper2][i % 5], life: 1.5 + rnd() * 1.7, fl: rnd() * TAU }); } }
  function crumbs(x, y, col, n) { for (let i = 0; i < n; i++) P.push({ k: 1, x, y, vx: (rnd() - 0.5) * 280, vy: -90 - rnd() * 230, col: i % 3 ? col : COL.ink, life: 0.6 + rnd() * 0.4, r: 2 + rnd() * 3.5 }); }
  function puff(x, y, r) { P.push({ k: 2, x, y, vx: (rnd() - 0.5) * 30, vy: -12 - rnd() * 16, r, life: 0.5, max: 0.5 }); }
  // drawn, not on the page: the words come from the language pack (lang/i18n.js); amounts stay as they are
  const TR = s => (window.GOOSE_I18N ? window.GOOSE_I18N.t(s) : s);
  function tag(x, y, text, col) { tags.push({ x, y, text: TR(text), t0: T, col: col || COL.ink }); }
  function eggShape(x, y, s) { g.fillStyle = COL.yolkDk; ell(g, x, y, 9.5 * s, 12 * s); g.fillStyle = COL.yolk; ell(g, x - 1.2 * s, y - 1.4 * s, 8.4 * s, 10.8 * s); g.fillStyle = COL.white; ell(g, x - 3.4 * s, y - 5 * s, 2 * s, 3.2 * s, 0.5); }
  function drawEgg() { const p = clamp((T - egg.t) / 1.05, 0, 1), x = mix(egg.x, VAULT_SPOT.u, p), y = mix(egg.y, VAULT_SPOT.v - 8, p), z = Math.abs(Math.sin(p * Math.PI * 3)) * 40 * (1 - p * 0.55) + 10 * p; g.fillStyle = COL.ground; ell(g, CX + x, CY + y + 1, 8, 2.6); eggShape(CX + x, CY + y - z - 10, outBack(p * 6)); }
  function vaultLines() {
    const v = data.vault || {}, n = (x, d) => Number(x || 0).toLocaleString("en-US", { minimumFractionDigits: d, maximumFractionDigits: d });
    const top = v.total > 0 ? `${TR("Science vault").toUpperCase()} · ${n(v.total, 2)} ${data.unit}` : TR("The science vault").toUpperCase();
    const note = TR(String(v.note || "released after its hold"));
    const sub = v.held > 0 ? `${TR("yours:")} ${n(v.held, 2)} · ${note}` : note;
    return [top, sub];
  }
  function drawVault() {
    const x = CX + VAULT_SPOT.u, y = CY + VAULT_SPOT.v, kk = Math.max(0, 1 - (T - vaultKick) / 0.5), sq = 1 + 0.2 * kk * Math.sin((T - vaultKick) * 30);
    const eggs = (data.vault && (data.vault.total > 0 || data.vault.held > 0)) ? 5 : Math.min(5, laid);
    g.fillStyle = COL.ground; ell(g, x + 4, y + 3, 42, 10);
    g.fillStyle = COL.clayDk; ell(g, x, y - 10, 38 * sq, 8);
    for (let i = 0; i < eggs; i++) eggShape(x - 22 + i * 11, y - 18 - (i % 2) * 5 - (i === 2 ? 6 * kk : 0), 0.92);
    g.fillStyle = COL.clay; g.beginPath(); g.ellipse(x, y - 10, 38 * sq, 20 / sq, 0, 0, Math.PI); g.closePath(); g.fill();
    g.strokeStyle = COL.clayDk; g.lineWidth = 2.6; g.lineCap = "round"; ln(g, [x - 34, y - 6, x - 46, y - 14]); ln(g, [x + 30, y - 4, x + 45, y - 12]); ln(g, [x - 16, y + 2, x - 2, y + 6]); ln(g, [x + 8, y + 3, x + 22, y - 1]);
    // the sign beside it
    const [top, sub] = vaultLines();
    g.font = '500 10.5px "DM Mono", Consolas, monospace'; const w1 = g.measureText(top).width;
    g.font = '400 9.5px "DM Mono", Consolas, monospace'; const w2 = g.measureText(sub).width;
    const sw = Math.max(114, Math.ceil(Math.max(w1, w2)) + 22), sx = x - 58 - sw / 2;
    g.strokeStyle = COL.ink; g.lineWidth = 3; ln(g, [x - 58, y + 2, x - 58, y - 44]);
    g.fillStyle = COL.shadow; rr(g, sx + 3, y - 71, sw, 34, 6); g.fillStyle = COL.white; rr(g, sx, y - 74, sw, 34, 6);
    g.textAlign = "center"; g.textBaseline = "middle";
    g.fillStyle = COL.ink; g.font = '500 10.5px "DM Mono", Consolas, monospace'; g.fillText(top, x - 58, y - 63);
    g.fillStyle = COL.mute; g.font = '400 9.5px "DM Mono", Consolas, monospace'; g.fillText(sub, x - 58, y - 50);
  }

  /* ---------- what happens ---------- */
  const ev = { t0: -1, honked: false, laid: false, grabbed: false };
  let nextNibble = 1.2, lastReal = 0;
  /** Reach for a building. real: take a bite that stays (the task moved on). Otherwise it is only a nibble. */
  function chomp(real, force) {
    let best = null, bd = 1e9;
    for (const b of EDIBLE) {
      if (real && b.n >= b.spots.length) continue;
      if (!force && b.v > G.v - 6) continue;
      const d = Math.abs(b.u - G.u) + Math.abs(b.v - G.v) * 2; if (d < bd) { bd = d; best = b; }
    }
    if (!best || (!force && bd > 330)) return false;
    const s = best.spots[real ? best.n : Math.floor(rnd() * Math.max(1, best.n || best.spots.length)) % best.spots.length];
    G.bite = { t: T, b: best, x: CX + best.u + s[0], y: CY + best.v + s[1], done: false, real };
    return true;
  }
  function freshCampus(quiet) {
    for (const b of EDIBLE) { b.n = 0; b.pop = quiet ? -9 : T; renderB(b); if (!quiet) for (let i = 0; i < 4; i++) puff(CX + b.u + (rnd() - 0.5) * b.w * 0.7, CY + b.v - rnd() * 30, 8 + rnd() * 8); }
    if (!quiet) tag(CX, CY - 150, "fresh task", COL.mintDk);
  }
  /** Bring the campus in line with the task's progress. quiet: no animation (first paint, or motion is off). */
  function syncBites(quiet) {
    const target = Math.round(clamp(data.ein.progress || 0, 0, 1) * TOTAL);
    if (target < eaten()) freshCampus(quiet);
    wantBites = target;
    const behind = wantBites - eaten();
    if (quiet || behind > 6) {             // too far behind to act out: catch up at once, spread over the buildings
      let left = quiet ? behind : behind - 3, i = 0, guard = 0;
      while (left > 0 && guard++ < 400) { const b = EDIBLE[i++ % EDIBLE.length]; if (b.n < b.spots.length) { b.n++; left--; } }
      EDIBLE.forEach(renderB);
    }
  }
  function step(dt) {
    const hashing = !!data.hash.on, science = !!data.ein.running, sn = Math.sin(G.ang), cs = Math.cos(G.ang);
    let e = ev.t0 >= 0 ? T - ev.t0 : -1;
    crowd();
    // a block: wait until he is at the front of the island (or start at once if he is standing around)
    if (ev.t0 < 0 && pendingBlocks > 0) {
      waitedForFront += dt;
      if ((sn > 0.86 && cs > -0.3 && cs < 0.1) || G.sp < 0.15 || waitedForFront > 9) { ev.t0 = T; ev.honked = ev.laid = ev.grabbed = false; e = 0; waitedForFront = 0; pendingBlocks--; }
    }
    const cruise = hashing ? 1 : science ? 0.36 : 0, target = e >= 0 ? (e < 3.05 ? 0 : cruise) : cruise;
    G.sp += (target - G.sp) * Math.min(1, dt * (target > G.sp ? 3.2 : 9));
    G.ang -= OMEGA * G.sp * dt;
    G.ph += dt * 19 * G.sp;
    G.u = PX * Math.cos(G.ang); G.v = PY * Math.sin(G.ang);
    const travel = Math.sin(G.ang) >= 0 ? 1 : -1;
    G.face = (e >= 0.3 && e < 1.85) ? -travel : travel;
    G.fs += (G.face - G.fs) * Math.min(1, dt * 16);
    G.lagK += (((e >= 0.1 && e < 1.0) || !hashing ? 0.42 : 1) - G.lagK) * Math.min(1, dt * 3.4);
    G.rear += ((e >= 0.62 && e < 1.0 ? 1 : 0) - G.rear) * Math.min(1, dt * 12);
    const hk = e >= 1.0 && e < 1.72 ? 1 : 0; G.honk += (hk - G.honk) * Math.min(1, dt * (hk ? 40 : 7));
    if (e >= 1.0 && !ev.honked) {
      ev.honked = true; honkT = T; scatter();
      if (level === "full") { freeze = 0.1; shake = 1.3; shakeT = 0; }
      const hx = CX + G.u + G.face * 74, hy = CY + G.v - 122;
      burst.x = hx + G.face * 205; burst.y = hy - 64; burst.hx = hx + G.face * 30; burst.hy = hy + 4; burst.gx = CX + G.u; burst.gy = CY + G.v;
      paper(hx + G.face * 110, hy + 50, level === "full" ? 70 : 30, 430); if (G.has) { G.has = false; crumbs(hx, hy, COL.yolk, 8); }
      for (const b of B) b.jig = T;
    }
    if (e >= 2.1 && !ev.laid) { ev.laid = true; G.squat = T; egg = { t: T, x: G.u - travel * 46, y: G.v + 3 }; puff(CX + egg.x, CY + egg.y - 6, 7); }
    if (egg && T - egg.t >= 1.05) { egg = null; laid++; vaultKick = T; }
    if (e >= 2.72 && !ev.grabbed) { ev.grabbed = true; chomp(eaten() < wantBites, true); }
    if (e >= 3.4) { ev.t0 = -1; nextNibble = T + 0.8; }
    // between blocks: real bites while the task moves on, nibbles while mining
    if (ev.t0 < 0 && !G.bite && T >= nextNibble) {
      const owed = eaten() < wantBites && science;
      if (owed) nextNibble = T + (chomp(true, T - lastReal > 7) ? 0.9 + rnd() * 0.9 : 0.25);
      else if (hashing) nextNibble = T + (chomp(false, false) ? 0.9 + rnd() * 0.9 : 0.25);
      else nextNibble = T + 0.5;
    }
    G.open = G.honk;
    if (G.bite) {
      const bt = T - G.bite.t;
      G.biteK = bt < 0.13 ? ease(bt / 0.13) : bt < 0.2 ? 1 : 1 - ease((bt - 0.2) / 0.28);
      G.open = Math.max(G.open, bt < 0.11 ? bt / 0.11 : bt < 0.15 ? 1 - (bt - 0.11) / 0.04 : 0);
      if (bt >= 0.13 && !G.bite.done) {
        const bb = G.bite.b, crumb = bb.id === "srv" ? COL.mint : bb.id === "ring" ? COL.yolk : COL.white; G.bite.done = true; bb.jig = T;
        if (G.bite.real && bb.n < bb.spots.length) { bb.n++; renderB(bb); lastReal = T; crumbs(G.bite.x, G.bite.y, crumb, 9); }
        else crumbs(G.bite.x, G.bite.y, crumb, 4);
        if (pendingShares > 0) { tag(G.bite.x, G.bite.y - 20, `+${pendingShares} share${pendingShares === 1 ? "" : "s"}`, COL.ink); pendingShares = 0; }
        G.item = (G.item + 1) % LOOT_KINDS; G.has = true;
      }
      if (bt > 0.5) { G.bite = null; G.biteK = 0; }
    }
    dustT -= dt; if (G.sp > 0.5 && dustT <= 0) { dustT = 0.1; puff(CX + G.u - travel * 28, CY + G.v - 3, 4 + rnd() * 4); }
    paperT -= dt; if (G.sp > 0.5 && paperT <= 0 && sci.length && level === "full") { paperT = 0.35; const rs = sci[Math.floor(rnd() * sci.length)]; if (rs.b === 0) P.push({ k: 0, x: CX + rs.px, y: CY + rs.py - 34, vx: (rnd() - 0.5) * 60, vy: -90 - rnd() * 60, rot: rnd() * TAU, vr: (rnd() - 0.5) * 12, col: COL.white, life: 1.3, fl: rnd() * TAU }); }
    for (const s of sci) {
      slot(s);
      if (s.b > 0) {
        if (!s.landed) {
          s.x += s.vx * dt; s.y += s.vy * dt; s.z += s.vz * dt; s.vz -= 1500 * dt; s.rot += s.vr * dt; s.vx *= 1 - 1.2 * dt; s.vy *= 1 - 1.2 * dt;
          const e2 = (s.x / (RX - 14)) * (s.x / (RX - 14)) + (s.y / (RY - 10)) * (s.y / (RY - 10)); if (e2 > 1) { const e1 = Math.sqrt(e2); s.x /= e1; s.y /= e1; s.vx *= -0.3; s.vy *= -0.3; }
          if (s.z <= 0 && s.vz < 0) { s.z = 0; s.landed = true; s.landT = T; s.rot = (s.vr > 0 ? 1 : -1) * Math.PI / 2; puff(CX + s.x, CY + s.y - 3, 5); }
        } else if (T - s.landT > s.daze) { s.rot *= Math.max(0, 1 - dt * 9); s.b = Math.max(0, s.b - dt / 1.2); }
        const kb = ease(s.b); s.px = mix(q[0], s.x, kb); s.py = mix(q[1], s.y, kb); if (s.landed && T - s.landT > s.daze) s.face = q[0] - s.x >= 0 ? 1 : -1;
        if (s.b === 0) s.rot = 0;
      } else { s.px = q[0]; s.py = q[1]; s.face = q[2]; s.z = 0; s.rot = 0; }
    }
    for (let i = P.length - 1; i >= 0; i--) {
      const p = P[i]; p.life -= dt; if (p.life <= 0) { P.splice(i, 1); continue; } p.x += p.vx * dt; p.y += p.vy * dt;
      if (p.k === 0) { p.vy = Math.min(95, p.vy + 260 * dt); p.vx *= 1 - 1.4 * dt; p.x += Math.sin(T * 5 + p.fl) * 40 * dt; p.rot += p.vr * dt; } else if (p.k === 1) p.vy += 700 * dt;
    }
    for (let i = tags.length - 1; i >= 0; i--) if (T - tags[i].t0 > 1.4) tags.splice(i, 1);
    for (const c of clouds) { c.x += c.sp * dt * (hashing ? 1 : 0.3); if (c.x > VW / 2 + 160) c.x = -VW / 2 - 160; }
  }

  /* ---------- drawing ---------- */
  const clouds = [{ x: -150, y: -338, s: 1, sp: 6 }, { x: 330, y: -238, s: 0.8, sp: 8 }, { x: -590, y: -150, s: 0.7, sp: 10 }, { x: 600, y: -92, s: 0.9, sp: 12 }], L = [];
  function cloud(x, y, s) { g.fillStyle = COL.shadow; rr(g, x - 60 * s + 5, y - 14 * s + 6, 120 * s, 28 * s, 14 * s); rr(g, x - 30 * s + 5, y - 34 * s + 6, 70 * s, 34 * s, 17 * s); g.fillStyle = COL.white; rr(g, x - 60 * s, y - 14 * s, 120 * s, 28 * s, 14 * s); rr(g, x - 30 * s, y - 34 * s, 70 * s, 34 * s, 17 * s); }
  function star(ox, oy, col) { g.fillStyle = col; g.beginPath(); for (let k = 0; k < 28; k++) { const a = k / 28 * TAU, r = k % 2 ? 122 : 170 + 16 * Math.sin(k * 5.1); if (k) g.lineTo(ox + Math.cos(a) * r * 1.22, oy + Math.sin(a) * r * 0.7); else g.moveTo(ox + Math.cos(a) * r * 1.22, oy + Math.sin(a) * r * 0.7); } g.closePath(); g.fill(); }
  function honkBurst() {
    const t = T - honkT; if (t < 0 || t > 1.02) return;
    const s = t < 0.16 ? outBack(t / 0.16) : t > 0.8 ? 1 - ease((t - 0.8) / 0.22) : 1 + 0.03 * Math.sin(t * 40), dx = burst.hx - burst.x, dy = burst.hy - burst.y;
    g.save(); g.translate(burst.x, burst.y); g.scale(s, s);
    g.fillStyle = COL.clayDk; tri(g, dx * 0.15 + 8, dy * 0.15 - 30 + 9, dx + 8, dy + 9, dx * 0.15 + 8, dy * 0.15 + 40 + 9);
    g.rotate(-0.07); star(8, 10, COL.clayDk); g.rotate(0.07);
    g.fillStyle = COL.yolk; tri(g, dx * 0.15, dy * 0.15 - 30, dx, dy, dx * 0.15, dy * 0.15 + 40);
    g.rotate(-0.07 + 0.015 * Math.sin(t * 50)); star(0, 0, COL.yolk);
    g.fillStyle = COL.ink; g.font = '800 96px "Bricolage Grotesque", "Segoe UI", system-ui, sans-serif'; g.textAlign = "center"; g.textBaseline = "middle"; g.fillText(TR(MASCOT.shout), 0, 6);
    g.restore();
  }
  function draw() {
    const top = -VH / 2 - OY, bottom = VH / 2 - OY;
    g.setTransform(1, 0, 0, 1, 0, 0); g.fillStyle = COL.paper; g.fillRect(0, 0, W, H);
    const sk = shake * Math.exp(-shakeT * 7), shx = sk * 11 * Math.sin(shakeT * 97), shy = sk * 11 * Math.cos(shakeT * 83);
    g.setTransform(K, 0, 0, K, W / 2 + shx * K, H / 2 + (OY + shy) * K);
    // sky: the sun and the clouds
    const sunX = Math.max(-VW / 2 + 120, CX - 436), sunY = Math.max(top + 96, -256);
    g.fillStyle = "rgba(244,183,40,0.24)"; ell(g, sunX, sunY, 86 + 4 * Math.sin(T * 1.3), 86 + 4 * Math.sin(T * 1.3)); g.fillStyle = COL.yolk; ell(g, sunX, sunY, 58, 58);
    const cloudLift = Math.max(0, top + 60 + 338);              // keep the highest cloud inside a short canvas
    for (const c of clouds) cloud(c.x + (T - honkT < 0.5 && T - honkT >= 0 ? Math.sin((T - honkT) * 40) * 5 : 0), c.y + cloudLift * (c.y / -338), c.s);
    // the paper sea
    g.fillStyle = COL.sea; g.beginPath(); g.moveTo(-VW / 2 - 60, bottom + 20); g.lineTo(-VW / 2 - 60, -58);
    for (let x = -VW / 2 - 60; x < VW / 2 + 60; x += 56) g.quadraticCurveTo(x + 28, -70, x + 56, -58);
    g.lineTo(VW / 2 + 80, bottom + 20); g.closePath(); g.fill();
    g.strokeStyle = COL.white; g.lineWidth = 3; g.lineCap = "round";
    for (let n = 0; n < 22; n++) { const wx = ((n * 173.3 + Math.sin(T * 0.5 + n) * 8) % VW) - VW / 2, wy = -22 + (n * 97 % 330); g.beginPath(); g.arc(wx, wy, 12, Math.PI * 0.18, Math.PI * 0.82); g.stroke(); }
    // the island
    g.fillStyle = COL.seaSh; ell(g, CX + 16, CY + CLIFF + 28, RX * 1.03, RY * 1.02);
    g.fillStyle = COL.clayDk; ell(g, CX, CY + CLIFF, RX, RY); g.fillRect(CX - RX, CY, RX * 2, CLIFF);
    g.fillStyle = COL.clay; ell(g, CX, CY + CLIFF - 17, RX, RY); g.fillRect(CX - RX, CY, RX * 2, CLIFF - 17);
    g.fillStyle = COL.mint; ell(g, CX, CY, RX, RY);
    g.fillStyle = COL.grass; ell(g, CX - 262, CY - 66, 64, 20); ell(g, CX + 300, CY + 52, 52, 17); ell(g, CX + 40, CY + 156, 96, 13); ell(g, CX + 240, CY - 96, 70, 18); ell(g, CX + 10, CY - 6, 150, 40);
    g.save(); g.translate(CX, CY); g.scale(1, PY / PX); g.strokeStyle = COL.paper2; g.lineWidth = 52; g.beginPath(); g.arc(0, 0, PX, 0, TAU); g.stroke();
    g.strokeStyle = COL.white; g.lineWidth = 3.4; g.setLineDash([16, 24]); g.beginPath(); g.arc(0, 0, PX, 0, TAU); g.stroke(); g.setLineDash([]); g.restore();
    const ht = T - honkT; if (ht >= 0 && ht < 0.6) { g.save(); g.beginPath(); g.ellipse(CX, CY, RX, RY, 0, 0, TAU); g.clip(); g.strokeStyle = COL.white; g.globalAlpha = 1 - ht / 0.6; g.lineWidth = 12 * (1 - ht / 0.6) + 2; g.beginPath(); g.ellipse(burst.gx, burst.gy, 40 + ht * 900, (40 + ht * 900) * 0.43, 0, 0, TAU); g.stroke(); g.restore(); }
    // everything that stands on the island, back to front
    L.length = 0;
    for (const b of B) L.push({ v: b.v, f: drawB, o: b });
    for (const s of sci) L.push({ v: s.py, f: drawSci, o: s });
    L.push({ v: G.v + 0.5, f: drawGoose, o: null }); L.push({ v: VAULT_SPOT.v, f: drawVault, o: null });
    if (egg) L.push({ v: VAULT_SPOT.v + 1, f: drawEgg, o: null });
    L.sort((a, b) => a.v - b.v);
    for (const it of L) it.f(it.o);
    // loose bits
    for (const p of P) {
      if (p.k === 0) { g.save(); g.translate(p.x, p.y); g.rotate(p.rot); g.scale(1, Math.cos(T * 7 + p.fl)); g.globalAlpha = Math.min(1, p.life * 2); g.fillStyle = p.col; g.fillRect(-5, -6.5, 10, 13); g.restore(); }
      else if (p.k === 1) { g.fillStyle = p.col; g.fillRect(p.x - p.r, p.y - p.r, p.r * 2, p.r * 2); }
      else { const a = p.life / p.max; g.globalAlpha = a * 0.9; g.fillStyle = COL.paper; ell(g, p.x, p.y, p.r * (2 - a), p.r * (2 - a) * 0.7); g.globalAlpha = 1; }
    }
    g.font = '500 11.5px "DM Mono", Consolas, monospace'; g.textAlign = "center"; g.textBaseline = "middle";
    for (const tg of tags) { const tt = T - tg.t0, tw = g.measureText(tg.text).width + 16, ty = tg.y - 30 * ease(tt / 0.5), ts = outBack(tt / 0.18); g.globalAlpha = tt > 1.1 ? Math.max(0, 1 - (tt - 1.1) / 0.3) : 1; g.save(); g.translate(tg.x, ty); g.scale(ts, ts); g.fillStyle = COL.shadow; rr(g, -tw / 2 + 2, -9, tw, 22, 7); g.fillStyle = COL.white; rr(g, -tw / 2, -11, tw, 22, 7); g.fillStyle = tg.col; g.fillText(tg.text, 0, 0.5); g.restore(); g.globalAlpha = 1; }
    honkBurst();
    for (const s of sci) if (s.b > 0 && !s.landed) drawSci(s);          // the ones in the air go over the burst
    g.setTransform(1, 0, 0, 1, 0, 0);
    if (grain) { g.globalAlpha = 0.5; g.fillStyle = grain; g.fillRect(0, 0, W, H); g.globalAlpha = 1; }
  }

  /* ---------- size, time, the loop ---------- */
  /* The page's cards cover the canvas's two bottom corners: the biggest scale at which nothing in KEEP is under one. */
  function fit(cw, ch, k) {
    k = Math.min(k, ch / 716);
    for (let n = 0; n < 70 && k > 0.42; n++, k *= 0.985) {
      const ox = cw / 2 + centre, oy = ch / 2 + CY * k;
      if (!KEEP.some((p) => oy + p[1] * k > clear.top && (ox + p[0] * k < clear.left || ox + p[0] * k > cw - clear.right))) break;
    }
    return k;
  }
  function size() {
    const cw = canvas.clientWidth || 2, ch = canvas.clientHeight || 2, dpr = Math.min(window.devicePixelRatio || 1, 2);
    KC = Math.min(cw / REF_W, ch / REF_H);
    // alone on his canvas the island sits in the middle; with the page's cards along the bottom it moves up and between them
    if (clear) { OY = 0; centre = (clear.left - clear.right) / 2; KC = fit(cw, ch, KC); } else { OY = 75; centre = 0; }
    K = KC * dpr; VW = cw / KC; VH = ch / KC; CX = centre / KC;
    const w = Math.max(2, Math.round(cw * dpr)), h = Math.max(2, Math.round(ch * dpr));
    if (canvas.width !== w || canvas.height !== h) { canvas.width = w; canvas.height = h; grain = null; }
    W = w; H = h;
    if (sprK !== K) { sprK = K; B.forEach(renderB); }
    if (!grain) {
      const t = document.createElement("canvas"); t.width = t.height = 160;
      const tg = t.getContext("2d"), id = tg.createImageData(160, 160);
      for (let i = 0; i < id.data.length; i += 4) { const v = Math.random(); id.data[i] = id.data[i + 1] = id.data[i + 2] = v < 0.5 ? 60 : 255; id.data[i + 3] = Math.random() * 20; }
      tg.putImageData(id, 0, 0); grain = g.createPattern(t, "repeat");
    }
  }
  function advance(dt) { shakeT += dt; if (freeze > 0) { freeze -= dt; dt = 0; } T += dt; if (dt > 0) step(dt); }
  function frame(now) {
    raf = requestAnimationFrame(frame);
    const dt = Math.min(0.033, (now - last) / 1000) * (level === "calm" ? 0.7 : 1); last = now;
    size(); advance(dt); draw();
  }
  /** One settled picture, for "still" motion and for the first paint. */
  function still() { size(); crowd(); for (let n = 0; n < 4; n++) step(1 / 60); draw(); }
  function wake() {
    if (raf || !shown || !onScreen) return;
    if (level === "still") { still(); return; }
    last = performance.now(); raf = requestAnimationFrame(frame);
  }
  function sleep() { cancelAnimationFrame(raf); raf = 0; }
  new IntersectionObserver((es) => { onScreen = es[es.length - 1].isIntersecting; if (onScreen) wake(); else sleep(); }).observe(canvas);
  if (document.fonts && document.fonts.load) { document.fonts.load('800 96px "Bricolage Grotesque"'); document.fonts.load('500 11px "DM Mono"').then(() => { if (level === "still" && shown) still(); }); }

  return {
    /** d: { ein: { running, progress 0..1 }, hash: { on, rate }, vault: { total, held, note }, unit } */
    setData(d) {
      data = { ...data, ...d };
      syncBites(first || level === "still" || !shown); first = false;
      if (level === "still" && shown) still();
    },
    /** "full" | "calm" | "still" */
    setLevel(l) { level = l === "calm" || l === "still" ? l : "full"; sleep(); if (level === "still") { ev.t0 = -1; pendingBlocks = 0; egg = null; G.bite = null; P.length = 0; tags.length = 0; } wake(); },
    setShown(on) { shown = !!on; if (shown) wake(); else sleep(); },
    resize() { size(); if (!raf && shown) { if (level === "still") still(); else draw(); } },
    /** Re-read the page's colour tokens (the look changed) and repaint the buildings. */
    readColors() {
      const cs = getComputedStyle(document.documentElement);
      for (const k in TOKENS) { const v = cs.getPropertyValue(TOKENS[k]).trim(); COL[k] = v || FALLBACK[k]; }
      HAIR = [COL.ink, COL.clayDk, COL.yolk, COL.mute, COL.ink];
      if (sprK) B.forEach(renderB);
    },
    /** The page lays cards over the canvas's bottom corners: { left, right } how far in each reaches, { top } where they
        start, all in CSS pixels. The island moves up and scales to stay between them. null: the canvas is all his. */
    keepClear(box) { clear = box && box.top > 0 ? { left: box.left || 0, right: box.right || 0, top: box.top } : null; },
    /** The chain found a block. */
    block() { if (level === "still") { laid++; if (shown) still(); return; } pendingBlocks = Math.min(2, pendingBlocks + 1); },
    /** The pool counted n more of this PC's shares. */
    shares(n) { pendingShares = Math.min(999, pendingShares + (n || 0)); },
    /** The Kessler task finished: the next setData brings the new task's progress and a fresh campus. */
    taskDone() { if (level !== "still" && shown) tag(CX, CY - 190, "task finished", COL.mintDk); },
    /** A point above the science vault sign, in CSS pixels inside the canvas: where the page floats its "+0.0220" notes. */
    dock() { const cw = canvas.clientWidth || 2, ch = canvas.clientHeight || 2; return [cw / 2 + (CX + VAULT_SPOT.u - 58) * KC, ch / 2 + (CY + VAULT_SPOT.v - 84 + OY) * KC]; },
    /** For UI tests. */
    peek() { return { T, eaten: eaten(), total: TOTAL, want: wantBites, eggs: laid, speed: G.sp, level, running: !!raf }; },
  };
}
return { createRaid };
})();
