const vm = require('node:vm');
const fs = require('node:fs');
const path = require('node:path');

class Element {
  constructor(tag = 'div') { this.tagName = tag; this.children = []; this.listeners = {}; this.dataset = {}; this.attributes = {}; this.style = {}; this.className = ''; this.hidden = false; this._text = ''; this._value = ''; }
  append(...kids) { this.children.push(...kids); }
  prepend(...kids) { this.children.unshift(...kids); }
  addEventListener(name, fn) { this.listeners[name] = fn; }
  setAttribute(name, value) { this.attributes[name] = String(value); }
  getAttribute(name) { return this.attributes[name]; }
  removeAttribute(name) { delete this.attributes[name]; }
  get textContent() { return this._text + this.children.map(c => typeof c === 'object' ? c.textContent : String(c)).join(''); }
  set textContent(value) { this._text = String(value); this.children = []; }
  get options() { return walk(this).filter(x => x.tagName === 'option'); }
  get value() { return this.tagName === 'select' && !this.options.some(o => o.value === this._value) ? '' : this._value; }
  set value(v) { this._value = String(v); }
  querySelector(selector) { return walk(this).find(x => selector[0] === '.' && x.className.split(' ').includes(selector.slice(1))) || null; }
  focus() {}
  select() {}
}
function walk(node) { return [node, ...node.children.filter(x => typeof x === 'object').flatMap(walk)]; }
function deferred() { let resolve, reject; const promise = new Promise((a, b) => { resolve = a; reject = b; }); return { promise, resolve, reject }; }
function makeWindow() {
  const nodes = new Map(), callbacks = {}, groups = new Map(), saved = new Map();
  const doc = {
    hidden: false, documentElement: new Element('html'),
    createElement: tag => new Element(tag),
    getElementById(id) { if (!nodes.has(id)) nodes.set(id, new Element(id.startsWith('term-') && ['term-agent', 'term-model'].includes(id) ? 'select' : 'div')); return nodes.get(id); },
    querySelector(selector) { return this.getElementById(selector); },
    querySelectorAll(selector) { return groups.get(selector) || []; }
  };
  doc.documentElement.classList = { remove() {} };
  const ctx = { document: doc, navigator: { language: 'en' }, console, URL, Map, Set, Date, Promise,
    localStorage: { getItem: k => saved.get(k) || null, setItem: (k, v) => saved.set(k, String(v)), removeItem: k => saved.delete(k) },
    setTimeout: () => 1, clearTimeout() {}, setInterval: () => 1, requestAnimationFrame: fn => fn(),
    addEventListener: (name, fn) => { callbacks[name] = fn; },
    confirm: () => true,
  };
  ctx.window = ctx; vm.createContext(ctx);
  function load(name) { vm.runInContext(fs.readFileSync(path.join(__dirname, '../../ui', name), 'utf8'), ctx, { filename: name }); }
  load('i18n.js');
  return { ctx, doc, groups, callbacks, nodes, saved, load };
}
module.exports = { Element, walk, deferred, makeWindow };
