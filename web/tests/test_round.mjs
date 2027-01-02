// The wallet's canvas fix in a small stand-in for a browser. Run with sh web/tests/run.sh.
import { readdirSync, readFileSync } from 'node:fs';
import { join } from 'node:path';
import { runInNewContext } from 'node:vm';
import { UI } from './dom.mjs';

const source = readFileSync(join(UI, 'round.js'), 'utf8');
let ok = 0, bad = 0;
const check = (cond, what) => { if (cond) ok++; else { bad++; console.error('FAIL', what); } };
const error = new Error('canvas context error');
const result = {};
const options = Object.freeze({ alpha: false, willReadFrequently: false });
const extra = {};

function page({ alpha = 255, probeResult, userAgent = 'X11; Linux x86_64' } = {}) {
  const calls = [], probes = [], paint = [];
  class Context {
    matrix = { inverse: () => ({ a: 1, b: 0, c: 0, d: 1, e: 0, f: 0 }) };
    getTransform() { return this.matrix; }
    rect(...args) { paint.push(['rect', ...args]); }
    beginPath() { paint.push(['beginPath']); }
    moveTo(...args) { paint.push(['moveTo', ...args]); }
    lineTo(...args) { paint.push(['lineTo', ...args]); }
    fill(...args) { paint.push(['fill', ...args]); }
    stroke(...args) { paint.push(['stroke', ...args]); }
    arc(...args) {
      if (args[2] < 0) throw new DOMException('radius', 'IndexSizeError');
      paint.push(['arc', ...args]);
    }
    ellipse(...args) {
      if (args[2] < 0 || args[3] < 0) throw new DOMException('radius', 'IndexSizeError');
      paint.push(['ellipse', ...args]);
    }
    clip(...args) { paint.push(['clip', ...args]); }
    fillRect(...args) { paint.push(['fillRect', ...args]); }
    getImageData(...args) { paint.push(['getImageData', ...args]); return { data: new Uint8ClampedArray([0, 0, 0, alpha]) }; }
  }
  const ctx = new Context();
  const natives = Object.getOwnPropertyNames(Context.prototype).map(name => [name, Context.prototype[name]]);
  const untouched = () => natives.every(([name, fn]) => Context.prototype[name] === fn);
  class Canvas {
    getContext(...args) {
      calls.push({ canvas: this, args, size: [this.width, this.height] });
      if (this === probes.at(-1)) {
        if (probeResult === 'throw') throw error;
        if (probeResult === 'null' || args[0] !== '2d') return null;
        return ctx;
      }
      if (args[2] === error) throw error;
      return result;
    }
  }
  const original = Canvas.prototype.getContext;
  const document = { createElement(tag) {
    check(tag === 'canvas', 'the check creates a canvas');
    const canvas = new Canvas();
    probes.push(canvas);
    return canvas;
  } };
  const box = { HTMLCanvasElement: Canvas, CanvasRenderingContext2D: Context, navigator: { userAgent }, document };
  box.window = box;
  runInNewContext(source, box, { filename: 'round.js' });
  return { Canvas, Context, original, calls, probes, paint, untouched, natives };
}

{
  const { Canvas, original, calls, probes, untouched } = page();
  const canvas = new Canvas(), saved = canvas.getContext;
  check(saved !== original && probes.length === 0 && calls.length === 0, 'the wrapper waits for the first 2d call');
  check(canvas.getContext('2d', options, extra) === result, 'a good engine returns the original context');
  check(Canvas.prototype.getContext === original, 'a good engine restores the original method');
  check(untouched(), 'a good engine keeps all native drawing methods');
  check(calls.at(-1).args[1] === options && calls.at(-1).args[2] === extra, 'a good engine keeps the options and extra argument');
  const other = new Canvas();
  check(saved.call(other, '2d', options, extra) === result, 'a retained wrapper still returns the original context');
  check(calls.at(-1).canvas === other && calls.at(-1).args[1] === options && calls.at(-1).args[2] === extra && probes.length === 1,
    'a retained wrapper passes straight through without another check');
}

