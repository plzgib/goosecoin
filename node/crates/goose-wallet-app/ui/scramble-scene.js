/* Egg Scramble: Track Dash — Upgraded Campus Oval Track 2D Renderer & Dual Keyboard/Mouse Controls */
(function (root) {
  'use strict';

  const C = root.GOOSE_ARCADE;
  const E = root.GOOSE_SCRAMBLE_ENGINE;
  const COL = C.COL;

  const RIVAL_SKINS = ['#F2C7A5', '#D99E73', '#8D5B3E', '#F7D8BE'];
  const RIVAL_HAIRS = ['#2B2A3A', '#6E452B', '#A3623A', '#4A4958'];
  const NIGHT_STARS = [
    [146, 32, 3.2], [238, 22, 3.8], [344, 18, 3.0], [458, 26, 3.6], [534, 42, 3.2],
    [34, 174, 3.0], [668, 194, 3.4], [38, 434, 3.2], [516, 566, 3.0], [210, 568, 3.2],
  ];

  function mountScrambleScene(canvas, hooks) {
    const ctx = canvas.getContext('2d');
    canvas.width = E.W;
    canvas.height = E.H;

    let sim = null;
    let seed = 1;
    let config = null;
    let mode = 'idle'; // idle | playing | celebrate | dead
    let rafId = 0;
    let lastTs = 0;
    let acc = 0;
    let tSec = 0;
    let pStride = 0;
    let gStride = 0;
    let shake = 0;
    let hitStop = 0;
    let nightAmt = 0;
    let celebrateT = 0;
    let celebrateConfettiAcc = 0;
    let celebrateHonked2 = false;
    let postEndT = 0;
    let ambG = { x: E.CX, y: E.CY - 148, ang: -Math.PI / 2, face: 1, seeded: false };
    let gAnim = { face: 1, rear: 0, honk: 0, open: 0, ko: 0, wakeShake: 0 };

    const keys = { up: false, down: false, left: false, right: false, shift: false };
    let pointerDown = false;
    let pointerX = E.CX, pointerY = E.CY + 148;
    let steerPointerId = null;
    let sprintPointerId = null;
    let touchControlsVisible = false;
    let queuedDash = false;
    const TOUCH_SPRINT_BTN = { x: 64, y: E.H - 60, r: 34 };
    const TOUCH_JUMP_BTN = { x: E.W - 64, y: E.H - 60, r: 34 };

    function inTouchPad(pos, btn) {
      const dx = pos[0] - btn.x, dy = pos[1] - btn.y;
      return dx * dx + dy * dy <= (btn.r + 10) * (btn.r + 10);
    }

    function isTextOrModalActive(ev) {
      if (ev.defaultPrevented || ev.ctrlKey || ev.metaKey || ev.altKey) return true;
      const t = ev.target;
      const ae = document.activeElement;
      const isEdit = (el) => Boolean(el && (el.isContentEditable || /^(INPUT|TEXTAREA|SELECT)$/.test(el.tagName)));
      if (isEdit(t) || isEdit(ae)) return true;
      if (document.querySelector('[role="dialog"]:not([hidden]), .modal:not([hidden]), .sheet-back:not([hidden])')) return true;
      return false;
    }

    const particles = [];
    const popups = [];
    const stompRings = [];

    function resetIdle(newSeed, newCfg) {
      seed = (newSeed === undefined || newSeed === null) ? ((Date.now() ^ 0x243f6a88) >>> 0) : (newSeed >>> 0);
      config = newCfg || E.DEFAULT_CONFIG;
      sim = E.createScrambleSim(seed, config);
      mode = 'idle';
      acc = 0;
      shake = 0;
      hitStop = 0;
      nightAmt = 0;
      celebrateT = 0;
      celebrateConfettiAcc = 0;
      celebrateHonked2 = false;
      postEndT = 0;
      ambG = { x: E.CX, y: E.CY - 148, ang: -Math.PI / 2, face: 1, seeded: false };
      gAnim = { face: 1, rear: 0, honk: 0, open: 0, ko: 0, wakeShake: 0 };
      queuedDash = false;
      particles.length = 0;
      popups.length = 0;
      stompRings.length = 0;
    }

    function startRun(newSeed, newCfg) {
      resetIdle(newSeed, newCfg);
      mode = 'playing';
    }

    function spawnBurst(x, y, count, color) {
      for (let i = 0; i < count; i++) {
        const a = Math.random() * Math.PI * 2;
        const spd = 40 + Math.random() * 145;
        particles.push({
          x, y,
          vx: Math.cos(a) * spd,
          vy: Math.sin(a) * spd,
          life: 0.4 + Math.random() * 0.35,
          maxLife: 0.75,
          r: 3.5 + Math.random() * 4.5,
          color: color || COL.white,
        });
      }
    }

    function spawnPopup(x, y, text, color) {
      popups.push({ x, y, text, color: color || COL.ink, life: 1.05, maxLife: 1.05 });
    }

    function canvasPos(ev) {
      const rect = canvas.getBoundingClientRect();
      return [
        ((ev.clientX - rect.left) / rect.width) * E.W,
        ((ev.clientY - rect.top) / rect.height) * E.H,
      ];
    }

    function computeInputByte(snap) {
      let dx = 0, dy = 0;
      if (keys.left) dx -= 1;
      if (keys.right) dx += 1;
      if (keys.up) dy -= 1;
      if (keys.down) dy += 1;

      if (dx === 0 && dy === 0 && pointerDown) {
        const pdx = pointerX - snap.px;
        const pdy = pointerY - snap.py;
        if (pdx * pdx + pdy * pdy > 14 * 14) {
          dx = pdx;
          dy = pdy;
        }
      }

      let dir = 0;
      if (dx !== 0 || dy !== 0) {
        let ang = Math.atan2(dy, dx);
        if (ang < 0) ang += Math.PI * 2;
        const sector = Math.round((ang / (Math.PI * 2)) * 16) % 16;
        dir = sector + 1;
      }
      const dashBit = queuedDash ? 32 : 0;
      const sprintBit = (keys.shift || sprintPointerId !== null) ? 64 : 0;
      queuedDash = false;
      return dir | dashBit | sprintBit;
    }

    function onPointerDown(ev) {
      ev.preventDefault();
      const pos = canvasPos(ev);
      if (ev.pointerType === 'touch') touchControlsVisible = true;
      if (mode === 'idle') {
        pointerX = pos[0];
        pointerY = pos[1];
        if (hooks && hooks.onRequestStart) hooks.onRequestStart();
        else startRun(seed, config);
        pointerDown = true;
        steerPointerId = ev.pointerId;
        return;
      }
      if (ev.button === 2) {
        queuedDash = true;
        return;
      }
      if (touchControlsVisible && mode === 'playing') {
        if (inTouchPad(pos, TOUCH_JUMP_BTN)) {
          queuedDash = true;
          return;
        }
        if (inTouchPad(pos, TOUCH_SPRINT_BTN)) {
          sprintPointerId = ev.pointerId;
          return;
        }
      }
      pointerX = pos[0];
      pointerY = pos[1];
      pointerDown = true;
      steerPointerId = ev.pointerId;
    }
    function onPointerMove(ev) {
      if (!pointerDown || (steerPointerId !== null && ev.pointerId !== steerPointerId)) return;
      const pos = canvasPos(ev);
      pointerX = pos[0];
      pointerY = pos[1];
    }
    function onPointerUp(ev) {
      if (sprintPointerId !== null && ev.pointerId === sprintPointerId) sprintPointerId = null;
      if (steerPointerId === null || ev.pointerId === steerPointerId) {
        pointerDown = false;
        steerPointerId = null;
      }
    }
    function onPointerCancel(ev) {
      if (sprintPointerId !== null && ev.pointerId === sprintPointerId) sprintPointerId = null;
      if (steerPointerId === null || ev.pointerId === steerPointerId) {
        pointerDown = false;
        steerPointerId = null;
      }
      queuedDash = false;
    }
    function onContextMenu(ev) { ev.preventDefault(); }
    function onKeyDown(ev) {
      if (isTextOrModalActive(ev)) return;
      const code = ev.code;
      if (code === 'ShiftLeft' || code === 'ShiftRight') {
        keys.shift = true;
        return;
      }
      if (code === 'ArrowUp' || code === 'KeyW') { ev.preventDefault(); keys.up = true; }
      else if (code === 'ArrowDown' || code === 'KeyS') { ev.preventDefault(); keys.down = true; }
      else if (code === 'ArrowLeft' || code === 'KeyA') { ev.preventDefault(); keys.left = true; }
      else if (code === 'ArrowRight' || code === 'KeyD') { ev.preventDefault(); keys.right = true; }
      else if (code === 'Space') {
        if (mode === 'playing') ev.preventDefault();
        else {
          if (ev.repeat) return;
          if (document.activeElement && document.activeElement.tagName === 'BUTTON') return;
          ev.preventDefault();
          if (hooks && hooks.onRequestStart) hooks.onRequestStart();
          else startRun(seed, config);
          return;
        }
        if (!ev.repeat) queuedDash = true;
        return;
      } else {
        return;
      }
      if (mode === 'idle') {
        if (ev.repeat) return;
        if (hooks && hooks.onRequestStart) hooks.onRequestStart();
        else startRun(seed, config);
      }
    }
    function onKeyUp(ev) {
      const code = ev.code;
      if (code === 'ArrowUp' || code === 'KeyW') keys.up = false;
      else if (code === 'ArrowDown' || code === 'KeyS') keys.down = false;
      else if (code === 'ArrowLeft' || code === 'KeyA') keys.left = false;
      else if (code === 'ArrowRight' || code === 'KeyD') keys.right = false;
      else if (code === 'ShiftLeft' || code === 'ShiftRight') keys.shift = false;
    }
    function onBlur() {
      keys.up = keys.down = keys.left = keys.right = keys.shift = false;
      pointerDown = false;
      steerPointerId = null;
      sprintPointerId = null;
      queuedDash = false;
    }

    canvas.addEventListener('pointerdown', onPointerDown);
    window.addEventListener('pointermove', onPointerMove);
    window.addEventListener('pointerup', onPointerUp);
    window.addEventListener('pointercancel', onPointerCancel);
    canvas.addEventListener('contextmenu', onContextMenu);
    window.addEventListener('keydown', onKeyDown);
    window.addEventListener('keyup', onKeyUp);
    window.addEventListener('blur', onBlur);

    function drawRooftopBeacon(c, x, y, chaosLevel, seedId) {
      if (chaosLevel < 1) return;
      const rate = chaosLevel >= 3 ? 16 : chaosLevel === 2 ? 11 : 6;
      const pulse = 0.5 + 0.5 * Math.sin(tSec * rate + seedId);
      c.save();
      if (pulse > 0.35) {
        const glowR = (chaosLevel >= 2 ? 14 : 9) * pulse;
        c.fillStyle = chaosLevel >= 2
          ? 'rgba(224,122,79,' + (0.36 * pulse).toFixed(2) + ')'
          : 'rgba(244,183,40,' + (0.28 * pulse).toFixed(2) + ')';
        C.ell(c, x, y, glowR, glowR);
      }
      c.fillStyle = chaosLevel >= 2 ? (pulse > 0.5 ? COL.clay : COL.yolk) : (pulse > 0.5 ? COL.yolk : COL.paper2);
      c.strokeStyle = COL.ink;
      c.lineWidth = 1.6;
      c.beginPath();
      c.arc(x, y, 3.6, 0, Math.PI * 2);
      c.fill(); c.stroke();
      c.restore();
    }

    function drawTopRightLaunchpadAndTruck(c, snap) {
      const br = snap.bgRocket;
      const padX = snap.PAD_X;
      const padY = snap.PAD_Y;
      const sc = 0.44;

      // Top-right campus service road leading into the launchpad!
      c.save();
      c.fillStyle = C.lerpHex(COL.paper2, '#4A495F', nightAmt * 0.72);
      C.rr(c, padX - 42, padY - 12, E.W - (padX - 42) + 8, 28, 7);
      c.fill();
      c.fillStyle = C.lerpHex(COL.lineD, '#343347', nightAmt * 0.72);
      c.fillRect(padX - 36, padY - 12, E.W - (padX - 36), 2.5);
      c.fillRect(padX - 36, padY + 14, E.W - (padX - 36), 2.5);
      c.fillStyle = C.lerpHex(COL.white, '#8A88A2', nightAmt * 0.6);
      for (let dx = padX + 16; dx < E.W; dx += 26) {
        c.fillRect(dx, padY + 0.5, 13, 3);
      }
      c.restore();

      // Launchpad slab + gantry tower (matching Nest Sneak / Kessler Goose)
      c.save();
      c.translate(padX, padY);
      c.scale(sc, sc);
      c.fillStyle = COL.paper2;
      C.rr(c, -52, -9, 104, 11, 4);
      c.fill();
      c.strokeStyle = C.lerpHex(COL.ink, COL.paper, nightAmt * 0.65);
      c.lineWidth = 4;
      c.lineCap = 'round';
      C.ln(c, [36, -8, 36, -132]);
      C.ln(c, [50, -8, 50, -132]);
      for (let gy = -18; gy > -120; gy -= 24) C.ln(c, [36, gy, 50, gy - 24]);
      const armX = (br && br.state === 'launching') ? 34 : 16;
      C.ln(c, [36, -100, armX, -100]);
      C.ln(c, [36, -54, armX, -54]);
      c.restore();

      // Rocket Truck rolling in from the right, hoisting full-size rocket upright onto the pad, then rolling off!
      if (br && br.state !== 'wait' && br.truckX > 500 && br.truckX < 795) {
        const truckScale = 0.78;
        C.drawRocketTruck(
          c,
          br.truckX,
          padY + 9,
          truckScale,
          br.bedAngleQ / 256,
          br.hasRocketOnTruck,
          tSec,
          br.state === 'driving' || br.state === 'hoisting',
          sc / truckScale
        );
      }

      // Loaded / igniting / launching rocket on the pad!
      if (br && br.rocketOnPad) {
        c.save();
        const sh = br.state === 'ignite' ? Math.sin(tSec * 70) * 1.8 : 0;
        c.translate(padX + sh, br.rocketY + 4);
        c.scale(sc, sc);
        if (br.state === 'ignite' || br.state === 'launching') {
          const fFlick = 0.85 + 0.30 * Math.sin(tSec * 58);
          const fLen = (br.state === 'launching' ? 62 : 28) * fFlick;
          c.fillStyle = COL.clay;
          C.tri(c, -13, -3, 13, -3, 0, fLen);
          c.fillStyle = COL.yolk;
          C.tri(c, -8.5, -3, 8.5, -3, 0, fLen * 0.72);
          c.fillStyle = COL.white;
          C.tri(c, -4.5, -3, 4.5, -3, 0, fLen * 0.42);
        }
        C.drawRocketFuselage(c, true);
        c.restore();
      }
    }

    function effectiveDishLutAng(snap) {
      return mode === 'playing' ? snap.dishLutAng : (160 + Math.sin(tSec * 1.05) * 24);
    }

    function drawDishTailwindCone(c, snap) {
      const angRad = (effectiveDishLutAng(snap) / 256) * Math.PI * 2;
      c.save();
      c.translate(snap.DISH_X, snap.DISH_Y);
      c.rotate(angRad);
      // Light, airy mint tailwind beam aligned pixel-for-pixel with engine boost cone!
      const grad = c.createLinearGradient(22, 0, 275, 0);
      grad.addColorStop(0, snap.inDishBoost ? 'rgba(127,200,178,0.22)' : 'rgba(127,200,178,0.09)');
      grad.addColorStop(1, 'rgba(127,200,178,0)');
      c.fillStyle = grad;
      c.beginPath();
      c.moveTo(22, -21);
      c.lineTo(275, -37);
      c.lineTo(275, 37);
      c.lineTo(22, 21);
      c.closePath();
      c.fill();

      c.strokeStyle = snap.inDishBoost ? 'rgba(72,158,136,0.44)' : 'rgba(72,158,136,0.20)';
      c.lineWidth = 1.9;
      c.lineCap = 'round';
      for (let w = 0; w < 4; w++) {
        const p = (tSec * 0.85 + w / 4) % 1;
        const dist = 26 + p * 238;
        const halfW = 20 + dist / 16;
        const arcR = halfW / Math.sin(Math.PI * 0.25);
        c.globalAlpha = Math.sin(p * Math.PI) * 0.65;
        c.beginPath();
        c.arc(dist - arcR * Math.cos(Math.PI * 0.25), 0, arcR, -Math.PI * 0.25, Math.PI * 0.25);
        c.stroke();
      }
      c.restore();
    }

    function drawCampusTree(c, x, y, sc, swaySeed, variant) {
      const sway = Math.sin(tSec * (1.8 + (variant % 2) * 0.5) + swaySeed) * 1.6 * sc;
      c.save();
      c.translate(x, y);
      c.scale(sc, sc);
      // Ground shadow
      c.fillStyle = COL.ground;
      C.ell(c, 3, 2, 16, 6);
      // Trunk
      c.fillStyle = C.lerpHex('#8A5A3B', '#3E3339', nightAmt * 0.72);
      c.strokeStyle = COL.ink;
      c.lineWidth = 2;
      C.rr(c, -3.5, -14, 7, 15, 2);
      c.fill(); c.stroke();
      if (variant === 1) {
        // Layered cut-paper pine tree
        const c1 = C.lerpHex('#4C9A84', '#22453F', nightAmt * 0.75);
        const c2 = C.lerpHex('#62B59D', '#2D5951', nightAmt * 0.75);
        c.fillStyle = c1;
        c.strokeStyle = COL.ink;
        c.lineWidth = 2.1;
        c.beginPath();
        c.moveTo(sway * 0.5, -42);
        c.lineTo(15 + sway * 0.2, -16);
        c.lineTo(-15 + sway * 0.2, -16);
        c.closePath();
        c.fill(); c.stroke();
        c.fillStyle = c2;
        c.beginPath();
        c.moveTo(sway, -50);
        c.lineTo(12 + sway * 0.4, -27);
        c.lineTo(-12 + sway * 0.4, -27);
        c.closePath();
        c.fill(); c.stroke();
      } else {
        // Round cut-paper campus oak canopy
        const darkL = C.lerpHex('#4A9983', '#20423C', nightAmt * 0.76);
        const midL = C.lerpHex('#67BB9F', '#2F5E55', nightAmt * 0.76);
        const hiL = C.lerpHex('#8BD2B9', '#3F766B', nightAmt * 0.72);
        c.fillStyle = darkL;
        c.strokeStyle = COL.ink;
        c.lineWidth = 2.1;
        c.beginPath();
        c.arc(-8 + sway * 0.6, -24, 11, 0, Math.PI * 2);
        c.arc(9 + sway * 0.6, -23, 10, 0, Math.PI * 2);
        c.arc(sway, -32, 13, 0, Math.PI * 2);
        c.fill(); c.stroke();
        c.fillStyle = midL;
        C.ell(c, sway * 0.8 - 1, -28, 12.5, 10.5);
        c.fillStyle = hiL;
        C.ell(c, sway - 4, -33, 6.5, 4.8);
      }
      c.restore();
    }

    function drawCampusBush(c, x, y, sc, hasFlowers) {
      c.save();
      c.translate(x, y);
      c.scale(sc, sc);
      c.fillStyle = COL.ground;
      C.ell(c, 2, 2, 14, 4.5);
      c.fillStyle = C.lerpHex('#52A58C', '#244A43', nightAmt * 0.76);
      c.strokeStyle = COL.ink;
      c.lineWidth = 1.9;
      c.beginPath();
      c.arc(-7, -4, 7, 0, Math.PI * 2);
      c.arc(7, -4, 6.5, 0, Math.PI * 2);
      c.arc(0, -8, 8.5, 0, Math.PI * 2);
      c.fill(); c.stroke();
      c.fillStyle = C.lerpHex('#75C7AC', '#35665D', nightAmt * 0.74);
      C.ell(c, -2, -8, 7, 5);
      if (hasFlowers) {
        c.fillStyle = COL.yolk;
        C.ell(c, -6, -6, 2.2, 2.2);
        c.fillStyle = COL.white;
        C.ell(c, 5, -7, 2.1, 2.1);
        c.fillStyle = COL.clay;
        C.ell(c, 1, -3, 2.0, 2.0);
      }
      c.restore();
    }

    function drawLamppost(c, x, y, sc) {
      c.save();
      c.translate(x, y);
      c.scale(sc, sc);
      c.fillStyle = COL.ground;
      C.ell(c, 2, 2, 8, 3);
      c.strokeStyle = COL.ink;
      c.lineWidth = 3;
      c.lineCap = 'round';
      C.ln(c, [0, 0, 0, -34]);
      C.ln(c, [-5, 0, 5, 0]);
      // Warm night-cover light pool!
      if (nightAmt > 0.12) {
        c.save();
        c.globalAlpha = 0.28 * nightAmt;
        c.fillStyle = COL.yolk;
        C.ell(c, 0, -34, 24, 24);
        c.globalAlpha = 0.14 * nightAmt;
        C.ell(c, 0, -4, 28, 12);
        c.restore();
      }
      c.fillStyle = nightAmt > 0.2 ? COL.yolk : COL.paper;
      c.strokeStyle = COL.ink;
      c.lineWidth = 2;
      c.beginPath();
      c.arc(0, -36, 5.2, 0, Math.PI * 2);
      c.fill(); c.stroke();
      c.restore();
    }

    function drawPennantPole(c, x, y, flagCol, chaosLevel, phase) {
      const whip = Math.sin(tSec * (5.5 + chaosLevel * 3.5) + phase) * (2.6 + chaosLevel * 1.1);
      c.save();
      c.translate(x, y);
      c.fillStyle = COL.ground;
      C.ell(c, 2, 2, 7, 2.5);
      c.strokeStyle = COL.ink;
      c.lineWidth = 2.4;
      c.lineCap = 'round';
      C.ln(c, [0, 0, 0, -34]);
      c.fillStyle = flagCol;
      c.lineWidth = 1.8;
      c.beginPath();
      c.moveTo(0, -33);
      c.quadraticCurveTo(10, -32 + whip, 21, -28 + whip * 0.7);
      c.quadraticCurveTo(11, -23 + whip * 0.5, 0, -21);
      c.closePath();
      c.fill(); c.stroke();
      c.fillStyle = COL.yolk;
      C.ell(c, 0, -35, 2.5, 2.5);
      c.restore();
    }

    function drawCampusGroundDecor(c, snap) {
      c.save();

      // Subtle diagonal campus lawn mowing bands so the grass has natural texture
      c.fillStyle = nightAmt > 0.35 ? 'rgba(255,253,247,0.024)' : 'rgba(255,253,247,0.052)';
      for (let sx = -120; sx < E.W + 140; sx += 56) {
        c.beginPath();
        c.moveTo(sx, 0);
        c.lineTo(sx + 26, 0);
        c.lineTo(sx - 94, E.H);
        c.lineTo(sx - 120, E.H);
        c.closePath();
        c.fill();
      }

      const roadCol = C.lerpHex(COL.paper2, '#4A495F', nightAmt * 0.72);
      const roadEdge = C.lerpHex(COL.lineD, '#343347', nightAmt * 0.72);
      const dashCol = C.lerpHex(COL.white, '#8A88A2', nightAmt * 0.6);

      // 1. NW Observatory slim curved walkway linking Annex door cleanly to the track curb (no box!)
      c.strokeStyle = roadEdge;
      c.lineWidth = 14;
      c.lineCap = 'round';
      c.beginPath();
      c.moveTo(132, 92);
      c.quadraticCurveTo(156, 124, 186, 152);
      c.stroke();
      c.strokeStyle = roadCol;
      c.lineWidth = 10;
      c.beginPath();
      c.moveTo(132, 92);
      c.quadraticCurveTo(156, 124, 186, 152);
      c.stroke();

      // 2. SW Science Lab paved service driveway coming in cleanly from the left edge (mirrors NE rocket road!)
      c.fillStyle = roadCol;
      C.rr(c, -8, E.H - 25, 182, 24, 7);
      c.fill();
      c.fillStyle = roadEdge;
      c.fillRect(0, E.H - 25, 170, 2.2);
      c.fillRect(0, E.H - 3, 170, 2.2);
      // Small paved turnout spur for the Lab Utility Cart
      c.fillStyle = roadCol;
      C.rr(c, 22, E.H - 102, 42, 82, 8);
      c.fill();
      c.strokeStyle = roadEdge;
      c.lineWidth = 2;
      C.rr(c, 22, E.H - 102, 42, 82, 8);
      c.stroke();
      // Erase seam where turnout joins driveway
      c.fillStyle = roadCol;
      c.fillRect(24, E.H - 27, 38, 12);
      c.fillStyle = dashCol;
      for (let dx = 10; dx < 156; dx += 24) {
        c.fillRect(dx, E.H - 14.5, 11, 2.5);
      }

      // 3. SE Telemetry insulated orange power/data conduit cable directly on the grass (no box!)
      c.strokeStyle = COL.ink;
      c.lineWidth = 5;
      c.lineCap = 'round';
      c.beginPath();
      c.moveTo(E.W - 132, E.H - 22);
      c.quadraticCurveTo(E.W - 108, E.H - 32, E.W - 84, E.H - 19);
      c.quadraticCurveTo(E.W - 54, E.H - 10, E.W - 26, E.H - 18);
      c.stroke();
      c.strokeStyle = COL.clay;
      c.lineWidth = 2.6;
      c.beginPath();
      c.moveTo(E.W - 132, E.H - 22);
      c.quadraticCurveTo(E.W - 108, E.H - 32, E.W - 84, E.H - 19);
      c.quadraticCurveTo(E.W - 54, E.H - 10, E.W - 26, E.H - 18);
      c.stroke();

      // 4. Trackside corner chevron boards hugging the 4 outer track curves (classic oval test track detail!)
      const chevAngles = [-2.52, -0.62, 0.60, 2.54];
      for (let i = 0; i < chevAngles.length; i++) {
        const a = chevAngles[i];
        const cx = E.CX + Math.cos(a) * (E.OUTER_RX + 15);
        const cy = E.CY + Math.sin(a) * (E.OUTER_RY + 15);
        const tangent = Math.atan2(Math.cos(a) * E.OUTER_RY, -Math.sin(a) * E.OUTER_RX);
        c.save();
        c.translate(cx, cy);
        c.rotate(tangent);
        c.fillStyle = COL.yolk;
        c.strokeStyle = COL.ink;
        c.lineWidth = 1.6;
        C.rr(c, -11, -3.5, 22, 7, 2);
        c.fill(); c.stroke();
        c.strokeStyle = COL.ink;
        c.lineWidth = 1.6;
        C.ln(c, [-5, -2.5, -2, 0, -5, 2.5]);
        C.ln(c, [2, -2.5, 5, 0, 2, 2.5]);
        c.restore();
      }

      // 5. Gentle slow-drifting cloud shadows across the outer campus grass
      c.fillStyle = 'rgba(43,42,58,0.055)';
      for (let i = 0; i < 3; i++) {
        const cx = ((tSec * (10 + i * 3) + i * 270) % (E.W + 220)) - 110;
        const cy = i === 0 ? 52 : i === 1 ? 548 : 292;
        C.ell(c, cx, cy, 58 + i * 8, 20 + i * 3);
        C.ell(c, cx + 32, cy - 5, 36, 15);
      }
      c.restore();
    }

    function drawBleachers(c, x, y) {
      // Cozy 2-tier wooden campus viewing stand facing the oval track!
      c.save();
      c.translate(x, y);
      c.fillStyle = COL.ground;
      C.ell(c, 2, 4, 42, 10);
      // Support posts
      c.strokeStyle = COL.ink;
      c.lineWidth = 2.4;
      C.ln(c, [-32, 0, -32, -19]);
      C.ln(c, [32, 0, 32, -19]);
      C.ln(c, [0, 0, 0, -19]);
      // Back tier plank + front tier plank
      const woodTop = C.lerpHex('#E6B87A', '#69564A', nightAmt * 0.72);
      const woodLow = C.lerpHex('#CF9755', '#55453C', nightAmt * 0.72);
      c.fillStyle = woodTop;
      c.strokeStyle = COL.ink;
      c.lineWidth = 1.9;
      C.rr(c, -38, -22, 76, 7.5, 2.5); c.fill(); c.stroke();
      c.fillStyle = woodLow;
      C.rr(c, -36, -11, 72, 7.5, 2.5); c.fill(); c.stroke();
      // Small safety side rails
      c.strokeStyle = COL.ink;
      c.lineWidth = 2;
      C.ln(c, [-37, -22, -37, -30]);
      C.ln(c, [37, -22, 37, -30]);
      C.ln(c, [-37, -29, 37, -29]);
      c.restore();
    }

    function drawCornerLandmarks(c, snap) {
      const cLvl = snap.chaosLevel || 0;

      // ---- TOP-LEFT: Observatory Quarter (Dome + Control Annex + Solar Array + Bleachers) ----
      // Solar Panel Array grounded directly on the grass at (172, 72)
      c.save();
      c.translate(172, 72);
      c.fillStyle = COL.ground;
      C.ell(c, 2, 3, 20, 6);
      c.strokeStyle = COL.ink;
      c.lineWidth = 2.4;
      C.ln(c, [-8, 0, -8, -8]);
      C.ln(c, [8, 0, 8, -8]);
      c.fillStyle = C.lerpHex('#356D78', '#224554', nightAmt * 0.65);
      c.lineWidth = 2;
      c.beginPath();
      c.moveTo(-19, -7);
      c.lineTo(15, -7);
      c.lineTo(20, -23);
      c.lineTo(-14, -23);
      c.closePath();
      c.fill(); c.stroke();
      c.strokeStyle = 'rgba(255,253,247,0.45)';
      c.lineWidth = 1.1;
      C.ln(c, [-16, -15, 17, -15]);
      C.ln(c, [-3, -7, 2, -23]);
      C.ln(c, [7, -7, 12, -23]);
      c.restore();

      // Observatory Control Annex at (128, 92) with glowing telemetry window & spinning anemometer
      c.save();
      c.translate(128, 92);
      c.fillStyle = COL.ground;
      C.ell(c, 3, 2, 24, 6);
      c.fillStyle = C.lerpHex(COL.white, '#696A80', nightAmt * 0.68);
      c.strokeStyle = COL.ink;
      c.lineWidth = 2.2;
      C.rr(c, -21, -28, 42, 28, 3);
      c.fill(); c.stroke();
      c.fillStyle = C.lerpHex(COL.shade, '#4E4F63', nightAmt * 0.65);
      c.fillRect(8, -27, 12, 26);
      c.fillStyle = COL.ink;
      C.rr(c, -24, -33, 48, 6.5, 2.5);
      c.fill();
      c.fillStyle = (Math.sin(tSec * 2.4) > -0.4 || nightAmt > 0.2) ? COL.mint : COL.yolk;
      c.fillRect(-15, -21, 16, 10);
      c.strokeStyle = COL.ink;
      c.lineWidth = 1.4;
      c.strokeRect(-15, -21, 16, 10);
      c.fillStyle = COL.clay;
      C.rr(c, 7, -16, 9, 16, 2);
      c.fill();
      // Spinning rooftop anemometer
      c.strokeStyle = COL.ink;
      c.lineWidth = 2;
      C.ln(c, [0, -33, 0, -45]);
      const spinX = Math.cos(tSec * (4.2 + cLvl * 3.2)) * 9;
      C.ln(c, [-spinX, -44, spinX, -44]);
      c.fillStyle = COL.clay;
      C.ell(c, -spinX, -44, 2.5, 2.5);
      c.fillStyle = COL.yolk;
      C.ell(c, spinX, -44, 2.5, 2.5);
      c.restore();

      // Main Observatory Dome
      C.drawCampusBuilding(c, 'obs', 66, 92, 0.64, tSec, nightAmt);
      drawRooftopBeacon(c, 66, 36, cLvl, 1);

      // Natural trees & shrubs framing NW Observatory
      drawCampusTree(c, 22, 86, 0.66, 0.4, 1);
      drawCampusBush(c, 100, 96, 0.62, true);
      drawCampusTree(c, 210, 74, 0.56, 1.5, 0);

      // Trackside Wooden Spectator Bleachers in the clear NW meadow wedge!
      drawBleachers(c, 78, 152);

      // ---- TOP-RIGHT: Rocket Launch Complex (Fuel Silos + Launch Control Bunker + Launchpad + Truck) ----
      // Twin Liquid-Fuel Silos directly on grass beside bunker
      c.save();
      const silos = [[496, 78, 28], [516, 82, 24]];
      for (let i = 0; i < silos.length; i++) {
        const sx = silos[i][0], sy = silos[i][1], sh = silos[i][2];
        c.fillStyle = COL.ground;
        C.ell(c, sx + 2, sy + 2, 10, 3.5);
        c.fillStyle = C.lerpHex(COL.white, '#696A80', nightAmt * 0.68);
        c.strokeStyle = COL.ink;
        c.lineWidth = 2;
        C.rr(c, sx - 8, sy - sh, 16, sh, 7);
        c.fill(); c.stroke();
        c.fillStyle = i === 0 ? COL.clay : COL.yolk;
        c.fillRect(sx - 7, sy - sh + 9, 14, 4.5);
      }
      // Overhead fuel pipe feeding Launch Control / Pad
      c.strokeStyle = COL.ink;
      c.lineWidth = 2.4;
      C.ln(c, [504, 62, 538, 62]);
      c.restore();

      // Launch Control Bunker sitting cleanly behind the rocket service road
      c.save();
      c.translate(556, 80);
      c.fillStyle = COL.ground;
      C.ell(c, 3, 2, 26, 6);
      c.fillStyle = C.lerpHex('#E9DFCD', '#57586D', nightAmt * 0.68);
      c.strokeStyle = COL.ink;
      c.lineWidth = 2.2;
      c.beginPath();
      c.moveTo(-22, 0);
      c.lineTo(-19, -24);
      c.lineTo(19, -24);
      c.lineTo(22, 0);
      c.closePath();
      c.fill(); c.stroke();
      c.fillStyle = COL.ink;
      C.rr(c, -15, -19, 30, 8, 2.5);
      c.fill();
      const isIgn = snap.bgRocket && (snap.bgRocket.state === 'ignite' || snap.bgRocket.state === 'launching');
      c.fillStyle = isIgn ? COL.yolk : COL.mint;
      c.fillRect(-12, -16.5, 24, 3.5);
      c.fillStyle = (Math.floor(tSec * (isIgn ? 10 : 2.5)) % 2 === 0) ? (isIgn ? COL.clay : COL.mint) : COL.yolk;
      c.strokeStyle = COL.ink;
      c.lineWidth = 1.4;
      c.beginPath();
      c.arc(14, -27, 3, 0, Math.PI * 2);
      c.fill(); c.stroke();
      c.restore();

      // Active Launchpad Gantry + Service Road + Rocket Truck!
      drawTopRightLaunchpadAndTruck(c, snap);

      // Safety Cones & Whipping Windsock along the launch road edge
      const cones = [[592, 124], [614, 124], [668, 124]];
      for (let i = 0; i < cones.length; i++) {
        const cx = cones[i][0], cy = cones[i][1];
        c.fillStyle = COL.clay;
        c.strokeStyle = COL.ink;
        c.lineWidth = 1.4;
        c.beginPath();
        c.moveTo(cx - 4.5, cy);
        c.lineTo(cx, cy - 9);
        c.lineTo(cx + 4.5, cy);
        c.closePath();
        c.fill(); c.stroke();
        c.fillStyle = COL.white;
        c.fillRect(cx - 2, cy - 5, 4, 1.8);
      }
      c.save();
      c.translate(570, 134);
      const windWave = Math.sin(tSec * (snap.inDishBoost ? 14 : (5 + cLvl * 3))) * (2.4 + cLvl * 1.1);
      c.strokeStyle = COL.ink;
      c.lineWidth = 2.2;
      C.ln(c, [0, 0, 0, -28]);
      c.fillStyle = COL.clay;
      c.lineWidth = 1.6;
      c.beginPath();
      c.moveTo(0, -27);
      c.lineTo(18, -24 + windWave);
      c.lineTo(17, -18 + windWave);
      c.lineTo(0, -19);
      c.closePath();
      c.fill(); c.stroke();
      c.fillStyle = COL.white;
      c.fillRect(6, -24.5 + windWave * 0.4, 4.5, 5.2);
      c.restore();
      drawCampusTree(c, 468, 60, 0.56, 2.1, 0);

      // ---- LEFT & RIGHT CAMPUS TREE FLANKS + MATCHING LAMPPOSTS & TRACK PENNANTS ----
      drawCampusTree(c, 22, 226, 0.72, 1.1, 0);
      drawLamppost(c, 42, 266, 0.86);
      drawPennantPole(c, 30, 344, COL.yolk, cLvl, 0.5);
      drawCampusTree(c, 22, 412, 0.68, 3.2, 1);
      drawCampusBush(c, 44, 434, 0.64, true);

      drawCampusTree(c, E.W - 22, 212, 0.70, 2.4, 1);
      drawLamppost(c, E.W - 40, 266, 0.86);
      drawPennantPole(c, E.W - 32, 346, COL.mint, cLvl, 2.2);
      drawCampusTree(c, E.W - 22, 424, 0.68, 4.1, 0);
      drawCampusBush(c, E.W - 44, 446, 0.64, true);

      // ---- BOTTOM-LEFT: Science Lab + Glass Egg-Research Greenhouse + Driveway Utility Cart ----
      // Parked Lab Utility Cart neatly on the paved turnout spur at (43, E.H - 86)
      c.save();
      c.translate(43, E.H - 86);
      c.fillStyle = COL.ground;
      C.ell(c, 1, 4, 16, 4.5);
      c.fillStyle = C.lerpHex(COL.white, '#696A80', nightAmt * 0.68);
      c.strokeStyle = COL.ink;
      c.lineWidth = 1.9;
      C.rr(c, -14, -10, 28, 11, 4); c.fill(); c.stroke();
      c.fillStyle = COL.mint;
      c.fillRect(-10, -8, 10, 5);
      c.strokeStyle = COL.ink;
      c.lineWidth = 1.8;
      C.ln(c, [-10, -10, -10, -20]);
      C.ln(c, [8, -10, 8, -20]);
      c.fillStyle = COL.yolk;
      C.rr(c, -13, -23, 25, 4.5, 2); c.fill(); c.stroke();
      c.fillStyle = COL.ink;
      C.ell(c, -8, 2, 4, 4);
      C.ell(c, 8, 2, 4, 4);
      c.fillStyle = COL.paper2;
      C.ell(c, -8, 2, 1.6, 1.6);
      C.ell(c, 8, 2, 1.6, 1.6);
      if (cLvl >= 2 && Math.sin(tSec * 14) > 0) {
        c.fillStyle = COL.clay;
        C.ell(c, -1, -25, 3.2, 3.2);
      }
      c.restore();

      // Bio-Research Glass Greenhouse Dome at (146, E.H - 16) — clean translucent hex glass + glowing eggs!
      c.save();
      c.translate(146, E.H - 16);
      c.fillStyle = COL.ground;
      C.ell(c, 3, 2, 27, 6.5);
      // Warm interior glow (especially cozy during Night Cover!)
      c.fillStyle = C.lerpHex('#C4ECE0', '#4A897D', nightAmt * 0.68);
      c.strokeStyle = COL.ink;
      c.lineWidth = 2.2;
      c.beginPath();
      c.arc(0, -4, 23, Math.PI, 0);
      c.lineTo(23, 0);
      c.lineTo(-23, 0);
      c.closePath();
      c.fill();
      if (nightAmt > 0.15) {
        c.save();
        c.globalAlpha = 0.28 * nightAmt;
        c.fillStyle = COL.yolk;
        C.ell(c, 0, -10, 20, 14);
        c.restore();
      }
      // Incubated Golden & White Goose Eggs inside the greenhouse
      c.fillStyle = COL.yolk;
      c.strokeStyle = COL.ink;
      c.lineWidth = 1.4;
      c.beginPath();
      c.ellipse(-7, -9, 4.2, 5.5, 0, 0, Math.PI * 2);
      c.fill(); c.stroke();
      c.fillStyle = COL.white;
      c.beginPath();
      c.ellipse(6, -8, 3.8, 4.9, 0, 0, Math.PI * 2);
      c.fill(); c.stroke();
      // Glass dome highlight & curved structural ribs
      c.strokeStyle = 'rgba(255,253,247,0.65)';
      c.lineWidth = 2.2;
      c.beginPath();
      c.arc(0, -4, 18.5, Math.PI * 1.15, Math.PI * 1.48);
      c.stroke();
      c.strokeStyle = COL.ink;
      c.lineWidth = 2.2;
      c.beginPath();
      c.arc(0, -4, 23, Math.PI, 0);
      c.lineTo(23, 0);
      c.lineTo(-23, 0);
      c.closePath();
      c.stroke();
      c.lineWidth = 1.4;
      c.beginPath();
      c.ellipse(0, -4, 10, 23, 0, Math.PI, 0);
      c.stroke();
      C.ln(c, [-23, -4, 23, -4]);
      c.restore();

      // Main Science Lab Building + Supply Crates beside loading side
      C.drawCampusBuilding(c, 'lab', 74, E.H - 16, 0.58, tSec, nightAmt);
      drawRooftopBeacon(c, 50, E.H - 64, cLvl, 2);
      c.save();
      c.translate(20, E.H - 18);
      c.fillStyle = C.lerpHex('#D99B52', '#644E3F', nightAmt * 0.7);
      c.strokeStyle = COL.ink;
      c.lineWidth = 1.7;
      C.rr(c, -10, -13, 13, 13, 2); c.fill(); c.stroke();
      C.ln(c, [-9, -12, 2, -1]);
      c.fillStyle = COL.yolk;
      C.rr(c, -6, -24, 11, 11, 2); c.fill(); c.stroke();
      c.restore();
      drawCampusBush(c, 180, E.H - 16, 0.64, true);

      // ---- BOTTOM-RIGHT: Comms Control Trailer + Scanning Radio Dish + Radio Mast (directly on grass!) ----
      c.save();
      c.translate(E.W - 150, E.H - 15);
      c.fillStyle = COL.ground;
      C.ell(c, 2, 2, 28, 6.5);
      c.fillStyle = C.lerpHex(COL.white, '#696A80', nightAmt * 0.68);
      c.strokeStyle = COL.ink;
      c.lineWidth = 2.2;
      C.rr(c, -26, -28, 52, 25, 4);
      c.fill(); c.stroke();
      c.fillStyle = COL.mint;
      c.fillRect(-25, -12, 50, 4.5);
      // Animated green radar scope window
      c.fillStyle = COL.ink;
      C.rr(c, -19, -23, 16, 10, 2); c.fill();
      c.strokeStyle = COL.mint;
      c.lineWidth = 1.4;
      c.beginPath();
      c.arc(-11, -18, 3.6, 0, Math.PI * 2);
      c.stroke();
      const swpA = tSec * 3.8;
      C.ln(c, [-11, -18, -11 + Math.cos(swpA) * 3.5, -18 + Math.sin(swpA) * 3.5]);
      // Door + spinning roof radar bar
      c.fillStyle = COL.clay;
      C.rr(c, 8, -22, 11, 18, 2); c.fill();
      c.strokeStyle = COL.ink;
      c.lineWidth = 2;
      C.ln(c, [0, -28, 0, -37]);
      const rSpin = Math.cos(tSec * (3.2 + cLvl * 2.5)) * 10;
      c.lineWidth = 2.6;
      C.ln(c, [-rSpin, -37, rSpin, -37]);
      c.fillStyle = COL.ink;
      C.ell(c, -15, 0, 4.5, 4.5);
      C.ell(c, 15, 0, 4.5, 4.5);
      c.restore();

      const dishVisualAng = ((effectiveDishLutAng(snap) - 192) / 256) * Math.PI * 2;
      C.drawCampusBuilding(c, 'dish', E.W - 84, E.H - 16, 0.54, tSec, nightAmt, { dishAng: dishVisualAng });
      C.drawCampusBuilding(c, 'mast', E.W - 26, E.H - 16, 0.54, tSec, nightAmt);
      drawRooftopBeacon(c, E.W - 68, E.H - 28, cLvl, 3);
      drawCampusBush(c, E.W - 188, E.H - 16, 0.62, false);
    }

    function drawCampusDistractions(c, snap) {
      const cLvl = snap.chaosLevel || 0;
      const panicked = (mode === 'playing') && (snap.gState === 'rage' || cLvl >= 2);
      const rocketActive = snap.bgRocket && (snap.bgRocket.state === 'driving' || snap.bgRocket.state === 'hoisting' || snap.bgRocket.state === 'ignite' || snap.bgRocket.state === 'launching');

      // 1. Cohesive Spectator Scientists — seated/cheering together in the NW Bleachers + Launch & Lab crew!
      //    (Smaller scale 0.62 & hideNet=true so they are unmistakably spectators, never track rivals!)
      const spectators = [
        { x: 56, y: 141, face: 1, skin: 1, hair: 2, phase: 0.3, excited: panicked, line: 'WATCH OUT!' },
        { x: 78, y: 141, face: 1, skin: 0, hair: 0, phase: 1.4, excited: panicked, line: 'GO GO!' },
        { x: 100, y: 141, face: 1, skin: 3, hair: 1, phase: 2.5, excited: panicked, line: 'MY DATA!' },
        { x: 534, y: 86, face: 1, skin: 2, hair: 0, phase: 3.6, excited: panicked || rocketActive, line: rocketActive ? 'LAUNCH!' : 'CLEAR PAD!' },
        { x: 112, y: E.H - 18, face: 1, skin: 1, hair: 3, phase: 4.8, excited: panicked, line: 'HONK?!' },
      ];
      for (let i = 0; i < spectators.length; i++) {
        const sp = spectators[i];
        const hop = sp.excited ? Math.abs(Math.sin(tSec * 9.5 + sp.phase)) * 4.8 : Math.abs(Math.sin(tSec * 2.4 + sp.phase)) * 1.2;
        C.drawScientistSprite(c, sp.x, sp.y - hop, {
          scale: 0.62,
          face: sp.face,
          stride: tSec * (sp.excited ? 12 : 2.6) + sp.phase,
          run: sp.excited ? 0.85 : 0.15,
          skin: RIVAL_SKINS[sp.skin % RIVAL_SKINS.length],
          hair: RIVAL_HAIRS[sp.hair % RIVAL_HAIRS.length],
          hideNet: true,
          netAngle: sp.excited ? -1.3 : -0.3,
          alert: sp.excited && (Math.sin(tSec * 3.1 + sp.phase) > 0.35),
          tSec: tSec,
        });
        if (sp.excited && mode === 'playing' && Math.sin(tSec * 1.35 + sp.phase * 2.1) > 0.76) {
          c.save();
          c.font = '800 8.5px "Bricolage Grotesque", sans-serif';
          const tw = Math.ceil(c.measureText(sp.line).width) + 12;
          const bx = Math.max(6, Math.min(E.W - tw - 6, sp.x - tw / 2));
          const by = sp.y - 42 - hop;
          c.fillStyle = COL.white;
          c.strokeStyle = COL.ink;
          c.lineWidth = 1.6;
          C.rr(c, bx, by, tw, 15, 5);
          c.fill(); c.stroke();
          c.fillStyle = COL.clayD;
          c.textAlign = 'center';
          c.textBaseline = 'middle';
          c.fillText(sp.line, bx + tw / 2, by + 8);
          c.restore();
        }
      }

      // 2. Campus Telemetry Camera Drone patrolling strictly outside the track with soft scanner beam!
      const droneAng = tSec * (0.38 + cLvl * 0.15);
      const rawDx = E.CX + Math.cos(droneAng) * 324;
      const rawDy = E.CY + Math.sin(droneAng) * 254;
      const droneX = Math.max(26, Math.min(E.W - 26, rawDx));
      const droneY = Math.max(22, Math.min(E.H - 22, rawDy));
      const droneBob = Math.sin(tSec * 7.2) * 3.0;
      c.save();
      c.fillStyle = 'rgba(43,42,58,0.16)';
      C.ell(c, droneX, droneY + 18, 10, 3.5);
      c.translate(droneX, droneY + droneBob);
      // Soft scanning spotlight cone aimed downward (glows warmly during Night Cover!)
      c.save();
      c.fillStyle = nightAmt > 0.25
        ? ('rgba(244,183,40,' + (0.14 + nightAmt * 0.12).toFixed(2) + ')')
        : 'rgba(255,253,247,0.10)';
      C.tri(c, -2, 3, 2, 3, 0, 26);
      C.tri(c, -3, 3, 3, 3, -10, 24);
      C.tri(c, -3, 3, 3, 3, 10, 24);
      c.restore();
      c.rotate(Math.cos(droneAng) * 0.14);
      c.strokeStyle = COL.ink;
      c.lineWidth = 2.2;
      C.ln(c, [-13, -3, 13, -3]);
      const rBlur = 5.5 + Math.sin(tSec * 48) * 2.2;
      c.strokeStyle = 'rgba(43,42,58,0.55)';
      c.lineWidth = 2;
      C.ln(c, [-13 - rBlur, -6, -13 + rBlur, -6]);
      C.ln(c, [13 - rBlur, -6, 13 + rBlur, -6]);
      c.fillStyle = COL.white;
      c.strokeStyle = COL.ink;
      c.lineWidth = 1.9;
      C.rr(c, -8, -5, 16, 9, 4);
      c.fill(); c.stroke();
      c.fillStyle = COL.ink;
      C.ell(c, 0, 1, 3, 3);
      c.fillStyle = (Math.floor(tSec * (4 + cLvl * 3)) % 2 === 0) ? COL.clay : COL.mint;
      C.ell(c, 0, 1, 1.5, 1.5);
      if (Math.sin(tSec * 3.7) > 0.96) {
        C.drawDiamond(c, 0, 8, 6.5, COL.white);
      }
      c.restore();

      // 3. Escalating High-Chaos Campus Distractions (clean & calm at Tier 1; hectic as Nest nears 1.00 G!)
      if (cLvl >= 1) {
        // Distant V-formation flock of geese gliding across top campus sky
        const flockX = E.W + 60 - ((tSec * (32 + cLvl * 14)) % (E.W + 180));
        const flockY = 24 + Math.sin(tSec * 1.3) * 7;
        c.save();
        c.strokeStyle = C.lerpHex(COL.ink, COL.paper, nightAmt * 0.72);
        c.lineWidth = 2;
        c.lineCap = 'round';
        const offsets = [[0, 0], [14, -7], [16, 7], [28, -12], [30, 12]];
        for (let i = 0; i < offsets.length; i++) {
          const bx = flockX + offsets[i][0];
          const by = flockY + offsets[i][1];
          const flap = Math.sin(tSec * 10 + i * 0.9) * 3.2;
          c.beginPath();
          c.moveTo(bx - 5, by - flap);
          c.quadraticCurveTo(bx - 2, by - 3, bx, by);
          c.quadraticCurveTo(bx + 2, by - 3, bx + 5, by - flap);
          c.stroke();
        }
        c.restore();

        // Wind-blown loose lab notes & stray white feathers across the outer edges
        const sheetCount = cLvl >= 3 ? 4 : 2;
        for (let i = 0; i < sheetCount; i++) {
          const sp = 32 + i * 11 + cLvl * 10;
          const px = ((tSec * sp + i * 195) % (E.W + 80)) - 40;
          const bandY = (i % 2 === 0) ? (30 + Math.sin(tSec * 2.4 + i * 2.1) * 12) : (E.H - 32 + Math.cos(tSec * 2.1 + i) * 10);
          c.save();
          c.translate(px, bandY);
          c.rotate(Math.sin(tSec * 4.5 + i * 1.7) * 0.35);
          c.fillStyle = COL.white;
          c.strokeStyle = COL.ink;
          c.lineWidth = 1.4;
          if (i % 2 === 0) {
            C.rr(c, -5, -4, 10, 8, 1.5);
            c.fill(); c.stroke();
            c.strokeStyle = COL.mute;
            c.lineWidth = 1;
            C.ln(c, [-3, -1, 3, -1]);
            C.ln(c, [-3, 1.5, 2, 1.5]);
          } else {
            // Drifting white goose feather
            c.beginPath();
            c.ellipse(0, 0, 7, 2.8, -0.2, 0, Math.PI * 2);
            c.fill(); c.stroke();
          }
          c.restore();
        }
      }
    }

    function drawCentralNest(c) {
      const cx = E.CX, cy = E.CY;
      c.save();

      // Lush central meadow island framed by crisp curb!
      c.fillStyle = C.lerpHex(COL.grass, '#325951', nightAmt * 0.72);
      c.strokeStyle = COL.ink;
      c.lineWidth = 3;
      c.beginPath();
      c.ellipse(cx, cy, E.NEST_RX + 4, E.NEST_RY + 4, 0, 0, Math.PI * 2);
      c.fill();
      c.stroke();

      // Subtle inner meadow ring highlight
      c.strokeStyle = C.lerpHex('#87CCB6', '#46746A', nightAmt * 0.72);
      c.lineWidth = 2.5;
      c.beginPath();
      c.ellipse(cx, cy, E.NEST_RX - 5, E.NEST_RY - 5, 0, 0, Math.PI * 2);
      c.stroke();

      // Grass tufts & tiny pastel wildflowers around the nest island
      const islandTufts = [
        [-96, -30], [94, -26], [-88, 38], [86, 42], [0, -68], [-44, 62], [48, 60],
      ];
      c.strokeStyle = C.lerpHex(COL.grassD, '#25443E', nightAmt * 0.7);
      c.lineWidth = 2;
      c.lineCap = 'round';
      for (let i = 0; i < islandTufts.length; i++) {
        const tx = cx + islandTufts[i][0], ty = cy + islandTufts[i][1];
        C.ln(c, [tx - 4, ty, tx - 6, ty - 6]);
        C.ln(c, [tx, ty, tx, ty - 8]);
        C.ln(c, [tx + 4, ty, tx + 6, ty - 6]);
        if (i % 2 === 0) {
          c.fillStyle = i === 0 ? COL.yolk : COL.white;
          C.ell(c, tx + 9, ty - 3, 2.8, 2.8);
        }
      }

      // ---- Authentic Layered Cut-Paper Woven Goose Nest ----
      // Ground shadow under nest
      c.fillStyle = 'rgba(43,42,58,0.24)';
      C.ell(c, cx + 4, cy + 12, 78, 45);

      // Protruding outer straw twigs radiating around rim
      c.strokeStyle = COL.ink;
      c.lineWidth = 4.5;
      c.lineCap = 'round';
      const twigs = [
        [-72, 2, -84, -6], [-62, 22, -78, 28], [-34, 36, -42, 46],
        [36, 36, 46, 45], [64, 20, 79, 25], [71, 0, 84, -8],
        [-52, -26, -66, -34], [54, -24, 68, -32],
      ];
      for (let i = 0; i < twigs.length; i++) {
        const tw = twigs[i];
        c.strokeStyle = COL.ink;
        c.lineWidth = 5;
        C.ln(c, [cx + tw[0], cy + tw[1], cx + tw[2], cy + tw[3]]);
        c.strokeStyle = i % 2 === 0 ? '#D99B52' : COL.clay;
        c.lineWidth = 2.4;
        C.ln(c, [cx + tw[0], cy + tw[1], cx + tw[2], cy + tw[3]]);
      }

      // Outer woven nest bowl
      c.fillStyle = '#BA6F3B';
      c.strokeStyle = COL.ink;
      c.lineWidth = 3;
      c.beginPath();
      c.ellipse(cx, cy + 4, 74, 42, 0, 0, Math.PI * 2);
      c.fill();
      c.stroke();

      // Lighter woven rim band
      c.fillStyle = '#D99B52';
      c.beginPath();
      c.ellipse(cx, cy + 1, 66, 35, 0, 0, Math.PI * 2);
      c.fill();

      // Cozy deep interior bowl
      c.fillStyle = '#4B3429';
      c.strokeStyle = COL.ink;
      c.lineWidth = 2.4;
      c.beginPath();
      c.ellipse(cx, cy - 1, 52, 25, 0, 0, Math.PI * 2);
      c.fill();
      c.stroke();

      // Half-tucked prized Goose Eggs nestled inside the central bowl!
      c.save();
      c.beginPath();
      c.ellipse(cx, cy - 1, 50, 24, 0, 0, Math.PI * 2);
      c.clip();
      C.drawEggShape(c, cx - 22, cy + 2, 0.50, 'white');
      C.drawEggShape(c, cx + 21, cy + 3, 0.50, 'brown');
      C.drawEggShape(c, cx, cy - 2, 0.56, 'golden');
      c.restore();

      // Golden sparkle atop center Golden Egg
      C.drawDiamond(c, cx + 10, cy - 14, 4.2 * (0.75 + 0.25 * Math.sin(tSec * 6)), COL.yolk);

      // Front crisscrossing straw strands hugging the tucked eggs!
      c.lineCap = 'round';
      const frontStraws = [
        [-58, 12, -16, 28, '#F4B728'],
        [-30, 24, 24, 29, '#E6B86A'],
        [14, 27, 58, 13, '#F4B728'],
        [-48, 22, -4, 34, '#8D4B22'],
        [4, 33, 48, 21, '#8D4B22'],
      ];
      for (let i = 0; i < frontStraws.length; i++) {
        const fs = frontStraws[i];
        c.strokeStyle = COL.ink;
        c.lineWidth = 5;
        C.ln(c, [cx + fs[0], cy + fs[1], cx + fs[2], cy + fs[3]]);
        c.strokeStyle = fs[4];
        c.lineWidth = 2.4;
        C.ln(c, [cx + fs[0], cy + fs[1], cx + fs[2], cy + fs[3]]);
      }

      // Miniature wooden campus sign beside the nest: "KEEP OUT"
      c.save();
      c.translate(cx + 84, cy + 16);
      c.rotate(0.14);
      c.fillStyle = COL.ink;
      c.fillRect(-2, 4, 4, 16);
      c.fillStyle = COL.paper;
      c.strokeStyle = COL.ink;
      c.lineWidth = 2;
      C.rr(c, -22, -11, 44, 18, 4);
      c.fill(); c.stroke();
      c.fillStyle = COL.clayD;
      c.font = '800 8px "Bricolage Grotesque", sans-serif';
      c.textAlign = 'center';
      c.textBaseline = 'middle';
      c.fillText('KEEP OUT', 0, -1.5);
      c.restore();

      c.restore();
    }

    function drawArena(c, snap) {
      const targetNight = snap.nightTicks > 0 ? 1 : 0;
      nightAmt += (targetNight - nightAmt) * 0.06;
      const cLvl = snap.chaosLevel || 0;

      // Campus grass background (shifts smoothly under Night Cover!)
      c.fillStyle = C.lerpHex(COL.grass, '#274340', nightAmt * 0.85);
      c.fillRect(0, 0, E.W, E.H);

      // Campus paved courtyards, lawn stripes, duck pond, fences & cloud shadows
      drawCampusGroundDecor(c, snap);

      // Twinkling stars around outer lawn during Night Cover!
      if (nightAmt > 0.1) {
        c.save();
        c.globalAlpha = nightAmt * 0.85;
        for (let i = 0; i < NIGHT_STARS.length; i++) {
          const st = NIGHT_STARS[i];
          const tw = 0.6 + 0.4 * Math.sin(tSec * 3.4 + i * 1.9);
          C.drawDiamond(c, st[0], st[1], st[2] * tw, i % 3 === 0 ? COL.yolk : COL.white);
        }
        c.restore();
      }

      // Subtle grass tufts
      c.strokeStyle = C.lerpHex(COL.grassD, '#1E3532', nightAmt * 0.8);
      c.lineWidth = 2.2;
      c.lineCap = 'round';
      const tufts = [[34, 240], [670, 260], [32, 370], [668, 365], [176, 562], [516, 560], [352, 42]];
      for (let i = 0; i < tufts.length; i++) {
        const tx = tufts[i][0], ty = tufts[i][1];
        C.ln(c, [tx - 5, ty, tx - 8, ty - 7]);
        C.ln(c, [tx, ty, tx, ty - 9]);
        C.ln(c, [tx + 5, ty, tx + 8, ty - 7]);
      }

      // Outer Campus Oval Running Track (thinner & crisper!)
      c.save();
      c.fillStyle = C.lerpHex(COL.grassD, '#1B2F2D', nightAmt * 0.85);
      C.ell(c, E.CX + 4, E.CY + 6, E.OUTER_RX + 6, E.OUTER_RY + 6);

      // Outer white/cream track curb
      c.fillStyle = C.lerpHex(COL.paper2, '#4A495F', nightAmt * 0.65);
      c.strokeStyle = COL.ink;
      c.lineWidth = 3.2;
      c.beginPath();
      c.ellipse(E.CX, E.CY, E.OUTER_RX + 4, E.OUTER_RY + 4, 0, 0, Math.PI * 2);
      c.fill();
      c.stroke();

      // Warm running-track clay surface
      c.fillStyle = C.lerpHex('#EBD7B7', '#5E5358', nightAmt * 0.68);
      c.beginPath();
      c.ellipse(E.CX, E.CY, E.OUTER_RX - 5, E.OUTER_RY - 5, 0, 0, Math.PI * 2);
      c.fill();

      // Subtle inner/outer lane stripes + dashed centerline
      c.strokeStyle = nightAmt > 0.35 ? 'rgba(246,234,215,0.22)' : 'rgba(205,185,149,0.75)';
      c.lineWidth = 2;
      c.beginPath();
      c.ellipse(E.CX, E.CY, (E.OUTER_RX * 0.72 + E.NEST_RX * 0.28), (E.OUTER_RY * 0.72 + E.NEST_RY * 0.28), 0, 0, Math.PI * 2);
      c.stroke();
      c.beginPath();
      c.ellipse(E.CX, E.CY, (E.OUTER_RX * 0.28 + E.NEST_RX * 0.72), (E.OUTER_RY * 0.28 + E.NEST_RY * 0.72), 0, 0, Math.PI * 2);
      c.stroke();

      c.strokeStyle = nightAmt > 0.35 ? 'rgba(255,253,247,0.45)' : 'rgba(255,253,247,0.88)';
      c.lineWidth = 3;
      c.setLineDash([14, 12]);
      c.beginPath();
      c.ellipse(E.CX, E.CY, (E.OUTER_RX + E.NEST_RX) * 0.5, (E.OUTER_RY + E.NEST_RY) * 0.5, 0, 0, Math.PI * 2);
      c.stroke();
      c.setLineDash([]);

      // Painted checkered Start/Finish strip at bottom straightaway!
      const sfTop = E.CY + E.NEST_RY + 6;
      const sfH = (E.OUTER_RY - E.NEST_RY) - 14;
      const sq = 11;
      const rows = Math.floor(sfH / sq);
      for (let r = 0; r < rows; r++) {
        for (let col = 0; col < 2; col++) {
          c.fillStyle = (r + col) % 2 === 0
            ? (nightAmt > 0.35 ? 'rgba(255,253,247,0.55)' : 'rgba(255,253,247,0.85)')
            : (nightAmt > 0.35 ? 'rgba(43,42,58,0.55)' : 'rgba(43,42,58,0.28)');
          c.fillRect(E.CX - sq + col * sq, sfTop + r * sq, sq, sq);
        }
      }
      c.restore();

      // Sweeping Radio Dish tailwind beam (rendered over track, under runners & eggs!)
      drawDishTailwindCone(c, snap);

      // Gorgeous layered central nest island
      drawCentralNest(c);

      // Corner campus buildings + active top-right Rocket Truck & Launchpad!
      drawCornerLandmarks(c, snap);

      // Lively campus perimeter distractions (spectators, camera drone, drifting notes & flock!)
      drawCampusDistractions(c, snap);

      // Stage 3 Kessler Panic distant lightning shimmer or Goose Rage red rim!
      if (cLvl >= 3 && mode === 'playing') {
        const fw = Math.sin(tSec * 19.3) * Math.sin(tSec * 7.1);
        if (fw > 0.88) {
          c.save();
          c.fillStyle = 'rgba(255,253,247,' + ((fw - 0.88) * 1.1).toFixed(2) + ')';
          c.fillRect(0, 0, E.W, E.H);
          c.restore();
        }
      }
      if (snap.gState === 'rage' && mode === 'playing') {
        c.save();
        c.strokeStyle = 'rgba(224,122,79,' + (0.35 + 0.25 * Math.sin(tSec * 14)) + ')';
        c.lineWidth = 12;
        c.strokeRect(6, 6, E.W - 12, E.H - 12);
        c.restore();
      } else if (cLvl >= 2 && mode === 'playing') {
        const p = 0.5 + 0.5 * Math.sin(tSec * (cLvl >= 3 ? 9 : 4.5));
        c.save();
        c.strokeStyle = cLvl >= 3
          ? 'rgba(224,122,79,' + (0.20 + 0.20 * p).toFixed(2) + ')'
          : 'rgba(244,183,40,' + (0.12 + 0.12 * p).toFixed(2) + ')';
        c.lineWidth = cLvl >= 3 ? 8 : 5;
        c.strokeRect(0, 0, E.W, E.H);
        c.restore();
      }
    }

    function drawExtraRunPickup(c, x, y) {
      const flap = Math.sin(tSec * 11) * 0.28;
      const pulse = 18 + Math.sin(tSec * 5.5) * 3;
      c.save();
      c.translate(x, y);
      c.fillStyle = 'rgba(127,200,178,0.34)';
      C.ell(c, 0, 0, pulse, pulse);
      for (let side = -1; side <= 1; side += 2) {
        c.save();
        c.scale(side, 1);
        c.translate(9, -1);
        c.rotate(-0.2 + flap);
        c.fillStyle = COL.white;
        c.strokeStyle = COL.ink;
        c.lineWidth = 2;
        c.beginPath();
        c.ellipse(6, -2, 9, 4.8, -0.25, 0, Math.PI * 2);
        c.fill(); c.stroke();
        c.restore();
      }
      c.fillStyle = COL.yolk;
      C.ell(c, 2, 2, 12, 12);
      c.fillStyle = COL.mint;
      c.strokeStyle = COL.ink;
      c.lineWidth = 2.4;
      c.beginPath();
      c.arc(0, 0, 12, 0, Math.PI * 2);
      c.fill(); c.stroke();
      c.fillStyle = COL.ink;
      c.font = '800 11.5px "Bricolage Grotesque", sans-serif';
      c.textAlign = 'center';
      c.textBaseline = 'middle';
      c.fillText('+1', 0, 0.5);
      c.restore();
    }

    function drawEggs(c, snap) {
      for (let i = 0; i < snap.eggs.length; i++) {
        const eg = snap.eggs[i];
        const ex = eg.xQ >> 8;
        const ey = eg.yQ >> 8;
        const frac = Math.max(0, eg.life / eg.maxLife);
        const blink = frac < 0.25 && Math.floor(tSec * 12) % 2 === 0;
        const bob = Math.sin(tSec * 5.2 + eg.id) * 2.5;

        if (eg.extraFlight) {
          if (!blink) drawExtraRunPickup(c, ex, ey + bob);
          continue;
        }
        c.save();
        c.fillStyle = COL.ground;
        C.ell(c, ex, ey + 13, 14, 5);
        c.strokeStyle = frac < 0.28 ? COL.clayD : (eg.kind === 'golden' ? COL.yolkD : COL.mintD);
        c.lineWidth = 2.6;
        c.beginPath();
        c.arc(ex, ey + 2, 18, -Math.PI / 2, -Math.PI / 2 + Math.PI * 2 * frac);
        c.stroke();

        if (!blink) {
          const sc = (eg.kind === 'golden' || eg.kind === 'silver') ? 0.56 : 0.48;
          C.drawEggShape(c, ex, ey + bob, sc, eg.kind);
          if (eg.kind === 'golden' || eg.kind === 'silver' || eg.kind === 'bronze') {
            C.drawDiamond(c, ex + 14, ey - 13 + bob, 4.5, eg.kind === 'golden' ? COL.yolk : COL.white);
          }
        }
        c.restore();
      }
    }

    function drawWrecks(c, snap) {
      for (let i = 0; i < snap.wrecks.length; i++) {
        const wk = snap.wrecks[i];
        const wx = wk.xQ >> 8, wy = wk.yQ >> 8;
        const expiring = wk.life < 120;
        if (expiring && Math.floor(tSec * 12) % 2 === 0) continue;

        c.save();
        c.fillStyle = COL.ground;
        C.ell(c, wx + 2, wy + 5, wk.r + 3, wk.r * 0.72);
        c.fillStyle = COL.clayD;
        c.strokeStyle = COL.ink;
        c.lineWidth = 2.2;
        c.beginPath();
        c.ellipse(wx, wy + 2, wk.r, wk.r * 0.68, 0, 0, Math.PI * 2);
        c.fill(); c.stroke();
        c.fillStyle = COL.ink;
        C.ell(c, wx, wy + 2, wk.r * 0.62, wk.r * 0.40);

        const rot = ((wk.rotQ / 256) * Math.PI * 2) * 0.35 - 0.35;
        C.drawSatelliteSprite(c, wx, wy - 4, rot, 0.88, wk.variant);

        for (let s = 0; s < 2; s++) {
          const p = (tSec * 0.65 + s * 0.5 + wk.id * 0.2) % 1;
          c.globalAlpha = 0.55 * (1 - p);
          c.fillStyle = COL.mute;
          C.ell(c, wx + Math.sin(p * 5 + wk.id) * 6, wy - 10 - p * 26, 4 + p * 6, 4 + p * 6);
        }
        c.globalAlpha = 1;
        if (Math.sin(tSec * 14 + wk.id) > 0.72) {
          C.drawDiamond(c, wx + 12, wy - 10, 4.5, COL.yolk);
        }
        c.restore();
      }
    }

    function drawDrops(c, snap) {
      for (let i = 0; i < snap.drops.length; i++) {
        const d = snap.drops[i];
        const dx = d.xQ >> 8, dy = d.yQ >> 8;
        c.save();
        if (d.warnTicks > 0) {
          const prog = 1 - d.warnTicks / 66;
          c.fillStyle = 'rgba(224,122,79,' + (0.14 + prog * 0.22) + ')';
          c.strokeStyle = COL.clayD;
          c.lineWidth = 2.6;
          c.setLineDash([7, 5]);
          c.beginPath();
          c.arc(dx, dy, d.r, 0, Math.PI * 2);
          c.fill(); c.stroke();
          c.setLineDash([]);
          c.strokeStyle = COL.ink;
          c.lineWidth = 2;
          c.beginPath();
          c.arc(dx, dy, Math.max(4, d.r * (1 - prog)), 0, Math.PI * 2);
          c.stroke();
          const satY = dy - (1 - prog) * 340;
          if (satY > -30) {
            C.drawSatelliteSprite(c, dx, satY, tSec * 9, 0.85, d.variant);
          }
          c.fillStyle = COL.clayD;
          c.font = '800 11px "DM Mono", monospace';
          c.textAlign = 'center';
          c.fillText('SPACE JUNK!', dx, dy - d.r - 8);
        } else {
          c.fillStyle = 'rgba(244,183,40,' + (d.slamTicks / 24 * 0.55) + ')';
          C.ell(c, dx, dy, d.r * 1.1, d.r * 0.8);
          C.drawSatelliteSprite(c, dx, dy, 0.4, 0.9, d.variant);
        }
        c.restore();
      }
    }

    function drawTelegraphs(c, snap) {
      if (snap.gState === 'bite_windup') {
        const ang = Math.atan2(snap.gTargetY - snap.gy, snap.gTargetX - snap.gx);
        const len = 115;
        const ex = snap.gx + Math.cos(ang) * len;
        const ey = snap.gy + Math.sin(ang) * len;
        c.save();
        c.strokeStyle = 'rgba(224,122,79,0.75)';
        c.lineWidth = 8;
        c.lineCap = 'round';
        c.setLineDash([10, 8]);
        C.ln(c, [snap.gx, snap.gy, ex, ey]);
        c.setLineDash([]);
        c.translate(ex, ey);
        c.rotate(ang);
        c.fillStyle = COL.clay;
        c.strokeStyle = COL.ink;
        c.lineWidth = 2;
        c.beginPath();
        c.moveTo(14, 0); c.lineTo(-8, -11); c.lineTo(-8, 11); c.closePath();
        c.fill(); c.stroke();
        c.restore();
      }

      if (snap.gState === 'stomp_jump') {
        const sDur = snap.gStompDur || 58;
        const sRad = (snap.gStompR || 48) + 2;
        const trackCutoff = sDur - Math.floor((sDur * 36) / 100);
        const prog = Math.max(0, Math.min(1, 1 - snap.gTimer / sDur));
        c.save();
        c.fillStyle = 'rgba(43,42,58,' + (0.15 + prog * 0.25) + ')';
        c.strokeStyle = snap.gTimer <= trackCutoff ? COL.clayD : COL.ink;
        c.lineWidth = 3;
        c.setLineDash([8, 6]);
        c.beginPath();
        c.arc(snap.gTargetX, snap.gTargetY, sRad, 0, Math.PI * 2);
        c.fill(); c.stroke();
        c.setLineDash([]);
        c.fillStyle = 'rgba(224,122,79,' + (0.28 * prog) + ')';
        c.beginPath();
        c.arc(snap.gTargetX, snap.gTargetY, sRad * prog, 0, Math.PI * 2);
        c.fill();
        c.fillStyle = COL.clayT;
        c.font = '800 12px "Bricolage Grotesque", sans-serif';
        c.textAlign = 'center';
        c.fillText('STOMP!', snap.gTargetX, snap.gTargetY + 4);
        c.restore();
      }

      for (let i = stompRings.length - 1; i >= 0; i--) {
        const r = stompRings[i];
        c.save();
        c.strokeStyle = COL.yolk;
        c.globalAlpha = Math.max(0, r.life / r.maxLife);
        c.lineWidth = 5 * (r.life / r.maxLife);
        c.beginPath();
        c.arc(r.x, r.y, r.rad, 0, Math.PI * 2);
        c.stroke();
        c.restore();
      }
    }

    function render(dt) {
      tSec += dt;
      const snap = sim.snapshot();

      if (mode === 'celebrate') {
        celebrateT += dt;
        if (celebrateT < 3.4) {
          celebrateConfettiAcc += dt;
          while (celebrateConfettiAcc >= 0.085) {
            celebrateConfettiAcc -= 0.085;
            const cols = [COL.yolk, COL.mint, COL.white, COL.clay];
            spawnBurst(120 + Math.random() * (E.W - 240), 70 + Math.random() * 140, 2, cols[Math.floor(Math.random() * cols.length)]);
          }
          if (!celebrateHonked2 && celebrateT >= 0.95) {
            celebrateHonked2 = true;
            C.SFX.honk(false);
          }
        }
      }

      ctx.save();
      if (shake > 0.2) {
        ctx.translate((Math.random() - 0.5) * shake, (Math.random() - 0.5) * shake);
        shake *= Math.pow(0.03, dt);
      }

      drawArena(ctx, snap);
      if (mode === 'playing') drawTelegraphs(ctx, snap);
      drawWrecks(ctx, snap);
      drawEggs(ctx, snap);
      drawDrops(ctx, snap);

      for (let i = stompRings.length - 1; i >= 0; i--) {
        const r = stompRings[i];
        r.life -= dt;
        r.rad += 160 * dt;
        if (r.life <= 0) stompRings.splice(i, 1);
      }

      // Build depth-sorted draw list of Player + 3 Rivals + Giant Goose!
      const actors = [];

      // Player scientist (distinct mint/yolk marker ring + brief "YOU" badge so you stand out cleanly!)
      actors.push({
        y: snap.py,
        draw: function () {
          const isWinEnd = mode === 'celebrate' || (snap.dead && (snap.deathReason === 'golden_cap' || snap.deathReason === 'max_time'));
          const isCrash = snap.dead && !isWinEnd;
          const netAng = (snap.pDirAngle / 256) * Math.PI * 2;
          const localNetAng = snap.pFace < 0 ? (Math.PI - netAng) : netAng;
          const jumpZ = mode === 'celebrate' ? Math.abs(Math.sin(celebrateT * 9)) * 20 : (snap.pZ || 0);

          // Crisp YOU highlight ring under player's feet!
          if (!isCrash) {
            ctx.save();
            ctx.strokeStyle = snap.inDishBoost ? COL.mint : COL.yolk;
            ctx.lineWidth = 3;
            ctx.beginPath();
            ctx.ellipse(snap.px, snap.py + 8, 17, 7, 0, 0, Math.PI * 2);
            ctx.stroke();
            ctx.restore();
          }

          if (jumpZ > 1 && !isCrash) {
            const sh = Math.max(0.45, 1 - jumpZ / 60);
            ctx.save();
            ctx.fillStyle = 'rgba(43,42,58,0.28)';
            C.ell(ctx, snap.px, snap.py + 10, 12 * sh, 4.5 * sh);
            ctx.restore();
          }
          if (snap.dashCd > 0 && !isCrash) {
            const frac = 1 - snap.dashCd / snap.dashMaxCd;
            ctx.save();
            ctx.strokeStyle = COL.mintD;
            ctx.lineWidth = 2.4;
            ctx.beginPath();
            ctx.arc(snap.px, snap.py + 2, 20, -Math.PI / 2, -Math.PI / 2 + Math.PI * 2 * frac);
            ctx.stroke();
            ctx.restore();
          }
          if ((snap.dashTimer > 0 || snap.inDishBoost || snap.sprinting) && !isCrash) {
            ctx.save();
            ctx.fillStyle = snap.inDishBoost ? 'rgba(127,200,178,0.42)' : 'rgba(244,183,40,0.34)';
            C.ell(ctx, snap.px, snap.py - 10 - jumpZ, 18, 14);
            if (snap.sprinting) {
              const ang = (snap.pDirAngle / 256) * Math.PI * 2;
              const bx = -Math.cos(ang), by = -Math.sin(ang);
              ctx.strokeStyle = 'rgba(255,253,247,0.82)';
              ctx.lineWidth = 2.4;
              ctx.lineCap = 'round';
              C.ln(ctx, [snap.px + bx * 12, snap.py - 10 + by * 12, snap.px + bx * 28, snap.py - 10 + by * 28]);
              C.ln(ctx, [snap.px + bx * 10 - by * 7, snap.py - 18 + by * 10 + bx * 7, snap.px + bx * 24 - by * 7, snap.py - 18 + by * 24 + bx * 7]);
            }
            ctx.restore();
          }
          C.drawScientistSprite(ctx, snap.px, snap.py + 8 - jumpZ, {
            scale: 1.04,
            face: snap.pFace,
            stride: mode === 'celebrate' ? celebrateT * 14 : pStride,
            run: isCrash ? 0 : (snap.dashTimer > 0 || snap.inDishBoost || snap.sprinting ? 1.5 : 0.85),
            ko: (isCrash && snap.deathReason !== 'stomped') ? 1 : 0,
            flat: isCrash && snap.deathReason === 'stomped',
            skin: RIVAL_SKINS[0],
            hair: RIVAL_HAIRS[0],
            netAngle: Math.max(-1.4, Math.min(0.6, localNetAng * 0.4 - 0.65)),
            netLen: snap.dashTimer > 0 ? 28 : 20,
            netRadius: snap.dashTimer > 0 ? 12 : 10,
            tSec: tSec,
          });
          // Compact stamina recovery bar beneath feet whenever sprinting or recharging!
          if (!isCrash && mode === 'playing' && snap.stamina < snap.staminaMax) {
            const frac = Math.max(0, Math.min(1, snap.stamina / snap.staminaMax));
            const bw = 34, bh = 5;
            const bx = snap.px - bw / 2, by = snap.py + 16;
            ctx.save();
            ctx.fillStyle = COL.paper;
            ctx.strokeStyle = COL.ink;
            ctx.lineWidth = 1.5;
            C.rr(ctx, bx, by, bw, bh, 3);
            ctx.fill(); ctx.stroke();
            if (frac > 0.02) {
              ctx.fillStyle = snap.sprintRecovering ? COL.clay : (snap.sprinting ? COL.yolk : COL.mintD);
              C.rr(ctx, bx + 1, by + 1, Math.max(2, (bw - 2) * frac), bh - 2, 2);
              ctx.fill();
            }
            ctx.restore();
          }
          // Clear "YOU" pill above your head at idle & first 3.5s of flight!
          if ((mode === 'idle' || (mode === 'playing' && snap.tick < 210)) && !isCrash) {
            ctx.save();
            ctx.fillStyle = COL.yolk;
            ctx.strokeStyle = COL.ink;
            ctx.lineWidth = 2;
            C.rr(ctx, snap.px - 17, snap.py - 56 - jumpZ, 34, 16, 6);
            ctx.fill(); ctx.stroke();
            ctx.fillStyle = COL.ink;
            ctx.font = '800 9.5px "Bricolage Grotesque", sans-serif';
            ctx.textAlign = 'center';
            ctx.textBaseline = 'middle';
            ctx.fillText('YOU', snap.px, snap.py - 47.5 - jumpZ);
            ctx.restore();
          }
        },
      });

      // Competing Rival Scientists!
      for (let ri = 0; ri < snap.rivals.length; ri++) {
        const r = snap.rivals[ri];
        if (r.state !== 'alive' && r.koTimer <= 0) continue;
        const rx = r.xQ >> 8, ry = r.yQ >> 8;
        actors.push({
          y: r.state === 'alive' ? ry : (ry - 200), // flattened pancakes lie flat on the track beneath runners!
          draw: function () {
            ctx.save();
            if (r.state !== 'alive') {
              ctx.globalAlpha = Math.max(0, Math.min(1, r.koTimer / 45));
            }
            C.drawScientistSprite(ctx, rx, ry + 8, {
              scale: 0.94,
              face: r.face,
              stride: tSec * (r.panicTicks > 0 ? 14 : 9.2) + r.id * 1.7,
              run: r.state === 'alive' ? (r.panicTicks > 0 ? 1.2 : 0.85) : 0,
              ko: r.state === 'ko' ? 1 : 0,
              flat: r.state === 'stomped',
              skin: RIVAL_SKINS[r.skinIdx % RIVAL_SKINS.length],
              hair: RIVAL_HAIRS[r.skinIdx % RIVAL_HAIRS.length],
              netAngle: -0.75,
              netLen: 18,
              netRadius: 9,
              alert: r.state === 'alive' && r.panicTicks > 0,
              tSec: tSec,
            });
            // Subtle rival tag dot so player immediately tells rivals apart from self!
            if (r.state === 'alive') {
              ctx.fillStyle = COL.clay;
              ctx.strokeStyle = COL.ink;
              ctx.lineWidth = 1.4;
              ctx.beginPath();
              ctx.arc(rx, ry - 44, 3.4, 0, Math.PI * 2);
              ctx.fill(); ctx.stroke();
            }
            ctx.restore();
          },
        });
      }

      // Ambient Goose oval patrol during idle, celebration, and after-round cooldown (never frozen in one place!)
      if (mode === 'dead' || mode === 'celebrate') postEndT += dt;
      else postEndT = 0;
      const ambientGoose = (mode === 'idle') || (mode === 'celebrate') || (mode === 'dead' && postEndT >= 0.65);
      let drawGx = snap.gx, drawGy = snap.gy, drawGFace = snap.gFace, drawGZ = snap.gZ;
      if (ambientGoose) {
        if (!ambG.seeded) {
          ambG.seeded = true;
          ambG.x = snap.gx;
          ambG.y = snap.gy;
          ambG.ang = Math.atan2((snap.gy - E.CY) / 146, (snap.gx - E.CX) / 212);
          ambG.face = snap.gFace || 1;
        }
        ambG.ang += dt * 0.62;
        const tgtX = E.CX + Math.cos(ambG.ang) * 212;
        const tgtY = E.CY + Math.sin(ambG.ang) * 146;
        const lerpK = Math.min(1, dt * 3.2);
        const prevX = ambG.x;
        ambG.x += (tgtX - ambG.x) * lerpK;
        ambG.y += (tgtY - ambG.y) * lerpK;
        if (Math.abs(ambG.x - prevX) > 0.08) ambG.face = ambG.x >= prevX ? 1 : -1;
        gStride -= dt * 11.5;
        drawGx = ambG.x;
        drawGy = ambG.y;
        drawGFace = ambG.face;
        drawGZ = 0;
      }

      // Smooth Nest-Sneak mascot pose animation (turns, rearing, lunging, dizzy KO & wake-up shake)
      const isDizzy = !ambientGoose && snap.gState === 'dizzy';
      const targetRear = (!ambientGoose && (snap.gState === 'bite_windup' || snap.gState === 'stomp_jump')) ? 1 : 0;
      const targetHonk = (!ambientGoose && (snap.gState === 'bite_lunge' || snap.gState === 'rage')) ? 1 : 0;
      const targetOpen = ambientGoose ? (mode === 'celebrate' ? 0.35 : 0.06)
        : snap.gState === 'rage' ? 0.55 + 0.35 * Math.abs(Math.sin(tSec * 18))
        : snap.gState === 'bite_lunge' ? 0.94
        : snap.gState === 'bite_windup' ? 0.45
        : isDizzy ? 0.05 : 0.06;
      const targetKo = isDizzy ? 1 : 0;
      const targetWake = (isDizzy && snap.gTimer > 0 && snap.gTimer < 72) ? (1 - snap.gTimer / 72) : 0;
      const kAnim = Math.min(1, dt * 11);
      gAnim.face += (drawGFace - gAnim.face) * kAnim;
      gAnim.rear += (targetRear - gAnim.rear) * Math.min(1, dt * 12);
      gAnim.honk += (targetHonk - gAnim.honk) * Math.min(1, dt * 13);
      gAnim.open += (targetOpen - gAnim.open) * Math.min(1, dt * 15);
      gAnim.ko += (targetKo - gAnim.ko) * Math.min(1, dt * 9);
      gAnim.wakeShake += (targetWake - gAnim.wakeShake) * Math.min(1, dt * 12);

      // Giant Goose (exact Nest Sneak flat cut-paper mascot! Always draws on top while leaping mid-stomp)
      actors.push({
        y: (!ambientGoose && snap.gState === 'stomp_jump') ? 9999 : drawGy,
        draw: function () {
          const isAngry = !ambientGoose && (snap.gState === 'rage' || snap.gState === 'bite_windup' || snap.gState === 'bite_lunge');
          const runAmt = ambientGoose ? 0.72
            : isDizzy ? 0
            : (snap.gState === 'rage' || snap.gState === 'bite_lunge') ? 1.0
            : 0.72;
          const feetY = drawGy + 16;
          const drawSneakGoose = (root.GOOSE_MASCOT && root.GOOSE_MASCOT.drawMascot) || (root.GOOSE_FAUCET_SCENE && root.GOOSE_FAUCET_SCENE.drawMascot);
          const gooseSize = 0.63;

          // Subtle warm aura only during Enraged Chase so rage state stays unmistakable
          if (!ambientGoose && snap.gState === 'rage' && gAnim.ko < 0.2) {
            ctx.save();
            ctx.fillStyle = 'rgba(224,122,79,0.20)';
            C.ell(ctx, drawGx, feetY - drawGZ - 36, 42 + Math.sin(tSec * 22) * 4, 36 + Math.cos(tSec * 22) * 3);
            ctx.restore();
          }

          let headPos = { x: drawGx + drawGFace * 28, y: feetY - drawGZ - 70 };
          if (drawSneakGoose) {
            const S = 1.14 * gooseSize;
            let mascotCol = COL;
            if (drawGZ > 1) {
              const sh = Math.max(0.35, 1 - drawGZ / 170);
              ctx.fillStyle = COL.ground;
              C.ell(ctx, drawGx, feetY + 2, 36 * S * sh, 9 * S * sh);
              mascotCol = Object.assign({}, COL, { ground: 'rgba(0,0,0,0)' });
            }
            headPos = drawSneakGoose(
              ctx,
              drawGx,
              feetY - drawGZ,
              {
                T: tSec,
                size: gooseSize,
                dir: drawGFace || 1,
                face: gAnim.face,
                run: runAmt,
                stride: gStride,
                rear: gAnim.rear,
                honk: gAnim.honk,
                open: gAnim.open,
                squat: 0,
                squatT: 0,
                bite: null,
                ko: gAnim.ko,
                wakeShake: gAnim.wakeShake,
                sad: 0,
                loot: -1,
              },
              mascotCol
            );
          } else {
            C.drawGooseMascot(ctx, drawGx, feetY, {
              scale: 0.66,
              face: drawGFace,
              stride: gStride,
              run: runAmt,
              open: gAnim.open,
              angry: isAngry,
              ko: gAnim.ko,
              zHeight: drawGZ,
              tSec: tSec,
            });
          }

          // Knocked-out Goose 10s countdown timer & status bar above head!
          if (isDizzy && snap.gTimer > 0) {
            const koMax = snap.gKoMaxTicks || 600;
            const frac = Math.max(0, Math.min(1, snap.gTimer / koMax));
            const secsLeft = snap.gTimer / 60;
            const warnLow = secsLeft <= 2.0;
            const bw = 96, bh = 32;
            const bx = Math.max(14, Math.min(E.W - bw - 14, headPos.x - bw / 2));
            const by = Math.max(14, headPos.y - 54);
            ctx.save();
            // Offset shadow
            ctx.fillStyle = warnLow ? COL.clayD : COL.ink;
            C.rr(ctx, bx + 3, by + 3, bw, bh, 10);
            ctx.fill();
            // Pill card
            ctx.fillStyle = COL.paper;
            ctx.strokeStyle = COL.ink;
            ctx.lineWidth = 2.2;
            C.rr(ctx, bx, by, bw, bh, 10);
            ctx.fill(); ctx.stroke();
            // Tiny pointer tail toward Goose
            ctx.fillStyle = COL.paper;
            ctx.beginPath();
            ctx.moveTo(bx + bw * 0.44, by + bh - 1);
            ctx.lineTo(bx + bw * 0.50, by + bh + 7);
            ctx.lineTo(bx + bw * 0.56, by + bh - 1);
            ctx.closePath();
            ctx.fill(); ctx.stroke();
            // Header row: "KO" + live countdown seconds
            ctx.font = '800 11.5px "Bricolage Grotesque", sans-serif';
            ctx.textAlign = 'left';
            ctx.textBaseline = 'middle';
            ctx.fillStyle = warnLow ? COL.clayD : COL.ink;
            ctx.fillText('KO · Zzz', bx + 9, by + 11.5);
            ctx.font = '700 11.5px "DM Mono", monospace';
            ctx.textAlign = 'right';
            ctx.fillStyle = warnLow ? COL.clayD : COL.mintT;
            ctx.fillText(secsLeft.toFixed(1) + 's', bx + bw - 9, by + 11.5);
            // Status bar track + fill (mint -> yolk -> clay warning)
            const tx = bx + 8, ty = by + 20, tw = bw - 16, th = 6;
            ctx.fillStyle = COL.paper2;
            ctx.strokeStyle = COL.ink;
            ctx.lineWidth = 1.4;
            C.rr(ctx, tx, ty, tw, th, 3);
            ctx.fill(); ctx.stroke();
            if (frac > 0.01) {
              const barCol = secsLeft <= 1.5
                ? (Math.sin(tSec * 20) > 0 ? COL.clay : COL.yolk)
                : (secsLeft <= 3.0 ? COL.yolk : COL.mintD);
              ctx.fillStyle = barCol;
              C.rr(ctx, tx + 1, ty + 1, Math.max(2, (tw - 2) * frac), th - 2, 2);
              ctx.fill();
            }
            ctx.restore();
          }

          let bubble = '';
          if (!ambientGoose) {
            if (snap.gState === 'bite_windup') bubble = 'HONK!';
            else if (snap.gState === 'rage') bubble = 'CHOMP!!';
          }
          if (bubble) {
            ctx.save();
            ctx.font = '800 14px "Bricolage Grotesque", sans-serif';
            const tw = ctx.measureText(bubble).width;
            const bw = Math.max(54, tw + 22);
            const bh = 28;
            const bx = Math.max(14, Math.min(E.W - bw - 14, headPos.x - bw / 2));
            const by = Math.max(14, headPos.y - 46);
            const bubbleAngry = snap.gState === 'rage';
            ctx.fillStyle = bubbleAngry ? COL.clayD : COL.ink;
            C.rr(ctx, bx + 3.5, by + 3.5, bw, bh, 11);
            ctx.fill();
            ctx.fillStyle = bubbleAngry ? COL.yolk : COL.white;
            ctx.strokeStyle = COL.ink;
            ctx.lineWidth = 2.4;
            C.rr(ctx, bx, by, bw, bh, 11);
            ctx.fill(); ctx.stroke();
            ctx.fillStyle = bubbleAngry ? COL.yolk : COL.white;
            ctx.beginPath();
            ctx.moveTo(bx + bw * 0.44, by + bh - 1);
            ctx.lineTo(bx + bw * 0.52, by + bh + 8);
            ctx.lineTo(bx + bw * 0.60, by + bh - 1);
            ctx.closePath();
            ctx.fill(); ctx.stroke();
            ctx.fillStyle = COL.ink;
            ctx.textAlign = 'center';
            ctx.textBaseline = 'middle';
            ctx.fillText(bubble, bx + bw / 2, by + bh / 2 + 1);
            ctx.restore();
          }
        },
      });

      actors.sort(function (a, b) { return a.y - b.y; });
      for (let i = 0; i < actors.length; i++) actors[i].draw();

      // Golden Goose Egg 3.2s Victory Celebration overlay!
      const ovOpen = Boolean(hooks && hooks.isOverlayOpen && hooks.isOverlayOpen());
      if (mode === 'celebrate' && !ovOpen) {
        const eggScale = Math.min(1.0, celebrateT / 0.35);
        const eggX = E.W * 0.5, eggY = 305 + Math.sin(celebrateT * 4.2) * 7;
        ctx.save();
        ctx.translate(eggX, eggY);
        ctx.rotate(celebrateT * 0.65);
        ctx.fillStyle = 'rgba(244, 183, 40, 0.25)';
        for (let r = 0; r < 10; r++) {
          ctx.rotate(Math.PI / 5);
          C.tri(ctx, -9, 0, 9, 0, 0, -96 * eggScale);
        }
        ctx.restore();
        C.drawEggShape(ctx, eggX, eggY, 1.25 * eggScale, 'golden');
        for (let k = 0; k < 5; k++) {
          const a = celebrateT * 2.4 + (k * Math.PI * 2) / 5;
          C.drawDiamond(ctx, eggX + Math.cos(a) * 52 * eggScale, eggY + Math.sin(a) * 44 * eggScale, 5.5, k % 2 ? COL.white : COL.yolk);
        }
        ctx.save();
        const goalTotal = (config.startBasketUnits || 0) + (snap.earnedUnits || 0);
        const ribbonTxt = goalTotal >= 100000000
          ? 'GOLDEN GOOSE EGG! · 1.00 GOOSE'
          : ('GOAL REACHED! · ' + C.fmtGooseFloor(goalTotal, 2) + ' GOOSE');
        ctx.font = '800 20px "Bricolage Grotesque", sans-serif';
        const bW = Math.min(E.W - 44, Math.max(410, Math.ceil(ctx.measureText(ribbonTxt).width) + 48));
        const bH = 54, bx = (E.W - bW) / 2, by = 64;
        ctx.fillStyle = COL.ink;
        C.rr(ctx, bx + 4, by + 4, bW, bH, 16); ctx.fill();
        ctx.fillStyle = COL.yolk;
        ctx.strokeStyle = COL.ink;
        ctx.lineWidth = 3;
        C.rr(ctx, bx, by, bW, bH, 16); ctx.fill(); ctx.stroke();
        ctx.fillStyle = COL.ink;
        ctx.textAlign = 'center';
        ctx.textBaseline = 'middle';
        ctx.fillText(ribbonTxt, E.W * 0.5, by + bH / 2 + 1, bW - 28);
        ctx.restore();
      }

      // On-canvas touch buttons for Sprint (hold) & Jump-Vault (tap) on touch devices while playing
      if (touchControlsVisible && mode === 'playing') {
        const drawTouchBtn = function (btn, label, active, ready) {
          ctx.save();
          ctx.globalAlpha = ready ? (active ? 0.96 : 0.78) : 0.42;
          ctx.fillStyle = active ? COL.yolk : COL.paper;
          ctx.strokeStyle = COL.ink;
          ctx.lineWidth = 2.6;
          ctx.beginPath();
          ctx.arc(btn.x, btn.y, btn.r, 0, Math.PI * 2);
          ctx.fill(); ctx.stroke();
          ctx.fillStyle = COL.ink;
          ctx.font = '800 11px "Bricolage Grotesque", sans-serif';
          ctx.textAlign = 'center';
          ctx.textBaseline = 'middle';
          ctx.fillText(label, btn.x, btn.y + 0.5);
          ctx.restore();
        };
        drawTouchBtn(TOUCH_SPRINT_BTN, 'SPRINT', sprintPointerId !== null, !snap.sprintRecovering && snap.stamina > 0);
        drawTouchBtn(TOUCH_JUMP_BTN, 'JUMP', snap.dashTimer > 0, snap.dashCd === 0 && !snap.sprintRecovering && snap.stamina >= (snap.jumpStaminaCost || 60));
      }

      // Particles
      for (let i = particles.length - 1; i >= 0; i--) {
        const pt = particles[i];
        pt.life -= dt;
        if (pt.life <= 0) { particles.splice(i, 1); continue; }
        pt.x += pt.vx * dt;
        pt.y += pt.vy * dt;
        ctx.save();
        ctx.globalAlpha = Math.max(0, pt.life / pt.maxLife);
        ctx.fillStyle = pt.color;
        C.ell(ctx, pt.x, pt.y, pt.r, pt.r);
        ctx.restore();
      }

      // Popups
      for (let i = popups.length - 1; i >= 0; i--) {
        const pp = popups[i];
        pp.life -= dt;
        if (pp.life <= 0) { popups.splice(i, 1); continue; }
        pp.y -= 36 * dt;
        ctx.save();
        ctx.globalAlpha = Math.max(0, pp.life / pp.maxLife);
        ctx.font = '800 15px "Bricolage Grotesque", sans-serif';
        ctx.textAlign = 'center';
        ctx.strokeStyle = COL.white;
        ctx.lineWidth = 4;
        ctx.strokeText(pp.text, pp.x, pp.y);
        ctx.fillStyle = pp.color;
        ctx.fillText(pp.text, pp.x, pp.y);
        ctx.restore();
      }

      // Top-center live HUD pill (Eggs, Rivals alive, Jump status, Run GOOSE + Chaos/Extra badges!)
      if (mode === 'playing') {
        let aliveRivals = 0;
        for (let i = 0; i < snap.rivals.length; i++) if (snap.rivals[i].state === 'alive') aliveRivals++;
        ctx.save();
        ctx.fillStyle = 'rgba(246,234,215,0.94)';
        ctx.strokeStyle = COL.ink;
        ctx.lineWidth = 2.5;
        C.rr(ctx, E.W / 2 - 178, 12, 356, 38, 12);
        ctx.fill(); ctx.stroke();
        ctx.fillStyle = COL.ink;
        ctx.font = '800 15.5px "Bricolage Grotesque", sans-serif';
        ctx.textAlign = 'left';
        ctx.textBaseline = 'middle';
        ctx.fillText('Eggs ' + snap.eggsCaught, E.W / 2 - 164, 31);
        ctx.fillStyle = aliveRivals === 0 ? COL.mintT : COL.clayD;
        ctx.font = '700 12px "DM Mono", monospace';
        ctx.textAlign = 'center';
        ctx.fillText('Rivals ' + aliveRivals + '/3', E.W / 2 - 42, 31);
        const jumpCost = snap.jumpStaminaCost || 60;
        const jumpReady = snap.dashCd === 0 && !snap.sprintRecovering && snap.stamina >= jumpCost;
        ctx.fillStyle = snap.inDishBoost ? COL.mintT : (snap.sprintRecovering ? COL.clayD : (jumpReady ? COL.mintT : COL.mute));
        ctx.fillText(snap.inDishBoost ? 'BOOST!' : (snap.sprintRecovering ? 'TIRED…' : (jumpReady ? 'JUMP OK' : 'JUMP…')), E.W / 2 + 44, 31);
        ctx.fillStyle = COL.mintT;
        ctx.font = '700 14px "DM Mono", monospace';
        ctx.textAlign = 'right';
        ctx.fillText('+' + C.fmtGoose(snap.earnedUnits, 3) + ' G', E.W / 2 + 164, 31);
        if ((snap.chaosLevel || 0) >= 1) {
          const cl = snap.chaosLevel;
          const lbl = cl >= 3 ? 'KESSLER PANIC!' : cl === 2 ? 'HIGH CHAOS' : 'CAMPUS ALERT';
          ctx.font = '800 11px "Bricolage Grotesque", sans-serif';
          const bw = Math.max(cl >= 3 ? 116 : 98, Math.ceil(ctx.measureText(lbl).width) + 22);
          const blink = cl >= 3 ? (Math.sin(tSec * 12) > 0) : false;
          ctx.fillStyle = cl >= 3 ? (blink ? COL.yolk : COL.clay) : cl === 2 ? COL.clay : COL.yolk;
          ctx.strokeStyle = COL.ink;
          ctx.lineWidth = 2;
          C.rr(ctx, E.W / 2 - bw / 2, 55, bw, 24, 8);
          ctx.fill(); ctx.stroke();
          ctx.fillStyle = (cl === 2 || (cl >= 3 && !blink)) ? COL.white : COL.ink;
          ctx.textAlign = 'center';
          ctx.fillText(lbl, E.W / 2, 67.5, bw - 12);
        }
        ctx.restore();
      }

      // Idle start prompt pad
      if (mode === 'idle' && !ovOpen) {
        ctx.save();
        const titleTxt = 'CLICK OR PRESS WASD / ARROWS TO START';
        const sub1Txt = 'Outrace 3 rivals • Hold Shift to Sprint • Space / Right-Click to Jump';
        const sub2Txt = 'Bait the Goose onto rivals & falling space debris for Golden Eggs!';
        const titleFont = '800 18px "Bricolage Grotesque", sans-serif';
        const subFont = '600 12.5px "DM Sans", sans-serif';
        ctx.font = titleFont;
        const wTitle = ctx.measureText(titleTxt).width;
        ctx.font = subFont;
        const wSub = Math.max(ctx.measureText(sub1Txt).width, ctx.measureText(sub2Txt).width);
        const padW = Math.min(536, Math.max(468, Math.ceil(Math.max(wTitle, wSub)) + 48));
        const padH = 92;
        const px = (E.W - padW) / 2, py = 468;
        ctx.fillStyle = COL.yolkD;
        C.rr(ctx, px + 5, py + 5, padW, padH, 18); ctx.fill();
        ctx.fillStyle = 'rgba(246,234,215,0.86)';
        ctx.strokeStyle = COL.ink;
        ctx.lineWidth = 3;
        ctx.setLineDash([8, 6]);
        C.rr(ctx, px, py, padW, padH, 18); ctx.fill(); ctx.stroke();
        ctx.setLineDash([]);
        ctx.fillStyle = COL.ink;
        ctx.font = titleFont;
        ctx.textAlign = 'center';
        ctx.textBaseline = 'middle';
        ctx.fillText(titleTxt, E.W / 2, py + 30, padW - 30);
        ctx.fillStyle = COL.mute;
        ctx.font = subFont;
        ctx.fillText(sub1Txt, E.W / 2, py + 56, padW - 30);
        ctx.fillText(sub2Txt, E.W / 2, py + 74, padW - 30);
        ctx.restore();
      }

      ctx.restore();
    }

    function frame(ts) {
      rafId = requestAnimationFrame(frame);
      if (!lastTs) lastTs = ts;
      const dt = Math.min(0.08, (ts - lastTs) / 1000);
      lastTs = ts;

      if (hitStop > 0) {
        hitStop -= dt;
        render(dt * 0.2);
        return;
      }

      if (mode === 'playing') {
        acc += dt;
        const stepDt = 1 / 60;
        while (acc >= stepDt && mode === 'playing') {
          acc -= stepDt;
          const prevSnap = sim.snapshot();
          const inp = computeInputByte(prevSnap);
          sim.step(inp);
          const snap = sim.snapshot();

          if ((inp & 31) !== 0 || snap.dashTimer > 0) pStride += (snap.sprinting ? 0.38 : snap.inDishBoost ? 0.34 : 0.26);
          if (snap.gState !== 'dizzy' && snap.gState !== 'stomp_jump' && snap.gState !== 'stomp_slam') {
            gStride -= (snap.gState === 'rage' ? 0.30 : snap.gState === 'bite_lunge' ? 0.34 : 0.16 + (snap.aggTier || 0) * 0.02);
          }

          for (let i = 0; i < snap.events.length; i++) {
            const ev = snap.events[i];
            if (ev.type === 'dash') {
              C.SFX.dash();
              spawnBurst(ev.x, ev.y, 6, COL.mint);
            } else if (ev.type === 'sprint_tired') {
              spawnPopup(ev.x, ev.y - 26, 'RECOVERING…', COL.clayD);
            } else if (ev.type === 'vault') {
              C.SFX.vault();
              spawnPopup(ev.x, ev.y - 34, 'VAULT!', COL.mintT);
              spawnBurst(ev.x, ev.y, 6, COL.yolk);
            } else if (ev.type === 'wreck_smash') {
              C.SFX.metalSmash();
              spawnPopup(ev.x, ev.y - 18, 'SMASH!', COL.clayD);
              spawnBurst(ev.x, ev.y, 12, COL.yolk);
            } else if (ev.type === 'egg_catch') {
              if (ev.kind === 'golden' || ev.kind === 'silver' || ev.kind === 'bronze') {
                C.SFX.bonusEgg(ev.kind);
                spawnBurst(ev.x, ev.y, 9, ev.kind === 'golden' ? COL.yolk : COL.white);
                spawnPopup(ev.x, ev.y - 12, '+' + C.fmtGoose(ev.units, 3) + ' ' + ev.kind.toUpperCase() + '!', COL.yolkD);
              } else {
                C.SFX.coin();
                spawnBurst(ev.x, ev.y, 5, COL.mint);
                spawnPopup(ev.x, ev.y - 10, '+' + C.fmtGoose(ev.units, 3), COL.mintT);
              }
            } else if (ev.type === 'extra_flight') {
              C.SFX.cashout(true);
              spawnBurst(ev.x, ev.y, 12, COL.mint);
              spawnPopup(ev.x, ev.y - 16, '+1 FREE RUN!', COL.mintT);
            } else if (ev.type === 'rival_steal') {
              C.SFX.yoink();
              spawnBurst(ev.x, ev.y, 5, COL.clay);
              spawnPopup(ev.x, ev.y - 14, 'RIVAL YOINK!', COL.clayD);
            } else if (ev.type === 'rival_ko') {
              C.SFX.rivalKo();
              shake = Math.max(shake, 5);
              spawnBurst(ev.x, ev.y, 10, COL.paper2);
              const koTxt = ev.reason === 'stomped' ? 'RIVAL SQUISHED!' : ev.reason === 'falling_junk' ? 'RIVAL BONKED!' : 'RIVAL OUT!';
              spawnPopup(ev.x, ev.y - 24, koTxt, COL.yolkD);
            } else if (ev.type === 'rocket_ignite') {
              C.SFX.armTick();
            } else if (ev.type === 'rocket_launch') {
              C.SFX.rocketLaunch();
              spawnBurst(ev.x, ev.y - 6, 8, COL.paper2);
              spawnPopup(ev.x - 24, ev.y - 26, 'LAUNCH!', COL.yolkD);
            } else if (ev.type === 'orbit_boom') {
              C.SFX.orbitBoom();
              spawnBurst(ev.x, ev.y, 10, COL.yolk);
            } else if (ev.type === 'night_cover') {
              C.SFX.sunCrack();
              spawnPopup(E.W / 2, 118, 'NIGHT COVER!', COL.yolk);
            } else if (ev.type === 'chaos_up') {
              C.SFX.chaosAlert();
              shake = Math.max(shake, 4 + ev.chaosLevel * 2);
              const cl = ev.chaosLevel >= 3 ? 'KESSLER PANIC!!' : ev.chaosLevel === 2 ? 'HIGH CHAOS!!' : 'CAMPUS ALERT!';
              spawnPopup(E.W / 2, 146, cl, ev.chaosLevel >= 2 ? COL.clayD : COL.yolkD);
            } else if (ev.type === 'honk') {
              C.SFX.honk(ev.angry);
            } else if (ev.type === 'rage_start') {
              C.SFX.honk(true);
              spawnPopup(ev.x, ev.y - 44, ev.targetPlayer ? 'GOOSE ENRAGED!!' : 'CHASING RIVAL!!', ev.targetPlayer ? COL.clayD : COL.mintT);
            } else if (ev.type === 'rage_escape') {
              C.SFX.bonusEgg('silver');
              spawnPopup(ev.x, ev.y - 26, 'ESCAPED! +' + C.fmtGoose(ev.units, 3), COL.mintT);
            } else if (ev.type === 'stomp_slam') {
              C.SFX.stomp();
              shake = 9;
              stompRings.push({ x: ev.x, y: ev.y, rad: 16, life: 0.42, maxLife: 0.42 });
              spawnBurst(ev.x, ev.y, 10, COL.paper2);
            } else if (ev.type === 'radar') {
              C.SFX.radar();
            } else if (ev.type === 'junk_slam') {
              C.SFX.satCrash();
              shake = 7;
              spawnBurst(ev.x, ev.y, 10, COL.clay);
            } else if (ev.type === 'goose_bonk') {
              C.SFX.gooseBonk();
              C.SFX.bonusEgg('golden');
              spawnPopup(ev.x, ev.y - 44, 'GOOSE BONKED! GOLDEN EGG!', COL.yolkD);
              spawnBurst(ev.x, ev.y - 12, 14, COL.yolk);
            } else if (ev.type === 'golden_win') {
              mode = 'celebrate';
              celebrateT = 0.001;
              celebrateConfettiAcc = 0;
              celebrateHonked2 = false;
              C.SFX.cashout(true);
              C.SFX.honk(false);
              spawnBurst(ev.x, ev.y, 16, COL.yolk);
              spawnBurst(ev.x, ev.y, 12, COL.mint);
              if (hooks && hooks.onRunEnd) hooks.onRunEnd(snap, sim.getTape());
            } else if (ev.type === 'timeout') {
              mode = 'dead';
              C.SFX.cashout(false);
              spawnPopup(E.W / 2, 150, 'RUN COMPLETE!', COL.mintT);
              if (hooks && hooks.onRunEnd) hooks.onRunEnd(snap, sim.getTape());
            } else if (ev.type === 'caught') {
              mode = 'dead';
              hitStop = 0.1;
              shake = 12;
              if (ev.reason === 'falling_junk') {
                C.SFX.satCrash();
                C.SFX.gooseBonk();
              } else if (ev.reason === 'stomped') {
                C.SFX.stomp();
                C.SFX.honk(true);
              } else {
                C.SFX.honkBite();
              }
              spawnBurst(ev.x, ev.y, 14, COL.white);
              if (hooks && hooks.onRunEnd) hooks.onRunEnd(snap, sim.getTape());
            }
          }
          if (snap.dead && mode === 'playing') {
            mode = 'dead';
            if (hooks && hooks.onRunEnd) hooks.onRunEnd(snap, sim.getTape());
          }
          if (hooks && hooks.onHudTick && (snap.tick % 4 === 0 || snap.dead)) {
            hooks.onHudTick(snap);
          }
        }
      }

      render(dt);
    }

    resetIdle(seed, E.DEFAULT_CONFIG);
    rafId = requestAnimationFrame(frame);

    return {
      resetIdle,
      startRun,
      stopRun() { if (mode !== 'celebrate') mode = 'dead'; acc = 0; },
      getMode() { return mode; },
      destroy() {
        cancelAnimationFrame(rafId);
        canvas.removeEventListener('pointerdown', onPointerDown);
        window.removeEventListener('pointermove', onPointerMove);
        window.removeEventListener('pointerup', onPointerUp);
        window.removeEventListener('pointercancel', onPointerCancel);
        canvas.removeEventListener('contextmenu', onContextMenu);
        window.removeEventListener('keydown', onKeyDown);
        window.removeEventListener('keyup', onKeyUp);
        window.removeEventListener('blur', onBlur);
      },
    };
  }

  root.GOOSE_SCRAMBLE_SCENE = { mount: mountScrambleScene };
})(typeof globalThis !== 'undefined' ? globalThis : window);
