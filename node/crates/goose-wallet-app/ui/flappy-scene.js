/* Kessler Goose: Campus Escape — Campus Raid 2D Canvas Renderer & Input Loop */
(function (root) {
  'use strict';

  const C = root.GOOSE_ARCADE;
  const E = root.GOOSE_FLAPPY_ENGINE;
  const COL = C.COL;

  const NIGHT_STARS = [
    [62, 54, 4.2], [148, 36, 3.4], [228, 78, 4.6], [312, 42, 3.6],
    [404, 66, 4.8], [486, 34, 3.2], [568, 72, 4.4], [648, 48, 3.8],
    [104, 118, 3.0], [274, 128, 3.4], [452, 114, 3.2], [612, 124, 3.6],
  ];
  const SKINS = ['#F2C7A5', '#D99E73', '#8D5B3E', '#F7D8BE'];
  const HAIRS = ['#2B2A3A', '#6E452B', '#A3623A', '#4A4958'];

  function mountFlappyScene(canvas, hooks) {
    const ctx = canvas.getContext('2d');
    canvas.width = E.W;
    canvas.height = E.H;

    let sim = null;
    let seed = 1;
    let config = null;
    let mode = 'idle'; // 'idle' | 'playing' | 'dead'
    let pendingFlap = false;
    let rafId = 0;
    let lastTs = 0;
    let acc = 0;
    let tSec = 0;
    let wingPhase = 0;
    let hitStop = 0;
    let shake = 0;
    let skyPhase = 0; // smoothed Day(0) -> Sunset(1) -> Midnight(2)
    let skyFlash = 0;
    let sunHalf = null; // sheared-off half-sun disc tumbling away when rocket clips the Sun (exact Nest Sneak style!)
    let celebrateT = 0; // >0 while celebrating a full 1.00 GOOSE Golden Egg victory!
    let celebrateConfettiAcc = 0;
    let celebrateHonked2 = false;

    const particles = [];
    const popups = [];

    function resetIdle(newSeed, newCfg) {
      seed = (newSeed === undefined || newSeed === null) ? ((Date.now() ^ 0x5f3759df) >>> 0) : (newSeed >>> 0);
      config = newCfg || E.DEFAULT_CONFIG;
      sim = E.createFlappySim(seed, config);
      mode = 'idle';
      pendingFlap = false;
      acc = 0;
      hitStop = 0;
      shake = 0;
      skyFlash = 0;
      sunHalf = null;
      celebrateT = 0;
      celebrateConfettiAcc = 0;
      celebrateHonked2 = false;
      particles.length = 0;
      popups.length = 0;
    }

    function startRun(newSeed, newCfg) {
      resetIdle(newSeed, newCfg);
      mode = 'playing';
      pendingFlap = true; // crisp first flap immediately on start!
    }

    function spawnFeathers(x, y, count, color) {
      for (let i = 0; i < count; i++) {
        const a = Math.random() * Math.PI * 2;
        const spd = 45 + Math.random() * 140;
        particles.push({
          x, y,
          vx: Math.cos(a) * spd - 35,
          vy: Math.sin(a) * spd - 40,
          life: 0.45 + Math.random() * 0.35,
          maxLife: 0.8,
          r: 3.5 + Math.random() * 4.5,
          color: color || COL.white,
          rot: Math.random() * 6.28,
        });
      }
    }

    function spawnPopup(x, y, text, color) {
      popups.push({ x, y, text, color: color || COL.ink, life: 0.95, maxLife: 0.95 });
    }

    function triggerFlap() {
      if (mode === 'idle') {
        if (hooks && hooks.onRequestStart) hooks.onRequestStart();
        else startRun(seed, config);
        return;
      }
      if (mode === 'playing') {
        pendingFlap = true;
      }
    }

    function onPointerDown(ev) {
      if (ev.button != null && ev.button !== 0) return;
      ev.preventDefault();
      triggerFlap();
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
    function onKeyDown(ev) {
      if (ev.repeat || isTextOrModalActive(ev)) return;
      if (ev.code === 'Space' || ev.code === 'ArrowUp' || ev.code === 'KeyW') {
        if (document.activeElement && document.activeElement.tagName === 'BUTTON' && ev.code === 'Space' && mode !== 'playing') {
          return;
        }
        ev.preventDefault();
        triggerFlap();
      }
    }

    function onBlur() {
      pendingFlap = false;
    }

    canvas.addEventListener('pointerdown', onPointerDown);
    window.addEventListener('keydown', onKeyDown);
    window.addEventListener('blur', onBlur);

    function buildingRoofOffset(kind) {
      // Exact rooftop standing Y offset above E.GROUND_Y for each authentic drawCampusBuilding scale
      if (kind === 'lab') return { scale: 0.62, roofY: 48 };
      if (kind === 'obs') return { scale: 0.60, roofY: 34 };
      if (kind === 'rocket') return { scale: 0.56, roofY: 7 };
      return { scale: 0.58, roofY: 8 }; // dish
    }

    function drawSkyAndBackdrop(c, snap) {
      // Smooth 30-gate cycle: 0..9 Sunny -> 10..19 Sunset -> 20..29 Midnight (or instant Midnight when Sun is knocked out!)
      const cyclePos = (snap.score % 30) / 10; // 0..3
      const targetSky = snap.sunKoTicks > 0 ? 2 : (cyclePos < 1 ? 0 : (cyclePos < 2 ? 1 : 2));
      skyPhase += (targetSky - skyPhase) * (snap.sunKoTicks > 0 ? 0.08 : 0.025);

      let skyTop, skyBot, hillCol, nightAmt = 0;
      if (skyPhase <= 1) {
        skyTop = C.lerpHex('#F6EAD7', '#E7A984', skyPhase);
        skyBot = C.lerpHex('#F3E2C5', '#F4C99E', skyPhase);
        hillCol = C.lerpHex('#87C8B3', '#6EA697', skyPhase);
      } else {
        const k = skyPhase - 1;
        nightAmt = k;
        skyTop = C.lerpHex('#E7A984', '#2B2A3A', k);
        skyBot = C.lerpHex('#F4C99E', '#3A3950', k);
        hillCol = C.lerpHex('#6EA697', '#385C58', k);
      }

      c.fillStyle = skyTop;
      c.fillRect(0, 0, E.W, E.GROUND_Y);
      c.fillStyle = skyBot;
      c.fillRect(0, E.GROUND_Y * 0.56, E.W, E.GROUND_Y * 0.44);

      // Night stars & faint orbital arc
      if (nightAmt > 0.08) {
        c.save();
        c.globalAlpha = nightAmt;
        c.strokeStyle = 'rgba(246,234,215,0.16)';
        c.lineWidth = 1.6;
        c.setLineDash([6, 8]);
        c.beginPath();
        c.ellipse(E.W * 0.5, E.GROUND_Y + 90, 440, 390, 0, Math.PI * 1.12, Math.PI * 1.88);
        c.stroke();
        c.setLineDash([]);
        for (let i = 0; i < NIGHT_STARS.length; i++) {
          const st = NIGHT_STARS[i];
          const tw = 0.65 + 0.35 * Math.sin(tSec * 3.1 + i * 1.7);
          C.drawDiamond(c, st[0], st[1], st[2] * tw, i % 3 === 0 ? COL.yolk : COL.white);
        }
        c.restore();
      }

      // Exact Nest Sneak glowing cut-paper Sun (daytime) -> bonked into Goosecoin Crescent Moon (nighttime)!
      const sunX = 574;
      const sunY = 58;
      const isNightSun = nightAmt > 0.35 || snap.sunKoTicks > 0;
      const haloR = (isNightSun ? 25 : 26) + 1.8 * Math.sin(tSec * 1.3);
      c.fillStyle = isNightSun ? 'rgba(244, 183, 40, 0.20)' : 'rgba(244, 183, 40, 0.24)';
      C.ell(c, sunX, sunY, haloR, haloR);
      if (isNightSun) {
        c.save();
        c.beginPath();
        c.arc(sunX, sunY, 17, 0, Math.PI * 2);
        c.clip();
        c.fillStyle = COL.yolk;
        c.fillRect(sunX - 20, sunY - 20, 40, 40);
        c.fillStyle = skyTop;
        C.ell(c, sunX + 8.5, sunY - 5.2, 15, 15);
        c.restore();
      } else {
        c.fillStyle = COL.yolk;
        C.ell(c, sunX, sunY, 17, 17);
      }

      // Impact flash burst right when rocket clips the Sun (exact Nest Sneak style)
      if (skyFlash > 0.01) {
        c.save();
        c.globalAlpha = skyFlash * 0.72;
        c.fillStyle = COL.white;
        C.ell(c, sunX, sunY, 22 + (1 - skyFlash) * 34, 22 + (1 - skyFlash) * 34);
        c.restore();
      }

      // Sheared-off half-sun disc tumbling away (exact Nest Sneak style!)
      if (sunHalf) {
        const sh = sunHalf;
        c.save();
        c.globalAlpha = Math.max(0, Math.min(1, sh.life * 1.4));
        c.translate(sh.x, sh.y);
        c.rotate(sh.rot);
        c.beginPath();
        c.arc(0, 0, 17, 0, Math.PI * 2);
        c.clip();
        c.fillStyle = COL.yolk;
        C.ell(c, 8.5, -5.2, 15, 15);
        c.strokeStyle = COL.white;
        c.lineWidth = 1.6;
        c.beginPath();
        c.arc(8.5, -5.2, 14.2, 1.3, 3.2);
        c.stroke();
        c.restore();
      }

      // ---- Escalating Campus Chaos Visual Distractions (strictly in background behind clouds/hills — fair & readable!) ----
      const cLvl = snap.chaosLevel || 0;
      if (cLvl >= 1) {
        c.save();
        // Stage 1+: Distant background Kessler meteor streaks zipping across the upper sky
        const meteorCount = cLvl >= 3 ? 7 : cLvl === 2 ? 4 : 2;
        c.lineCap = 'round';
        for (let m = 0; m < meteorCount; m++) {
          const period = 1.65 + (m % 3) * 0.55;
          const ph = ((tSec * (0.85 + cLvl * 0.18) + m * 0.71) % period) / period;
          if (ph < 0.72) {
            const mx = E.W + 50 - ph * (E.W + 170) - (m * 73) % 160;
            const my = 18 + ((m * 59) % 185) + ph * 175;
            const len = 32 + cLvl * 11;
            const alpha = Math.sin((ph / 0.72) * Math.PI) * (cLvl >= 3 ? 0.44 : cLvl === 2 ? 0.34 : 0.24);
            c.strokeStyle = (m % 2 === 0 ? 'rgba(244,183,40,' : 'rgba(224,122,79,') + alpha.toFixed(2) + ')';
            c.lineWidth = cLvl >= 3 ? 3.2 : 2.4;
            C.ln(c, [mx + len, my - len * 0.55, mx, my]);
          }
        }
        // Stage 2+: Sweeping translucent campus searchlights arcing up from behind the distant hills!
        if (cLvl >= 2) {
          const beamCount = cLvl >= 3 ? 4 : 2;
          for (let b = 0; b < beamCount; b++) {
            const bx = 110 + b * (E.W - 220) / Math.max(1, beamCount - 1);
            const sweep = Math.sin(tSec * (1.7 + b * 0.45 + (cLvl >= 3 ? 0.9 : 0)) + b * 1.9) * 0.58;
            c.save();
            c.translate(bx, E.GROUND_Y - 12);
            c.rotate(sweep);
            const gBeam = c.createLinearGradient(0, 0, 0, -440);
            const bCol = (b % 2 === 0)
              ? (cLvl >= 3 ? 'rgba(224,122,79,0.16)' : 'rgba(244,183,40,0.12)')
              : (cLvl >= 3 ? 'rgba(244,183,40,0.15)' : 'rgba(127,200,178,0.10)');
            gBeam.addColorStop(0, bCol);
            gBeam.addColorStop(1, 'rgba(244,183,40,0)');
            c.fillStyle = gBeam;
            C.tri(c, -8, 0, 8, 0, -64, -440);
            C.tri(c, -8, 0, 8, 0, 64, -440);
            c.restore();
          }
        }
        // Stage 3 (85%–100% FULL KESSLER PANIC): subtle background storm lightning flicker + warm urgency edge shimmer
        if (cLvl >= 3) {
          const flashWave = Math.sin(tSec * 19.3) * Math.sin(tSec * 7.1);
          if (flashWave > 0.86) {
            c.fillStyle = 'rgba(255, 253, 247, ' + ((flashWave - 0.86) * 1.35).toFixed(2) + ')';
            c.fillRect(0, 0, E.W, E.GROUND_Y);
          }
        }
        c.restore();
      }

      // Exact Nest Sneak cut-paper double-pill clouds (4 in daytime -> fades cleanly down to 2 dim clouds at night!)
      const clouds = [
        { bx: 150, y: 66, s: 0.56, sp: 14, keepAtNight: true },
        { bx: 374, y: 112, s: 0.62, sp: 11, keepAtNight: false },
        { bx: 548, y: 48, s: 0.50, sp: 18, keepAtNight: true },
        { bx: 686, y: 94, s: 0.46, sp: 15, keepAtNight: false },
      ];
      const cloudSpan = E.W + 180;
      for (let i = 0; i < clouds.length; i++) {
        const cl = clouds[i];
        const alpha = cl.keepAtNight ? (1 - 0.34 * nightAmt) : (1 - nightAmt);
        if (alpha <= 0.01) continue;
        const cx = (((cl.bx - tSec * cl.sp) % cloudSpan) + cloudSpan) % cloudSpan - 90;
        C.drawCampusCloud(c, cx, cl.y, cl.s, nightAmt, alpha);
      }

      // Distant rolling campus hills
      c.fillStyle = hillCol;
      c.beginPath();
      c.moveTo(0, E.GROUND_Y);
      const hillOff = (snap.tick * 0.9) % 360;
      for (let hx = -360; hx <= E.W + 360; hx += 180) {
        c.quadraticCurveTo(hx - hillOff + 90, E.GROUND_Y - 72, hx - hillOff + 180, E.GROUND_Y - 18);
      }
      c.lineTo(E.W, E.GROUND_Y);
      c.closePath();
      c.fill();

      // ---- Cohesive Parallax Campus Horizon (same Goosecoin Campus style as Egg Scramble, behind gates!) ----
      drawParallaxCampusHorizon(c, snap, nightAmt);

      // ---- Background Launchpad Complex (Silos + Bunker + Gantry + Windsock + Launching Rocket) ----
      drawBgLaunchpad(c, snap, nightAmt);

      // Ground meadow + subtle diagonal lawn stripes + campus road strip with scrolling dashes
      c.fillStyle = C.lerpHex(COL.grass, '#325A52', nightAmt * 0.82);
      c.fillRect(0, E.GROUND_Y, E.W, E.H - E.GROUND_Y);
      c.save();
      c.beginPath();
      c.rect(0, E.GROUND_Y, E.W, E.H - E.GROUND_Y);
      c.clip();
      c.fillStyle = nightAmt > 0.35 ? 'rgba(255,253,247,0.03)' : 'rgba(255,253,247,0.065)';
      const lawnOff = (snap.tick * 3.1) % 56;
      for (let sx = -112; sx < E.W + 140; sx += 56) {
        const bx = sx - lawnOff;
        c.beginPath();
        c.moveTo(bx, E.GROUND_Y);
        c.lineTo(bx + 24, E.GROUND_Y);
        c.lineTo(bx - 16, E.H);
        c.lineTo(bx - 40, E.H);
        c.closePath();
        c.fill();
      }
      c.restore();
      c.fillStyle = COL.ink;
      c.fillRect(0, E.GROUND_Y - 2, E.W, 3);

      // Scrolling tiny grass tufts on upper & lower green verges
      c.strokeStyle = C.lerpHex(COL.grassD, '#1E3532', nightAmt * 0.8);
      c.lineWidth = 1.8;
      c.lineCap = 'round';
      const tuftOff = (snap.tick * 3.1) % 140;
      for (let tx = -140; tx < E.W + 140; tx += 140) {
        const gx1 = tx - tuftOff + 36;
        const gx2 = tx - tuftOff + 104;
        if (Math.abs(gx1 - snap.PAD_X) > 36) {
          C.ln(c, [gx1 - 3, E.GROUND_Y + 13, gx1 - 5, E.GROUND_Y + 8]);
          C.ln(c, [gx1, E.GROUND_Y + 13, gx1, E.GROUND_Y + 6]);
          C.ln(c, [gx1 + 3, E.GROUND_Y + 13, gx1 + 5, E.GROUND_Y + 8]);
        }
        C.ln(c, [gx2 - 3, E.H - 7, gx2 - 5, E.H - 12]);
        C.ln(c, [gx2, E.H - 7, gx2, E.H - 14]);
        C.ln(c, [gx2 + 3, E.H - 7, gx2 + 5, E.H - 12]);
      }

      c.fillStyle = C.lerpHex(COL.paper2, '#4A495F', nightAmt * 0.72);
      c.fillRect(0, E.GROUND_Y + 18, E.W, 34);
      // Launchpad spur apron linking the road up to the launchpad!
      c.fillRect(snap.PAD_X - 28, E.GROUND_Y + 1, 56, 20);
      c.fillStyle = C.lerpHex(COL.lineD, '#343347', nightAmt * 0.72);
      c.fillRect(0, E.GROUND_Y + 18, E.W, 3);
      c.fillRect(0, E.GROUND_Y + 50, E.W, 3);
      const dashOff = (snap.tick * 3.1) % 44;
      c.fillStyle = C.lerpHex(COL.white, '#8A88A2', nightAmt * 0.6);
      for (let dx = -44; dx < E.W + 44; dx += 44) {
        c.fillRect(dx - dashOff, E.GROUND_Y + 33, 22, 4);
      }
      // Small orange safety cones flanking the launchpad road spur!
      const spurCones = [snap.PAD_X - 30, snap.PAD_X + 30];
      for (let i = 0; i < spurCones.length; i++) {
        const cx = spurCones[i], cy = E.GROUND_Y + 17;
        c.fillStyle = COL.clay;
        c.strokeStyle = COL.ink;
        c.lineWidth = 1.4;
        c.beginPath();
        c.moveTo(cx - 4, cy);
        c.lineTo(cx, cy - 8);
        c.lineTo(cx + 4, cy);
        c.closePath();
        c.fill(); c.stroke();
        c.fillStyle = COL.white;
        c.fillRect(cx - 1.8, cy - 4.5, 3.6, 1.6);
      }
      return nightAmt;
    }

    function drawParallaxCampusHorizon(c, snap, nightAmt) {
      const cLvl = snap.chaosLevel || 0;
      const gy = E.GROUND_Y - 1;
      const span = 1040;
      const scroll = (snap.tick * 1.15) % span;
      const glowWarm = Math.max(nightAmt, skyPhase > 0.45 ? Math.min(1, (skyPhase - 0.45) * 1.2) : 0);

      // Distant V-formation flock of geese gliding across high background sky under chaos!
      if (cLvl >= 1) {
        const flockX = E.W + 70 - ((tSec * (32 + cLvl * 14)) % (E.W + 200));
        const flockY = 76 + Math.sin(tSec * 1.2) * 9;
        c.save();
        c.globalAlpha = 0.65;
        c.strokeStyle = C.lerpHex(COL.ink, COL.paper, nightAmt * 0.72);
        c.lineWidth = 1.9;
        c.lineCap = 'round';
        const offsets = [[0, 0], [13, -6], [15, 6], [26, -11], [28, 11]];
        for (let i = 0; i < offsets.length; i++) {
          const bx = flockX + offsets[i][0];
          const by = flockY + offsets[i][1];
          const flap = Math.sin(tSec * 9.5 + i * 0.9) * 3;
          c.beginPath();
          c.moveTo(bx - 4.5, by - flap);
          c.quadraticCurveTo(bx - 1.8, by - 2.6, bx, by);
          c.quadraticCurveTo(bx + 1.8, by - 2.6, bx + 4.5, by - flap);
          c.stroke();
        }
        c.restore();
      }

      // Distant background Campus Camera Drone patrolling along the horizon above the green hills!
      const droneX = (((tSec * (24 + cLvl * 9) + 120) % (E.W + 120)) - 60);
      const droneY = E.GROUND_Y - 96 + Math.sin(tSec * 2.1) * 10;
      c.save();
      c.globalAlpha = 0.78;
      c.translate(droneX, droneY);
      if (glowWarm > 0.2) {
        c.fillStyle = 'rgba(244,183,40,' + (0.12 * glowWarm).toFixed(2) + ')';
        C.tri(c, -2, 3, 2, 3, -9, 26);
        C.tri(c, -2, 3, 2, 3, 9, 26);
      }
      c.rotate(Math.sin(tSec * 2.4) * 0.12);
      c.strokeStyle = COL.ink;
      c.lineWidth = 1.8;
      C.ln(c, [-10, -2, 10, -2]);
      const rBlur = 4.2 + Math.sin(tSec * 46) * 1.8;
      c.strokeStyle = 'rgba(43,42,58,0.5)';
      C.ln(c, [-10 - rBlur, -4.5, -10 + rBlur, -4.5]);
      C.ln(c, [10 - rBlur, -4.5, 10 + rBlur, -4.5]);
      c.fillStyle = COL.white;
      c.strokeStyle = COL.ink;
      c.lineWidth = 1.6;
      C.rr(c, -6.5, -4, 13, 7, 3);
      c.fill(); c.stroke();
      c.fillStyle = (Math.floor(tSec * (4 + cLvl * 3)) % 2 === 0) ? COL.clay : COL.mint;
      C.ell(c, 0, 0.5, 1.5, 1.5);
      c.restore();

      function drawTree(x, sc, swaySeed, variant) {
        const sway = Math.sin(tSec * (1.7 + (variant % 2) * 0.45) + swaySeed) * 1.4 * sc;
        c.save();
        c.translate(x, gy);
        c.scale(sc, sc);
        c.fillStyle = C.lerpHex('#8A5A3B', '#3E3339', nightAmt * 0.72);
        c.strokeStyle = COL.ink;
        c.lineWidth = 1.9;
        C.rr(c, -3.2, -14, 6.4, 14, 2);
        c.fill(); c.stroke();
        if (variant === 1) {
          c.fillStyle = C.lerpHex('#4C9A84', '#22453F', nightAmt * 0.75);
          c.beginPath();
          c.moveTo(sway * 0.5, -42);
          c.lineTo(14 + sway * 0.2, -15);
          c.lineTo(-14 + sway * 0.2, -15);
          c.closePath();
          c.fill(); c.stroke();
          c.fillStyle = C.lerpHex('#62B59D', '#2D5951', nightAmt * 0.75);
          c.beginPath();
          c.moveTo(sway, -50);
          c.lineTo(11 + sway * 0.4, -26);
          c.lineTo(-11 + sway * 0.4, -26);
          c.closePath();
          c.fill(); c.stroke();
        } else {
          c.fillStyle = C.lerpHex('#4A9983', '#20423C', nightAmt * 0.76);
          c.beginPath();
          c.arc(-8 + sway * 0.6, -24, 10.5, 0, Math.PI * 2);
          c.arc(8.5 + sway * 0.6, -23, 9.5, 0, Math.PI * 2);
          c.arc(sway, -31, 12.5, 0, Math.PI * 2);
          c.fill(); c.stroke();
          c.fillStyle = C.lerpHex('#67BB9F', '#2F5E55', nightAmt * 0.76);
          C.ell(c, sway * 0.8 - 1, -27, 11.5, 9.5);
          c.fillStyle = C.lerpHex('#8BD2B9', '#3F766B', nightAmt * 0.72);
          C.ell(c, sway - 4, -32, 6, 4.4);
        }
        c.restore();
      }

      function drawBush(x, sc, flowers) {
        c.save();
        c.translate(x, gy);
        c.scale(sc, sc);
        c.fillStyle = C.lerpHex('#52A58C', '#244A43', nightAmt * 0.76);
        c.strokeStyle = COL.ink;
        c.lineWidth = 1.8;
        c.beginPath();
        c.arc(-7, -4, 6.8, 0, Math.PI * 2);
        c.arc(7, -4, 6.2, 0, Math.PI * 2);
        c.arc(0, -8, 8.2, 0, Math.PI * 2);
        c.fill(); c.stroke();
        c.fillStyle = C.lerpHex('#75C7AC', '#35665D', nightAmt * 0.74);
        C.ell(c, -2, -8, 6.6, 4.6);
        if (flowers) {
          c.fillStyle = COL.yolk; C.ell(c, -5.5, -6, 2, 2);
          c.fillStyle = COL.white; C.ell(c, 5, -7, 1.9, 1.9);
        }
        c.restore();
      }

      function drawLamppost(x) {
        c.save();
        c.translate(x, gy);
        c.strokeStyle = COL.ink;
        c.lineWidth = 2.4;
        c.lineCap = 'round';
        C.ln(c, [0, 0, 0, -28]);
        if (glowWarm > 0.12) {
          c.save();
          c.globalAlpha = 0.28 * glowWarm;
          c.fillStyle = COL.yolk;
          C.ell(c, 0, -29, 20, 20);
          c.restore();
        }
        c.fillStyle = glowWarm > 0.2 ? COL.yolk : COL.paper;
        c.strokeStyle = COL.ink;
        c.lineWidth = 1.8;
        c.beginPath();
        c.arc(0, -30, 4.4, 0, Math.PI * 2);
        c.fill(); c.stroke();
        c.restore();
      }

      function drawPennant(x, col, phase) {
        const whip = Math.sin(tSec * (5.2 + cLvl * 3.2) + phase) * (2.2 + cLvl * 1.0);
        c.save();
        c.translate(x, gy);
        c.strokeStyle = COL.ink;
        c.lineWidth = 2;
        C.ln(c, [0, 0, 0, -28]);
        c.fillStyle = col;
        c.lineWidth = 1.5;
        c.beginPath();
        c.moveTo(0, -27);
        c.quadraticCurveTo(9, -26 + whip, 18, -22 + whip * 0.7);
        c.quadraticCurveTo(9, -18 + whip * 0.5, 0, -17);
        c.closePath();
        c.fill(); c.stroke();
        c.restore();
      }

      function drawGreenhouse(x) {
        c.save();
        c.translate(x, gy);
        c.fillStyle = C.lerpHex('#C4ECE0', '#4A897D', nightAmt * 0.68);
        c.strokeStyle = COL.ink;
        c.lineWidth = 2;
        c.beginPath();
        c.arc(0, -3, 21, Math.PI, 0);
        c.lineTo(21, 0);
        c.lineTo(-21, 0);
        c.closePath();
        c.fill();
        if (glowWarm > 0.15) {
          c.save();
          c.globalAlpha = 0.28 * glowWarm;
          c.fillStyle = COL.yolk;
          C.ell(c, 0, -9, 17, 12);
          c.restore();
        }
        c.fillStyle = COL.yolk;
        c.strokeStyle = COL.ink;
        c.lineWidth = 1.3;
        c.beginPath(); c.ellipse(-6, -8, 3.8, 5, 0, 0, Math.PI * 2); c.fill(); c.stroke();
        c.fillStyle = COL.white;
        c.beginPath(); c.ellipse(5.5, -7, 3.4, 4.4, 0, 0, Math.PI * 2); c.fill(); c.stroke();
        c.strokeStyle = 'rgba(255,253,247,0.62)';
        c.lineWidth = 2;
        c.beginPath(); c.arc(0, -3, 16.5, Math.PI * 1.15, Math.PI * 1.48); c.stroke();
        c.strokeStyle = COL.ink;
        c.lineWidth = 2;
        c.beginPath(); c.arc(0, -3, 21, Math.PI, 0); c.lineTo(21, 0); c.lineTo(-21, 0); c.closePath(); c.stroke();
        c.lineWidth = 1.3;
        c.beginPath(); c.ellipse(0, -3, 9, 21, 0, Math.PI, 0); c.stroke();
        C.ln(c, [-21, -3, 21, -3]);
        c.restore();
      }

      function drawAnnexAndSolar(x) {
        // Control Annex with spinning anemometer + tilted solar array beside it
        c.save();
        c.translate(x, gy);
        c.fillStyle = C.lerpHex(COL.white, '#696A80', nightAmt * 0.68);
        c.strokeStyle = COL.ink;
        c.lineWidth = 2;
        C.rr(c, -18, -24, 36, 24, 3); c.fill(); c.stroke();
        c.fillStyle = C.lerpHex(COL.shade, '#4E4F63', nightAmt * 0.65);
        c.fillRect(6, -23, 11, 22);
        c.fillStyle = COL.ink;
        C.rr(c, -21, -28, 42, 5.5, 2); c.fill();
        c.fillStyle = (Math.sin(tSec * 2.4) > -0.4 || glowWarm > 0.2) ? COL.mint : COL.yolk;
        c.fillRect(-13, -18, 13, 8.5);
        c.strokeStyle = COL.ink; c.lineWidth = 1.3; c.strokeRect(-13, -18, 13, 8.5);
        c.fillStyle = COL.clay; C.rr(c, 5, -14, 8, 14, 2); c.fill();
        c.strokeStyle = COL.ink; c.lineWidth = 1.8; C.ln(c, [0, -28, 0, -38]);
        const spinX = Math.cos(tSec * (4.2 + cLvl * 3.0)) * 7.5;
        C.ln(c, [-spinX, -37, spinX, -37]);
        c.fillStyle = COL.clay; C.ell(c, -spinX, -37, 2.1, 2.1);
        c.fillStyle = COL.yolk; C.ell(c, spinX, -37, 2.1, 2.1);
        // Solar Panel Array next door
        c.translate(36, 0);
        c.strokeStyle = COL.ink; c.lineWidth = 2;
        C.ln(c, [-6, 0, -6, -7]); C.ln(c, [6, 0, 6, -7]);
        c.fillStyle = C.lerpHex('#356D78', '#224554', nightAmt * 0.65);
        c.beginPath(); c.moveTo(-15, -6); c.lineTo(12, -6); c.lineTo(16, -19); c.lineTo(-11, -19); c.closePath();
        c.fill(); c.stroke();
        c.strokeStyle = 'rgba(255,253,247,0.42)'; c.lineWidth = 1;
        C.ln(c, [-13, -12.5, 14, -12.5]);
        C.ln(c, [-1, -6, 3, -19]);
        c.restore();
      }

      function drawBleachersWithFans(x) {
        c.save();
        c.translate(x, gy);
        c.strokeStyle = COL.ink; c.lineWidth = 2;
        C.ln(c, [-26, 0, -26, -16]); C.ln(c, [26, 0, 26, -16]); C.ln(c, [0, 0, 0, -16]);
        c.fillStyle = C.lerpHex('#E6B87A', '#69564A', nightAmt * 0.72);
        C.rr(c, -31, -18, 62, 6, 2); c.fill(); c.stroke();
        c.fillStyle = C.lerpHex('#CF9755', '#55453C', nightAmt * 0.72);
        C.rr(c, -29, -9, 58, 6, 2); c.fill(); c.stroke();
        c.restore();
        const excited = (mode === 'playing') && cLvl >= 2;
        const fans = [-17, 0, 17];
        for (let i = 0; i < fans.length; i++) {
          const hop = excited ? Math.abs(Math.sin(tSec * 9.5 + i * 1.4)) * 4 : Math.abs(Math.sin(tSec * 2.5 + i)) * 1.1;
          C.drawScientistSprite(c, x + fans[i], gy - 12 - hop, {
            scale: 0.48,
            face: -1,
            stride: tSec * (excited ? 11 : 2.5) + i,
            run: excited ? 0.8 : 0.15,
            skin: SKINS[i % SKINS.length],
            hair: HAIRS[(i + 1) % HAIRS.length],
            hideNet: true,
            netAngle: excited ? -1.3 : -0.35,
            alert: excited && (Math.sin(tSec * 3.1 + i) > 0.4),
            tSec: tSec,
          });
        }
      }

      function drawCommsTrailer(x) {
        c.save();
        c.translate(x, gy);
        c.fillStyle = C.lerpHex(COL.white, '#696A80', nightAmt * 0.68);
        c.strokeStyle = COL.ink;
        c.lineWidth = 2;
        C.rr(c, -22, -25, 44, 21, 3.5); c.fill(); c.stroke();
        c.fillStyle = COL.mint; c.fillRect(-21, -11, 42, 4);
        c.fillStyle = COL.ink; C.rr(c, -16, -21, 14, 8.5, 2); c.fill();
        c.strokeStyle = COL.mint; c.lineWidth = 1.2;
        c.beginPath(); c.arc(-9, -16.8, 3, 0, Math.PI * 2); c.stroke();
        const swp = tSec * 3.8;
        C.ln(c, [-9, -16.8, -9 + Math.cos(swp) * 2.8, -16.8 + Math.sin(swp) * 2.8]);
        c.fillStyle = COL.clay; C.rr(c, 6, -20, 9.5, 15, 2); c.fill();
        c.strokeStyle = COL.ink; c.lineWidth = 1.8; C.ln(c, [0, -25, 0, -33]);
        const rSpin = Math.cos(tSec * (3.1 + cLvl * 2.5)) * 8.5;
        c.lineWidth = 2.2; C.ln(c, [-rSpin, -33, rSpin, -33]);
        c.fillStyle = COL.ink; C.ell(c, -12, -2, 3.8, 3.8); C.ell(c, 12, -2, 3.8, 3.8);
        c.restore();
      }

      function drawUtilityCart(x) {
        c.save();
        c.translate(x, gy - 2);
        c.fillStyle = C.lerpHex(COL.white, '#696A80', nightAmt * 0.68);
        c.strokeStyle = COL.ink; c.lineWidth = 1.7;
        C.rr(c, -12, -9, 24, 9, 3.5); c.fill(); c.stroke();
        c.fillStyle = COL.mint; c.fillRect(-8, -7, 8, 4);
        C.ln(c, [-8, -9, -8, -17]); C.ln(c, [7, -9, 7, -17]);
        c.fillStyle = COL.yolk; C.rr(c, -11, -20, 21, 4, 1.8); c.fill(); c.stroke();
        c.fillStyle = COL.ink; C.ell(c, -7, 1, 3.4, 3.4); C.ell(c, 7, 1, 3.4, 3.4);
        if (cLvl >= 2 && Math.sin(tSec * 14) > 0) {
          c.fillStyle = COL.clay; C.ell(c, -1, -22, 2.6, 2.6);
        }
        c.restore();
      }

      // Render 2 seamless tiling passes of the 1040px campus horizon behind foreground gates!
      // Smoothly feather props behind the stationary Launchpad Complex instead of popping mid-canvas.
      const padCenter = snap.PAD_X - 24;
      const drawProp = function (x, drawFn) {
        if (x <= -80 || x >= E.W + 80) return;
        const dist = Math.abs(x - padCenter);
        if (dist <= 68) return;
        const fade = dist >= 122 ? 1 : (dist - 68) / 54;
        c.save();
        c.globalAlpha = 0.90 * fade;
        drawFn();
        c.restore();
      };
      for (let tile = -1; tile <= 1; tile++) {
        const ox = tile * span - scroll;
        if (ox > E.W + 100 || ox + span < -100) continue;

        drawProp(ox + 58, function () { drawTree(ox + 58, 0.76, 0.4, 1); });
        drawProp(ox + 96, function () { drawBush(ox + 96, 0.72, true); });
        drawProp(ox + 150, function () { drawAnnexAndSolar(ox + 150); });
        drawProp(ox + 236, function () { drawLamppost(ox + 236); });
        drawProp(ox + 276, function () { drawTree(ox + 276, 0.74, 1.6, 0); });

        drawProp(ox + 356, function () { drawBleachersWithFans(ox + 356); });
        drawProp(ox + 422, function () { drawPennant(ox + 422, COL.yolk, 0.7); });
        drawProp(ox + 466, function () { drawTree(ox + 466, 0.68, 2.3, 1); });

        drawProp(ox + 544, function () { drawGreenhouse(ox + 544); });
        drawProp(ox + 592, function () { drawUtilityCart(ox + 592); });
        drawProp(ox + 634, function () { drawBush(ox + 634, 0.70, true); });
        drawProp(ox + 678, function () { drawLamppost(ox + 678); });

        drawProp(ox + 748, function () { drawTree(ox + 748, 0.78, 3.1, 0); });
        drawProp(ox + 820, function () { drawCommsTrailer(ox + 820); });
        drawProp(ox + 884, function () { drawPennant(ox + 884, COL.mint, 2.2); });
        drawProp(ox + 936, function () { drawTree(ox + 936, 0.72, 4.2, 1); });
        drawProp(ox + 986, function () { drawBush(ox + 986, 0.68, false); });
      }
    }

    function drawForegroundRoadActors(c, snap) {
      const cLvl = snap.chaosLevel || 0;
      // Deterministic road scientists jogging along the foreground road (always in front of campus buildings!)
      const PANIC_LINES_1 = ['EYES UP!', 'HONK ALERT!'];
      const PANIC_LINES_2 = ['STOP THAT GOOSE!', 'GET THE NETS!', 'LOOK OUT!'];
      const PANIC_LINES_3 = ['DEFCON HONK!!', 'LAUNCH EVERYTHING!!', 'NEAR 1.00 G!!'];
      for (let i = 0; i < snap.roadSci.length; i++) {
        const rs = snap.roadSci[i];
        if (rs.airborne) continue;
        const hopY = rs.dodgeTicks > 0 ? -Math.sin((rs.dodgeTicks / 30) * Math.PI) * 14 : 0;
        const rx = rs.xQ >> 8;
        C.drawScientistSprite(c, rx, E.GROUND_Y + 45 + hopY, {
          scale: 0.72,
          face: rs.dir,
          stride: tSec * (7.5 + cLvl * 3.4) + rs.id,
          run: rs.koTicks > 0 ? 0 : (0.85 + cLvl * 0.12),
          ko: rs.koTicks > 0 ? Math.min(1, rs.koTicks / 24) : 0,
          skin: SKINS[rs.skinIdx % SKINS.length],
          hair: HAIRS[rs.skinIdx % HAIRS.length],
          alert: rs.dodgeTicks > 0 || (cLvl >= 2 && rs.koTicks === 0 && ((Math.floor(tSec * 2) + i) % 3 === 0)),
          tSec: tSec,
        });
        // Frantic comic panic shout bubbles from jogging road scientists as chaos climbs!
        if (cLvl >= 1 && rs.koTicks === 0 && mode === 'playing') {
          const cycle = (tSec * (0.45 + cLvl * 0.16) + i * 1.37) % 3.2;
          if (cycle < 1.15 && rx > 64 && rx < E.W - 64) {
            const pool = cLvl >= 3 ? PANIC_LINES_3 : cLvl === 2 ? PANIC_LINES_2 : PANIC_LINES_1;
            const txt = pool[(Math.floor(tSec * 0.5) + i) % pool.length];
            c.save();
            c.font = '800 10.5px "Bricolage Grotesque", sans-serif';
            const bw = Math.max(66, c.measureText(txt).width + 16);
            const bx = Math.max(8, Math.min(E.W - bw - 8, rx - bw / 2));
            const by = E.GROUND_Y - 12;
            c.globalAlpha = Math.min(1, Math.sin((cycle / 1.15) * Math.PI) * 1.4);
            c.fillStyle = cLvl >= 3 ? COL.yolk : COL.white;
            c.strokeStyle = COL.ink;
            c.lineWidth = 2;
            C.rr(c, bx, by, bw, 20, 7);
            c.fill(); c.stroke();
            c.fillStyle = cLvl >= 3 ? COL.ink : COL.clayD;
            c.textAlign = 'center';
            c.textBaseline = 'middle';
            c.fillText(txt, bx + bw / 2, by + 10.5);
            c.restore();
          }
        }
      }

      // Rocket Truck driving LEFT -> RIGHT along the foreground road to load the launchpad!
      // Truck rocket uses exact pad scale (0.44 / 1.06) so it never changes size when placed on the pad!
      const br = snap.bgRocket;
      if (br && br.state !== 'wait' && br.truckX > -110 && br.truckX < 810) {
        const truckScale = 1.06;
        C.drawRocketTruck(
          c,
          br.truckX,
          E.GROUND_Y + 38,
          truckScale,
          br.bedAngleQ / 256,
          br.hasRocketOnTruck,
          tSec,
          br.state === 'driving' || br.state === 'hoisting',
          0.44 / truckScale
        );
      }
    }

    function drawBgLaunchpad(c, snap, nightAmt) {
      const br = snap.bgRocket;
      if (!br) return;
      const padX = snap.PAD_X;
      const padY = E.GROUND_Y - 4;
      const sc = 0.44;
      const cLvl = snap.chaosLevel || 0;

      // Matching Egg Scramble Launch Complex: Twin Liquid-Fuel Silos + Launch Control Bunker + Windsock!
      c.save();
      c.globalAlpha = 0.90;
      const gy = E.GROUND_Y - 1;
      const silos = [[padX - 94, gy, 24], [padX - 77, gy, 21]];
      for (let i = 0; i < silos.length; i++) {
        const sx = silos[i][0], sy = silos[i][1], sh = silos[i][2];
        c.fillStyle = C.lerpHex(COL.white, '#696A80', nightAmt * 0.68);
        c.strokeStyle = COL.ink;
        c.lineWidth = 1.8;
        C.rr(c, sx - 6.5, sy - sh, 13, sh, 5.5);
        c.fill(); c.stroke();
        c.fillStyle = i === 0 ? COL.clay : COL.yolk;
        c.fillRect(sx - 5.5, sy - sh + 7, 11, 3.8);
      }
      c.strokeStyle = COL.ink;
      c.lineWidth = 2;
      C.ln(c, [padX - 88, gy - 14, padX - 58, gy - 14]);

      // Launch Control Bunker right beside the pad (pulses amber on ignite/launch!)
      c.save();
      c.translate(padX - 44, gy);
      c.fillStyle = C.lerpHex('#E9DFCD', '#57586D', nightAmt * 0.68);
      c.strokeStyle = COL.ink;
      c.lineWidth = 2;
      c.beginPath();
      c.moveTo(-18, 0); c.lineTo(-15, -20); c.lineTo(15, -20); c.lineTo(18, 0); c.closePath();
      c.fill(); c.stroke();
      c.fillStyle = COL.ink;
      C.rr(c, -12, -16, 24, 6.5, 2); c.fill();
      const isIgn = br.state === 'ignite' || br.state === 'launching';
      c.fillStyle = isIgn ? COL.yolk : COL.mint;
      c.fillRect(-9.5, -14, 19, 2.8);
      c.fillStyle = (Math.floor(tSec * (isIgn ? 10 : 2.5)) % 2 === 0) ? (isIgn ? COL.clay : COL.mint) : COL.yolk;
      c.strokeStyle = COL.ink; c.lineWidth = 1.3;
      c.beginPath(); c.arc(11, -22.5, 2.5, 0, Math.PI * 2); c.fill(); c.stroke();
      c.restore();

      // Whipping Orange/White Windsock to the right of the gantry!
      c.save();
      c.translate(padX + 44, gy);
      const windWave = Math.sin(tSec * (5 + cLvl * 3.2)) * (2.2 + cLvl * 1.1);
      c.strokeStyle = COL.ink; c.lineWidth = 2;
      C.ln(c, [0, 0, 0, -25]);
      c.fillStyle = COL.clay; c.lineWidth = 1.5;
      c.beginPath();
      c.moveTo(0, -24); c.lineTo(15, -21 + windWave); c.lineTo(14, -16 + windWave); c.lineTo(0, -17); c.closePath();
      c.fill(); c.stroke();
      c.fillStyle = COL.white;
      c.fillRect(5, -21.5 + windWave * 0.4, 3.8, 4.4);
      c.restore();
      c.restore();

      // Subtle background launchpad slab + gantry tower (stays behind foreground gates)
      c.save();
      c.globalAlpha = 0.88;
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
      const armX = br.state === 'launching' ? 34 : 16;
      C.ln(c, [36, -100, armX, -100]);
      C.ln(c, [36, -54, armX, -54]);
      c.restore();

      // Loaded or launching striped Goosecoin rocket with flickering cut-paper flame jet!
      if (br.rocketOnPad) {
        c.save();
        const sh = br.state === 'ignite' ? Math.sin(tSec * 70) * 1.8 : 0;
        c.translate(padX + sh, br.rocketY + 6);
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

    function drawFlyingScientist(c, fs) {
      const fx = fs.xQ >> 8;
      const fy = fs.yQ >> 8;
      const signedRot = fs.rotQ >= 128 ? fs.rotQ - 256 : fs.rotQ;
      const rot = (signedRot / 256) * Math.PI * 2;

      if (fs.riding) {
        // Hilarious Rocket-Riding Scientist surging forward left -> right with blazing thruster jet & smoke puffs!
        c.save();
        c.translate(fx, fy);
        c.rotate(rot);

        // Trailing smoke puffs behind rocket tail
        for (let s = 0; s < 3; s++) {
          const ph = ((tSec * 9 + s * 0.33) % 1);
          const sx = -32 - ph * 52;
          const sy = Math.sin(tSec * 18 + s * 2.1) * 5;
          c.fillStyle = 'rgba(246, 234, 215, ' + ((1 - ph) * 0.62).toFixed(2) + ')';
          C.ell(c, sx, sy, 6 + ph * 8, 5 + ph * 6);
        }

        // 3-layer cut-paper rocket thruster flame shooting left out of the rocket tail!
        const flick = 0.82 + 0.34 * Math.sin(tSec * 62 + fs.id);
        const fLen = 40 * flick;
        c.fillStyle = COL.clay;
        C.tri(c, -23, -10, -23, 10, -23 - fLen, 0);
        c.fillStyle = COL.yolk;
        C.tri(c, -23, -6.5, -23, 6.5, -23 - fLen * 0.72, 0);
        c.fillStyle = COL.white;
        C.tri(c, -23, -3.5, -23, 3.5, -23 - fLen * 0.42, 0);

        // Spent rocket stage (same sprite as topKind === 1, nose pointing right!)
        C.drawSatelliteSprite(c, 0, 0, 0, 1.16, 1);

        // Scientist perched atop the roaring rocket leaning forward & hanging on!
        c.save();
        c.translate(-2, -6);
        c.rotate(0.18 + Math.sin(tSec * 24) * 0.08);
        C.drawScientistSprite(c, 0, 2, {
          scale: 0.78,
          face: 1,
          stride: tSec * 22,
          run: 0.55,
          skin: SKINS[fs.skinIdx % SKINS.length],
          hair: HAIRS[fs.skinIdx % HAIRS.length],
          hideNet: true,
          alert: false,
          tSec: tSec,
        });
        c.restore();
        c.restore();

        // Crisp comic speech bubble riding above!
        c.save();
        const bubX = Math.max(10, Math.min(E.W - 96, fx - 44));
        const bubY = Math.max(12, fy - 62);
        c.fillStyle = COL.white;
        c.strokeStyle = COL.ink;
        c.lineWidth = 2.2;
        C.rr(c, bubX, bubY, 84, 22, 8);
        c.fill(); c.stroke();
        c.fillStyle = COL.clayD;
        c.font = '800 11.5px "Bricolage Grotesque", sans-serif';
        c.textAlign = 'center';
        c.textBaseline = 'middle';
        c.fillText('YEEHAW!!', bubX + 42, bubY + 11.5);
        c.restore();
        return;
      }

      c.save();
      // Subtle comedic swoosh arc behind the tumbling scientist
      c.strokeStyle = fs.lethal ? 'rgba(224,122,79,0.65)' : 'rgba(255,253,247,0.55)';
      c.lineWidth = 4;
      c.lineCap = 'round';
      C.ln(c, [fx - (fs.vxQ >> 5), fy - (fs.vyQ >> 5), fx, fy]);
      c.translate(fx, fy);
      c.rotate(rot);
      C.drawScientistSprite(c, 0, 14, {
        scale: 0.78,
        face: fs.vxQ >= 0 ? 1 : -1,
        stride: tSec * 18,
        run: 1,
        skin: SKINS[fs.skinIdx % SKINS.length],
        hair: HAIRS[fs.skinIdx % HAIRS.length],
        hideNet: true,
        alert: false,
        tSec: tSec,
      });
      // Show stolen coin, metallic egg, or +1 Extra Flight clutched by the tumbling scientist!
      if (fs.stolenKind) {
        if (fs.stolenKind === 'coin') {
          C.drawCoinSprite(c, 14, -6, 0.72, tSec, false);
        } else if (fs.stolenKind === 'extra_flight') {
          c.fillStyle = COL.mint;
          c.strokeStyle = COL.ink;
          c.lineWidth = 2;
          c.beginPath();
          c.arc(14, -6, 9, 0, Math.PI * 2);
          c.fill(); c.stroke();
          c.fillStyle = COL.ink;
          c.font = '800 9px "Bricolage Grotesque", sans-serif';
          c.textAlign = 'center';
          c.textBaseline = 'middle';
          c.fillText('+1', 14, -5.5);
        } else {
          C.drawEggShape(c, 14, -6, 0.34, fs.stolenKind);
        }
      }
      c.restore();

      // Clear clay ! hazard badge ONLY on active lethal scientists (strictly below 0.70 G live Nest total — exact engine rule!)
      const liveNestUnits = Math.min(100000000, ((config && config.startBasketUnits) || 0) + (sim ? sim.snapshot().earnedUnits : 0));
      if (fs.lethal && liveNestUnits < 70000000 && fy < E.GROUND_Y - 18) {
        c.save();
        c.fillStyle = COL.clay;
        c.strokeStyle = COL.ink;
        c.lineWidth = 2;
        c.beginPath();
        c.moveTo(fx, fy - 34);
        c.lineTo(fx + 9, fy - 25);
        c.lineTo(fx, fy - 16);
        c.lineTo(fx - 9, fy - 25);
        c.closePath();
        c.fill(); c.stroke();
        c.fillStyle = COL.white;
        c.font = '800 11px "Bricolage Grotesque", sans-serif';
        c.textAlign = 'center';
        c.textBaseline = 'middle';
        c.fillText('!', fx, fy - 24.5);
        c.restore();
      }
    }

    function drawGate(c, g, nightAmt, chaosLevel) {
      const gx = g.xQ >> 8;
      const junkY = g.junkY;
      const minClear = Math.max(112, g.gapH - 10);
      const botTop = Math.max(junkY + minClear, g.baseGapY + (g.gapH >> 1) + g.bobOffY);
      const netX = gx + g.sciOffX;

      // ---- TOP HAZARD: Single floating Kessler space-junk piece (removed if rocket blasted it!) ----
      if (!g.junkKo) {
        c.save();
        const rot = Math.sin(tSec * 1.6 + g.id) * 0.16;
        C.drawSatelliteSprite(c, gx, junkY, rot, 1.12, g.topKind);
        c.restore();
      }

      // ---- BOTTOM HAZARD: Authentic Wallet Campus Building + Pacing Scientist with Moving Telescopic Net ----
      c.save();
      const bSpec = buildingRoofOffset(g.bldgKind);
      const dishAngRad = g.bldgKind === 'dish' ? (g.dishAngQ / 256) : 0;

      // If this building is the Satellite Dish, render exact engine push cone using the EXACT quantized LUT beam angle (0.0 px lateral error!)
      if (g.bldgKind === 'dish') {
        const dishOriginX = gx + 1;
        const dishOriginY = E.GROUND_Y - 56;
        const beamLutIdx = C.divFloor(g.dishAngQ * 4074, 25600) & 255;
        const beamRad = (beamLutIdx >= 128 ? beamLutIdx - 256 : beamLutIdx) * (Math.PI * 2 / 256);
        c.save();
        c.translate(dishOriginX, dishOriginY);
        c.rotate(beamRad);
        // Subtle soft cone showing exact push boundary (zero invisible push outside!)
        const coneGrad = c.createLinearGradient(0, -18, 0, -430);
        coneGrad.addColorStop(0, nightAmt > 0.35 ? 'rgba(127,200,178,0.18)' : 'rgba(47,127,108,0.13)');
        coneGrad.addColorStop(1, 'rgba(127,200,178,0.0)');
        c.fillStyle = coneGrad;
        c.beginPath();
        c.moveTo(-23, -18);
        c.lineTo(-49, -430);
        c.lineTo(49, -430);
        c.lineTo(23, -18);
        c.closePath();
        c.fill();

        c.strokeStyle = nightAmt > 0.35 ? 'rgba(127,200,178,0.62)' : 'rgba(47,127,108,0.40)';
        c.lineWidth = 2.6;
        c.lineCap = 'round';
        for (let w = 0; w < 5; w++) {
          const p = (tSec * 0.72 + w / 5) % 1;
          const dist = 22 + p * 400;
          const halfW = 22 + dist / 16;
          const arcR = halfW / Math.sin(Math.PI * 0.28);
          c.globalAlpha = Math.sin(p * Math.PI) * 0.85;
          c.beginPath();
          c.arc(0, -dist + arcR * Math.cos(Math.PI * 0.28), arcR, -Math.PI * 0.78, -Math.PI * 0.22);
          c.stroke();
        }
        c.restore();
      }

      C.drawCampusBuilding(c, g.bldgKind, gx, E.GROUND_Y, bSpec.scale, tSec, nightAmt, { dishAng: dishAngRad });

      // Blinking rooftop campus alarm beacons when Kessler Chaos kicks in (Stage 1+ amber -> Stage 2-3 flashing red siren!)
      if (chaosLevel >= 1) {
        const bx = gx + (g.bldgKind === 'lab' ? -24 : g.bldgKind === 'obs' ? 0 : 18);
        const by = E.GROUND_Y - bSpec.roofY - (g.bldgKind === 'obs' ? 14 : 4);
        const rate = chaosLevel >= 3 ? 16 : chaosLevel === 2 ? 11 : 6;
        const pulse = 0.5 + 0.5 * Math.sin(tSec * rate + g.id);
        c.save();
        if (pulse > 0.35) {
          const glowR = (chaosLevel >= 2 ? 13 : 8) * pulse;
          c.fillStyle = chaosLevel >= 2
            ? 'rgba(224,122,79,' + (0.34 * pulse).toFixed(2) + ')'
            : 'rgba(244,183,40,' + (0.28 * pulse).toFixed(2) + ')';
          C.ell(c, bx, by, glowR, glowR);
        }
        c.fillStyle = chaosLevel >= 2 ? (pulse > 0.5 ? COL.clay : COL.yolk) : (pulse > 0.5 ? COL.yolk : COL.paper2);
        c.strokeStyle = COL.ink;
        c.lineWidth = 1.6;
        c.beginPath();
        c.arc(bx, by, 3.6, 0, Math.PI * 2);
        c.fill(); c.stroke();
        c.restore();
      }

      const sciY = E.GROUND_Y - bSpec.roofY;
      const netRimY = botTop + 18;
      const poleBottomY = sciY - 20;

      // Shift dark ink outlines & mesh lines brighter at night so net details stay razor-sharp against the #2B2A3A sky!
      const rimCol = C.lerpHex(COL.ink, COL.paper, nightAmt * 0.85);
      const meshCol = C.lerpHex(COL.mintD, '#D7F5EC', nightAmt * 0.85);
      const poleInner = g.bobAmp >= 20
        ? C.lerpHex(COL.clay, COL.yolk, nightAmt * 0.45)
        : C.lerpHex(COL.line, COL.white, nightAmt * 0.55);

      if (g.sciKo) {
        // Knocked out by falling space junk! Dropped net lies flat on the roof — barrier removed!
        c.strokeStyle = rimCol;
        c.lineWidth = 4;
        c.lineCap = 'round';
        C.ln(c, [netX - 24, sciY - 4, netX + 20, sciY - 2]);
        c.fillStyle = 'rgba(127, 200, 178, 0.35)';
        c.lineWidth = 2.2;
        c.beginPath();
        c.ellipse(netX + 26, sciY - 4, 15, 7, 0.2, 0, Math.PI * 2);
        c.fill();
        c.stroke();
        C.drawScientistSprite(c, netX, sciY, {
          scale: 0.90,
          face: g.sciDir,
          stride: 0,
          run: 0,
          ko: 1,
          skin: SKINS[g.skinIdx % SKINS.length],
          hair: HAIRS[g.skinIdx % HAIRS.length],
          hideNet: true,
          tSec: tSec,
        });
      } else {
        // Telescopic pole extending from the pacing scientist's hand up to the bobbing net hoop!
        c.strokeStyle = rimCol;
        c.lineWidth = 5;
        c.lineCap = 'round';
        C.ln(c, [netX + g.sciDir * 8, poleBottomY, netX, netRimY + 17]);
        c.strokeStyle = poleInner;
        c.lineWidth = 2.2;
        C.ln(c, [netX + g.sciDir * 8, poleBottomY, netX, netRimY + 17]);

        // Oversized mint butterfly net hoop (follows netX & botTop pixel-for-pixel!)
        c.fillStyle = 'rgba(127, 200, 178, ' + (0.42 + nightAmt * 0.14).toFixed(2) + ')';
        c.strokeStyle = rimCol;
        c.lineWidth = 3;
        c.beginPath();
        c.ellipse(netX, netRimY, 27, 18, 0, 0, Math.PI * 2);
        c.fill();
        c.stroke();
        c.strokeStyle = meshCol;
        c.lineWidth = 1.6;
        C.ln(c, [netX - 20, netRimY, netX + 20, netRimY]);
        C.ln(c, [netX, netRimY - 13, netX, netRimY + 13]);
        C.ln(c, [netX - 13, netRimY - 10, netX + 13, netRimY + 10]);
        C.ln(c, [netX + 13, netRimY - 10, netX - 13, netRimY + 10]);

        // Scientist actively jogging back and forth on the building rooftop!
        C.drawScientistSprite(c, netX, sciY, {
          scale: 0.90,
          face: g.sciDir,
          stride: tSec * 7.2 + g.id,
          run: 0.82,
          skin: SKINS[g.skinIdx % SKINS.length],
          hair: HAIRS[g.skinIdx % HAIRS.length],
          hideNet: true,
          netAngle: -1.35,
          alert: g.bobAmp >= 22,
        });
      }
      c.restore();
    }

    function drawExtraFlightPickup(c, x, y) {
      const flap = Math.sin(tSec * 11) * 0.28;
      const pulse = 20 + Math.sin(tSec * 5.5) * 3;
      c.save();
      c.translate(x, y);
      // Soft pulsing mint halo
      c.fillStyle = 'rgba(127, 200, 178, 0.32)';
      C.ell(c, 0, 0, pulse, pulse);
      // Fluttering left & right cut-paper goose wings
      for (let side = -1; side <= 1; side += 2) {
        c.save();
        c.scale(side, 1);
        c.translate(10, -1);
        c.rotate(-0.22 + flap);
        c.fillStyle = COL.white;
        c.strokeStyle = COL.ink;
        c.lineWidth = 2.2;
        c.beginPath();
        c.ellipse(7, -3, 10, 5.2, -0.25, 0, Math.PI * 2);
        c.fill(); c.stroke();
        c.restore();
      }
      // Mint medallion with yolk highlight & crisp +1 label
      c.fillStyle = COL.yolk;
      C.ell(c, 2, 2, 13, 13);
      c.fillStyle = COL.mint;
      c.strokeStyle = COL.ink;
      c.lineWidth = 2.5;
      c.beginPath();
      c.arc(0, 0, 13, 0, Math.PI * 2);
      c.fill(); c.stroke();
      c.fillStyle = COL.ink;
      c.font = '800 12px "Bricolage Grotesque", sans-serif';
      c.textAlign = 'center';
      c.textBaseline = 'middle';
      c.fillText('+1', 0, 0.5);
      // Orbiting sparkle diamond
      C.drawDiamond(c, -16, -15, 4.2 * (0.7 + 0.3 * Math.sin(tSec * 8)), COL.yolk);
      c.restore();
    }

    function drawFallingJunk(c, j) {
      const jx = j.xQ >> 8;
      const jy = j.yQ >> 8;
      if (j.warnTicks > 0) {
        // Fair Radar Warning Ping + dashed trajectory integrated along actual (vxQ, vyQ, gQ)!
        const pulse = 0.55 + 0.45 * Math.sin(tSec * 20);
        c.save();
        c.strokeStyle = 'rgba(224,122,79,0.55)';
        c.lineWidth = 2;
        c.setLineDash([6, 6]);
        c.beginPath();
        let pxQ = j.xQ, pyQ = j.yQ, pvyQ = j.vyQ;
        c.moveTo(pxQ >> 8, Math.max(32, pyQ >> 8));
        for (let st = 0; st < 64; st++) {
          pxQ += j.vxQ;
          pvyQ += j.gQ;
          pyQ += pvyQ;
          const sy = pyQ >> 8;
          if ((st & 3) === 3 || sy >= E.GROUND_Y - 10) c.lineTo(pxQ >> 8, Math.min(E.GROUND_Y - 10, sy));
          if (sy >= E.GROUND_Y - 10) break;
        }
        c.stroke();
        c.setLineDash([]);
        // Concentric radar arcs
        c.strokeStyle = COL.clay;
        c.lineWidth = 2.2;
        c.beginPath();
        c.arc(jx, 26, 14 + pulse * 10, 0.15 * Math.PI, 0.85 * Math.PI);
        c.stroke();
        // Warning diamond
        c.fillStyle = COL.clay;
        c.strokeStyle = COL.ink;
        c.lineWidth = 2.2;
        c.beginPath();
        c.moveTo(jx, 8);
        c.lineTo(jx + 13, 21);
        c.lineTo(jx, 34);
        c.lineTo(jx - 13, 21);
        c.closePath();
        c.fill();
        c.stroke();
        c.fillStyle = COL.white;
        c.font = '800 14px "Bricolage Grotesque", sans-serif';
        c.textAlign = 'center';
        c.textBaseline = 'middle';
        c.fillText('!', jx, 22);
        c.restore();
        return;
      }

      // Active tumbling Kessler space junk with clay/yolk reentry trail!
      c.save();
      c.strokeStyle = 'rgba(224,122,79,0.75)';
      c.lineWidth = 10;
      c.lineCap = 'round';
      C.ln(c, [jx + 16, jy - 26, jx, jy]);
      c.strokeStyle = 'rgba(244,183,40,0.85)';
      c.lineWidth = 5;
      C.ln(c, [jx + 11, jy - 18, jx, jy]);
      C.drawSatelliteSprite(c, jx, jy, (j.rotQ / 256) * Math.PI * 2, 0.92, j.variant);
      c.restore();
    }

    function render(dt) {
      tSec += dt;
      const snap = sim.snapshot();

      // Update sheared-off half-sun disc & impact flash (exact Nest Sneak physics)
      if (skyFlash > 0) skyFlash = Math.max(0, skyFlash - dt * 2.4);
      if (sunHalf) {
        sunHalf.x += sunHalf.vx * dt;
        sunHalf.y += sunHalf.vy * dt;
        sunHalf.vy += 170 * dt;
        sunHalf.rot += sunHalf.vrot * dt;
        sunHalf.life -= dt * 0.55;
        if (sunHalf.life <= 0 || sunHalf.y > E.GROUND_Y) sunHalf = null;
      }

      ctx.save();
      if (shake > 0.2) {
        ctx.translate((Math.random() - 0.5) * shake, (Math.random() - 0.5) * shake);
        shake *= Math.pow(0.04, dt);
      }

      const nightAmt = drawSkyAndBackdrop(ctx, snap);

      // Corridor gates (floating space junk above + authentic wallet campus buildings, dish waves & pacing scientist nets below)
      for (let i = 0; i < snap.gates.length; i++) drawGate(ctx, snap.gates[i], nightAmt, snap.chaosLevel || 0);

      // Foreground road scientists (and their nets!) + Rocket Truck render cleanly IN FRONT of campus buildings!
      drawForegroundRoadActors(ctx, snap);

      // Collectibles (GOOSE coins, risky metallic eggs, and rare Winged +1 Extra Flight!)
      for (let i = 0; i < snap.pickups.length; i++) {
        const p = snap.pickups[i];
        if (p.collected) continue;
        const px = p.xQ >> 8;
        const py = (p.yQ >> 8) + Math.sin(tSec * 5 + p.id) * 4;
        if (p.extraFlight) {
          drawExtraFlightPickup(ctx, px, py);
        } else if (p.bonus) {
          C.drawDiamond(ctx, px - 15, py - 15, 4.5 * (0.7 + 0.3 * Math.sin(tSec * 7 + p.id)), COL.yolk);
          C.drawEggShape(ctx, px, py, 0.48, p.kind);
        } else {
          C.drawCoinSprite(ctx, px, py, 1.0, tSec, false);
        }
      }

      // Dynamic falling space junk + rocket-truck-punted flying scientists!
      for (let i = 0; i < snap.junk.length; i++) drawFallingJunk(ctx, snap.junk[i]);
      for (let i = 0; i < snap.flyingSci.length; i++) drawFlyingScientist(ctx, snap.flyingSci[i]);

      // Update Golden Egg victory celebration choreography (3.2s unobstructed victory loop + confetti shower!)
      if (mode === 'celebrate') {
        celebrateT += dt;
        if (celebrateT < 3.4) {
          celebrateConfettiAcc += dt;
          while (celebrateConfettiAcc >= 0.085) {
            celebrateConfettiAcc -= 0.085;
            const cols = [COL.yolk, COL.mint, COL.white, COL.clay];
            const col = cols[Math.floor(Math.random() * cols.length)];
            spawnFeathers(110 + Math.random() * (E.W - 220), 60 + Math.random() * 140, 2, col);
          }
          if (!celebrateHonked2 && celebrateT >= 0.95) {
            celebrateHonked2 = true;
            C.SFX.honk(false);
          }
        }
      }

      // Player Goose! (Joyful victory loop on 1.00 G Golden Egg win; dizzy KO only on actual crash!)
      const isCelebrate = mode === 'celebrate';
      const isWinEnd = isCelebrate || (snap.dead && (snap.deathReason === 'golden_cap' || snap.deathReason === 'max_time'));
      const isCrash = snap.dead && !isWinEnd;
      const idleBob = (mode === 'idle' || isWinEnd) ? Math.sin(tSec * 4.5) * 9 : 0;

      let gxPlayer = mode === 'idle' ? E.GOOSE_X : snap.x;
      let gy = mode === 'idle' ? 250 + idleBob : snap.y + (isWinEnd ? idleBob * 0.5 : 0);
      let pitch = mode === 'idle' ? Math.sin(tSec * 4.5) * 0.08
        : isWinEnd ? -0.14
        : isCrash ? 0.85
        : Math.max(-0.42, Math.min(0.95, snap.vy * 0.095));

      if (isCelebrate) {
        // Glide smoothly toward center-sky and fly a joyous figure-eight victory loop + celebratory barrel roll!
        const ease = Math.min(1, celebrateT / 0.65);
        const loopX = E.W * 0.5 + Math.sin(celebrateT * 2.8) * 78;
        const loopY = 232 + Math.sin(celebrateT * 5.6) * 28;
        gxPlayer = snap.x + (loopX - snap.x) * ease;
        gy = snap.y + (loopY - snap.y) * ease;
        const rollProg = (celebrateT >= 0.45 && celebrateT <= 1.20) ? ((celebrateT - 0.45) / 0.75) : 0;
        pitch = rollProg > 0 ? (-rollProg * Math.PI * 2) : (Math.cos(celebrateT * 5.6) * 0.22 - 0.12);
      }

      if (!isCrash) wingPhase += dt * (isCelebrate ? 20 : (mode === 'idle' || isWinEnd) ? 9 : (snap.vy < 0 ? 22 : 10));

      // Giant gleaming Golden Goose Egg starburst + victory banner during unobstructed 3.2s celebration!
      const ovOpen = Boolean(hooks && hooks.isOverlayOpen && hooks.isOverlayOpen());
      if (isCelebrate && !ovOpen) {
        const eggScale = Math.min(1.0, celebrateT / 0.35);
        const eggX = E.W * 0.5;
        const eggY = 342 + Math.sin(celebrateT * 4.2) * 7;
        ctx.save();
        // Rotating golden sun-rays behind the Golden Goose Egg
        ctx.translate(eggX, eggY);
        ctx.rotate(celebrateT * 0.65);
        ctx.fillStyle = 'rgba(244, 183, 40, 0.22)';
        for (let r = 0; r < 10; r++) {
          ctx.rotate(Math.PI / 5);
          C.tri(ctx, -9, 0, 9, 0, 0, -96 * eggScale);
        }
        ctx.restore();
        C.drawEggShape(ctx, eggX, eggY, 1.25 * eggScale, 'golden');
        // Orbiting sparkle diamonds around the Golden Goose Egg
        for (let k = 0; k < 5; k++) {
          const a = celebrateT * 2.4 + (k * Math.PI * 2) / 5;
          C.drawDiamond(ctx, eggX + Math.cos(a) * 52 * eggScale, eggY + Math.sin(a) * 44 * eggScale, 5.5, k % 2 ? COL.white : COL.yolk);
        }
        // Top celebratory ribbon banner
        ctx.save();
        const goalTotal = (config.startBasketUnits || 0) + (snap.earnedUnits || 0);
        const ribbonTxt = goalTotal >= 100000000
          ? 'GOLDEN GOOSE EGG! · 1.00 GOOSE'
          : ('GOAL REACHED! · ' + C.fmtGooseFloor(goalTotal, 2) + ' GOOSE');
        ctx.font = '800 20px "Bricolage Grotesque", sans-serif';
        const bW = Math.min(E.W - 44, Math.max(410, Math.ceil(ctx.measureText(ribbonTxt).width) + 48));
        const bH = 54;
        const bx = (E.W - bW) / 2, by = 68;
        ctx.fillStyle = COL.ink;
        C.rr(ctx, bx + 4, by + 4, bW, bH, 16);
        ctx.fill();
        ctx.fillStyle = COL.yolk;
        ctx.strokeStyle = COL.ink;
        ctx.lineWidth = 3;
        C.rr(ctx, bx, by, bW, bH, 16);
        ctx.fill(); ctx.stroke();
        ctx.fillStyle = COL.ink;
        ctx.textAlign = 'center';
        ctx.textBaseline = 'middle';
        ctx.fillText(ribbonTxt, E.W * 0.5, by + bH / 2 + 1, bW - 28);
        ctx.restore();
      }

      C.drawGooseMascot(ctx, gxPlayer, gy, {
        scale: isCelebrate ? 0.58 : 0.52,
        flying: true,
        pitch: pitch,
        wingPhase: wingPhase,
        open: isCrash ? 0.7 : isCelebrate ? (0.35 + 0.35 * Math.abs(Math.sin(celebrateT * 7))) : isWinEnd ? 0.35 : (snap.vy < -3 ? 0.35 : 0.05),
        ko: isCrash ? 1 : 0,
        tSec: tSec,
      });

      // Joyful HONK!! speech bubble during celebration!
      if (isCelebrate && !ovOpen) {
        ctx.save();
        const honkTxt = 'HONK!! 1.00 G!';
        ctx.font = '800 13.5px "Bricolage Grotesque", sans-serif';
        const bubW = Math.max(128, Math.ceil(ctx.measureText(honkTxt).width) + 24);
        const bubX = Math.min(E.W - bubW - 18, gxPlayer + 28);
        const bubY = Math.max(134, gy - 58);
        ctx.fillStyle = COL.white;
        ctx.strokeStyle = COL.ink;
        ctx.lineWidth = 2.6;
        C.rr(ctx, bubX, bubY, bubW, 30, 11);
        ctx.fill(); ctx.stroke();
        ctx.fillStyle = COL.yolkD;
        ctx.textAlign = 'center';
        ctx.textBaseline = 'middle';
        ctx.fillText(honkTxt, bubX + bubW / 2, bubY + 15.5, bubW - 14);
        ctx.restore();
      }

      // Caught-in-net slapstick HONK bubble!
      if (snap.dead && snap.deathReason === 'scientist_net') {
        ctx.save();
        ctx.fillStyle = COL.white;
        ctx.strokeStyle = COL.ink;
        ctx.lineWidth = 2.4;
        C.rr(ctx, gxPlayer + 20, gy - 54, 78, 28, 10);
        ctx.fill(); ctx.stroke();
        ctx.fillStyle = COL.clayD;
        ctx.font = '800 14px "Bricolage Grotesque", sans-serif';
        ctx.textAlign = 'center';
        ctx.textBaseline = 'middle';
        ctx.fillText('HONK!!', gxPlayer + 59, gy - 40);
        ctx.restore();
      }

      // Feather particles
      for (let i = particles.length - 1; i >= 0; i--) {
        const pt = particles[i];
        pt.life -= dt;
        if (pt.life <= 0) { particles.splice(i, 1); continue; }
        pt.x += pt.vx * dt;
        pt.y += pt.vy * dt;
        pt.vy += 260 * dt;
        ctx.save();
        ctx.globalAlpha = Math.max(0, pt.life / pt.maxLife);
        ctx.translate(pt.x, pt.y);
        ctx.rotate(pt.rot + tSec * 4);
        ctx.fillStyle = pt.color;
        C.ell(ctx, 0, 0, pt.r * 1.4, pt.r * 0.7);
        ctx.restore();
      }

      // Floating coin / bonk popups
      for (let i = popups.length - 1; i >= 0; i--) {
        const pp = popups[i];
        pp.life -= dt;
        if (pp.life <= 0) { popups.splice(i, 1); continue; }
        pp.y -= 42 * dt;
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

      // Subtle pulsing urgency border vignette at High Chaos (60%+) / Full Kessler Panic (85%+)
      if (mode === 'playing' && (snap.chaosLevel || 0) >= 2) {
        const cLvl = snap.chaosLevel;
        const p = 0.5 + 0.5 * Math.sin(tSec * (cLvl >= 3 ? 9 : 4.5));
        ctx.save();
        ctx.strokeStyle = cLvl >= 3
          ? 'rgba(224,122,79,' + (0.24 + 0.24 * p).toFixed(2) + ')'
          : 'rgba(244,183,40,' + (0.14 + 0.14 * p).toFixed(2) + ')';
        ctx.lineWidth = cLvl >= 3 ? 10 : 6;
        ctx.strokeRect(0, 0, E.W, E.H);
        ctx.restore();
      }

      // Top-left live HUD pill on canvas (with live Nest Sneak egg tier dot!)
      if (mode === 'playing') {
        const tierCols = ['#FFFDF7', '#D59467', '#E3BC8E', '#D0864E', '#D6E0EB', '#F4B728'];
        const dotCol = tierCols[snap.tierIdx || 0] || COL.white;
        ctx.save();
        ctx.fillStyle = 'rgba(246,234,215,0.92)';
        ctx.strokeStyle = COL.ink;
        ctx.lineWidth = 2.5;
        C.rr(ctx, 14, 14, 232, 40, 12);
        ctx.fill(); ctx.stroke();
        // Mini egg tier swatch inside HUD pill
        ctx.fillStyle = dotCol;
        ctx.strokeStyle = COL.ink;
        ctx.lineWidth = 2;
        ctx.beginPath();
        ctx.ellipse(31, 34, 6.5, 8.5, 0, 0, Math.PI * 2);
        ctx.fill(); ctx.stroke();
        ctx.fillStyle = COL.ink;
        ctx.font = '800 17px "Bricolage Grotesque", sans-serif';
        ctx.textAlign = 'left';
        ctx.textBaseline = 'middle';
        ctx.fillText('Gates ' + snap.score, 44, 34);
        ctx.fillStyle = COL.mintT;
        ctx.font = '700 14px "DM Mono", monospace';
        ctx.textAlign = 'right';
        ctx.fillText('+' + C.fmtGoose(snap.earnedUnits, 3) + ' G', 234, 34);
        let badgeX = 254;
        if ((snap.chaosLevel || 0) >= 1) {
          const cl = snap.chaosLevel;
          const lbl = cl >= 3 ? 'KESSLER PANIC!' : cl === 2 ? 'HIGH CHAOS' : 'CAMPUS ALERT';
          ctx.font = '800 12px "Bricolage Grotesque", sans-serif';
          const bw = Math.max(cl >= 3 ? 124 : cl === 2 ? 98 : 112, Math.ceil(ctx.measureText(lbl).width) + 24);
          const blink = cl >= 3 ? (Math.sin(tSec * 12) > 0) : false;
          ctx.fillStyle = cl >= 3 ? (blink ? COL.yolk : COL.clay) : cl === 2 ? COL.clay : COL.yolk;
          ctx.strokeStyle = COL.ink;
          ctx.lineWidth = 2.2;
          C.rr(ctx, badgeX, 19, bw, 30, 10);
          ctx.fill(); ctx.stroke();
          ctx.fillStyle = (cl === 2 || (cl >= 3 && !blink)) ? COL.white : COL.ink;
          ctx.textAlign = 'center';
          ctx.fillText(lbl, badgeX + bw / 2, 34.5, bw - 14);
          badgeX += bw + 8;
        }
        if (snap.extraFlights > 0) {
          ctx.font = '800 12.5px "Bricolage Grotesque", sans-serif';
          const fw = Math.max(86, Math.ceil(ctx.measureText('+1 FLIGHT').width) + 22);
          ctx.fillStyle = COL.mint;
          ctx.strokeStyle = COL.ink;
          ctx.lineWidth = 2.2;
          C.rr(ctx, badgeX, 19, fw, 30, 10);
          ctx.fill(); ctx.stroke();
          ctx.fillStyle = COL.ink;
          ctx.textAlign = 'center';
          ctx.fillText('+1 FLIGHT', badgeX + fw / 2, 34.5, fw - 12);
        }
        ctx.restore();
      }

      // Idle start prompt pad (hidden whenever cooldown / result overlay is showing!)
      if (mode === 'idle' && !(hooks && hooks.isOverlayOpen && hooks.isOverlayOpen())) {
        ctx.save();
        const titleTxt = 'CLICK OR PRESS SPACE TO FLY';
        const subTxt = 'Dodge falling space junk above & scientist nets below';
        const titleFont = '800 20px "Bricolage Grotesque", sans-serif';
        const subFont = '600 13px "DM Sans", sans-serif';
        ctx.font = titleFont;
        const titleW = ctx.measureText(titleTxt).width;
        ctx.font = subFont;
        const subW = ctx.measureText(subTxt).width;
        const padW = Math.min(E.W - 44, Math.max(380, Math.ceil(Math.max(titleW, subW)) + 48));
        const padH = 82;
        const px = (E.W - padW) / 2, py = 360;
        ctx.fillStyle = COL.mintD;
        C.rr(ctx, px + 5, py + 5, padW, padH, 18);
        ctx.fill();
        ctx.fillStyle = 'rgba(246,234,215,0.84)';
        ctx.strokeStyle = COL.ink;
        ctx.lineWidth = 3;
        ctx.setLineDash([8, 6]);
        C.rr(ctx, px, py, padW, padH, 18);
        ctx.fill(); ctx.stroke();
        ctx.setLineDash([]);
        ctx.fillStyle = COL.ink;
        ctx.font = titleFont;
        ctx.textAlign = 'center';
        ctx.textBaseline = 'middle';
        ctx.fillText(titleTxt, E.W / 2, py + 31, padW - 30);
        ctx.fillStyle = COL.mute;
        ctx.font = subFont;
        ctx.fillText(subTxt, E.W / 2, py + 58, padW - 30);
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
          const flapNow = pendingFlap;
          pendingFlap = false;
          sim.step(flapNow);
          const snap = sim.snapshot();
          for (let i = 0; i < snap.events.length; i++) {
            const ev = snap.events[i];
            if (ev.type === 'flap') {
              C.SFX.flap();
              spawnFeathers(ev.x - 14, ev.y + 4, 4, COL.white);
            } else if (ev.type === 'pickup') {
              if (ev.bonus) {
                C.SFX.bonusEgg(ev.kind);
                spawnPopup(ev.x, ev.y - 12, '+' + C.fmtGoose(ev.units, 3) + ' ' + (ev.mult || 3) + 'x!', COL.yolkD);
                spawnFeathers(ev.x, ev.y, 7, COL.yolk);
              } else {
                C.SFX.coin();
                spawnPopup(ev.x, ev.y - 10, '+' + C.fmtGoose(ev.units, 3), COL.mintT);
              }
            } else if (ev.type === 'radar') {
              C.SFX.radar();
            } else if (ev.type === 'rocket_ignite') {
              C.SFX.armTick();
            } else if (ev.type === 'rocket_launch') {
              C.SFX.rocketLaunch();
              if ((snap.chaosLevel || 0) >= 2) shake = Math.max(shake, 2.5 + snap.chaosLevel);
              spawnFeathers(ev.x, ev.y - 6, 8, COL.paper2);
            } else if (ev.type === 'chaos_up') {
              C.SFX.chaosAlert();
              shake = Math.max(shake, 4 + ev.chaosLevel * 2);
              const cLabel = ev.chaosLevel >= 3 ? 'KESSLER PANIC!!' : ev.chaosLevel === 2 ? 'HIGH CHAOS!!' : 'CAMPUS ALERT!';
              const cCol = ev.chaosLevel >= 2 ? COL.clayD : COL.yolkD;
              spawnFeathers(E.W * 0.5, 118, 10, ev.chaosLevel >= 2 ? COL.clay : COL.yolk);
              spawnPopup(E.W * 0.5, 146, cLabel, cCol);
            } else if (ev.type === 'orbit_boom') {
              C.SFX.orbitBoom();
              spawnFeathers(ev.x, ev.y, 12, COL.yolk);
              spawnPopup(ev.x, ev.y + 18, 'ORBIT HIT!', COL.yolk);
            } else if (ev.type === 'junk_blasted') {
              C.SFX.metalSmash();
              shake = 7;
              spawnFeathers(ev.x, ev.y, 12, COL.yolk);
              spawnFeathers(ev.x, ev.y, 6, COL.clay);
              spawnPopup(ev.x, ev.y - 12, 'JUNK BLASTED!', COL.yolkD);
            } else if (ev.type === 'sun_ko') {
              C.SFX.sunCrack();
              shake = 8;
              skyFlash = 1.0;
              sunHalf = {
                x: ev.x,
                y: ev.y,
                vx: 84,
                vy: -42,
                rot: 0,
                vrot: 5.2,
                life: 1.0,
              };
              spawnFeathers(ev.x, ev.y, 14, COL.yolk);
              spawnPopup(ev.x - 24, ev.y + 34, 'LIGHTS OUT!!', COL.yolk);
            } else if (ev.type === 'roof_bonk') {
              C.SFX.gooseBonk();
              shake = 6;
              spawnPopup(ev.x, ev.y - 10, 'BONK! CLEAR!', COL.yolkD);
              spawnFeathers(ev.x, ev.y, 10, COL.yolk);
            } else if (ev.type === 'sci_steal') {
              C.SFX.yoink();
              spawnFeathers(ev.x, ev.y, 7, ev.extraFlight ? COL.mint : ev.bonus ? COL.yolk : COL.clay);
              spawnPopup(ev.x, ev.y - 14, ev.extraFlight ? 'FLIGHT STOLEN!' : ev.bonus ? 'EGG STOLEN!' : 'YOINK!', COL.clayD);
            } else if (ev.type === 'sci_punt') {
              C.SFX.truckPunt();
              spawnFeathers(ev.x, ev.y, 7, COL.paper2);
              spawnPopup(ev.x, ev.y - 18, ev.aimGoose ? 'INCOMING!!' : ev.aimRocket ? 'WHOA!!' : 'YOINK!', COL.clayD);
            } else if (ev.type === 'sci_rocket_ride') {
              C.SFX.rocketRide();
              shake = 4.5;
              spawnFeathers(ev.x - 16, ev.y, 8, COL.yolk);
              spawnFeathers(ev.x - 16, ev.y, 6, COL.clay);
              spawnPopup(ev.x, ev.y - 24, 'ROCKET RIDE!!', COL.yolkD);
            } else if (ev.type === 'rocket_ride_smash') {
              C.SFX.metalSmash();
              C.SFX.orbitBoom();
              shake = 9;
              spawnFeathers(ev.x, ev.y, 14, COL.yolk);
              spawnFeathers(ev.x, ev.y, 10, COL.clay);
              spawnFeathers(ev.x, ev.y, 8, COL.white);
              spawnPopup(ev.x, ev.y - 16, 'KABOOM!!', COL.clayD);
            } else if (ev.type === 'rocket_ride_sputter') {
              C.SFX.sputter();
              spawnFeathers(ev.x, ev.y, 8, COL.paper2);
              spawnPopup(ev.x - 26, ev.y - 12, 'SPUTTER!', COL.mute);
            } else if (ev.type === 'sci_roof_bonk') {
              C.SFX.gooseBonk();
              shake = 6;
              spawnFeathers(ev.x, ev.y, 10, COL.yolk);
              spawnPopup(ev.x, ev.y - 14, 'DOMINO BONK!', COL.yolkD);
            } else if (ev.type === 'sci_road_bonk') {
              C.SFX.sciLand();
              spawnFeathers(ev.x, ev.y, 8, COL.paper2);
              spawnPopup(ev.x, ev.y - 18, 'SPLAT!', COL.clayD);
            } else if (ev.type === 'sci_dodge') {
              spawnPopup(ev.x, ev.y - 18, 'WHEW!', COL.mintT);
            } else if (ev.type === 'sci_land') {
              C.SFX.sciLand();
              spawnFeathers(ev.x, ev.y, 6, COL.paper2);
            } else if (ev.type === 'junk_land') {
              C.SFX.satCrash();
              spawnFeathers(ev.x, E.GROUND_Y, 6, COL.clay);
            } else if (ev.type === 'extra_flight') {
              C.SFX.cashout(true);
              spawnFeathers(ev.x, ev.y, 12, COL.mint);
              spawnFeathers(ev.x, ev.y, 8, COL.white);
              spawnPopup(ev.x, ev.y - 16, '+1 FREE FLIGHT!', COL.mintT);
            } else if (ev.type === 'tier_up') {
              C.SFX.bonusEgg(ev.tier.id);
              spawnFeathers(ev.x, ev.y, 10, COL.yolk);
              spawnPopup(E.W * 0.5, 118, ev.tier.label.toUpperCase() + ' · +' + C.fmtGoose(ev.tier.coinUnits, 3) + '/coin!', COL.yolkD);
            } else if (ev.type === 'golden_win') {
              mode = 'celebrate';
              celebrateT = 0.001;
              celebrateConfettiAcc = 0;
              celebrateHonked2 = false;
              C.SFX.cashout(true);
              C.SFX.honk(false);
              spawnFeathers(ev.x, ev.y, 18, COL.yolk);
              spawnFeathers(ev.x, ev.y, 12, COL.mint);
              spawnFeathers(ev.x, ev.y, 10, COL.white);
              if (hooks && hooks.onRunEnd) hooks.onRunEnd(snap, sim.getTape());
            } else if (ev.type === 'timeout') {
              mode = 'dead';
              C.SFX.cashout(false);
              spawnPopup(E.W * 0.5, 160, 'FLIGHT COMPLETE!', COL.mintT);
              if (hooks && hooks.onRunEnd) hooks.onRunEnd(snap, sim.getTape());
            } else if (ev.type === 'crash') {
              mode = 'dead';
              hitStop = 0.09;
              shake = 10;
              if (ev.reason === 'falling_junk' || ev.reason === 'space_junk_gate') {
                C.SFX.satCrash();
                C.SFX.honk(true);
              } else if (ev.reason === 'ground') {
                C.SFX.sciLand();
                C.SFX.honk(true);
              } else {
                C.SFX.honkBite();
              }
              spawnFeathers(ev.x, ev.y, 14, COL.white);
              if (hooks && hooks.onRunEnd) hooks.onRunEnd(snap, sim.getTape());
            }
          }
          // Safety belt: guarantee terminal sim state ALWAYS settles exactly once!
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
      stopRun() { if (mode !== 'celebrate') mode = 'dead'; pendingFlap = false; acc = 0; },
      getMode() { return mode; },
      destroy() {
        cancelAnimationFrame(rafId);
        canvas.removeEventListener('pointerdown', onPointerDown);
        window.removeEventListener('keydown', onKeyDown);
        window.removeEventListener('blur', onBlur);
      },
    };
  }

  root.GOOSE_FLAPPY_SCENE = { mount: mountFlappyScene };
})(typeof globalThis !== 'undefined' ? globalThis : window);
