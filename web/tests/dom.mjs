// The little of a browser's page that the wallet screens' tests need: elements made from HTML text, looked up by simple
// selectors (tag, #id, .class, [attr], [attr="v"], :not([attr]), inside one another), and clicks and forms sent up to the document. No layout.
import { readFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { createContext, runInContext } from 'node:vm';

export const UI = join(dirname(fileURLToPath(import.meta.url)), '..', '..', 'node', 'crates', 'goose-wallet-app', 'ui');
/** The scripts of the wallet's page (ui/index.html), in its order, without the language engine: a test that runs the screens takes them all. */
export const SCRIPTS = [...readFileSync(join(UI, 'index.html'), 'utf8').matchAll(/<script src="((?!lang\/)[^"]+)"/g)].map((m) => m[1]);
const VOID = /^(area|br|col|hr|img|input|link|meta|path|circle|rect|source|use|wbr)$/;
const ENT = { amp: '&', lt: '<', gt: '>', quot: '"', '#39': "'", nbsp: '\u00a0' };
const plain = (s) => s.replace(/&(amp|lt|gt|quot|#39|nbsp);/g, (m, e) => ENT[e]);
const coded = (s) => s.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;').replace(/"/g, '&quot;');

function test(el, sel) {
  const not = /:not\(([^)]*)\)/.exec(sel);
  if (not) return !test(el, not[1]) && test(el, sel.replace(not[0], '') || '*');
  const parts = sel.match(/\[[^\]]*\]|[#.]?[\w-]+|\*/g) || [];
  if (parts.join('') !== sel) return false;   // a selector this file does not know matches nothing
  return parts.every((p) => {
    if (p === '*') return true;
    if (p[0] === '#') return el.attrs.id === p.slice(1);
    if (p[0] === '.') return el.classList.contains(p.slice(1));
    if (p[0] !== '[') return el.tagName === p.toUpperCase();
    const m = /^\[([\w-]+)(?:="?([^"\]]*)"?)?\]$/.exec(p);
    return !!m && m[1] in el.attrs && (m[2] === undefined || el.attrs[m[1]] === m[2]);
  });
}
const fits = (el, list) => list.split(',').some((one) => {
  const steps = one.trim().split(/\s+/);
  if (!test(el, steps.pop())) return false;
  let up = el.parentElement;
  for (const s of steps.reverse()) { while (up && !test(up, s)) up = up.parentElement; if (!up) return false; up = up.parentElement; }
  return true;
});

export class El {
  constructor(tag, attrs = {}, doc = null) {
    Object.assign(this, { tagName: tag.toUpperCase(), attrs, doc, kids: [], parentElement: null, value: attrs.value || '', scrollTop: 0, on: {} });
    this.style = { setProperty() {}, removeProperty() {} };
    const el = this;
    this.dataset = new Proxy({}, { get: (t, k) => el.attrs[data(k)], set: (t, k, v) => { el.attrs[data(k)] = String(v); return true; }, deleteProperty: (t, k) => delete el.attrs[data(k)] });
    const names = () => (el.attrs.class || '').split(/\s+/).filter(Boolean), put = (a) => { el.attrs.class = a.join(' '); };
    this.classList = { contains: (c) => names().includes(c), add: (...c) => put([...new Set([...names(), ...c])]), remove: (...c) => put(names().filter((x) => !c.includes(x))),
      toggle: (c, on = !names().includes(c)) => { put(names().filter((x) => x !== c).concat(on ? [c] : [])); return on; } };
  }
  getAttribute(k) { return this.attrs[k] ?? null; }
  setAttribute(k, v) { this.attrs[k] = String(v); }
  removeAttribute(k) { delete this.attrs[k]; }
  get id() { return this.attrs.id || ''; } set id(v) { this.attrs.id = v; }
  get className() { return this.attrs.class || ''; } set className(v) { this.attrs.class = v; }
  get hidden() { return 'hidden' in this.attrs; } set hidden(v) { if (v) this.attrs.hidden = ''; else delete this.attrs.hidden; }
  get disabled() { return 'disabled' in this.attrs; } set disabled(v) { if (v) this.attrs.disabled = ''; else delete this.attrs.disabled; }
  get isConnected() { for (let e = this; e; e = e.parentElement) if (e.tagName === 'HTML') return true; return false; }
  get children() { return this.kids.filter((k) => k instanceof El); }
  get firstChild() { return this.kids[0] || null; }
  get textContent() { return this.kids.map((k) => (typeof k === 'string' ? k : k.textContent)).join(''); }
  set textContent(v) { this.fill([String(v)]); }
  get innerHTML() { return this.kids.map((k) => (typeof k === 'string' ? coded(k) : k.outerHTML)).join(''); }
  set innerHTML(h) { this.fill(parse(String(h), this.doc)); }
  get outerHTML() { const t = this.tagName.toLowerCase(), a = Object.entries(this.attrs).filter(([k]) => k !== 'data-h').map(([k, v]) => ` ${k}="${coded(v)}"`).join(''); return `<${t}${a}>` + (VOID.test(t) ? '' : `${this.innerHTML}</${t}>`); }
  fill(kids) { for (const k of this.kids) if (k instanceof El) k.parentElement = null; this.kids = []; this.append(...kids); }
  append(...kids) { this.insert(this.kids.length, kids); }
  prepend(...kids) { this.insert(0, kids); }
  appendChild(k) { this.append(k); return k; }
  insert(at, kids) { for (const k of kids) if (k instanceof El) { k.remove(); k.parentElement = this; } this.kids.splice(at, 0, ...kids); }
  insertAdjacentHTML(where, h) {
    const kids = parse(h, this.doc), up = this.parentElement;
    if (where === 'beforeend') this.append(...kids); else if (where === 'afterbegin') this.insert(0, kids); else up.insert(up.kids.indexOf(this) + (where === 'afterend' ? 1 : 0), kids);
  }
  remove() { const up = this.parentElement; if (up) up.kids = up.kids.filter((k) => k !== this); this.parentElement = null; }
  contains(e) { for (; e; e = e.parentElement) if (e === this) return true; return false; }
  matches(s) { return fits(this, s); }
  closest(s) { for (let e = this; e; e = e.parentElement) if (fits(e, s)) return e; return null; }
  querySelectorAll(s) { const out = []; const walk = (e) => e.kids.forEach((k) => { if (k instanceof El) { if (fits(k, s)) out.push(k); walk(k); } }); walk(this); return out; }
  querySelector(s) { return this.querySelectorAll(s)[0] || null; }
  getClientRects() { return [1]; }
  getBoundingClientRect() { return { left: 0, right: 0, top: 0, bottom: 0, width: 0, height: 0 }; }
  focus() { this.doc.activeElement = this; }
  blur() {}
  addEventListener(ev, fn) { (this.on[ev] ||= []).push(fn); }
}
const data = (k) => 'data-' + String(k).replace(/[A-Z]/g, (c) => '-' + c.toLowerCase());

function parse(html, doc) {
  const top = new El('top', {}, doc), re = /<!--[\s\S]*?-->|<(\/?)([a-zA-Z][\w-]*)((?:\s+[^\s=>/]+(?:="[^"]*"|=[^\s">]+)?)*)\s*(\/?)>|[^<]+|</g;
  let at = top, m;
  while ((m = re.exec(html))) {
    if (m[0].startsWith('<!--')) continue;
    if (!m[2]) { at.kids.push(plain(m[0])); continue; }
    const tag = m[2].toLowerCase();
    if (m[1]) { for (let e = at; e !== top; e = e.parentElement) if (e.tagName === tag.toUpperCase()) { at = e.parentElement; break; } continue; }
    const attrs = {};
    for (const a of m[3].matchAll(/([^\s=>/]+)(?:="([^"]*)"|=([^\s">]+))?/g)) attrs[a[1]] = plain(a[2] || a[3] || '');
    const el = new El(tag, attrs, doc);
    el.parentElement = at; at.kids.push(el);
    if (!m[4] && !VOID.test(tag)) at = el;
  }
  return top.kids;
}

