/* art.js: the drawings of the old look ("Campus raid"): the flat paper-cut goose, his mark, the island of the
   Wallet and Science tabs, the gate, and the corner picture and the padlock of Settings. The Mine tab's scene is
   a canvas (raid.js, mascot.js).
   Pure functions that return SVG text. No data is fetched here and nothing here talks to the wallet.
   Callers pass text that is already safe to put in markup. */
'use strict';
const ART = (() => {
  const K = '#2B2A3A', W = '#FFFDF7';
  const RM = matchMedia('(prefers-reduced-motion:reduce)').matches;

  // the one shared symbol: the mascot. Every goose on every screen is a <use> of it.
  const symbols = () => `<svg width="0" height="0" style="position:absolute" aria-hidden="true" focusable="false"><symbol id="mascot" viewBox="-100 -150 220 215" overflow="visible">${MASCOT}</symbol></svg>`;
  // his head alone, for a small round badge (the Updates card, the bar above the tabs)
  const head = size => `<svg viewBox="26 -146 92 92" width="${size}" height="${size}" aria-hidden="true" focusable="false"><use href="#mascot" x="-100" y="-150" width="220" height="215"/></svg>`;

  const ICON = {
    wallet: '<path d="M17.5 7.5V6A1.500 1.500 0 0 0 16 4.500H5.500A1.500 1.500 0 0 0 4 6v12a1.500 1.500 0 0 0 1.500 1.500h13A1.500 1.500 0 0 0 20 18V9a1.500 1.500 0 0 0-1.500-1.500H6.500"/><circle cx="16" cy="13.500" r="1.300"/>',
    mine: '<rect x="6.500" y="6.500" width="11" height="11" rx="2"/><rect x="9.500" y="9.500" width="5" height="5" rx="0.800"/><path d="M9.500 3v3.500M14.500 3v3.500M9.500 17.500V21M14.500 17.500V21M3 9.500h3.500M3 14.500h3.500M17.500 9.500H21M17.500 14.500H21"/>',
    pool: '<circle cx="12" cy="6" r="2.500"/><circle cx="5.500" cy="17.500" r="2.500"/><circle cx="18.500" cy="17.500" r="2.500"/><path d="M10.800 8.200L6.700 15.300M13.200 8.200L17.300 15.300M8 17.500H16"/>',
    // the Faucet tab: a goose egg resting in its nest
    faucet: '<path d="M12 4.5C9.2 4.5 7.5 8.8 7.5 12.2C7.5 14.9 9.4 16.5 12 16.5C14.6 16.5 16.5 14.9 16.5 12.2C16.5 8.8 14.8 4.5 12 4.5Z"/><path d="M4.5 15.2C5.4 18.2 8.2 19.8 12 19.8C15.8 19.8 18.6 18.2 19.5 15.2"/><path d="M6.8 17.2H17.2"/>',
    science: '<rect x="2.500" y="6.500" width="19" height="10" rx="2"/><circle cx="9" cy="11.500" r="2.800"/><circle cx="9" cy="11.500" r="0.600"/><path d="M14.500 9.500H18.500M14.500 12H18.500M14.500 14.500H17M6 16.500v2.500M10 16.500v2.500M14 16.500v2.500"/>',
    // the Leaderboard tab: a podium with a pennant on the top step
    leaderboard: '<path d="M3.500 20.500h17M9 20.500V12h6v8.500M3.500 20.500V15.500H9M15 20.500V14H20.500v6.500M12 12V4.500l4 1.700-4 1.700"/>',
    explorer: '<rect x="3.500" y="3.500" width="8" height="8" rx="2"/><rect x="12.500" y="12.500" width="8" height="8" rx="2"/><path d="M11.500 7.500H14.500a2 2 0 0 1 2 2V12.500"/>',
    // the corner bug button of every tab (issue #200): a beetle, its legs and feelers
    bug: '<rect x="7.500" y="7.500" width="9" height="12" rx="4.500"/><path d="M12 11v8.500M9.500 7.800 8 5M14.500 7.800 16 5M7.500 11.500H4M7.500 15.500 4.500 17.500M16.500 11.500H20M16.500 15.500l3 2"/>',
    settings: '<path d="M4 7h9M17 7h3M4 12h3M11 12h9M4 17h11M19 17h1"/><circle cx="15" cy="7" r="2"/><circle cx="9" cy="12" r="2"/><circle cx="17" cy="17" r="2"/>',
  };

  /* ---------- the old look ("Campus raid"): the flat paper-cut goose and the small drawings of the shell,
     the Wallet tab and the gate. The goose is ONE piece: to change the mascot, replace MASCOT (the whole animal,
     in a -100 -150 220 215 box, facing right, feet at y 58) and MARK (his head on the clay disc, 46 x 46). ---------- */
  const MASCOT = `<path d="M-7 26L-12 58" fill="none" stroke="#D96B12" stroke-width="5.2" stroke-linecap="round"/><path d="M15 26L16 58" fill="none" stroke="#F08A24" stroke-width="5.2" stroke-linecap="round"/><path d="M-16 55L3 58L-16 60Z" fill="#D96B12"/><path d="M12 55L31 58L12 60Z" fill="#F08A24"/><path d="M34 -20C40 -70 28 -100 62 -112" fill="none" stroke="#D9C6A8" stroke-width="21" stroke-linecap="round"/><path d="M33 -22C39 -72 27 -102 61 -114" fill="none" stroke="#FFFDF7" stroke-width="17" stroke-linecap="round"/><path d="M-46 -8C-68 -30 -84 -38 -90 -31C-78 -22 -66 -2 -50 14C-38 34 -6 40 20 34C48 28 60 6 54 -14C48 -34 22 -40 2 -36C-18 -32 -34 -22 -46 -8Z" fill="#FFFDF7"/><path d="M-42 -6C-26 -30 10 -30 26 -10C14 10 -10 18 -36 12C-50 10 -52 2 -42 -6Z" fill="#D9C6A8"/><path d="M30 -34L40 2L46 -32" fill="none" stroke="#F4B728" stroke-width="2"/><g transform="translate(40 2) rotate(4)"><rect x="-8" y="-1" width="16" height="21" rx="3" fill="#F4B728"/><rect x="-5" y="3" width="10" height="8" fill="#2B2A3A"/><circle cx="-0.5" cy="7.4" r="2.6" fill="#FFFDF7"/><rect x="1.5" y="6.6" width="3.2" height="1.6" fill="#F08A24"/><rect x="-5" y="13.5" width="10" height="1.6" fill="#2B2A3A"/><rect x="-5" y="16.4" width="6.5" height="1.6" fill="#2B2A3A"/></g><g transform="translate(62 -114) rotate(6)"><path d="M9 1.5L44 3L42.5 7L26 9.4L9 10Z" fill="#D96B12"/><path d="M9 -9.5L30 -8.4L47.5 -2.2L48.5 2.4L9 2.6Z" fill="#F08A24"/><ellipse cx="0" cy="0" rx="16.5" ry="15.5" fill="#FFFDF7"/><circle cx="4" cy="-4.4" r="2.75" fill="#2B2A3A"/><path d="M-5.5 -12.6L11.8 -7" fill="none" stroke="#2B2A3A" stroke-width="3.9"/><path d="M-15.3 -4.6A16 16 0 0 1 5.8 -14.9" fill="none" stroke="#2B2A3A" stroke-width="3.2"/><g transform="translate(3.5 -17.6) rotate(-19.5)"><rect x="-9.5" y="-6.8" width="19" height="13.6" rx="5" fill="#2B2A3A"/><rect x="-7.3" y="-4.7" width="14.6" height="9.4" rx="3.4" fill="#7FC8B2"/></g></g>`;
  const MARK = `<circle cx="23" cy="24" r="20" fill="#B9532B"/><circle cx="21" cy="21" r="20" fill="#E07A4F"/><path d="M13 36C13 28 15 23 21 20" fill="none" stroke="#FFFDF7" stroke-width="6.4" stroke-linecap="round"/><circle cx="22" cy="16.4" r="6.8" fill="#FFFDF7"/><path d="M27 13.4L38.4 15.6L37.6 18.6L26.8 20Z" fill="#D96B12"/><path d="M27 11.4L36.4 13.6L38.4 15.6L27 17.8Z" fill="#F08A24"/><circle cx="24.2" cy="15.2" r="1.25" fill="#2B2A3A"/><path d="M19.4 11.2L26.2 13.2" fill="none" stroke="#2B2A3A" stroke-width="1.9"/><g transform="translate(21.4 7.6) rotate(-19.5)"><rect x="-5.2" y="-3.6" width="10.4" height="7.2" rx="2.6" fill="#2B2A3A"/><rect x="-3.8" y="-2.3" width="7.6" height="4.6" rx="1.8" fill="#7FC8B2"/></g>`;
  const mascot = (cls = '') => `<svg class="mascot${cls ? ' ' + cls : ''}" viewBox="-100 -150 220 215" aria-hidden="true" focusable="false"><use href="#mascot" x="-100" y="-150" width="220" height="215"/></svg>`;
  const mark = size => `<svg viewBox="0 0 46 46" width="${size}" height="${size}" aria-hidden="true" focusable="false">${MARK}</svg>`;
  // the island of the Wallet tab's status card and of the Science tab's band: the dish, the little satellite, and the goose standing on it
  const homeScene = () => `<svg class="isle" viewBox="0 0 300 260" aria-hidden="true" focusable="false"><g fill="var(--white)"><rect x="12" y="26" width="58" height="15" rx="7.5" fill="var(--mint-d)" transform="translate(3 3)"/><rect x="12" y="26" width="58" height="15" rx="7.5"/><rect x="38" y="40" width="34" height="12" rx="6" fill="var(--mint-d)" transform="translate(3 3)"/><rect x="38" y="40" width="34" height="12" rx="6"/></g><path d="M118 22l5 5-5 5-5-5z" fill="var(--ink)"/><path d="M92 70l4 4-4 4-4-4z" fill="var(--yolk)"/><path d="M262 132l4.5 4.5-4.5 4.5-4.5-4.5z" fill="var(--clay)"/><path d="M170 14l3.5 3.5-3.5 3.5-3.5-3.5z" fill="var(--white)"/><g transform="translate(10 20)"><path d="M22 192C20 166 56 154 98 156C132 149 176 149 212 156C256 156 282 172 278 196C272 224 232 236 150 236C68 236 24 222 22 192Z" fill="var(--mint-d)"/></g><path d="M22 205C20 179 56 167 98 169C132 162 176 162 212 169C256 169 282 185 278 209C272 237 232 249 150 249C68 249 24 235 22 205Z" fill="var(--clay-d)"/><path d="M22 192C20 166 56 154 98 156C132 149 176 149 212 156C256 156 282 172 278 196C272 224 232 236 150 236C68 236 24 222 22 192Z" fill="var(--clay)"/><ellipse cx="68" cy="214" rx="17" ry="5" fill="var(--clay-d)"/><ellipse cx="238" cy="216" rx="14" ry="4.5" fill="var(--clay-d)"/><ellipse cx="178" cy="203" rx="72" ry="18" fill="var(--mint-d)"/><ellipse cx="178" cy="198" rx="72" ry="18" fill="var(--mint)"/><path d="M60 202L60 160" fill="none" stroke="var(--mint-d)" stroke-width="7" stroke-linecap="round"/><ellipse cx="60" cy="203" rx="14" ry="5" fill="var(--mint-d)"/><g transform="translate(60 158) rotate(-38)"><path d="M-34 0A34 30 0 0 0 34 0Z" fill="var(--mint-d)"/><ellipse cx="0" cy="0" rx="34" ry="8.5" fill="var(--white)"/><path d="M0 0L0 -34" fill="none" stroke="var(--ink)" stroke-width="2.6"/><circle cx="0" cy="-37" r="4.5" fill="var(--ink)"/><g class="waves" fill="none" stroke="var(--white)" stroke-width="4" stroke-linecap="round"><path d="M-9.9 -47.9A14 14 0 0 1 9.9 -47.9"/><path d="M-18.4 -56.4A26 26 0 0 1 18.4 -56.4"/><path d="M-26.9 -64.9A38 38 0 0 1 26.9 -64.9"/></g></g><g transform="translate(260 69) rotate(8) scale(1.17)"><path d="M0 -13L0 0" fill="none" stroke="var(--ink)" stroke-width="1.8"/><rect x="-9" y="0" width="18" height="13" rx="2.5" fill="var(--ink)"/><rect x="-27" y="2.5" width="16" height="8" fill="var(--yolk)"/><rect x="11" y="2.5" width="16" height="8" fill="var(--yolk)"/><path d="M-19 2.5V10.5M19 2.5V10.5" fill="none" stroke="var(--ink)" stroke-width="1.2"/><circle cx="0" cy="6.5" r="2.8" fill="var(--mint)"/></g></svg>${mascot()}<span class="honk" aria-hidden="true">HONK!</span>`;
  // the gate: the goose on a yolk disc. prop is what stands beside him: 'lock', 'paper', 'tick' or nothing.
  const GPROP = {
    lock: `<g transform="translate(-84 8)"><path d="M-11 0V-13A11 11 0 0 1 11 -13V0" fill="none" stroke="${K}" stroke-width="6"/><rect x="-17" y="2" width="40" height="34" rx="7" fill="#B9532B"/><rect x="-20" y="-1" width="40" height="34" rx="7" fill="#E07A4F"/><circle cx="0" cy="13" r="5" fill="${K}"/><rect x="-2" y="14" width="4" height="10" rx="2" fill="${K}"/></g>`,
    paper: `<g transform="translate(-84 -6) rotate(-7)"><rect x="-19" y="-21" width="44" height="56" rx="5" fill="#D9C6A8"/><rect x="-22" y="-24" width="44" height="56" rx="5" fill="${W}"/><g fill="${K}"><rect x="-15" y="-15" width="13" height="4" rx="2"/><rect x="2" y="-15" width="13" height="4" rx="2"/><rect x="-15" y="-6" width="13" height="4" rx="2"/><rect x="2" y="-6" width="13" height="4" rx="2"/><rect x="-15" y="3" width="13" height="4" rx="2"/><rect x="2" y="3" width="13" height="4" rx="2"/><rect x="-15" y="12" width="13" height="4" rx="2"/><rect x="2" y="12" width="13" height="4" rx="2"/></g></g>`,
    tick: `<g transform="translate(-84 8)"><circle cx="3" cy="3" r="24" fill="#1F5E50"/><circle cx="0" cy="0" r="24" fill="#7FC8B2"/><path d="M-11 1L-3 9L12 -8" fill="none" stroke="${K}" stroke-width="6" stroke-linecap="round" stroke-linejoin="round"/></g>`,
  };
  const gateArt = prop => `<svg id="gate-goose" viewBox="-126 -164 274 246" aria-hidden="true" focusable="false"><circle cx="15" cy="-45" r="106" fill="#C98A0C"/><circle cx="10" cy="-50" r="106" fill="#F4B728"/>
    <rect x="-117" y="-121" width="54" height="14" rx="7" fill="#D9C6A8"/><rect x="-120" y="-124" width="54" height="14" rx="7" fill="${W}"/><rect x="-95" y="-111" width="32" height="11" rx="5.5" fill="#D9C6A8"/><rect x="-98" y="-114" width="32" height="11" rx="5.5" fill="${W}"/>
    <path d="M130 -158l5 5-5 5-5-5z" fill="${K}"/><path d="M-112 -30l4.5 4.5-4.5 4.5-4.5-4.5z" fill="#E07A4F"/><path d="M118 20l4 4-4 4-4-4z" fill="#7FC8B2"/>
    <rect x="-116" y="60" width="262" height="13" rx="6.5" fill="#D9C6A8"/><rect x="-120" y="56" width="262" height="13" rx="6.5" fill="#EEDFC6"/>
    <use href="#mascot" x="-100" y="-150" width="220" height="215"/>${GPROP[prop] || ''}</svg>`;
  // small line icons, drawn on a 24 x 24 grid
  const GLYPH = { send: 'M7 17L17 7M9 7h8v8', recv: 'M17 7L7 17M7 9v8h8', x: 'M6 6l12 12M18 6L6 18',
    back: 'M19 12H6M11 6l-6 6 6 6' };
  const glyph = k => `<svg class="gl" viewBox="0 0 24 24" aria-hidden="true" focusable="false"><path d="${GLYPH[k]}"/></svg>`;

  /* ---------- SETTINGS (the old wallet's js/goose.js and js/wallet.js): the corner picture of the hero, where he
     joins a monitor and a tower with a wrench in his beak, and the padlock of the Security card. ---------- */
  const FEET = [7, 59], BEAK = [110, -112];   // between his feet and the tip of his beak, in the mascot's own drawing
  // the mascot inside a scene's SVG, standing with his feet at (fx, fy). s is the scale (1 = 220 units wide).
  const goose = (fx, fy, s) => `<use href="#mascot" x="${(fx - (FEET[0] + 100) * s).toFixed(2)}" y="${(fy - (FEET[1] + 150) * s).toFixed(2)}" width="${(220 * s).toFixed(2)}" height="${(215 * s).toFixed(2)}"/>`;
  const at = (fx, fy, s, mx = BEAK[0], my = BEAK[1]) => [fx + (mx - FEET[0]) * s, fy + (my - FEET[1]) * s];
  function settingsScene() {
    const fx = -52, fy = 113, s = 0.5, [bx, by] = at(fx, fy, s);
    return `<svg class="st-ill" viewBox="-116 0 326 130" aria-hidden="true" focusable="false">
    <ellipse cx="-50" cy="116" rx="42" ry="6" fill="var(--line)"/>
    ${goose(fx, fy, s)}
    <g transform="translate(${(bx - 4).toFixed(1)} ${(by + 1).toFixed(1)}) rotate(-34)">
      <rect x="-3" y="0" width="6" height="26" rx="3" fill="var(--ink)"/>
      <circle cx="0" cy="30" r="8.5" fill="var(--ink)"/>
      <rect x="-3.2" y="30" width="6.4" height="10" fill="var(--paper2)"/>
    </g>
    <rect x="24" y="19" width="112" height="74" rx="11" fill="var(--line)"/>
    <rect x="20" y="14" width="112" height="74" rx="11" fill="var(--white)"/>
    <rect x="29" y="23" width="94" height="52" rx="6" fill="var(--mint)"/>
    <rect x="39" y="53" width="11" height="16" rx="3" fill="var(--mint-d)"/>
    <rect x="56" y="43" width="11" height="26" rx="3" fill="var(--white)"/>
    <rect x="73" y="48" width="11" height="21" rx="3" fill="var(--mint-d)"/>
    <rect x="90" y="33" width="11" height="36" rx="3" fill="var(--white)"/>
    <rect x="107" y="38" width="9" height="31" rx="3" fill="var(--mint-d)"/>
    <circle cx="76" cy="82" r="2.2" fill="var(--clay)"/>
    <rect x="66" y="88" width="20" height="14" fill="var(--ink)"/>
    <rect x="49" y="102" width="54" height="9" rx="4.5" fill="var(--line)" transform="translate(4 4)"/>
    <rect x="49" y="102" width="54" height="9" rx="4.5" fill="var(--ink)"/>
    <rect x="156" y="12" width="46" height="98" rx="10" fill="var(--line)" transform="translate(5 5)"/>
    <rect x="156" y="12" width="46" height="98" rx="10" fill="var(--ink)"/>
    <rect x="164" y="21" width="30" height="8" rx="4" fill="var(--mint)"/>
    <circle cx="179" cy="64" r="18" fill="var(--clay-d)"/>
    <circle cx="179" cy="64" r="16" fill="var(--clay)"/>
    <rect x="176.5" y="49" width="5" height="30" rx="2.5" fill="var(--clay-d)" transform="rotate(45 179 64)"/>
    <rect x="176.5" y="49" width="5" height="30" rx="2.5" fill="var(--clay-d)" transform="rotate(-45 179 64)"/>
    <circle cx="179" cy="64" r="5" fill="var(--ink)"/>
    <circle cx="179" cy="95" r="4" fill="var(--yolk)"/>
  </svg>`;
  }
  /* ---------- EXPLORER: he reads the chain through a magnifying glass. Three paper-cut blocks, linked, the newest
     one clay. ---------- */
  function explorerScene() {
    const fx = -52, fy = 113, s = 0.5, [bx, by] = at(fx, fy, s);
    const block = (x, top, edge, bar) => `<rect x="${x + 4}" y="66" width="46" height="46" rx="10" fill="var(--${edge})"/><rect x="${x}" y="62" width="46" height="46" rx="10" fill="var(--${top})"/>
    <rect x="${x + 9}" y="73" width="28" height="6" rx="3" fill="var(--${bar})"/><rect x="${x + 9}" y="84" width="18" height="6" rx="3" fill="var(--${bar})"/>`;
    return `<svg class="ex-ill" viewBox="-116 0 326 130" aria-hidden="true" focusable="false">
    <ellipse cx="-50" cy="116" rx="42" ry="6" fill="var(--line)"/>
    <rect x="76" y="81" width="92" height="8" rx="4" fill="var(--ink)"/>
    ${block(40, 'white', 'line', 'line')}${block(98, 'white', 'line', 'mint')}${block(156, 'clay', 'clay-d', 'white')}
    ${goose(fx, fy, s)}
    <g transform="translate(${(bx - 4).toFixed(1)} ${(by + 1).toFixed(1)}) rotate(-52)">
      <rect x="-3" y="0" width="6" height="24" rx="3" fill="var(--ink)"/>
      <circle cx="0" cy="36" r="14" fill="var(--white)" stroke="var(--ink)" stroke-width="6"/>
    </g>
  </svg>`;
  }
  // the padlock: shut when the key file is sealed with a password, open when it has none
  const padlock = shut => { const arm = shut ? 'M30 42V31a15 15 0 0 1 30 0v11' : 'M30 42V31a15 15 0 0 1 30 0v3';
    return `<svg class="st-padlock" viewBox="0 0 84 84" aria-hidden="true" focusable="false"><path d="${arm}" fill="none" stroke="var(--line)" stroke-width="9" stroke-linecap="round" transform="translate(3 3)"/><rect x="14" y="40" width="56" height="40" rx="11" fill="var(--clay-d)" transform="translate(3 3)"/><path d="${arm}" fill="none" stroke="var(--ink)" stroke-width="9" stroke-linecap="round"/><rect x="14" y="40" width="56" height="40" rx="11" fill="var(--clay)"/><circle cx="42" cy="58" r="9" fill="var(--mint)"/><circle cx="42" cy="56" r="3.4" fill="var(--ink)"/><path d="M40.4 57h3.2l1 7h-5.2z" fill="var(--ink)"/></svg>`; };

  return { K, RM, head, symbols, ICON, mascot, mark, homeScene, gateArt, glyph, settingsScene, explorerScene, padlock };
})();