{
  const { Canvas, calls, probes, paint, original, untouched } = page({ alpha: 0 });
  const canvas = new Canvas();
  check(canvas.getContext('webgl', options, extra) === result && probes.length === 0, 'webgl leaves the check pending');
  check(calls[0].canvas === canvas && calls[0].args[1] === options && calls[0].args[2] === extra, 'webgl keeps the receiver and arguments');
  check(canvas.getContext('2d', options, extra) === result, 'the first 2d call still returns the original context');
  const probe = calls.find((call) => call.canvas === probes[0]);
  check(probe?.size.join() === '200,200' && probe.args.length === 1 && probe.args[0] === '2d', 'the check uses a 200 by 200 canvas and no options');
  check(JSON.stringify(paint) === JSON.stringify([
    ['beginPath'], ['arc', 100, 100, 80, 0, 2 * Math.PI], ['clip'], ['fillRect', 0, 0, 200, 200], ['getImageData', 100, 100, 1, 1],
  ]), 'the check clips and fills before reading the middle pixel');
  const first = calls.at(-1);
  check(first.canvas === canvas && first.args[2] === extra, 'the 2d receiver and extra argument reach the original method');
  check(first.args[1] === options && first.args[1].alpha === false && options.willReadFrequently === false,
    'a bad engine keeps the exact caller options without forcing software drawing');
  check(Canvas.prototype.getContext === original && !untouched(), 'only the drawing fallback stays installed');
  const other = new Canvas();
  other.getContext('2d');
  check(calls.at(-1).args.length === 1 && probes.length === 1, 'later 2d calls add no options and skip the probe');
  check(other.getContext('webgl', options, extra) === result && calls.at(-1).canvas === other && calls.at(-1).args[1] === options && calls.at(-1).args[2] === extra,
    'webgl remains untouched after the check');
  for (const kind of ['2d', 'webgl']) {
    let caught;
    try { canvas.getContext(kind, options, error); } catch (err) { caught = err; }
    check(caught === error, `the original ${kind} error comes through`);
  }
}

{
  const { Canvas, Context, paint, natives } = page({ alpha: 0 });
  new Canvas().getContext('2d');
  const c = new Context(), tau = Math.PI * 2;
  check(natives.filter(([n, fn]) => Context.prototype[n] !== fn).map(([n]) => n).sort().join() === 'clip,fill,stroke',
    'only painting and clipping are wrapped');
  for (const draw of [() => c.arc(0, 0, -1, 0, 1), () => c.ellipse(0, 0, 1, -1, 0, 0, 1)]) {
    let caught;
    try { draw(); } catch (err) { caught = err; }
    check(caught?.name === 'IndexSizeError', 'negative radii still throw');
  }
  c.beginPath();
  c.arc(0, 0, 26, 0, tau);
  c.clip('evenodd');
  check(paint.at(-3).join() === ['arc', 0, 0, 26, 0, tau].join() &&
    paint.at(-2).join() === 'rect,-512,-512,0,1' && paint.at(-1).join() === 'clip,evenodd',
    'the moon keeps its native arc and fill rule');
  c.matrix = { inverse: () => ({ a: 0, b: -0.5, c: 0.5, d: 0, e: -8, f: 12 }) };
  c.beginPath();
  c.moveTo(0, 0);
  c.lineTo(4, 5);
  c.lineCap = 'round';
  c.fill('nonzero');
  c.stroke();
  check(paint.slice(-4).map(a => a.join()).join('|') === 'rect,-264,268,0,1|fill,nonzero|rect,-264,268,0,1|stroke',
    'a translated rotated 2x path can be filled and stroked with late round caps');
  for (const [transform, inverse, toCanvas] of [
    ['scale', { a: 0.5, b: 0, c: 0, d: 0.25, e: -5, f: -2 }, (x, y) => [2 * x + 10, 4 * y + 8]],
    ['rotation', { a: 0, b: -1, c: 1, d: 0, e: -7, f: 13 }, (x, y) => [13 - y, 7 + x]],
    ['reflection', { a: -1, b: 0, c: 0, d: 1, e: 20, f: 0 }, (x, y) => [20 - x, y]],
  ]) {
    c.matrix = { inverse: () => inverse };
    for (const name of ['fill', 'stroke', 'clip']) {
      c.beginPath();
      c.arc(0, 0, 26, 0, tau);
      const before = paint.length;
      c[name]();
      const [op, x, y, w, h] = paint[before];
      check(paint.length === before + 2 && op === 'rect' && w === 0 && h === 1 &&
        toCanvas(x, y).join() === '-512,-512' && paint.at(-1).join() === name,
        `${transform} puts the separate line at canvas pixel (-512,-512) immediately before ${name}`);
    }
  }
  class Path2D {}
  const path = Object.freeze(new Path2D());
  for (const n of ['clip', 'fill', 'stroke']) {
    c.matrix = { inverse() { throw new Error('an explicit path needs no bounds adjustment'); } };
    for (const args of n === 'stroke' ? [[path]] : [[path], [path, 'evenodd']]) {
      const before = paint.length;
      c[n](...args);
      const call = paint.at(-1);
      check(paint.length === before + 1 && call[0] === n && call.length === args.length + 1 &&
        args.every((arg, i) => call[i + 1] === arg), n + ' passes the explicit path and any fill rule through unchanged');
    }
    c.matrix = { inverse: () => ({ a: NaN }) };
    const before = paint.length;
    c[n]();
    check(paint.length === before + 1 && paint.at(-1).join() === n, 'a singular transform skips the extra rectangle for ' + n);
  }
}

