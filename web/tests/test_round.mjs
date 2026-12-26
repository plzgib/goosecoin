// The wallet's canvas fix in a small stand-in for a browser. Run with sh web/tests/run.sh.
import { readFileSync } from 'node:fs';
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
  const ctx = {
    beginPath() { paint.push(['beginPath']); },
    arc(...args) { paint.push(['arc', ...args]); },
    clip() { paint.push(['clip']); },
    fillRect(...args) { paint.push(['fillRect', ...args]); },
    getImageData(...args) { paint.push(['getImageData', ...args]); return { data: new Uint8ClampedArray([0, 0, 0, alpha]) }; },
  };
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
  const box = { HTMLCanvasElement: Canvas, navigator: { userAgent }, document };
  box.window = box;
  runInNewContext(source, box, { filename: 'round.js' });
  return { Canvas, original, calls, probes, paint };
}

{
  const { Canvas, original, calls, probes } = page();
  const canvas = new Canvas(), saved = canvas.getContext;
  check(saved !== original && probes.length === 0 && calls.length === 0, 'the wrapper waits for the first 2d call');
  check(canvas.getContext('2d', options, extra) === result, 'a good engine returns the original context');
  check(Canvas.prototype.getContext === original, 'a good engine restores the original method');
  check(calls.at(-1).args[1] === options && calls.at(-1).args[2] === extra, 'a good engine keeps the options and extra argument');
  const other = new Canvas();
  check(saved.call(other, '2d', options, extra) === result, 'a retained wrapper still returns the original context');
  check(calls.at(-1).canvas === other && calls.at(-1).args[1] === options && calls.at(-1).args[2] === extra && probes.length === 1,
    'a retained wrapper passes straight through without another check');
}

{
  const { Canvas, calls, probes, paint } = page({ alpha: 0 });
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
  check(first.args[1]?.willReadFrequently === true && first.args[1].alpha === false && options.willReadFrequently === false,
    'a bad engine forces the read option and keeps the caller options');
  const other = new Canvas();
  other.getContext('2d');
  check(calls.at(-1).args[1]?.willReadFrequently === true && probes.length === 1, 'later 2d calls also get the option without checking again');
  check(other.getContext('webgl', options, extra) === result && calls.at(-1).canvas === other && calls.at(-1).args[1] === options && calls.at(-1).args[2] === extra,
    'webgl remains untouched after the check');
  for (const kind of ['2d', 'webgl']) {
    let caught;
    try { canvas.getContext(kind, options, error); } catch (err) { caught = err; }
    check(caught === error, `the original ${kind} error comes through`);
  }
}

const withoutCanvas = { navigator: { userAgent: 'Linux' } };
runInNewContext(source, withoutCanvas, { filename: 'round.js' });
check(Object.keys(withoutCanvas).join() === 'navigator', 'there is nothing to do without a canvas class');
for (const userAgent of ['Windows NT 10.0', 'Linux; Android 14']) {
  const { Canvas, original, probes } = page({ userAgent });
  check(Canvas.prototype.getContext === original && new Canvas().getContext('2d') === result && probes.length === 0,
    `the prototype is untouched on ${userAgent}`);
}
for (const probeResult of ['null', 'throw']) {
  const { Canvas, original, calls, probes } = page({ probeResult });
  const canvas = new Canvas();
  check(canvas.getContext('2d', options) === result && Canvas.prototype.getContext === original && calls.at(-1).args[1] === options && probes.length === 1,
    `a probe context that ${probeResult === 'null' ? 'returns null' : 'throws'} leaves the original method and options alone`);
}

const firstScript = /<script\b[^>]*>/i.exec(readFileSync(join(UI, 'index.html'), 'utf8'))?.[0];
check(/\ssrc\s*=\s*["']round\.js["']/i.test(firstScript), 'round.js is the first script in the wallet page');
const devScripts = readFileSync(join(UI, 'dev', 'index.html'), 'utf8').match(/<script\b[^>]*>/gi) || [];
const devFirstScript = devScripts.find((tag) => !/\ssrc\s*=\s*["']mock\.js["']/i.test(tag));
check(/\ssrc\s*=\s*["']\.\.\/round\.js["']/i.test(devFirstScript), 'round.js precedes every script but mock.js in the dev wallet page');

console.log(`round: ${ok} ok, ${bad} failed`);
process.exit(bad ? 1 : 0);