/** A page: { window (the scripts' globals), document, run(file under ui/), click(element), submit(form), type(field, text), go(hash) }. */
export function page(hash = '', globals = {}) {
  const document = { on: {}, addEventListener(ev, fn) { (this.on[ev] ||= []).push(fn); }, fonts: null };
  const html = new El('html', {}, document), body = new El('body', {}, document), root = new El('div', { id: 'root' }, document);
  html.append(body); body.append(root);
  Object.assign(document, { documentElement: html, body, activeElement: body, createElement: (t) => new El(t, {}, document),
    getElementById: (i) => html.querySelector('#' + i), querySelector: (s) => html.querySelector(s), querySelectorAll: (s) => html.querySelectorAll(s) });
  const heard = {}, fire = (ev, target) => (document.on[ev] || []).forEach((fn) => fn({ target, preventDefault() {}, key: '' }));
  const location = { search: '', reload() {}, get hash() { return hash; }, set hash(h) { h = '#' + String(h).replace(/^#/, ''); if (h !== hash) { hash = h; (heard.hashchange || []).forEach((fn) => fn()); } } };
  const window = createContext({ console, document, location, URLSearchParams, TextEncoder, TextDecoder, crypto, navigator: { platform: '', userAgent: '' }, sessionStorage: { getItem: () => null, setItem() {} },
    setTimeout, clearTimeout, setInterval: () => 0, clearInterval() {}, scrollTo() {}, getSelection: () => '', requestAnimationFrame: () => 0, cancelAnimationFrame() {},
    matchMedia: () => ({ matches: false, addEventListener() {} }), ResizeObserver: class { observe() {} disconnect() {} }, MutationObserver: class { observe() {} disconnect() {} },
    addEventListener: (ev, fn) => (heard[ev] ||= []).push(fn), ...globals });
  window.window = window;
  return { window, document, run: (...f) => runInContext(readFileSync(join(UI, ...f), 'utf8'), window, { filename: f.join('/') }), go: (h) => { location.hash = h; },
    click: (el) => fire('click', el), submit: (f) => fire('submit', f), type: (f, t) => { f.value = t; fire('input', f); }, settle: async (n = 60) => { for (let i = 0; i < n; i++) await new Promise((r) => setImmediate(r)); } };
}