// Include new scene scripts automatically. Ignore standalone comment lines
// such as the explanation of this limitation in round.js.
for (const file of readdirSync(UI, { recursive: true }).filter(f => /\.(?:m?js|html)$/.test(f))) {
  const lines = readFileSync(join(UI, file), 'utf8').split('\n');
  check(!lines.some(line => !/^\s*\/\//.test(line) && /\bPath2D\b/.test(line)),
    `${file} must use the current path because round.js cannot fix Path2D objects`);
}

const withoutCanvas = { navigator: { userAgent: 'Linux' } };
runInNewContext(source, withoutCanvas, { filename: 'round.js' });
check(Object.keys(withoutCanvas).join() === 'navigator', 'there is nothing to do without a canvas class');
for (const userAgent of ['Windows NT 10.0', 'Linux; Android 14', 'Macintosh; Intel Mac OS X']) {
  const { Canvas, original, probes, untouched } = page({ userAgent });
  check(Canvas.prototype.getContext === original && new Canvas().getContext('2d') === result && probes.length === 0 && untouched(),
    `the prototype is untouched on ${userAgent}`);
}
for (const probeResult of ['null', 'throw']) {
  const { Canvas, original, calls, probes, untouched } = page({ probeResult });
  const canvas = new Canvas();
  check(canvas.getContext('2d', options) === result && Canvas.prototype.getContext === original && calls.at(-1).args[1] === options && probes.length === 1 && untouched(),
    `a probe context that ${probeResult === 'null' ? 'returns null' : 'throws'} leaves the original method and options alone`);
}

const firstScript = /<script\b[^>]*>/i.exec(readFileSync(join(UI, 'index.html'), 'utf8'))?.[0];
check(/\ssrc\s*=\s*["']round\.js["']/i.test(firstScript), 'round.js is the first script in the wallet page');
const devScripts = readFileSync(join(UI, 'dev', 'index.html'), 'utf8').match(/<script\b[^>]*>/gi) || [];
const devFirstScript = devScripts.find((tag) => !/\ssrc\s*=\s*["']mock\.js["']/i.test(tag));
check(/\ssrc\s*=\s*["']\.\.\/round\.js["']/i.test(devFirstScript), 'round.js precedes every script but mock.js in the dev wallet page');

console.log(`round: ${ok} ok, ${bad} failed`);
process.exit(bad ? 1 : 0);
