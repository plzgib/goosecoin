/* Shared Campus Raid palette, deterministic fixed-point PRNG/LUT,
   authentic Goosecoin sprites, and CSP-safe procedural Web Audio SFX. */
(function (root) {
  'use strict';

  const ATOMIC = 100000000; // 1 GOOSE = 1e8 base units
  const Q = 256;            // Q8 fixed-point subpixels per px

  const COL = {
    paper: '#F6EAD7',
    paper2: '#EEDFC6',
    line: '#D9C6A8',
    lineD: '#CDB995',
    ink: '#2B2A3A',
    inkL: '#3E3D4E',
    mute: '#5E5A66',
    faint: '#7A7266',
    slate: '#44435A',
    clay: '#E07A4F',
    clayL: '#E38761',
    clayD: '#B9532B',
    clayT: '#9C3F1B',
    mint: '#7FC8B2',
    mintD: '#2F7F6C',
    mintT: '#1F5E50',
    grass: '#6FBBA4',
    grassD: '#56A48D',
    yolk: '#F4B728',
    yolkD: '#C98A0C',
    white: '#FFFDF7',
    shade: '#E6DCC8',
    beak: '#F08A24',
    beakD: '#D96B12',
    mouth: '#C2503E',
    ground: 'rgba(43,42,58,0.16)',
  };

  // Frozen 256-entry literal integer sine LUT in [-256..256] (zero runtime Math.sin drift between JS & Python!)
  const SIN_LUT = Object.freeze([
    0,6,13,19,25,31,38,44,50,56,62,68,74,80,86,92,
    98,104,109,115,121,126,132,137,142,147,152,157,162,167,172,177,
    181,185,190,194,198,202,206,209,213,216,220,223,226,229,231,234,
    237,239,241,243,245,247,248,250,251,252,253,254,255,255,256,256,
    256,256,256,255,255,254,253,252,251,250,248,247,245,243,241,239,
    237,234,231,229,226,223,220,216,213,209,206,202,198,194,190,185,
    181,177,172,167,162,157,152,147,142,137,132,126,121,115,109,104,
    98,92,86,80,74,68,62,56,50,44,38,31,25,19,13,6,
    0,-6,-13,-19,-25,-31,-38,-44,-50,-56,-62,-68,-74,-80,-86,-92,
    -98,-104,-109,-115,-121,-126,-132,-137,-142,-147,-152,-157,-162,-167,-172,-177,
    -181,-185,-190,-194,-198,-202,-206,-209,-213,-216,-220,-223,-226,-229,-231,-234,
    -237,-239,-241,-243,-245,-247,-248,-250,-251,-252,-253,-254,-255,-255,-256,-256,
    -256,-256,-256,-255,-255,-254,-253,-252,-251,-250,-248,-247,-245,-243,-241,-239,
    -237,-234,-231,-229,-226,-223,-220,-216,-213,-209,-206,-202,-198,-194,-190,-185,
    -181,-177,-172,-167,-162,-157,-152,-147,-142,-137,-132,-126,-121,-115,-109,-104,
    -98,-92,-86,-80,-74,-68,-62,-56,-50,-44,-38,-31,-25,-19,-13,-6,
  ]);
  function sinQ(angle256) {
    return SIN_LUT[((angle256 | 0) & 255)];
  }
  function cosQ(angle256) {
    return SIN_LUT[(((angle256 | 0) + 64) & 255)];
  }

  // Exact floor integer division (100% identical to Python `a // b` for positive & negative ints!)
  function divFloor(a, b) {
    return Math.floor(a / b) | 0;
  }

  // Pure 32-bit Mulberry32 PRNG (bit-exact across JS and Python; seed 0 is distinct, no aliasing!)
  function createRng(seed) {
    let a = (seed >>> 0);
    return {
      nextU32() {
        a = (a + 0x6d2b79f5) >>> 0;
        let t = Math.imul(a ^ (a >>> 15), 1 | a);
        t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
        return (t ^ (t >>> 14)) >>> 0;
      },
      nextInt(lo, hi) {
        const span = (hi - lo + 1) | 0;
        if (span <= 1) return lo | 0;
        return (lo + (this.nextU32() % span)) | 0;
      },
    };
  }

  // Exact Nest Sneak Egg Tier table from goosecoin-faucet/payout.py:63-71 (sum = 10,000 bps, EV = 0.21075 G, Golden = 1.5% at 1.00 G)
  const NEST_SNEAK_EGG_SPEC = Object.freeze([
    Object.freeze({ kind: 'white',    label: 'White Goose Egg',    loCents: 1,   hiCents: 14,  bps: 5200 }),
    Object.freeze({ kind: 'brown',    label: 'Brown Goose Egg',    loCents: 15,  hiCents: 30,  bps: 2800 }),
    Object.freeze({ kind: 'speckled', label: 'Speckled Goose Egg', loCents: 31,  hiCents: 49,  bps: 1100 }),
    Object.freeze({ kind: 'bronze',   label: 'Bronze Goose Egg',   loCents: 50,  hiCents: 69,  bps: 500  }),
    Object.freeze({ kind: 'silver',   label: 'Silver Goose Egg',   loCents: 70,  hiCents: 90,  bps: 250  }),
    Object.freeze({ kind: 'golden',   label: 'Golden Goose Egg',   loCents: 100, hiCents: 100, bps: 150  }),
  ]);

  function rollNestSneakCeiling(rng, maxPoolUnits) {
    const r = rng.nextInt(0, 9999);
    let acc = 0;
    let tier = NEST_SNEAK_EGG_SPEC[0];
    for (let i = 0; i < NEST_SNEAK_EGG_SPEC.length; i++) {
      acc += NEST_SNEAK_EGG_SPEC[i].bps;
      if (r < acc) { tier = NEST_SNEAK_EGG_SPEC[i]; break; }
    }
    let cents = rng.nextInt(tier.loCents, tier.hiCents);
    const maxCents = maxPoolUnits != null ? Math.max(1, Math.floor(maxPoolUnits / 1000000)) : 100;
    if (cents > maxCents) cents = maxCents;
    return {
      tier: tier.kind,
      label: tier.label,
      cents: cents,
      units: cents * 1000000,
    };
  }

  function hashMix(h, v) {
    h = (h ^ (v | 0)) >>> 0;
    return Math.imul(h, 0x01000193) >>> 0;
  }

  function fmtGoose(units, decimals) {
    const d = decimals == null ? 3 : decimals;
    const neg = units < 0;
    const u = Math.abs(Math.round(units));
    const val = u / ATOMIC;
    return (neg ? '-' : '') + val.toFixed(d);
  }

  function fmtGooseFloor(units, decimals) {
    const d = decimals == null ? 3 : decimals;
    const neg = units < 0;
    const u = Math.abs(Math.trunc(Number(units) || 0));
    const scale = Math.pow(10, Math.max(0, 8 - d));
    const floored = Math.floor(u / scale) * scale;
    return (neg ? '-' : '') + (floored / ATOMIC).toFixed(d);
  }

  // ---- Canvas primitives ----
  function ell(c, x, y, rx, ry) {
    c.beginPath();
    c.ellipse(x, y, Math.max(0.1, rx), Math.max(0.1, ry), 0, 0, Math.PI * 2);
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
    c.moveTo(pts[0], pts[1]);
    for (let i = 2; i < pts.length; i += 2) c.lineTo(pts[i], pts[i + 1]);
    c.stroke();
  }
  function rr(c, x, y, w, h, r) {
    const rad = Math.min(r, w / 2, h / 2);
    c.beginPath();
    c.moveTo(x + rad, y);
    c.arcTo(x + w, y, x + w, y + h, rad);
    c.arcTo(x + w, y + h, x, y + h, rad);
    c.arcTo(x, y + h, x, y, rad);
    c.arcTo(x, y, x + w, y, rad);
    c.closePath();
  }
  function mix(a, b, t) {
    return a + (b - a) * t;
  }
  function hexToRgb(h) {
    const n = parseInt(h.slice(1), 16);
    return [(n >> 16) & 255, (n >> 8) & 255, n & 255];
  }
  function lerpHex(a, b, t) {
    const k = Math.max(0, Math.min(1, t));
    const ca = hexToRgb(a), cb = hexToRgb(b);
    const r = Math.round(ca[0] + (cb[0] - ca[0]) * k);
    const g = Math.round(ca[1] + (cb[1] - ca[1]) * k);
    const bl = Math.round(ca[2] + (cb[2] - ca[2]) * k);
    return 'rgb(' + r + ',' + g + ',' + bl + ')';
  }
  function drawDiamond(c, x, y, s, color) {
    c.fillStyle = color;
    c.beginPath();
    c.moveTo(x, y - s);
    c.lineTo(x + s * 0.72, y);
    c.lineTo(x, y + s);
    c.lineTo(x - s * 0.72, y);
    c.closePath();
    c.fill();
  }

  // ---- Authentic Goosecoin Sprites ----
  function drawEggShape(c, x, y, scale, kind) {
    c.save();
    c.translate(x, y);
    c.scale(scale, scale);
    let fill = COL.white, shade = COL.line;
    if (kind === 'golden') { fill = COL.yolk; shade = COL.yolkD; }
    else if (kind === 'silver') { fill = '#D6E0EB'; shade = '#8E9FB2'; }
    else if (kind === 'bronze') { fill = '#D0864E'; shade = '#9E5625'; }
    else if (kind === 'brown') { fill = '#D59467'; shade = COL.clayD; }
    else if (kind === 'speckled') { fill = '#E6C59C'; shade = '#C99F72'; }

    c.fillStyle = shade;
    c.beginPath();
    c.moveTo(3, -24);
    c.bezierCurveTo(-15, -24, -22, -1, -22, 12);
    c.bezierCurveTo(-22, 26, -12, 32, 3, 32);
    c.bezierCurveTo(18, 32, 26, 26, 26, 12);
    c.bezierCurveTo(26, -1, 19, -24, 3, -24);
    c.closePath();
    c.fill();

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

    c.strokeStyle = (kind === 'golden' || kind === 'silver') ? COL.white
      : kind === 'bronze' ? '#FBE7D0' : 'rgba(255,253,247,0.85)';
    c.lineWidth = 4.2;
    c.lineCap = 'round';
    c.beginPath();
    c.moveTo(-10, -10);
    c.quadraticCurveTo(-13, 0, -11, 7);
    c.stroke();

    if (kind === 'speckled' || kind === 'brown') {
      c.fillStyle = COL.clayD;
      c.beginPath();
      c.arc(8, -4, 2.5, 0, Math.PI * 2);
      c.arc(12, 8, 2.2, 0, Math.PI * 2);
      c.arc(2, 14, 2.5, 0, Math.PI * 2);
      c.fill();
    }
    c.restore();
  }


  // Authentic wallet/faucet-scene Rocket Truck (backs in, hoists rocket upright on hydraulic bed, drives off)

  function drawCoinSprite(c, x, y, scale, tSec, shiny) {
    c.save();
    c.translate(x, y);
    const spin = 0.78 + 0.22 * Math.abs(Math.cos(tSec * 4.2 + x * 0.03));
    c.scale(scale * spin, scale);
    // Offset rim shadow
    c.fillStyle = shiny ? COL.clayD : COL.yolkD;
    ell(c, 2.2, 2.2, 13.5, 13.5);
    // Main coin body
    c.fillStyle = shiny ? '#FFE066' : COL.yolk;
    c.strokeStyle = COL.ink;
    c.lineWidth = 2.6;
    c.beginPath();
    c.arc(0, 0, 13.5, 0, Math.PI * 2);
    c.fill();
    c.stroke();
    // Inner ring
    c.strokeStyle = shiny ? COL.white : COL.yolkD;
    c.lineWidth = 1.6;
    c.beginPath();
    c.arc(0, 0, 9.2, 0, Math.PI * 2);
    c.stroke();
    // Mini goose silhouette emblem
    c.fillStyle = COL.ink;
    ell(c, -1, 2.2, 4.4, 3.0);
    ell(c, 2.2, -3.5, 2.6, 2.5);
    c.strokeStyle = COL.ink;
    c.lineWidth = 2.6;
    c.lineCap = 'round';
    ln(c, [1.5, 0.8, 2.2, -3.0]);
    c.fillStyle = COL.clayD;
    tri(c, 4.2, -4.4, 7.6, -3.2, 4.2, -2.0);
    c.restore();
  }


  // Authentic wallet/faucet-scene Rocket Truck (backs in, hoists rocket upright on hydraulic bed, drives off)

  function drawSatelliteSprite(c, x, y, rot, scale, variant) {
    c.save();
    c.translate(x, y);
    c.rotate(rot);
    c.scale(scale, scale);
    const v = variant || 0;
    if (v === 1) {
      // Spent rocket stage tumbling
      c.fillStyle = COL.white;
      c.strokeStyle = COL.ink;
      c.lineWidth = 2.4;
      rr(c, -22, -9, 36, 18, 4);
      c.fill();
      c.stroke();
      c.fillStyle = COL.clay;
      c.beginPath();
      c.moveTo(14, -9);
      c.lineTo(28, 0);
      c.lineTo(14, 9);
      c.closePath();
      c.fill();
      c.stroke();
      c.fillStyle = COL.ink;
      c.fillRect(-10, -9, 5, 18);
      c.fillStyle = COL.yolk;
      ell(c, 2, 0, 3.5, 3.5);
    } else if (v === 2) {
      // Broken solar panel shard + dish chunk
      c.fillStyle = COL.yolk;
      c.strokeStyle = COL.ink;
      c.lineWidth = 2.2;
      rr(c, -26, -8, 52, 16, 2.5);
      c.fill();
      c.stroke();
      c.lineWidth = 1.5;
      for (let gx = -14; gx <= 14; gx += 14) ln(c, [gx, -8, gx, 8]);
      ln(c, [-26, 0, 26, 0]);
      c.fillStyle = COL.ink;
      rr(c, -6, -11, 12, 22, 3);
      c.fill();
      c.fillStyle = COL.mint;
      ell(c, 0, 0, 3.2, 3.2);
    } else {
      // Authentic Goosecoin solar-winged satellite
      c.strokeStyle = COL.ink;
      c.lineWidth = 2.4;
      c.lineCap = 'round';
      ln(c, [0, -16, 0, -2]);
      c.fillStyle = COL.clay;
      ell(c, 0, -17, 3.4, 3.4);
      c.fillStyle = COL.yolk;
      c.strokeStyle = COL.ink;
      c.lineWidth = 2;
      rr(c, -30, -4, 18, 10, 2);
      c.fill();
      c.stroke();
      rr(c, 12, -4, 18, 10, 2);
      c.fill();
      c.stroke();
      c.lineWidth = 1.4;
      ln(c, [-21, -4, -21, 6]);
      ln(c, [21, -4, 21, 6]);
      c.fillStyle = COL.ink;
      rr(c, -11, -7, 22, 16, 3.5);
      c.fill();
      c.fillStyle = COL.mint;
      ell(c, 0, 1, 3.8, 3.8);
    }
    c.restore();
  }


  // Authentic wallet/faucet-scene Rocket Truck (backs in, hoists rocket upright on hydraulic bed, drives off)

  // Authentic Campus Raid scientist (reused in both Flappy and Egg Scramble)
  function drawScientistSprite(c, x, y, opts) {
    const o = opts || {};
    const sc = o.scale || 1;
    const face = o.face == null ? 1 : o.face;
    const stride = o.stride || 0;
    const run = o.run == null ? 0 : o.run;
    const ko = o.ko || 0;
    const skin = o.skin || '#F2C7A5';
    const hair = o.hair || '#4B3A32';
    const netAngle = o.netAngle == null ? -0.95 : o.netAngle; // radians in local facing space
    const netLen = o.netLen == null ? 24 : o.netLen;
    const netRadius = o.netRadius == null ? 10 : o.netRadius;
    const alert = !!o.alert;
    const flat = !!o.flat;
    const hop = -Math.abs(Math.sin(stride)) * 3.5 * run * (1 - ko);

    c.save();
    c.translate(x, y);
    if (flat) {
      // Stomped pancake scientist!
      c.scale(sc * 1.45, sc * 0.28);
      c.fillStyle = COL.white;
      c.strokeStyle = COL.ink;
      c.lineWidth = 3;
      ell(c, 0, 0, 18, 14);
      c.stroke();
      c.fillStyle = skin;
      ell(c, 12, -2, 8, 8);
      c.fillStyle = COL.ink;
      rr(c, 13, -6, 7, 5, 2);
      c.fill();
      c.restore();
      return;
    }

    // Shadow
    c.fillStyle = COL.ground;
    ell(c, 0, 2, 11 * sc, 3.6 * sc);

    if (ko > 0.01) {
      c.translate(0, ko * 4);
      c.rotate(ko * (face >= 0 ? -1.45 : 1.45));
    }
    c.scale(sc * (face < 0 ? -1 : 1), sc);

    // Legs
    c.strokeStyle = COL.ink;
    c.lineWidth = 3.2;
    c.lineCap = 'round';
    const legSwing = 6.2 * Math.sin(stride) * run * (1 - ko);
    const backLift = Math.max(0, -Math.cos(stride)) * 2.5 * run * (1 - ko);
    const frontLift = Math.max(0, Math.cos(stride)) * 2.5 * run * (1 - ko);
    ln(c, [-2.5, -11 + hop, -2.5 - legSwing, -backLift]);
    ln(c, [2.5, -11 + hop, 2.5 + legSwing, -frontLift]);

    // Lab coat
    c.fillStyle = COL.white;
    c.strokeStyle = COL.ink;
    c.lineWidth = 2.0;
    c.beginPath();
    c.moveTo(-5.6, -26 + hop);
    c.lineTo(5.6, -26 + hop);
    c.lineTo(7.4, -10 + hop);
    c.lineTo(-7.4, -10 + hop);
    c.closePath();
    c.fill();
    c.stroke();

    // Coat lapel detail
    c.strokeStyle = COL.lineD;
    c.lineWidth = 1.4;
    ln(c, [0, -25 + hop, 0, -11 + hop]);

    // Arm + butterfly net
    const shX = 3.2, shY = -22 + hop;
    const handX = shX + Math.cos(netAngle) * 9;
    const handY = shY + Math.sin(netAngle) * 9;
    c.strokeStyle = COL.white;
    c.lineWidth = 3.4;
    ln(c, [shX, shY, handX, handY]);
    c.strokeStyle = COL.ink;
    c.lineWidth = 1.6;
    ln(c, [shX, shY, handX, handY]);

    if (!o.hideNet) {
      const tipX = handX + Math.cos(netAngle) * netLen;
      const tipY = handY + Math.sin(netAngle) * netLen;
      c.strokeStyle = COL.ink;
      c.lineWidth = 2.2;
      ln(c, [handX, handY, tipX, tipY]);
      const rimX = tipX + Math.cos(netAngle) * netRadius;
      const rimY = tipY + Math.sin(netAngle) * netRadius;
      c.fillStyle = 'rgba(127, 200, 178, 0.36)';
      c.strokeStyle = COL.ink;
      c.lineWidth = 2.0;
      c.beginPath();
      c.arc(rimX, rimY, netRadius, 0, Math.PI * 2);
      c.fill();
      c.stroke();
      c.strokeStyle = COL.mintD;
      c.lineWidth = 1.1;
      ln(c, [rimX - netRadius * 0.7, rimY, rimX + netRadius * 0.7, rimY]);
      ln(c, [rimX, rimY - netRadius * 0.7, rimX, rimY + netRadius * 0.7]);
    }

    // Head, hair, goggles
    c.fillStyle = skin;
    c.strokeStyle = COL.ink;
    c.lineWidth = 1.8;
    c.beginPath();
    c.arc(0.5, -31.5 + hop, 6.2, 0, Math.PI * 2);
    c.fill();
    c.stroke();

    c.fillStyle = hair;
    c.beginPath();
    c.arc(0.5, -32.6 + hop, 6.4, Math.PI * 1.05, Math.PI * 1.98);
    c.closePath();
    c.fill();

    // Lab goggles
    c.strokeStyle = COL.ink;
    c.lineWidth = 1.7;
    ln(c, [-5.4, -31.8 + hop, 1.5, -31.8 + hop]);
    c.fillStyle = COL.ink;
    rr(c, 0.8, -34.2 + hop, 6.6, 4.4, 1.8);
    c.fill();
    c.fillStyle = COL.mint;
    rr(c, 2.0, -33.2 + hop, 4.2, 2.4, 1.0);
    c.fill();

    // Alert exclamation mark
    if (alert && ko < 0.2) {
      c.fillStyle = COL.clay;
      c.strokeStyle = COL.ink;
      c.lineWidth = 1.6;
      c.beginPath();
      c.moveTo(0, -56 + hop);
      c.lineTo(7, -48 + hop);
      c.lineTo(0, -40 + hop);
      c.lineTo(-7, -48 + hop);
      c.closePath();
      c.fill();
      c.stroke();
      c.fillStyle = COL.white;
      c.font = '800 10px "Bricolage Grotesque", sans-serif';
      c.textAlign = 'center';
      c.textBaseline = 'middle';
      c.fillText('!', 0, -47.5 + hop);
    }

    c.restore();

    // Orbiting dizzy stars when bonked
    if (ko > 0.3) {
      const t = o.tSec || 0;
      for (let i = 0; i < 3; i++) {
        const a = t * 5.2 + i * (Math.PI * 2 / 3);
        drawDiamond(c, x + Math.cos(a) * 14 * sc, y - 22 * sc + Math.sin(a) * 5 * sc, 4.2 * sc, COL.yolk);
      }
    }
  }

  // Authentic Goosecoin Mascot (exact lineless cut-paper Nest Sneak Goose style — adapted smoothly for flight!)
  function drawGooseMascot(c, x, y, opts) {
    const o = opts || {};
    const sc = o.scale == null ? 0.56 : o.scale;
    const face = o.face == null ? 1 : o.face;
    const flying = !!o.flying;
    const pitch = o.pitch || 0;
    const wingPhase = o.wingPhase || 0;
    const stride = o.stride || 0;
    const run = o.run || 0;
    const open = o.open || 0;
    const angry = !!o.angry;
    const ko = o.ko || 0;
    const tSec = o.tSec || 0;
    const zHeight = o.zHeight || 0;

    if (!flying && o.showShadow !== false) {
      const sh = Math.max(0.35, 1 - zHeight / 170);
      c.fillStyle = COL.ground;
      ell(c, x, y + 4, (36 + ko * 14) * sc * sh, (10 + ko * 3) * sc * sh);
    }

    c.save();
    c.translate(x, y - zHeight);
    c.rotate(pitch);
    if (ko > 0.01 && !flying) {
      c.translate(0, -14 * sc);
      c.rotate(-1.34 * ko * (face < 0 ? -1 : 1));
      c.translate(0, (14 + 16 * ko) * sc);
    }
    c.scale(sc * (face < 0 ? -1 : 1), sc);

    // Subtle red-orange rage aura when enraged in Egg Scramble
    if (angry && ko < 0.2) {
      c.save();
      c.fillStyle = 'rgba(224,122,79,0.22)';
      ell(c, 4, -52, 58 + Math.sin(tSec * 22) * 5, 52 + Math.cos(tSec * 22) * 4);
      c.restore();
    }

    const bob = flying ? 0 : -Math.abs(Math.sin(stride)) * 5 * run * (1 - ko);
    const bodyY = flying ? 2 : -46 + bob;

    // Legs (exact Nest Sneak orange lineWidth=6 round legs: tucked smoothly back in flight, jogging on ground)
    c.lineWidth = 6;
    c.lineCap = 'round';
    c.lineJoin = 'round';
    if (flying) {
      for (let k = 0; k < 2; k++) {
        c.strokeStyle = k ? COL.beak : COL.beakD;
        const kick = Math.sin(wingPhase + k * 1.4) * 3.5;
        ln(c, [-10, bodyY + 12, -28 + k * 5, bodyY + 21 + kick, -21 + k * 5, bodyY + 25 + kick]);
      }
    } else {
      for (let k = 0; k < 2; k++) {
        const p = stride + k * Math.PI;
        const fx = -4 + 15 * Math.cos(p) * run * (1 - ko) + (k ? 6 : -6) * (1 - run * (1 - ko));
        const fy = -Math.max(0, Math.sin(p)) * 9 * run * (1 - ko) - ko * (k ? 6 : 2);
        c.strokeStyle = k ? COL.beak : COL.beakD;
        ln(c, [-4, -30 + bob, fx, fy, fx + 9, fy]);
      }
    }

    // Back flapping wing when flying (clean lineless Nest Sneak warm cut-paper shade!)
    if (flying) {
      c.save();
      c.translate(-5, bodyY - 9);
      c.rotate(-0.55 + Math.sin(wingPhase) * 0.92);
      c.fillStyle = '#D9CEB7';
      c.beginPath();
      c.ellipse(-6, -15, 22, 10.5, -0.28, 0, Math.PI * 2);
      c.fill();
      c.restore();
    }

    // Subtle soft paper drop-shadow behind white silhouette in flight so white feathers pop off pale cream sky!
    const nbx = 20, nby = bodyY - 12;
    const hx = flying ? 46 : 46 + (angry ? 14 : 0);
    const hy = flying ? bodyY - 40 : bodyY - 56 + (angry ? 10 : 0);
    const cpx = nbx + (hx - nbx) * 0.2 - 3;
    const cpy = nby + (hy - nby) * 0.72;
    if (flying) {
      c.save();
      c.translate(2.5, 3.5);
      c.fillStyle = 'rgba(43,42,58,0.12)';
      tri(c, -32, bodyY - 10, -58, bodyY - 25 + Math.sin(tSec * 16) * 2.5, -24, bodyY - 19);
      ell(c, -4, bodyY, 37, 24);
      c.strokeStyle = 'rgba(43,42,58,0.12)';
      c.lineWidth = 16;
      c.lineCap = 'round';
      c.beginPath();
      c.moveTo(nbx, nby);
      c.quadraticCurveTo(cpx, cpy, hx, hy);
      c.stroke();
      ell(c, hx, hy, 13, 12.5);
      c.restore();
    }

    // Body + signature pointed white tail (exact Nest Sneak lineless 37×24 oval & tail wedge!)
    c.save();
    c.translate(-4, bodyY);
    c.fillStyle = COL.white;
    tri(c, -28, -10, -54, -27 + (flying ? Math.sin(tSec * 16) * 2.8 : 0), -20, -20);
    ell(c, 0, 0, 37, 24);
    c.restore();

    // Graceful curved white neck (exact Nest Sneak lineWidth=16 pure white tube, NO chunky black border!)
    c.strokeStyle = COL.white;
    c.lineWidth = 16;
    c.lineCap = 'round';
    c.beginPath();
    c.moveTo(nbx, nby);
    c.quadraticCurveTo(cpx, cpy, hx, hy);
    c.stroke();

    // Exact Nest Sneak golden V-chain & swinging VISITOR ID badge (wraps cleanly around neck!)
    {
      const t = 0.17, mt = 1 - t;
      const ncx = mt * mt * nbx + 2 * mt * t * cpx + t * t * hx;
      const ncy = mt * mt * nby + 2 * mt * t * cpy + t * t * hy;
      const tx = 2 * mt * (cpx - nbx) + 2 * t * (hx - cpx);
      const ty = 2 * mt * (cpy - nby) + 2 * t * (hy - cpy);
      const tlen = Math.hypot(tx, ty) || 1;
      let nx = -ty / tlen, ny = tx / tlen;
      if (nx < 0) { nx = -nx; ny = -ny; }
      const sepX = Math.max(4.8, nx * 7.4);
      const sepY = ny * 7.4 * (Math.abs(nx) < 0.5 ? 0.45 : 1);
      const lx = ncx - sepX, ly = ncy - sepY;
      const rx = ncx + sepX, ry = ncy + sepY;
      const sw = flying ? (-7.5 + Math.sin(wingPhase * 0.7) * 3.2) : (Math.sin(stride * 0.5) * 4.0 * run - 4.0 * run);
      const bx = ncx + (flying ? sw : 3.2 + sw);
      const by = ncy + (flying ? 25.5 : 27.5);
      c.lineCap = 'round';
      c.lineJoin = 'round';
      c.strokeStyle = COL.yolk;
      c.lineWidth = 2.3;
      ln(c, [lx, ly, bx, by, rx, ry]);

      c.save();
      c.translate(bx, by);
      c.rotate(flying ? (0.30 - Math.sin(wingPhase * 0.7) * 0.08) : (0.07 - sw * 0.03));
      c.fillStyle = COL.yolkD;
      rr(c, -7.2, -0.6, 14.4, 18.4, 2.9);
      c.fill();
      c.fillStyle = COL.yolk;
      rr(c, -6.6, 0, 13.2, 17.2, 2.4);
      c.fill();
      c.fillStyle = COL.ink;
      c.fillRect(-4.4, 2.4, 8.8, 6.8);
      c.fillStyle = COL.white;
      ell(c, -0.5, 5.9, 2.1, 2.1);
      c.fillStyle = COL.beak;
      c.fillRect(1.0, 5.2, 2.8, 1.4);
      c.fillStyle = COL.ink;
      c.fillRect(-4.4, 11.0, 8.8, 1.4);
      c.fillRect(-4.4, 13.5, 5.6, 1.4);
      c.restore();
    }

    // Front wing (exact Nest Sneak cut-paper COL.shade lineless wing — flaps cleanly in flight!)
    c.save();
    c.translate(-8, bodyY - 1);
    if (flying) {
      c.rotate(0.18 - Math.sin(wingPhase) * 1.05);
      c.fillStyle = COL.shade;
      c.beginPath();
      c.ellipse(-8, -8, 24, 12, -0.22, 0, Math.PI * 2);
      c.fill();
      // Subtle soft cream upper-edge feather highlight
      c.fillStyle = 'rgba(255,253,247,0.55)';
      c.beginPath();
      c.ellipse(-4, -12, 16, 4.5, -0.22, 0, Math.PI * 2);
      c.fill();
    } else {
      c.rotate(-0.12 + 0.32 * Math.sin(stride) * run * (1 - ko) + (angry ? -0.55 : 0));
      c.fillStyle = COL.shade;
      ell(c, -8, 2, 21, 12);
    }
    c.restore();

    // Head + exact Nest Sneak beak + curved goggle strap + pushed-up mint goggles + signature determined brow!
    c.save();
    c.translate(hx, hy);
    c.rotate(flying ? 0.04 : 0.08);
    const op = Math.max(0, Math.min(1, open));
    c.save();
    c.rotate(op * 0.5);
    c.fillStyle = COL.beakD;
    tri(c, 6, 1, 32, 3, 6, 10);
    c.restore();
    if (op > 0.08) {
      c.fillStyle = COL.mouth;
      tri(c, 8, 0, 30, -3 - op * 8, 28, 4 + op * 11);
    }
    c.save();
    c.rotate(-op * 0.45);
    c.fillStyle = COL.beak;
    c.beginPath();
    c.moveTo(6, -8);
    c.lineTo(26, -6);
    c.lineTo(37, 0);
    c.lineTo(6, 3);
    c.closePath();
    c.fill();
    if (op > 0.3) {
      c.fillStyle = COL.white;
      for (let k = 0; k < 4; k++) tri(c, 12 + k * 5, 2, 14.5 + k * 5, 6.5, 17 + k * 5, 2);
    }
    c.restore();

    // Lineless pure white head (exact Nest Sneak 13×12.5)
    c.fillStyle = COL.white;
    ell(c, 0, 0, 13, 12.5);

    // Exact Nest Sneak curved dark goggle strap hugging the back of the head
    c.strokeStyle = COL.ink;
    c.lineWidth = 2.8;
    c.lineCap = 'round';
    c.beginPath();
    c.arc(0, 0, 12.6, Math.PI * 1.07, Math.PI * 1.59);
    c.stroke();

    // Exact Nest Sneak pushed-up mint lab goggles
    c.save();
    c.translate(2.0, -13.2);
    c.rotate(-0.33 + ko * 0.24);
    c.fillStyle = COL.ink;
    rr(c, -9.4, -5.8, 18.8, 11.4, 4.2);
    c.fill();
    c.fillStyle = COL.mint;
    rr(c, -7.1, -3.8, 14.2, 7.4, 3);
    c.fill();
    c.restore();

    if (ko > 0.45) {
      c.strokeStyle = COL.ink;
      c.lineWidth = 2.4;
      c.lineCap = 'round';
      ln(c, [1.8, -4.6, 7.2, 0.8]);
      ln(c, [7.2, -4.6, 1.8, 0.8]);
    } else {
      c.fillStyle = COL.ink;
      ell(c, 4.5, -2, 2.3, 2.3);
      // The signature Nest Sneak brow that never relaxes!
      c.strokeStyle = COL.ink;
      c.lineWidth = 2.6;
      c.lineCap = 'round';
      ln(c, [-1, -8.5, 10, -4.5]);
    }
    c.restore(); // head
    c.restore(); // mascot

    // Orbiting dizzy stars when knocked out (exact Nest Sneak yolk/white diamonds!)
    if (ko > 0.35) {
      for (let i = 0; i < 3; i++) {
        const a = tSec * 4.8 + i * (Math.PI * 2 / 3);
        const sx = x + Math.cos(a) * 24 * sc;
        const sy = y - zHeight - (flying ? 32 : 64) * sc + Math.sin(a) * 7 * sc;
        drawDiamond(c, sx, sy, 5.2 * sc, i % 2 === 0 ? COL.yolk : COL.white);
      }
    }
  }

  // Authentic wallet/faucet-scene Rocket Fuselage + Campus Buildings (seamless across Wallet, Nest Sneak, Flappy Goose, Egg Scramble)
  function drawRocketFuselage(c, withShade) {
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

  function drawCampusBuilding(c, kind, x, y, s, tSec, nightLvl, opts) {
    const nl = nightLvl || 0;
    const o = opts || {};
    const sw = kind === 'lab' ? 68 : kind === 'obs' ? 48 : kind === 'rocket' ? 46 : kind === 'dish' ? 34 : 18;
    c.fillStyle = COL.ground;
    ell(c, x + 5 * s, y + 1.5, sw * s, sw * 0.26 * s);

    c.save();
    c.translate(x, y);
    c.scale(s, s);

    if (kind === 'dish') {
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
      const dishAng = (o.dishAng != null) ? o.dishAng : (Math.sin(tSec * 0.36 + x * 0.01) * 0.58);
      c.save();
      c.translate(2, -80);
      c.rotate(dishAng);
      c.fillStyle = COL.shade;
      ell(c, 0, 6, 52, 32);
      c.fillStyle = COL.white;
      ell(c, 0, 0, 52, 30);
      c.fillStyle = COL.shade;
      ell(c, 3, 3, 38, 20);
      c.strokeStyle = COL.ink;
      c.lineWidth = 4;
      ln(c, [0, 2, 0, -38]);
      c.fillStyle = COL.clay;
      ell(c, 0, -40, 6.5, 6.5);
      c.strokeStyle = COL.white;
      c.lineWidth = 3.6;
      c.lineCap = 'round';
      for (let n = 0; n < 3; n++) {
        const q = (tSec * 0.68 + n / 3) % 1;
        c.globalAlpha = 0.92 * (1 - q);
        c.beginPath();
        c.arc(0, -40, 14 + q * 36, -Math.PI / 2 - 0.62, -Math.PI / 2 + 0.62);
        c.stroke();
      }
      c.globalAlpha = 1;
      c.restore();
    } else if (kind === 'obs') {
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
      const obsAng = -0.45 + Math.sin(tSec * 0.35 + x * 0.01) * 0.35;
      c.save();
      c.translate(0, -52);
      c.rotate(obsAng);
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
      c.fillStyle = COL.ink;
      c.fillRect(-48, -56, 96, 5);
      rr(c, -9, -28, 18, 28, 8);
      c.fill();
    } else if (kind === 'rocket') {
      c.fillStyle = COL.paper2;
      rr(c, -52, -9, 104, 11, 4);
      c.fill();
      c.strokeStyle = COL.ink;
      c.lineWidth = 4;
      c.lineCap = 'round';
      ln(c, [36, -8, 36, -132]);
      ln(c, [50, -8, 50, -132]);
      for (let gy = -18; gy > -120; gy -= 24) ln(c, [36, gy, 50, gy - 24]);
      ln(c, [36, -100, 16, -100]);
      ln(c, [36, -54, 16, -54]);
      drawRocketFuselage(c, true);
    } else if (kind === 'lab') {
      c.fillStyle = COL.clayD;
      c.fillRect(-48, -108, 16, 34);
      c.fillStyle = COL.ink;
      c.fillRect(-51, -112, 22, 6);
      c.fillStyle = COL.yolk;
      rr(c, 8, -100, 42, 22, 10);
      c.fill();
      c.fillStyle = COL.yolkD;
      c.fillRect(10, -90, 38, 3.5);
      c.fillStyle = COL.ink;
      c.fillRect(16, -80, 4, 6);
      c.fillRect(38, -80, 4, 6);
      c.fillStyle = COL.white;
      c.fillRect(-64, -70, 128, 70);
      c.fillStyle = COL.shade;
      c.fillRect(32, -70, 32, 70);
      c.fillStyle = COL.ink;
      rr(c, -69, -77, 138, 9, 3);
      c.fill();
      for (let r = 0; r < 2; r++) {
        for (let q = 0; q < 4; q++) {
          const isLit = (r === 0 && (q === 0 || q === 3)) || (r === 1 && q === 2);
          c.fillStyle = isLit ? COL.yolk : COL.mint;
          c.fillRect(-54 + q * 21, -58 + r * 24, 13, 14);
          if (nl > 0.15) {
            c.save();
            c.globalAlpha = (isLit ? 0.32 : 0.22) * nl;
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
      for (let n = 0; n < 3; n++) {
        const p = (tSec * 0.42 + n / 3) % 1;
        c.globalAlpha = 0.92 * (1 - p);
        c.fillStyle = COL.white;
        const sx = -40 + Math.sin(p * 5 + n) * 6 + p * 16;
        const sy = -118 - p * 56;
        ell(c, sx, sy, 6 + p * 10, 6 + p * 10);
      }
      c.globalAlpha = 1;
    } else if (kind === 'mast') {
      c.strokeStyle = lerpHex(COL.ink, COL.shade, nl);
      c.lineWidth = 4.2;
      c.lineCap = 'round';
      c.lineJoin = 'round';
      ln(c, [-22, 0, 0, -72, 22, 0]);
      ln(c, [-12, -42, 12, -42]);
      ln(c, [0, 0, 0, -122]);
      ln(c, [-15, -98, 15, -98]);
      ln(c, [-9, -110, 9, -110]);
      const on = (tSec * 1.5) % 1 < 0.5;
      c.fillStyle = on ? COL.clay : lerpHex(COL.ink, COL.white, nl);
      ell(c, 0, -126, on ? 8.5 : 5, on ? 8.5 : 5);
      if (on) {
        c.globalAlpha = 0.28 + 0.16 * nl;
        ell(c, 0, -126, 16, 16);
        c.globalAlpha = 1;
      }
    }
    c.restore();
  }

  // Authentic wallet/faucet-scene Rocket Truck (backs in, hoists rocket upright on hydraulic bed, drives off)
  function drawRocketTruck(c, x, y, scale, bedAngle, hasRocket, tSec, flashing, rocketScale) {
    const rScale = rocketScale || 0.32;
    const pivX = -26, pivY = -10, boomLen = rScale > 0.36 ? 54 : 46;
    const cosA = Math.cos(bedAngle), sinA = Math.sin(bedAngle);
    c.save();
    c.translate(x, y);
    c.scale(scale, scale);

    c.fillStyle = 'rgba(43,42,58,0.18)';
    ell(c, 4, 4, 34, 6);

    // Hydraulic lift cylinder
    const cylBaseX = 2, cylBaseY = -8, attachDist = 25;
    const attX = pivX + cosA * attachDist;
    const attY = pivY - sinA * attachDist;
    const midX = cylBaseX + (attX - cylBaseX) * 0.52;
    const midY = cylBaseY + (attY - cylBaseY) * 0.52;
    c.strokeStyle = COL.ink; c.lineWidth = 4.6; c.lineCap = 'round';
    ln(c, [cylBaseX, cylBaseY, midX, midY]);
    c.strokeStyle = COL.yolk; c.lineWidth = 2.4;
    ln(c, [cylBaseX, cylBaseY, midX, midY]);
    c.strokeStyle = COL.ink; c.lineWidth = 3.2;
    ln(c, [midX, midY, attX, attY]);
    c.strokeStyle = '#DCE4EC'; c.lineWidth = 1.6;
    ln(c, [midX, midY, attX, attY]);

    // Hinged erector boom + rocket carried on bed
    c.save();
    c.translate(pivX, pivY);
    c.rotate(-bedAngle);
    c.fillStyle = COL.ink;
    rr(c, -2, -3.5, boomLen + 2, 5.5, 2.2); c.fill();
    c.fillStyle = COL.yolk;
    c.fillRect(1, -2.1, boomLen - 4, 2.2);
    c.fillStyle = COL.clay; c.strokeStyle = COL.ink; c.lineWidth = 1.2;
    c.fillRect(8, -7, 4, 4); c.strokeRect(8, -7, 4, 4);
    c.fillRect(boomLen - 15, -7, 4, 4); c.strokeRect(boomLen - 15, -7, 4, 4);
    if (hasRocket) {
      c.save();
      c.translate(4, -(3.5 + 16 * rScale));
      c.rotate(Math.PI / 2);
      c.scale(rScale, rScale);
      drawRocketFuselage(c, true);
      c.restore();
    }
    c.restore();

    // Flatbed deck
    c.fillStyle = COL.ink;
    rr(c, -28, -9, 44, 7, 2.5); c.fill();
    c.fillStyle = COL.clay;
    c.fillRect(-26, -7, 38, 2.2);

    // Mint cab + windshield
    c.fillStyle = COL.mint; c.strokeStyle = COL.ink; c.lineWidth = 2;
    rr(c, 14, -22, 22, 20, 5); c.fill(); c.stroke();
    c.fillStyle = COL.white;
    rr(c, 22, -19, 11, 8, 3); c.fill(); c.stroke();

    // Flashing amber cab beacon
    if (flashing) {
      const on = Math.sin(tSec * 16) > 0;
      if (on) {
        c.fillStyle = 'rgba(244,183,40,0.36)';
        ell(c, 22, -25, 8.5, 8.5);
      }
      c.fillStyle = on ? COL.yolk : COL.yolkD;
      c.strokeStyle = COL.ink; c.lineWidth = 1.5;
      c.beginPath(); c.arc(22, -24.5, 3.2, 0, Math.PI * 2); c.fill(); c.stroke();
    }

    // Wheels
    const wheels = [-18, -4, 24];
    for (let i = 0; i < wheels.length; i++) {
      c.fillStyle = COL.ink;
      ell(c, wheels[i], -1, 5.5, 5.5);
      c.fillStyle = COL.paper2;
      ell(c, wheels[i], -1, 2.2, 2.2);
    }
    c.restore();
  }

  // ---- CSP-Safe Procedural Web Audio SFX (matched to Nest Sneak sound palette + distinct arcade event SFX) ----
  const SFX = (function () {
    let ctx = null;
    let master = null;
    let muted = true; // Sound Off by default; user opts in from the Faucet speaker icon
    let volume = 0.8;
    function ensure() {
      if (muted || volume <= 0.001 || typeof window === 'undefined') return null;
      const AC = window.AudioContext || window.webkitAudioContext;
      if (!AC) return null;
      if (!ctx) {
        ctx = new AC();
        master = ctx.createGain();
        master.gain.value = volume;
        master.connect(ctx.destination);
      }
      if (ctx.state === 'suspended') ctx.resume().catch(function () {});
      return ctx;
    }
    function tone(freq, freqEnd, dur, type, vol, delay) {
      const a = ensure();
      if (!a || !master) return;
      const now = a.currentTime + (delay || 0);
      const osc = a.createOscillator();
      const gain = a.createGain();
      osc.type = type || 'triangle';
      osc.frequency.setValueAtTime(freq, now);
      if (freqEnd && freqEnd !== freq) {
        osc.frequency.exponentialRampToValueAtTime(Math.max(30, freqEnd), now + dur);
      }
      gain.gain.setValueAtTime(0.0001, now);
      gain.gain.linearRampToValueAtTime(vol || 0.08, now + 0.01);
      gain.gain.exponentialRampToValueAtTime(0.0001, now + dur);
      osc.connect(gain);
      gain.connect(master);
      osc.start(now);
      osc.stop(now + dur + 0.02);
    }
    function noiseBurst(dur, fStart, fMid, fEnd, qVal, peakVol, delay) {
      const a = ensure();
      if (!a || !master) return;
      const now = a.currentTime + (delay || 0);
      const bufLen = Math.max(64, Math.floor(a.sampleRate * dur));
      const buf = a.createBuffer(1, bufLen, a.sampleRate);
      const data = buf.getChannelData(0);
      for (let i = 0; i < bufLen; i++) data[i] = Math.random() * 2 - 1;
      const src = a.createBufferSource();
      src.buffer = buf;
      const filt = a.createBiquadFilter();
      filt.type = 'bandpass';
      filt.frequency.setValueAtTime(fStart, now);
      if (fMid) filt.frequency.exponentialRampToValueAtTime(fMid, now + dur * 0.45);
      if (fEnd) filt.frequency.exponentialRampToValueAtTime(fEnd, now + dur);
      filt.Q.setValueAtTime(qVal || 1.4, now);
      const gain = a.createGain();
      gain.gain.setValueAtTime(0.001, now);
      gain.gain.linearRampToValueAtTime(peakVol || 0.09, now + Math.min(0.22, dur * 0.25));
      gain.gain.exponentialRampToValueAtTime(0.001, now + dur);
      src.connect(filt).connect(gain).connect(master);
      src.start(now);
      src.stop(now + dur + 0.04);
    }
    return {
      isMuted() { return muted; },
      setMuted(v) { muted = !!v; },
      getVolume() { return volume; },
      setVolume(v) {
        const next = Math.max(0, Math.min(1, Number(v) || 0));
        volume = next;
        if (master) master.gain.value = next;
      },
      volTick() {
        tone(440, 620, 0.08, 'sine', 0.08);
      },
      suspend() { if (ctx && ctx.state === 'running') ctx.suspend().catch(function () {}); },
      // --- Shared Nest Sneak signature sounds ---
      armTick() {
        tone(440, 620, 0.085, 'sine', 0.085);
      },
      rocketLaunch() {
        // Authentic Nest Sneak filtered-noise rocket rumble
        noiseBurst(1.45, 160, 520, 240, 1.4, 0.105, 0);
      },
      satCrash() {
        // Authentic Nest Sneak satellite ground crash thud
        tone(165, 42, 0.23, 'triangle', 0.20, 0);
        noiseBurst(0.14, 420, 220, 120, 1.1, 0.06, 0);
      },
      gooseBonk() {
        // Authentic Nest Sneak clean hollow cartoon bonk
        tone(310, 115, 0.14, 'sine', 0.21, 0);
      },
      sunCrack() {
        // Authentic Nest Sneak hollow sun-crack thud + descending twilight chime
        tone(340, 92, 0.19, 'triangle', 0.17, 0);
        [880, 659.25, 523.25].forEach(function (freq, idx) {
          tone(freq, freq, 0.26, 'sine', 0.055, 0.04 + idx * 0.075);
        });
      },
      honk(angry) {
        // Authentic Nest Sneak nasal bandpass-filtered goose HONK
        const a = ensure();
        if (!a || !master) return;
        const now = a.currentTime;
        const osc = a.createOscillator();
        const filt = a.createBiquadFilter();
        const gain = a.createGain();
        osc.type = 'sawtooth';
        const f0 = angry ? 510 : 440;
        const f1 = angry ? 340 : 310;
        const f2 = angry ? 420 : 365;
        osc.frequency.setValueAtTime(f0, now);
        osc.frequency.exponentialRampToValueAtTime(f1, now + 0.13);
        osc.frequency.exponentialRampToValueAtTime(f2, now + 0.23);
        filt.type = 'bandpass';
        filt.frequency.setValueAtTime(angry ? 980 : 840, now);
        filt.Q.setValueAtTime(3.2, now);
        gain.gain.setValueAtTime(0.001, now);
        gain.gain.linearRampToValueAtTime(angry ? 0.19 : 0.14, now + 0.02);
        gain.gain.exponentialRampToValueAtTime(0.001, now + 0.27);
        osc.connect(filt).connect(gain).connect(master);
        osc.start(now);
        osc.stop(now + 0.29);
      },
      honkBite() {
        // Authentic Nest Sneak HONK + sharp CHOMP snap
        this.honk(true);
        tone(220, 65, 0.10, 'triangle', 0.22, 0.06);
      },
      coin() {
        // Nest Sneak pickupTick double sine chime
        tone(520, 520, 0.12, 'sine', 0.065, 0);
        tone(740, 740, 0.13, 'sine', 0.065, 0.06);
      },
      bonusEgg(tier) {
        // Nest Sneak goldenPickup shimmer for golden/silver, crisp bright triad for bronze/speckled
        const notes = tier === 'golden'
          ? [659.25, 880, 1174.66, 1567.98]
          : tier === 'silver'
            ? [587.33, 783.99, 1046.5, 1318.5]
            : [523.25, 659.25, 880];
        notes.forEach(function (freq, i) {
          tone(freq, freq, tier === 'golden' ? 0.22 : 0.16, 'triangle', 0.075, i * 0.055);
        });
      },
      cashout(isGolden) {
        // Authentic Nest Sneak eggWin fanfare
        const notes = isGolden !== false
          ? [523.25, 659.25, 783.99, 1046.5, 1318.5]
          : [493.88, 659.25, 783.99];
        notes.forEach(function (freq, idx) {
          tone(freq, freq, isGolden !== false ? 0.30 : 0.20, isGolden !== false ? 'triangle' : 'sine', 0.085, idx * 0.075);
        });
      },
      // --- Distinct arcade action & hazard SFX ---
      flap() {
        // Crisp airy goose wing-beat
        tone(210, 390, 0.075, 'triangle', 0.065);
        noiseBurst(0.065, 700, 1100, 500, 1.8, 0.03, 0);
      },
      vault() {
        // Clean springy scientist jump-vault hop (distinct from wing flap)
        tone(280, 610, 0.11, 'sine', 0.085);
        tone(420, 780, 0.08, 'triangle', 0.04, 0.025);
      },
      dash() {
        // Quick sprint / dish-boost air whoosh
        noiseBurst(0.14, 900, 1500, 520, 1.3, 0.055, 0);
        tone(460, 220, 0.09, 'sine', 0.045);
      },
      radar() {
        // High-pitched incoming debris radar ping
        tone(980, 980, 0.055, 'sine', 0.048, 0);
        tone(1280, 1280, 0.055, 'sine', 0.038, 0.08);
      },
      chaosAlert() {
        // Distinct 2-pulse campus alarm klaxon
        tone(640, 760, 0.11, 'triangle', 0.075, 0);
        tone(760, 920, 0.14, 'triangle', 0.075, 0.12);
      },
      truckPunt() {
        // Truck bumper thump + comical rising cartoon launch whistle (distinct from satellite hit!)
        tone(150, 72, 0.09, 'triangle', 0.14, 0);
        tone(310, 880, 0.24, 'sine', 0.085, 0.03);
      },
      sciLand() {
        // Muffled road flop / cartoon splat when a scientist lands back on the pavement
        tone(195, 78, 0.11, 'sine', 0.11, 0);
        tone(440, 290, 0.08, 'triangle', 0.045, 0.03);
      },
      yoink() {
        // Mischievous quick up-down zip when a scientist steals a coin or egg
        tone(420, 960, 0.07, 'triangle', 0.075, 0);
        tone(960, 520, 0.09, 'sine', 0.06, 0.06);
      },
      orbitBoom() {
        // Distant high-altitude orbital detonation pop
        noiseBurst(0.24, 520, 260, 110, 1.0, 0.085, 0);
        tone(135, 48, 0.20, 'sine', 0.11, 0);
      },
      metalSmash() {
        // Metallic clang + debris crunch when a rocket blasts floating space junk
        tone(720, 290, 0.16, 'square', 0.055, 0);
        tone(1040, 410, 0.14, 'triangle', 0.065, 0.015);
        noiseBurst(0.18, 1200, 620, 240, 1.5, 0.075, 0);
      },
      rocketRide() {
        // Exciting jet-ignition whoosh + rising whistle when a scientist mounts a floating rocket
        noiseBurst(0.36, 360, 1280, 720, 1.3, 0.08, 0);
        tone(340, 920, 0.26, 'sawtooth', 0.045, 0.02);
      },
      sputter() {
        // Comical 3-puff rocket fuel sputter
        tone(280, 190, 0.055, 'triangle', 0.065, 0);
        tone(220, 150, 0.055, 'triangle', 0.055, 0.075);
        tone(170, 110, 0.07, 'triangle', 0.045, 0.15);
      },
      stomp() {
        // Heavy giant-goose ground slam
        tone(128, 38, 0.24, 'sine', 0.18, 0);
        tone(92, 36, 0.19, 'triangle', 0.11, 0.02);
        noiseBurst(0.14, 240, 140, 80, 1.1, 0.07, 0);
      },
      rivalKo() {
        // Comical rival scientist knockout squish/slide (distinct from satellite crash)
        tone(390, 130, 0.14, 'triangle', 0.10, 0);
        tone(540, 230, 0.18, 'sine', 0.065, 0.05);
      },
      bonk() {
        // Backward-compatible alias for clean Nest Sneak bonk
        this.gooseBonk();
      },
    };
  })();

  function drawCampusCloud(c, x, y, s, nightLvl, alpha) {
    const nl = nightLvl || 0;
    const a = alpha == null ? 1 : alpha;
    if (a <= 0.01) return;
    c.save();
    c.globalAlpha = a;
    c.fillStyle = lerpHex(COL.line, '#44435A', nl);
    rr(c, x - 54 * s + 3.5, y - 12 * s + 4, 108 * s, 24 * s, 12 * s);
    c.fill();
    rr(c, x - 26 * s + 3.5, y - 28 * s + 4, 62 * s, 28 * s, 14 * s);
    c.fill();
    c.fillStyle = lerpHex(COL.white, '#696780', nl);
    rr(c, x - 54 * s, y - 12 * s, 108 * s, 24 * s, 12 * s);
    c.fill();
    rr(c, x - 26 * s, y - 28 * s, 62 * s, 28 * s, 14 * s);
    c.fill();
    c.restore();
  }

  const api = {
    ATOMIC, Q, COL, SIN_LUT, sinQ, cosQ, divFloor, createRng, hashMix, fmtGoose, fmtGooseFloor,
    NEST_SNEAK_EGG_SPEC, rollNestSneakCeiling,
    ell, tri, ln, rr, mix, lerpHex, drawDiamond,
    drawEggShape, drawCoinSprite, drawSatelliteSprite, drawScientistSprite, drawGooseMascot,
    drawRocketFuselage, drawCampusBuilding, drawRocketTruck, drawCampusCloud,
    SFX,
  };
  if (typeof module !== 'undefined' && module.exports) module.exports = api;
  root.GOOSE_ARCADE = api;
})(typeof globalThis !== 'undefined' ? globalThis : window);
