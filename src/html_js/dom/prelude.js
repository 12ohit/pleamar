// The DOM layer of a live `html` document: `window`, `document`, `Element`, events, timers, `console`,
// `pleamar`… in JS over the primitives `__n.*` (natives.rs), which call Blitz. QuickJS-NG is only the language.
// This file evaluates to the object the host calls into (`fireTimer`, `fireRaf`, `dispatch`, `deliver`…).
(function (g) {
  'use strict';
  const N = g.__n;
  delete g.__n;
  const CV = g.__cv; // canvas.js (Canvas 2D), evaluated before this file
  delete g.__cv;
  const EMPTY = Object.freeze([]);
  const kebab = (s) => s.replace(/[A-Z]/g, (c) => '-' + c.toLowerCase());
  const camel = (s) => s.replace(/-([a-z])/g, (_, c) => c.toUpperCase());
  const noop = () => {};

  // ---------- named stand-ins for what pleamar does not have (yet) ----------
  // A known API that is not there throws an error that says so, instead of «x is not a function».
  const unsupported = (name, hint) => function () { throw new g.DOMException(name + ' is not supported in pleamar' + (hint ? ' (' + hint + ')' : ''), 'NotSupportedError'); };
  const warned = new Set();
  const warnOnce = (key, msg) => { if (!warned.has(key)) { warned.add(key); N.log('warn', msg); } };

  class DOMException extends Error {
    constructor(message, name) { super(message); this.name = name || 'Error'; this.code = 0; }
  }
  g.DOMException = DOMException;

  // ---------- events ----------
  class Event {
    constructor(type, init) {
      init = init || {};
      this.type = String(type);
      this.bubbles = !!init.bubbles;
      this.cancelable = !!init.cancelable;
      this.composed = !!init.composed;
      this.defaultPrevented = false;
      this.isTrusted = false;
      this.target = null;
      this.currentTarget = null;
      this.eventPhase = 0;
      this.timeStamp = N.now();
      this._stop = false;
      this._stopNow = false;
      this._passive = false;
      this._path = EMPTY;
    }
    preventDefault() { if (this.cancelable && !this._passive) this.defaultPrevented = true; }
    stopPropagation() { this._stop = true; }
    stopImmediatePropagation() { this._stop = true; this._stopNow = true; }
    composedPath() { return this._path.slice(); }
    get srcElement() { return this.target; }
    get returnValue() { return !this.defaultPrevented; }
    set returnValue(v) { if (!v) this.preventDefault(); }
    get cancelBubble() { return this._stop; }
    set cancelBubble(v) { if (v) this._stop = true; }
  }
  Event.NONE = 0; Event.CAPTURING_PHASE = 1; Event.AT_TARGET = 2; Event.BUBBLING_PHASE = 3;
  class CustomEvent extends Event { constructor(t, i) { super(t, i); this.detail = i && i.detail !== undefined ? i.detail : null; } }
  class UIEvent extends Event { constructor(t, i) { super(t, i); i = i || {}; this.detail = i.detail || 0; this.view = g.window; } }
  class MouseEvent extends UIEvent {
    constructor(t, i) {
      super(t, i); i = i || {};
      this.clientX = i.clientX || 0; this.clientY = i.clientY || 0;
      this.pageX = i.pageX !== undefined ? i.pageX : this.clientX; this.pageY = i.pageY !== undefined ? i.pageY : this.clientY;
      this.screenX = i.screenX || 0; this.screenY = i.screenY || 0;
      this.offsetX = i.offsetX || 0; this.offsetY = i.offsetY || 0;
      this.button = i.button || 0; this.buttons = i.buttons || 0;
      this.ctrlKey = !!i.ctrlKey; this.shiftKey = !!i.shiftKey; this.altKey = !!i.altKey; this.metaKey = !!i.metaKey;
      this.relatedTarget = i.relatedTarget || null;
    }
    get x() { return this.clientX; }
    get y() { return this.clientY; }
    getModifierState(k) { return k === 'Control' ? this.ctrlKey : k === 'Shift' ? this.shiftKey : k === 'Alt' ? this.altKey : k === 'Meta' ? this.metaKey : false; }
  }
  class PointerEvent extends MouseEvent {
    constructor(t, i) { super(t, i); i = i || {}; this.pointerId = i.pointerId || 1; this.pointerType = i.pointerType || 'mouse'; this.isPrimary = i.isPrimary !== false; this.pressure = i.pressure || 0; this.width = 1; this.height = 1; this.tiltX = 0; this.tiltY = 0; }
  }
  class WheelEvent extends MouseEvent { constructor(t, i) { super(t, i); i = i || {}; this.deltaX = i.deltaX || 0; this.deltaY = i.deltaY || 0; this.deltaZ = 0; this.deltaMode = i.deltaMode || 0; } }
  class KeyboardEvent extends UIEvent {
    constructor(t, i) {
      super(t, i); i = i || {};
      this.key = i.key === undefined ? '' : String(i.key); this.code = i.code || ''; this.location = i.location || 0; this.repeat = !!i.repeat; this.isComposing = !!i.isComposing;
      this.ctrlKey = !!i.ctrlKey; this.shiftKey = !!i.shiftKey; this.altKey = !!i.altKey; this.metaKey = !!i.metaKey;
    }
    getModifierState(k) { return k === 'Control' ? this.ctrlKey : k === 'Shift' ? this.shiftKey : k === 'Alt' ? this.altKey : k === 'Meta' ? this.metaKey : false; }
  }
  class InputEvent extends UIEvent { constructor(t, i) { super(t, i); i = i || {}; this.data = i.data === undefined ? null : i.data; this.inputType = i.inputType || ''; this.isComposing = false; } }
  class FocusEvent extends UIEvent { constructor(t, i) { super(t, i); this.relatedTarget = (i && i.relatedTarget) || null; } }
  class ErrorEvent extends Event { constructor(t, i) { super(t, i); i = i || {}; this.message = i.message || ''; this.error = i.error; this.filename = i.filename || ''; this.lineno = i.lineno || 0; this.colno = i.colno || 0; } }
  class MessageEvent extends Event { constructor(t, i) { super(t, i); i = i || {}; this.data = i.data; this.origin = i.origin || ''; this.source = i.source || null; } }
  class SubmitEvent extends Event { constructor(t, i) { super(t, i); this.submitter = (i && i.submitter) || null; } }
  class TouchEvent extends UIEvent {}
  class AnimationEvent extends Event {}
  class TransitionEvent extends Event {}
  for (const [k, v] of Object.entries({ Event, CustomEvent, UIEvent, MouseEvent, PointerEvent, WheelEvent, KeyboardEvent, InputEvent, FocusEvent, ErrorEvent, MessageEvent, SubmitEvent, TouchEvent, AnimationEvent, TransitionEvent })) g[k] = v;

  const reportError = (e) => {
    const msg = e && e.message !== undefined ? String(e.message) : String(e);
    const stack = e && e.stack ? String(e.stack) : '';
    const m = /:(\d+):(\d+)\)?\s*$/m.exec(stack);
    const ev = new ErrorEvent('error', { cancelable: true, message: msg, error: e, lineno: m ? +m[1] : 0, colno: m ? +m[2] : 0 });
    ev.target = g; ev._path = [g];
    let handled = false;
    try { runListeners(g, ev, 'bubble'); handled = ev.defaultPrevented; } catch (_) { /* a failing error handler must not loop */ }
    if (!handled) N.reportError(msg, stack, m ? +m[1] : undefined);
  };
  g.reportError = reportError;

  // The listeners of one node for one phase. Errors in a listener are reported and the others still run.
  function runListeners(node, ev, phase) {
    const list = node._l && node._l[ev.type];
    if (!list || !list.length) return;
    ev.currentTarget = node;
    for (const l of list.slice()) {
      if (l.removed) continue;
      if (phase === 'capture' && !l.capture) continue;
      if (phase === 'bubble' && l.capture) continue;
      if (l.once) node.removeEventListener(ev.type, l.fn, l.capture);
      ev._passive = l.passive;
      try {
        if (typeof l.fn === 'function') l.fn.call(node, ev);
        else if (l.fn && typeof l.fn.handleEvent === 'function') l.fn.handleEvent(ev);
      } catch (e) {
        if (ev.type === 'error' && node === g) throw e;
        reportError(e);
      }
      ev._passive = false;
      if (ev._stopNow) return;
    }
  }

  class EventTarget {
    addEventListener(type, fn, opts) {
      if (fn == null) return;
      const capture = typeof opts === 'boolean' ? opts : !!(opts && opts.capture);
      const once = !!(opts && typeof opts === 'object' && opts.once);
      const passive = !!(opts && typeof opts === 'object' && opts.passive);
      const signal = opts && typeof opts === 'object' ? opts.signal : null;
      if (signal && signal.aborted) return;
      this._l = this._l || Object.create(null);
      type = String(type);
      const list = (this._l[type] = this._l[type] || []);
      if (list.some((l) => l.fn === fn && l.capture === capture)) return;
      list.push({ fn, capture, once, passive, removed: false });
      N.listenAdd(type);
      if (signal) signal.addEventListener('abort', () => this.removeEventListener(type, fn, capture), { once: true });
    }
    removeEventListener(type, fn, opts) {
      const capture = typeof opts === 'boolean' ? opts : !!(opts && opts.capture);
      const list = this._l && this._l[type];
      if (!list) return;
      const i = list.findIndex((l) => l.fn === fn && l.capture === capture);
      if (i >= 0) { list[i].removed = true; list.splice(i, 1); }
    }
    dispatchEvent(ev) {
      if (!(ev instanceof Event)) throw new TypeError('dispatchEvent needs an Event');
      const chain = [];
      let n = this;
      while (n) { chain.push(n); n = n.parentNode; }
      dispatchChain(ev, chain, this);
      return !ev.defaultPrevented;
    }
  }
  g.EventTarget = EventTarget;

  // chain = [target, parent, …, root]; document and window are added at the end. Capture, target, bubble.
  function dispatchChain(ev, chain, target) {
    const full = chain.slice();
    if (full[full.length - 1] !== document && !(full.length && full[full.length - 1] === g)) {
      if (full[full.length - 1] && full[full.length - 1].nodeType !== 9) full.push(document);
    }
    full.push(g);
    ev.target = target;
    ev._path = full;
    for (let i = full.length - 1; i > 0 && !ev._stop; i--) { ev.eventPhase = 1; runListeners(full[i], ev, 'capture'); }
    if (!ev._stop) {
      ev.eventPhase = 2;
      runListeners(full[0], ev, 'capture');
      if (!ev._stopNow) runListeners(full[0], ev, 'bubble');
    }
    if (ev.bubbles) for (let i = 1; i < full.length && !ev._stop; i++) { ev.eventPhase = 3; runListeners(full[i], ev, 'bubble'); }
    ev.eventPhase = 0;
    ev.currentTarget = null;
    return !ev.defaultPrevented;
  }

  // ---------- wrappers: one JS object per node, the same one every time ----------
  // A node in the document keeps its wrapper (listeners and expando properties live on it). A detached node's
  // wrapper is weak: when the page lets go of it the native node is dropped too (N.release).
  const strong = new Map();
  const weak = new Map();
  const reg = new FinalizationRegistry((id) => {
    const w = weak.get(id);
    if (w && w.deref()) return;
    weak.delete(id);
    N.release(id);
  });
  const demote = (ids) => { for (const id of ids) { const o = strong.get(id); if (o) { strong.delete(id); weak.set(id, new WeakRef(o)); reg.register(o, id); } } };
  const promote = (ids) => { for (const id of ids) { const w = weak.get(id); const o = w && w.deref(); if (o) { weak.delete(id); strong.set(id, o); } } };
  // [1|0, ids…] from the natives that move nodes: the ones that got connected / disconnected
  const conn = (r) => { if (r.length) (r[0] === 1 ? promote : demote)(r.slice(1)); };

  const ctorByTag = Object.create(null);
  let ROOT_ID = -1;
  function wrap(id) {
    if (id === -1 || id == null) return null;
    let o = strong.get(id);
    if (o) return o;
    const w = weak.get(id);
    if (w && (o = w.deref())) return o;
    const info = N.info(id);
    const t = +info[0];
    if (!t) return null;
    if (t === 9) { return document; }
    if (t === 3) o = new Text(id);
    else if (t === 8) o = new Comment(id);
    else {
      const [, ns, tag] = info;
      const C = ns === 'html' ? (ctorByTag[tag] || (tag.includes('-') ? HTMLElement : HTMLUnknownElement)) : ns === 'svg' ? SVGElement : Element;
      o = new C(id);
      o._ns = ns; o._tag = tag;
    }
    if (N.connected(id)) strong.set(id, o); else { weak.set(id, new WeakRef(o)); reg.register(o, id); }
    return o;
  }
  const idOf = (n) => (n && n._id !== undefined ? n._id : -1);
  const wrapAll = (ids) => ids.map(wrap);
  const toNodeList = (arr) => { Object.defineProperty(arr, 'item', { value: (i) => arr[i] || null, enumerable: false }); return arr; };

  // ---------- Node ----------
  class Node extends EventTarget {
    constructor(id) { super(); this._id = id; }
    get nodeType() { return this._t; }
    get ownerDocument() { return document; }
    get parentNode() { return wrap(N.parent(this._id)); }
    get parentElement() { const p = this.parentNode; return p && p.nodeType === 1 ? p : null; }
    get childNodes() { return toNodeList(wrapAll(N.children(this._id))); }
    get firstChild() { return wrap(N.firstChild(this._id)); }
    get lastChild() { return wrap(N.lastChild(this._id)); }
    get nextSibling() { return wrap(N.sibling(this._id, 1)); }
    get previousSibling() { return wrap(N.sibling(this._id, -1)); }
    get isConnected() { return N.connected(this._id); }
    get textContent() { return N.text(this._id); }
    set textContent(v) { mutate(this, 'text'); conn(N.setText(this._id, v == null ? '' : String(v))); }
    appendChild(c) { return insert(this, c, null); }
    insertBefore(c, ref) { return insert(this, c, ref == null ? null : ref); }
    removeChild(c) {
      if (!c || c.parentNode !== this) throw new DOMException('The node to be removed is not a child of this node', 'NotFoundError');
      conn(N.remove(c._id)); recordChildList(this, [], [c]); return c;
    }
    replaceChild(n, o) {
      if (!o || o.parentNode !== this) throw new DOMException('The node to be replaced is not a child of this node', 'NotFoundError');
      this.insertBefore(n, o); this.removeChild(o); return o;
    }
    contains(o) { for (let n = o; n; n = n.parentNode) if (n === this) return true; return false; }
    hasChildNodes() { return N.childCount(this._id, false) > 0; }
    cloneNode(deep) { const c = wrap(N.clone(this._id, !!deep)); if (c && c.nodeType === 1) { scanInline(c._id); } return c; }
    isSameNode(o) { return this === o; }
    isEqualNode(o) { return !!o && this.nodeType === o.nodeType && this.nodeName === o.nodeName && (this.nodeType !== 1 || this.outerHTML === o.outerHTML) && (this.nodeType === 1 || this.textContent === o.textContent); }
    getRootNode() { let n = this; while (n.parentNode) n = n.parentNode; return n; }
    normalize() {}
    compareDocumentPosition(o) { return N.compare(this._id, idOf(o)); }
    lookupNamespaceURI() { return null; }
  }
  Node.ELEMENT_NODE = 1; Node.TEXT_NODE = 3; Node.COMMENT_NODE = 8; Node.DOCUMENT_NODE = 9; Node.DOCUMENT_FRAGMENT_NODE = 11;
  Node.DOCUMENT_POSITION_DISCONNECTED = 1; Node.DOCUMENT_POSITION_PRECEDING = 2; Node.DOCUMENT_POSITION_FOLLOWING = 4; Node.DOCUMENT_POSITION_CONTAINS = 8; Node.DOCUMENT_POSITION_CONTAINED_BY = 16;
  Object.defineProperty(Node.prototype, '_t', { value: 1, writable: true });

  // Where a node (or a fragment's children) goes. `ref === null`: at the end.
  function insert(parent, c, ref) {
    if (!(c instanceof Node)) throw new TypeError("Failed to execute 'insertBefore' on 'Node': parameter 1 is not of type 'Node'.");
    if (c instanceof DocumentFragment) {
      const kids = c.childNodes;
      for (const k of kids) insert(parent, k, ref);
      return c;
    }
    const oldParent = c.parentNode;
    const r = ref === null ? N.append(parent._id, c._id) : N.insertBefore(c._id, ref._id);
    conn(r);
    if (oldParent && oldParent !== parent) recordChildList(oldParent, [], [c]);
    recordChildList(parent, [c], []);
    if (c.nodeType === 1 && c._tag === 'script') warnOnce('script-insert', 'a <script> inserted after load is not run by pleamar');
    return c;
  }

  class CharacterData extends Node {
    get data() { return N.text(this._id); }
    set data(v) { mutate(this, 'text'); N.setText(this._id, String(v)); }
    get nodeValue() { return this.data; }
    set nodeValue(v) { this.data = v; }
    get length() { return this.data.length; }
    appendData(s) { this.data = this.data + s; }
    remove() { const p = this.parentNode; if (p) p.removeChild(this); }
    before(...a) { const p = this.parentNode; if (p) for (const n of toNodes(a)) p.insertBefore(n, this); }
    after(...a) { const p = this.parentNode; if (p) { const nx = this.nextSibling; for (const n of toNodes(a)) p.insertBefore(n, nx); } }
    replaceWith(...a) { const p = this.parentNode; if (p) { const nx = this.nextSibling; p.removeChild(this); for (const n of toNodes(a)) p.insertBefore(n, nx); } }
    get nextElementSibling() { let n = this.nextSibling; while (n && n.nodeType !== 1) n = n.nextSibling; return n; }
    get previousElementSibling() { let n = this.previousSibling; while (n && n.nodeType !== 1) n = n.previousSibling; return n; }
  }
  class Text extends CharacterData {
    get nodeName() { return '#text'; }
    get wholeText() { return this.data; }
    splitText(at) { const t = this.data; this.data = t.slice(0, at); const n = document.createTextNode(t.slice(at)); const p = this.parentNode; if (p) p.insertBefore(n, this.nextSibling); return n; }
  }
  Text.prototype._t = 3;
  class Comment extends CharacterData { get nodeName() { return '#comment'; } }
  Comment.prototype._t = 8;
  g.Node = Node; g.CharacterData = CharacterData; g.Text = Text; g.Comment = Comment;

  // A DocumentFragment is a detached holder element: its children move to wherever it is inserted.
  class DocumentFragment extends Node {
    get nodeName() { return '#document-fragment'; }
    get children() { return liveChildren(this); }
    get firstElementChild() { return wrap(N.elChildren(this._id)[0] ?? -1); }
    get lastElementChild() { const c = N.elChildren(this._id); return wrap(c.length ? c[c.length - 1] : -1); }
    get childElementCount() { return N.childCount(this._id, true); }
    append(...a) { for (const n of toNodes(a)) this.appendChild(n); }
    prepend(...a) { const f = this.firstChild; for (const n of toNodes(a)) this.insertBefore(n, f); }
    replaceChildren(...a) { for (const c of this.childNodes) this.removeChild(c); this.append(...a); }
    querySelector(s) { return wrap(N.qs(this._id, s)); }
    querySelectorAll(s) { return toNodeList(wrapAll(N.qsAll(this._id, s))); }
    getElementById(id) { return this.querySelector('#' + cssEscape(id)); }
    cloneNode(deep) { const f = new DocumentFragment(N.createEl('html', 'pleamar-fragment')); wrapFrag(f); if (deep) for (const c of this.childNodes) f.appendChild(c.cloneNode(true)); return f; }
    get isConnected() { return false; }
    get textContent() { return N.text(this._id); }
    set textContent(v) { N.setText(this._id, v == null ? '' : String(v)); }
    get innerHTML() { return N.children(this._id).map((c) => { const n = wrap(c); return n.nodeType === 1 ? n.outerHTML : n.nodeType === 3 ? n.data.replace(/&/g, '&amp;').replace(/</g, '&lt;') : ''; }).join(''); }
    set innerHTML(v) {
      for (const c of this.childNodes) this.removeChild(c);
      const tmp = document.createElement('div'); tmp.innerHTML = String(v);
      for (const c of tmp.childNodes) this.appendChild(c);
    }
  }
  DocumentFragment.prototype._t = 11;
  g.DocumentFragment = DocumentFragment;
  function wrapFrag(f) { f._weak = true; weak.set(f._id, new WeakRef(f)); reg.register(f, f._id); return f; }
  const newFragment = () => { const f = new DocumentFragment(N.createEl('html', 'pleamar-fragment')); return wrapFrag(f); };

  // ---------- inline handlers: <button onclick="…"> ----------
  function scanInline(rootId) {
    const a = N.inlineHandlers(rootId);
    for (let i = 0; i < a.length; i += 3) {
      const el = wrap(+a[i]);
      if (el) setInlineHandler(el, a[i + 1].slice(2), a[i + 2]);
    }
  }
  function setInlineHandler(el, type, code) {
    el._inl = el._inl || Object.create(null);
    if (el._inl[type]) el.removeEventListener(type, el._inl[type]);
    let fn;
    try { fn = new Function('event', code); } catch (e) { reportError(e); return; }
    const h = function (ev) { const r = fn.call(this, ev); if (r === false) ev.preventDefault(); };
    el._inl[type] = h;
    el.addEventListener(type, h);
  }

  // ---------- MutationObserver (childList + attributes; delivered as a microtask) ----------
  const mutObs = [];
  function record(node, rec) {
    if (!mutObs.length) return;
    for (const o of mutObs) {
      for (const t of o._targets) {
        const hit = t.node === node || (t.opts.subtree && t.node.contains(node));
        if (!hit) continue;
        if (rec.type === 'childList' && !t.opts.childList) continue;
        if (rec.type === 'attributes' && !t.opts.attributes) continue;
        if (rec.type === 'attributes' && t.opts.attributeFilter && !t.opts.attributeFilter.includes(rec.attributeName)) continue;
        o._queue.push(Object.assign({ target: node, addedNodes: [], removedNodes: [], attributeName: null, oldValue: null, previousSibling: null, nextSibling: null }, rec));
        if (!o._scheduled) { o._scheduled = true; Promise.resolve().then(() => { o._scheduled = false; const q = o._queue; o._queue = []; if (q.length) o._cb(q, o); }); }
        break;
      }
    }
  }
  const recordChildList = (parent, added, removed) => { if (mutObs.length) record(parent, { type: 'childList', addedNodes: added, removedNodes: removed }); };
  const mutate = (node, what) => { if (mutObs.length && what === 'text') record(node.nodeType === 1 ? node : node.parentNode || node, { type: 'childList' }); };
  class MutationObserver {
    constructor(cb) { this._cb = cb; this._targets = []; this._queue = []; this._scheduled = false; }
    observe(node, opts) { opts = opts || {}; if (opts.attributeFilter || opts.attributeOldValue) opts.attributes = true; this._targets.push({ node, opts }); if (!mutObs.includes(this)) mutObs.push(this); }
    disconnect() { this._targets = []; const i = mutObs.indexOf(this); if (i >= 0) mutObs.splice(i, 1); }
    takeRecords() { const q = this._queue; this._queue = []; return q; }
  }
  g.MutationObserver = MutationObserver;

  // ---------- Element ----------
  const toNodes = (args) => args.map((a) => (a instanceof Node ? a : document.createTextNode(String(a))));
  const cssEscape = (s) => String(s).replace(/[^a-zA-Z0-9_\u00a0-\uffff-]/g, (c) => '\\' + c).replace(/^(-?)(\d)/, (m, a, d) => a + '\\3' + d + ' ');

  function liveChildren(el) {
    const snap = () => N.elChildren(el._id).map(wrap);
    return new Proxy([], {
      get(_, p) {
        if (p === 'length') return N.childCount(el._id, true);
        if (typeof p === 'string' && p !== '' && p.charCodeAt(0) >= 48 && p.charCodeAt(0) <= 57) return wrap(N.elChildAt(el._id, +p));
        if (p === 'item') return (i) => wrap(N.elChildAt(el._id, i));
        if (p === 'namedItem') return (n) => snap().find((c) => c.id === n || c.getAttribute('name') === n) || null;
        if (p === Symbol.iterator) return function* () { for (const c of snap()) yield c; };
        const a = snap();
        const v = a[p];
        return typeof v === 'function' ? v.bind(a) : v;
      },
      has(_, p) { return p === 'length' || (typeof p === 'string' && +p >= 0 && +p < N.childCount(el._id, true)) || p in Array.prototype; },
      ownKeys() { const n = N.childCount(el._id, true); const k = []; for (let i = 0; i < n; i++) k.push(String(i)); k.push('length'); return k; },
      getOwnPropertyDescriptor(_, p) { if (p === 'length') return { value: N.childCount(el._id, true), enumerable: false, configurable: false, writable: false }; const v = typeof p === 'string' && +p >= 0 ? wrap(N.elChildAt(el._id, +p)) : null; return v ? { value: v, enumerable: true, configurable: true, writable: false } : undefined; },
    });
  }

  // An array-like view: `list[0]`, `Array.from(list)`, `slice.call(list)` work like in a browser.
  function indexed(o) {
    return new Proxy(o, { get(t, k, r) { if (typeof k === 'string' && k.length && k.charCodeAt(0) >= 48 && k.charCodeAt(0) <= 57) return t._get()[+k]; return Reflect.get(t, k, t); }, has(t, k) { return typeof k === 'string' && /^\d+$/.test(k) ? +k < t._get().length : k in t; } });
  }
  class ClassList {
    constructor(el) { this.el = el; }
    _get() { return (N.getAttr(this.el._id, 'class') || '').split(/\s+/).filter(Boolean); }
    _set(a) { setAttr(this.el, 'class', a.join(' ')); }
    add(...c) { const a = this._get(); for (const x of c) { if (/\s/.test(x) || x === '') throw new DOMException('The token provided must not contain whitespace', 'InvalidCharacterError'); if (!a.includes(x)) a.push(x); } this._set(a); }
    remove(...c) { this._set(this._get().filter((x) => !c.includes(x))); }
    contains(c) { return this._get().includes(c); }
    toggle(c, force) {
      const has = this.contains(c);
      const want = force === undefined ? !has : !!force;
      if (want && !has) this.add(c); else if (!want && has) this.remove(c);
      return want;
    }
    replace(o, n) { const a = this._get(); const i = a.indexOf(o); if (i < 0) return false; a[i] = n; this._set([...new Set(a)]); return true; }
    item(i) { return this._get()[i] ?? null; }
    forEach(f, t) { this._get().forEach(f, t); }
    entries() { return this._get().entries(); }
    keys() { return this._get().keys(); }
    values() { return this._get().values(); }
    [Symbol.iterator]() { return this._get()[Symbol.iterator](); }
    get length() { return this._get().length; }
    get value() { return N.getAttr(this.el._id, 'class') || ''; }
    set value(v) { setAttr(this.el, 'class', String(v)); }
    toString() { return this.value; }
  }

  // The one place attributes are set from: records for MutationObserver.
  function setAttr(el, name, v) {
    if (mutObs.length) record(el, { type: 'attributes', attributeName: name, oldValue: N.getAttr(el._id, name) });
    N.setAttr(el._id, name, v);
    if (name.length > 2 && name.charCodeAt(0) === 111 && name.charCodeAt(1) === 110 && el._tag !== undefined) { const t = name.toLowerCase().slice(2); setInlineHandler(el, t, v); }
  }

  const STYLE_ALIAS = { cssFloat: 'float', styleFloat: 'float' };
  const kebabProp = (p) => { if (STYLE_ALIAS[p]) return STYLE_ALIAS[p]; if (/^(webkit|moz|ms|o)[A-Z]/.test(p)) return '-' + kebab(p); return kebab(p); };
  function makeStyle(el) {
    const api = {
      setProperty(n, v, prio) { if (v == null || v === '') { this.removeProperty(n); return; } mutateStyle(el, n); N.setStyle(el._id, n, String(v) + (prio === 'important' ? ' !important' : '')); },
      removeProperty(n) { mutateStyle(el, n); return N.rmStyle(el._id, n) || ''; },
      getPropertyValue(n) { return N.getStyle(el._id, n) || ''; },
      getPropertyPriority() { return ''; },
      item(i) { const t = N.styleText(el._id).split(';').map((x) => x.split(':')[0].trim()).filter(Boolean); return t[i] || ''; },
      get length() { return N.styleText(el._id).split(';').filter((x) => x.trim()).length; },
    };
    return new Proxy(api, {
      get(t, p) {
        if (typeof p !== 'string') return undefined;
        if (p in t) { const v = t[p]; return typeof v === 'function' ? v.bind(t) : v; }
        if (p === 'cssText') return N.styleText(el._id);
        return N.getStyle(el._id, kebabProp(p)) || '';
      },
      set(t, p, v) { if (p === 'cssText') { setAttr(el, 'style', String(v)); return true; } if (v == null || v === '') t.removeProperty(kebabProp(String(p))); else t.setProperty(kebabProp(String(p)), v); return true; },
    });
  }
  const mutateStyle = (el, n) => { if (mutObs.length) record(el, { type: 'attributes', attributeName: 'style' }); };

  function makeDataset(el) {
    const keys = () => N.attrNames(el._id).filter((a) => a.startsWith('data-')).map((a) => camel(a.slice(5)));
    return new Proxy({}, {
      get(_, p) { if (typeof p !== 'string') return undefined; const v = N.getAttr(el._id, 'data-' + kebab(p)); return v == null ? undefined : v; },
      set(_, p, v) { setAttr(el, 'data-' + kebab(String(p)), String(v)); return true; },
      deleteProperty(_, p) { N.rmAttr(el._id, 'data-' + kebab(String(p))); return true; },
      has(_, p) { return typeof p === 'string' && N.getAttr(el._id, 'data-' + kebab(p)) != null; },
      ownKeys() { return keys(); },
      getOwnPropertyDescriptor(_, p) { const v = typeof p === 'string' ? N.getAttr(el._id, 'data-' + kebab(p)) : null; return v == null ? undefined : { value: v, enumerable: true, configurable: true, writable: true }; },
    });
  }

  // Reflect an attribute as a property.
  const reflectStr = (C, prop, attr, dflt) => Object.defineProperty(C.prototype, prop, { get() { const v = N.getAttr(this._id, attr || prop.toLowerCase()); return v == null ? (dflt || '') : v; }, set(v) { setAttr(this, attr || prop.toLowerCase(), String(v)); }, configurable: true });
  const reflectBool = (C, prop, attr) => Object.defineProperty(C.prototype, prop, { get() { return N.getAttr(this._id, attr || prop.toLowerCase()) != null; }, set(v) { if (v) setAttr(this, attr || prop.toLowerCase(), ''); else N.rmAttr(this._id, attr || prop.toLowerCase()); }, configurable: true });
  const reflectNum = (C, prop, attr, dflt) => Object.defineProperty(C.prototype, prop, { get() { const v = N.getAttr(this._id, attr || prop.toLowerCase()); const n = v == null ? NaN : parseFloat(v); return Number.isNaN(n) ? dflt : n; }, set(v) { setAttr(this, attr || prop.toLowerCase(), String(v)); }, configurable: true });

  class Element extends Node {
    get nodeName() { return this._ns === 'html' ? this._tag.toUpperCase() : this._tag; }
    get tagName() { return this.nodeName; }
    get localName() { return this._tag; }
    get namespaceURI() { return this._ns === 'html' ? 'http://www.w3.org/1999/xhtml' : this._ns === 'svg' ? 'http://www.w3.org/2000/svg' : this._ns === 'mathml' ? 'http://www.w3.org/1998/Math/MathML' : this._ns; }
    get prefix() { return null; }
    get id() { return N.getAttr(this._id, 'id') || ''; }
    set id(v) { setAttr(this, 'id', String(v)); }
    get className() { return N.getAttr(this._id, 'class') || ''; }
    set className(v) { setAttr(this, 'class', String(v)); }
    get classList() { return this._cl || (this._cl = indexed(new ClassList(this))); }
    get style() { return this._st || (this._st = makeStyle(this)); }
    set style(v) { this.style.cssText = String(v); }
    get dataset() { return this._ds || (this._ds = makeDataset(this)); }
    get attributes() { return N.attrNames(this._id).map((n) => ({ name: n, nodeName: n, localName: n, value: N.getAttr(this._id, n) || '', nodeValue: N.getAttr(this._id, n) || '', specified: true })); }
    get children() { return liveChildren(this); }
    get firstElementChild() { return wrap(N.elChildren(this._id)[0] ?? -1); }
    get lastElementChild() { const c = N.elChildren(this._id); return wrap(c.length ? c[c.length - 1] : -1); }
    get childElementCount() { return N.childCount(this._id, true); }
    get nextElementSibling() { let n = this.nextSibling; while (n && n.nodeType !== 1) n = n.nextSibling; return n; }
    get previousElementSibling() { let n = this.previousSibling; while (n && n.nodeType !== 1) n = n.previousSibling; return n; }
    get innerHTML() { return N.innerHtml(this._id); }
    set innerHTML(v) { mutate(this, 'text'); const s = v == null ? '' : String(v); conn(N.setHtml(this._id, s)); if (s.includes('on')) scanInline(this._id); }
    get outerHTML() { return N.outerHtml(this._id); }
    set outerHTML(v) { const p = this.parentNode; if (!p) throw new DOMException('This element has no parent node', 'NoModificationAllowedError'); const t = document.createElement(p.localName || 'div'); t.innerHTML = String(v); const nx = this.nextSibling; p.removeChild(this); for (const c of t.childNodes) p.insertBefore(c, nx); }
    get innerText() { return N.text(this._id); }
    set innerText(v) { this.textContent = v; }
    get textContent() { return N.text(this._id); }
    set textContent(v) { mutate(this, 'text'); conn(N.setText(this._id, v == null ? '' : String(v))); }
    getAttribute(n) { const v = N.getAttr(this._id, String(n)); return v == null ? null : v; }
    setAttribute(n, v) { setAttr(this, String(n), String(v)); }
    removeAttribute(n) { if (mutObs.length) record(this, { type: 'attributes', attributeName: n, oldValue: N.getAttr(this._id, n) }); N.rmAttr(this._id, String(n)); }
    hasAttribute(n) { return N.getAttr(this._id, String(n)) != null; }
    hasAttributes() { return N.attrNames(this._id).length > 0; }
    getAttributeNames() { return N.attrNames(this._id); }
    getAttributeNS(ns, n) { return this.getAttribute(n); }
    setAttributeNS(ns, n, v) { this.setAttribute(n, v); }
    removeAttributeNS(ns, n) { this.removeAttribute(n); }
    hasAttributeNS(ns, n) { return this.hasAttribute(n); }
    toggleAttribute(n, f) { const h = this.hasAttribute(n); const w = f === undefined ? !h : !!f; if (w && !h) this.setAttribute(n, ''); else if (!w && h) this.removeAttribute(n); return w; }
    querySelector(s) { return wrap(N.qs(this._id, String(s))); }
    querySelectorAll(s) { return toNodeList(wrapAll(N.qsAll(this._id, String(s)))); }
    getElementsByClassName(c) { return toNodeList(wrapAll(N.qsAll(this._id, '.' + String(c).trim().split(/\s+/).map(cssEscape).join('.')))); }
    getElementsByTagName(t) { return toNodeList(wrapAll(N.qsAll(this._id, t === '*' ? '*' : String(t)))); }
    matches(s) { return N.matches(this._id, String(s)); }
    webkitMatchesSelector(s) { return this.matches(s); }
    closest(s) { return wrap(N.closest(this._id, String(s))); }
    getBoundingClientRect() { return rectOf(N.rect(this._id)); }
    getClientRects() { const r = N.rects(this._id); const out = []; for (let i = 0; i < r.length; i += 4) out.push(rectOf(r.slice(i, i + 4))); return out; }
    get offsetWidth() { return Math.round(N.offset(this._id)[2]); }
    get offsetHeight() { return Math.round(N.offset(this._id)[3]); }
    get offsetLeft() { return Math.round(N.offset(this._id)[0]); }
    get offsetTop() { return Math.round(N.offset(this._id)[1]); }
    get offsetParent() { for (let n = this.parentElement; n; n = n.parentElement) { const p = n.style.position || N.computed(n._id, 'position'); if (p && p !== 'static') return n; } return document.body; }
    get clientWidth() { return Math.round(N.scrollInfo(this._id)[4]); }
    get clientHeight() { return Math.round(N.scrollInfo(this._id)[5]); }
    get clientLeft() { return 0; }
    get clientTop() { return 0; }
    get scrollWidth() { return Math.round(N.scrollInfo(this._id)[3]); }
    get scrollHeight() { return Math.round(N.scrollInfo(this._id)[2]); }
    get scrollTop() { return N.scrollInfo(this._id)[0]; }
    set scrollTop(v) { N.setScroll(this._id, this.scrollLeft, +v || 0); }
    get scrollLeft() { return N.scrollInfo(this._id)[1]; }
    set scrollLeft(v) { N.setScroll(this._id, +v || 0, this.scrollTop); }
    scrollTo(x, y) { if (typeof x === 'object' && x) { y = x.top; x = x.left; } N.setScroll(this._id, x === undefined ? this.scrollLeft : +x, y === undefined ? this.scrollTop : +y); }
    scroll(x, y) { this.scrollTo(x, y); }
    scrollBy(x, y) { if (typeof x === 'object' && x) { y = x.top; x = x.left; } N.setScroll(this._id, this.scrollLeft + (+x || 0), this.scrollTop + (+y || 0)); }
    scrollIntoView() {
      const r = N.rect(this._id); const v = N.viewport();
      if (r[1] < 0 || r[1] + r[3] > v[1]) { const root = document.documentElement; N.setScroll(root._id, root.scrollLeft, root.scrollTop + r[1]); }
    }
    append(...a) { for (const n of toNodes(a)) this.appendChild(n); }
    prepend(...a) { const f = this.firstChild; for (const n of toNodes(a)) this.insertBefore(n, f); }
    replaceChildren(...a) { for (const c of this.childNodes) this.removeChild(c); this.append(...a); }
    before(...a) { const p = this.parentNode; if (p) for (const n of toNodes(a)) p.insertBefore(n, this); }
    after(...a) { const p = this.parentNode; if (p) { const nx = this.nextSibling; for (const n of toNodes(a)) p.insertBefore(n, nx); } }
    remove() { const p = this.parentNode; if (p) p.removeChild(this); }
    replaceWith(...a) { const p = this.parentNode; if (p) { const nx = this.nextSibling; p.removeChild(this); for (const n of toNodes(a)) p.insertBefore(n, nx); } }
    insertAdjacentHTML(pos, html) {
      const tmp = document.createElement(this._tag === 'tr' || this._tag === 'tbody' || this._tag === 'table' ? this._tag : 'div');
      tmp.innerHTML = String(html);
      const nodes = tmp.childNodes;
      this._adjacent(pos, nodes);
    }
    insertAdjacentElement(pos, el) { this._adjacent(pos, [el]); return el; }
    insertAdjacentText(pos, t) { this._adjacent(pos, [document.createTextNode(String(t))]); }
    _adjacent(pos, nodes) {
      pos = String(pos).toLowerCase();
      if (pos === 'beforeend') nodes.forEach((n) => this.appendChild(n));
      else if (pos === 'afterbegin') { const f = this.firstChild; nodes.forEach((n) => this.insertBefore(n, f)); }
      else if (pos === 'beforebegin') nodes.forEach((n) => this.before(n));
      else if (pos === 'afterend') { let at = this.nextSibling; const p = this.parentNode; nodes.forEach((n) => p.insertBefore(n, at)); }
      else throw new DOMException("The value provided ('" + pos + "') is not one of 'beforeBegin', 'afterBegin', 'beforeEnd', or 'afterEnd'.", 'SyntaxError');
    }
    focus() { if (N.focus(this._id)) {} }
    blur() { N.blur(this._id); }
    click() { if (this.disabled) return; activate(this); }
    attachShadow() { throw new DOMException('Element.attachShadow (Shadow DOM) is not supported in pleamar', 'NotSupportedError'); }
    animate() { warnOnce('animate', 'Element.animate (Web Animations) is not supported in pleamar: use CSS animations and transitions'); return { finished: Promise.resolve(), ready: Promise.resolve(), cancel: noop, finish: noop, play: noop, pause: noop, reverse: noop, onfinish: null, addEventListener: noop }; }
    getAnimations() { return []; }
    requestFullscreen() { return Promise.reject(new DOMException('Fullscreen is not supported in pleamar', 'NotSupportedError')); }
    setPointerCapture() {}
    releasePointerCapture() {}
    hasPointerCapture() { return false; }
    checkVisibility() { return N.rect(this._id)[2] > 0 || N.rect(this._id)[3] > 0; }
    get isContentEditable() { return this.getAttribute('contenteditable') === 'true' || this.getAttribute('contenteditable') === ''; }
    get contentEditable() { return this.getAttribute('contenteditable') || 'inherit'; }
    set contentEditable(v) { this.setAttribute('contenteditable', String(v)); }
    get tabIndex() { const v = N.getAttr(this._id, 'tabindex'); return v == null ? (['a', 'button', 'input', 'select', 'textarea'].includes(this._tag) ? 0 : -1) : parseInt(v, 10) || 0; }
    set tabIndex(v) { setAttr(this, 'tabindex', String(v)); }
    get slot() { return N.getAttr(this._id, 'slot') || ''; }
    get shadowRoot() { return null; }
  }
  const rectOf = (r) => ({ x: r[0], y: r[1], left: r[0], top: r[1], width: r[2], height: r[3], right: r[0] + r[2], bottom: r[1] + r[3], toJSON() { return { x: this.x, y: this.y, width: this.width, height: this.height, top: this.top, right: this.right, bottom: this.bottom, left: this.left }; } });
  Element.prototype._t = 1;
  for (const p of ['title', 'lang', 'dir', 'role']) reflectStr(Element, p);
  reflectStr(Element, 'accessKey', 'accesskey');
  reflectBool(Element, 'hidden');
  reflectBool(Element, 'draggable');
  g.Element = Element;

  class HTMLElement extends Element {}
  class HTMLUnknownElement extends HTMLElement {}
  class SVGElement extends Element {
    get ownerSVGElement() { for (let n = this.parentElement; n; n = n.parentElement) if (n._tag === 'svg') return n; return null; }
    get viewportElement() { return this.ownerSVGElement; }
    getBBox() { throw new DOMException('SVGElement.getBBox is not supported in pleamar yet (SVG step)', 'NotSupportedError'); }
    getComputedTextLength() { throw new DOMException('SVGTextContentElement.getComputedTextLength is not supported in pleamar yet (SVG step)', 'NotSupportedError'); }
    getTotalLength() { throw new DOMException('SVGGeometryElement.getTotalLength is not supported in pleamar yet (SVG step)', 'NotSupportedError'); }
    get className() { return { baseVal: N.getAttr(this._id, 'class') || '', animVal: N.getAttr(this._id, 'class') || '' }; }
    set className(v) { setAttr(this, 'class', String(v)); }
  }
  g.HTMLElement = HTMLElement; g.SVGElement = SVGElement; g.HTMLUnknownElement = HTMLUnknownElement;

  // ----- form controls -----
  const inputType = (el) => (N.getAttr(el._id, 'type') || 'text').toLowerCase();
  class HTMLInputElement extends HTMLElement {
    get type() { return inputType(this); }
    set type(v) { setAttr(this, 'type', String(v)); }
    get value() {
      const t = inputType(this);
      if (t === 'checkbox' || t === 'radio') { const v = N.getAttr(this._id, 'value'); return v == null ? 'on' : v; }
      const v = N.getValue(this._id);
      if (v != null) return v;
      const a = N.getAttr(this._id, 'value'); return a == null ? '' : a;
    }
    set value(v) { N.setValue(this._id, v == null ? '' : String(v)); }
    get defaultValue() { return N.getAttr(this._id, 'value') || ''; }
    get checked() { const c = N.getChecked(this._id); return c == null ? N.getAttr(this._id, 'checked') != null : c; }
    set checked(v) {
      v = !!v;
      if (v && inputType(this) === 'radio') { const name = this.name; if (name) for (const r of groupOf(this)) if (r !== this && r.checked) N.setChecked(r._id, false); }
      N.setChecked(this._id, v);
    }
    get defaultChecked() { return N.getAttr(this._id, 'checked') != null; }
    get valueAsNumber() { const n = parseFloat(this.value); return Number.isNaN(n) ? NaN : n; }
    set valueAsNumber(v) { this.value = String(v); }
    get form() { return this.closest('form'); }
    get files() { return []; }
    get labels() { return labelsOf(this); }
    get selectionStart() { return this.value.length; }
    get selectionEnd() { return this.value.length; }
    select() { N.focus(this._id); }
    setSelectionRange() {}
    setRangeText() {}
    stepUp(n) { this.value = String((this.valueAsNumber || 0) + (n === undefined ? 1 : n) * (parseFloat(this.getAttribute('step')) || 1)); }
    stepDown(n) { this.stepUp(-(n === undefined ? 1 : n)); }
    showPicker() {}
    get validity() { return validityOf(this); }
    get validationMessage() { return this._custom || (validityOf(this).valid ? '' : 'Invalid value'); }
    setCustomValidity(m) { this._custom = String(m); }
    checkValidity() { const ok = validityOf(this).valid; if (!ok) this.dispatchEvent(new Event('invalid', { cancelable: true })); return ok; }
    reportValidity() { return this.checkValidity(); }
    get willValidate() { return !this.disabled && !['hidden', 'button', 'submit', 'reset'].includes(inputType(this)); }
  }
  for (const [p, a] of [['name'], ['placeholder'], ['pattern'], ['min'], ['max'], ['step'], ['autocomplete'], ['accept'], ['alt'], ['src'], ['inputMode', 'inputmode'], ['list']]) reflectStr(HTMLInputElement, p, a);
  for (const p of ['disabled', 'required', 'readOnly', 'multiple', 'autofocus']) reflectBool(HTMLInputElement, p, p === 'readOnly' ? 'readonly' : undefined);
  reflectNum(HTMLInputElement, 'maxLength', 'maxlength', -1); reflectNum(HTMLInputElement, 'minLength', 'minlength', -1); reflectNum(HTMLInputElement, 'size', 'size', 20);

  const groupOf = (r) => Array.from((r.form || document).querySelectorAll('input[type=radio]')).filter((x) => x.name === r.name);
  const labelsOf = (el) => { const out = []; const id = el.id; if (id) for (const l of document.querySelectorAll('label')) if (l.getAttribute('for') === id) out.push(l); const p = el.closest('label'); if (p && !out.includes(p)) out.push(p); return out; };
  function validityOf(el) {
    const v = el.value; const t = el.type; const st = { valueMissing: false, typeMismatch: false, patternMismatch: false, tooLong: false, tooShort: false, rangeUnderflow: false, rangeOverflow: false, stepMismatch: false, badInput: false, customError: !!el._custom };
    if (!el.disabled) {
      if (el.required) st.valueMissing = (t === 'checkbox' || t === 'radio') ? !el.checked : v === '';
      if (v !== '') {
        if (t === 'email' && !/^[^\s@]+@[^\s@]+\.[^\s@]+$/.test(v)) st.typeMismatch = true;
        if (t === 'url' && !/^[a-z][a-z0-9+.-]*:\/\/\S+$/i.test(v)) st.typeMismatch = true;
        const pat = el.getAttribute('pattern'); if (pat) { try { if (!new RegExp('^(?:' + pat + ')$').test(v)) st.patternMismatch = true; } catch (_) {} }
        const ml = el.getAttribute('maxlength'); if (ml != null && v.length > +ml) st.tooLong = true;
        const nl = el.getAttribute('minlength'); if (nl != null && v.length < +nl) st.tooShort = true;
        if (t === 'number' || t === 'range') { const n = parseFloat(v); if (Number.isNaN(n)) st.badInput = true; else { const mn = el.getAttribute('min'); const mx = el.getAttribute('max'); if (mn != null && n < +mn) st.rangeUnderflow = true; if (mx != null && n > +mx) st.rangeOverflow = true; } }
      }
    }
    st.valid = !Object.values(st).some(Boolean);
    return st;
  }
  class HTMLTextAreaElement extends HTMLElement {
    get type() { return 'textarea'; }
    get value() { const v = N.getValue(this._id); return v == null ? N.text(this._id) : v; }
    set value(v) { N.setValue(this._id, v == null ? '' : String(v)); }
    get defaultValue() { return N.text(this._id); }
    get form() { return this.closest('form'); }
    get labels() { return labelsOf(this); }
    get textLength() { return this.value.length; }
    select() { N.focus(this._id); }
    setSelectionRange() {}
    get validity() { return validityOf(this); }
    setCustomValidity(m) { this._custom = String(m); }
    checkValidity() { return validityOf(this).valid; }
    reportValidity() { return this.checkValidity(); }
  }
  for (const p of ['name', 'placeholder', 'wrap']) reflectStr(HTMLTextAreaElement, p);
  for (const p of ['disabled', 'required', 'readOnly', 'autofocus']) reflectBool(HTMLTextAreaElement, p, p === 'readOnly' ? 'readonly' : undefined);
  reflectNum(HTMLTextAreaElement, 'rows', 'rows', 2); reflectNum(HTMLTextAreaElement, 'cols', 'cols', 20); reflectNum(HTMLTextAreaElement, 'maxLength', 'maxlength', -1);

  class HTMLOptionElement extends HTMLElement {
    get value() { const v = N.getAttr(this._id, 'value'); return v == null ? this.text : v; }
    set value(v) { setAttr(this, 'value', String(v)); }
    get text() { return N.text(this._id).replace(/\s+/g, ' ').trim(); }
    set text(v) { N.setText(this._id, String(v)); }
    get label() { return N.getAttr(this._id, 'label') || this.text; }
    get selected() { return this._sel !== undefined ? this._sel : N.getAttr(this._id, 'selected') != null; }
    set selected(v) { this._sel = !!v; const s = this.closest('select'); if (v && s && !s.multiple) for (const o of s.options) if (o !== this) o._sel = false; }
    get defaultSelected() { return N.getAttr(this._id, 'selected') != null; }
    get index() { const s = this.closest('select'); return s ? Array.from(s.options).indexOf(this) : 0; }
    get form() { return this.closest('form'); }
  }
  reflectBool(HTMLOptionElement, 'disabled');
  class HTMLSelectElement extends HTMLElement {
    get type() { return this.multiple ? 'select-multiple' : 'select-one'; }
    get options() { return toNodeList(Array.from(this.querySelectorAll('option'))); }
    get selectedIndex() { const o = Array.from(this.options); const i = o.findIndex((x) => x.selected); return i >= 0 ? i : (o.length && !this.multiple ? 0 : -1); }
    set selectedIndex(i) { const o = Array.from(this.options); o.forEach((x, k) => { x._sel = k === i; }); }
    get selectedOptions() { const o = Array.from(this.options); const sel = o.filter((x) => x.selected); return sel.length ? sel : (o.length && !this.multiple ? [o[0]] : []); }
    get value() { const s = this.selectedOptions[0]; return s ? s.value : ''; }
    set value(v) { const o = Array.from(this.options); let hit = false; o.forEach((x) => { x._sel = !hit && x.value === String(v); if (x._sel) hit = true; }); }
    get length() { return this.options.length; }
    get form() { return this.closest('form'); }
    get labels() { return labelsOf(this); }
    add(o, before) { this.insertBefore(o, before == null ? null : (typeof before === 'number' ? this.options[before] : before)); }
    remove(i) { if (i === undefined) super.remove(); else { const o = this.options[i]; if (o) o.remove(); } }
    get validity() { return { valid: !(this.required && this.value === ''), valueMissing: this.required && this.value === '' }; }
    checkValidity() { return this.validity.valid; }
    reportValidity() { return this.checkValidity(); }
    setCustomValidity() {}
  }
  for (const p of ['name']) reflectStr(HTMLSelectElement, p);
  for (const p of ['disabled', 'required', 'multiple', 'autofocus']) reflectBool(HTMLSelectElement, p);
  class HTMLButtonElement extends HTMLElement {
    get type() { const t = (N.getAttr(this._id, 'type') || 'submit').toLowerCase(); return ['submit', 'reset', 'button'].includes(t) ? t : 'submit'; }
    set type(v) { setAttr(this, 'type', String(v)); }
    get form() { return this.closest('form'); }
    get labels() { return labelsOf(this); }
    get value() { return N.getAttr(this._id, 'value') || ''; }
    set value(v) { setAttr(this, 'value', String(v)); }
    get validity() { return { valid: true }; }
    checkValidity() { return true; }
    reportValidity() { return true; }
    setCustomValidity() {}
  }
  reflectStr(HTMLButtonElement, 'name'); reflectBool(HTMLButtonElement, 'disabled'); reflectBool(HTMLButtonElement, 'autofocus');
  class HTMLFormElement extends HTMLElement {
    get elements() { return toNodeList(Array.from(this.querySelectorAll('input,select,textarea,button,fieldset,output,object'))); }
    get length() { return this.elements.length; }
    get action() { return N.getAttr(this._id, 'action') || ''; }
    set action(v) { setAttr(this, 'action', String(v)); }
    get method() { return (N.getAttr(this._id, 'method') || 'get').toLowerCase(); }
    set method(v) { setAttr(this, 'method', String(v)); }
    get noValidate() { return N.getAttr(this._id, 'novalidate') != null; }
    submit() { warnOnce('form-submit', 'form.submit() does nothing in pleamar (there is no navigation)'); }
    requestSubmit(submitter) {
      if (!this.noValidate && !this.checkValidity()) return;
      const ev = new SubmitEvent('submit', { bubbles: true, cancelable: true, submitter: submitter || null });
      this.dispatchEvent(ev);
    }
    reset() {
      const ev = new Event('reset', { bubbles: true, cancelable: true });
      if (!this.dispatchEvent(ev)) return;
      for (const el of this.elements) {
        if (el._tag === 'input') { const t = el.type; if (t === 'checkbox' || t === 'radio') el.checked = el.defaultChecked; else el.value = el.defaultValue; }
        else if (el._tag === 'textarea') el.value = el.defaultValue;
        else if (el._tag === 'select') { Array.from(el.options).forEach((o) => { o._sel = o.defaultSelected; }); }
      }
    }
    checkValidity() { let ok = true; for (const el of this.elements) if (el.checkValidity && !el.checkValidity()) ok = false; return ok; }
    reportValidity() { return this.checkValidity(); }
    get validity() { return { valid: this.checkValidity() }; }
  }
  reflectStr(HTMLFormElement, 'name'); reflectStr(HTMLFormElement, 'target');
  class HTMLLabelElement extends HTMLElement {
    get htmlFor() { return N.getAttr(this._id, 'for') || ''; }
    set htmlFor(v) { setAttr(this, 'for', String(v)); }
    get control() { const f = this.htmlFor; return f ? document.getElementById(f) : this.querySelector('input,select,textarea,button'); }
    get form() { return this.closest('form'); }
  }
  class HTMLAnchorElement extends HTMLElement {
    get href() { const h = N.getAttr(this._id, 'href'); if (h == null) return ''; try { return new g.URL(h, N.docUrl()).href; } catch (_) { return h; } }
    set href(v) { setAttr(this, 'href', String(v)); }
    get hash() { const h = this.getAttribute('href') || ''; const i = h.indexOf('#'); return i >= 0 ? h.slice(i) : ''; }
    get search() { const h = this.getAttribute('href') || ''; const m = /\?[^#]*/.exec(h); return m ? m[0] : ''; }
    get pathname() { try { return new g.URL(this.href).pathname; } catch (_) { return ''; } }
    get origin() { return 'null'; }
    toString() { return this.href; }
  }
  reflectStr(HTMLAnchorElement, 'target'); reflectStr(HTMLAnchorElement, 'rel'); reflectStr(HTMLAnchorElement, 'download');
  class HTMLImageElement extends HTMLElement {
    get src() { return N.getAttr(this._id, 'src') || ''; }
    set src(v) { setAttr(this, 'src', String(v)); this._watch(); }
    setAttribute(n, v) { super.setAttribute(n, v); if (String(n).toLowerCase() === 'src') this._watch(); }
    // Blitz loads the picture through the host's net provider; the page hears `load` (or `error`) when it is there.
    _watch() {
      if (this._watching) return;
      this._watching = true;
      const t0 = N.now();
      CV.imgHold(this);
      const poll = () => {
        const st = CV.imgState(this, t0);
        if (st === 0) { g.setTimeout(poll, 16); return; }
        this._watching = false;
        CV.imgRelease(this);
        const ev = new Event(st === 1 ? 'load' : 'error'); ev.target = this; this.dispatchEvent(ev);
      };
      g.setTimeout(poll, 0);
    }
    get naturalWidth() { return CV.imgSize(this)[0]; }
    get naturalHeight() { return CV.imgSize(this)[1]; }
    get complete() { return !N.getAttr(this._id, 'src') || CV.imgSize(this)[0] > 0; }
    get width() { const w = N.getAttr(this._id, 'width'); return w != null ? parseFloat(w) : N.rect(this._id)[2]; }
    set width(v) { setAttr(this, 'width', String(v)); }
    get height() { const w = N.getAttr(this._id, 'height'); return w != null ? parseFloat(w) : N.rect(this._id)[3]; }
    set height(v) { setAttr(this, 'height', String(v)); }
    decode() { return Promise.resolve(); }
  }
  reflectStr(HTMLImageElement, 'alt'); reflectStr(HTMLImageElement, 'loading');
  class HTMLTemplateElement extends HTMLElement {
    get content() { return this._content || (this._content = new DocumentFragment(N.templateContents(this._id))); }
    get innerHTML() { return this.content.innerHTML; }
    set innerHTML(v) { this.content.innerHTML = v; }
  }
  class HTMLCanvasElement extends HTMLElement {
    getContext(type) { return CV.get(this, String(type)); }
    toDataURL(type, q) { return CV.toDataURL(this, type, q); }
    toBlob() { throw new DOMException('HTMLCanvasElement.toBlob is not supported in pleamar (no Blob yet): use toDataURL', 'NotSupportedError'); }
    captureStream() { throw new DOMException('HTMLCanvasElement.captureStream is not supported in pleamar', 'NotSupportedError'); }
    transferControlToOffscreen() { throw new DOMException('HTMLCanvasElement.transferControlToOffscreen is not supported in pleamar', 'NotSupportedError'); }
    setAttribute(n, v) { super.setAttribute(n, v); if (n === 'width' || n === 'height') CV.reset(this); }
    get width() { const v = N.getAttr(this._id, 'width'); return v == null ? 300 : parseInt(v, 10) || 0; }
    set width(v) { setAttr(this, 'width', String(v >>> 0)); CV.reset(this); }
    get height() { const v = N.getAttr(this._id, 'height'); return v == null ? 150 : parseInt(v, 10) || 0; }
    set height(v) { setAttr(this, 'height', String(v >>> 0)); CV.reset(this); }
  }
  class HTMLDetailsElement extends HTMLElement { get open() { return N.getAttr(this._id, 'open') != null; } set open(v) { if (v) setAttr(this, 'open', ''); else N.rmAttr(this._id, 'open'); } }
  class HTMLDialogElement extends HTMLElement {
    get open() { return N.getAttr(this._id, 'open') != null; }
    show() { setAttr(this, 'open', ''); }
    showModal() { setAttr(this, 'open', ''); }
    close(v) { N.rmAttr(this._id, 'open'); if (v !== undefined) this.returnValue = v; this.dispatchEvent(new Event('close')); }
  }
  class HTMLTableElement extends HTMLElement { get rows() { return toNodeList(Array.from(this.querySelectorAll('tr'))); } get tBodies() { return toNodeList(Array.from(this.querySelectorAll('tbody'))); } }
  class HTMLTableSectionElement extends HTMLElement { get rows() { return toNodeList(Array.from(this.children).filter((c) => c._tag === 'tr')); } }
  class HTMLTableRowElement extends HTMLElement { get cells() { return toNodeList(Array.from(this.children).filter((c) => c._tag === 'td' || c._tag === 'th')); } get rowIndex() { const t = this.closest('table'); return t ? Array.from(t.rows).indexOf(this) : -1; } }
  class HTMLMediaElement extends HTMLElement { play() { return Promise.resolve(); } pause() {} load() {} }
  Object.assign(ctorByTag, {
    input: HTMLInputElement, textarea: HTMLTextAreaElement, select: HTMLSelectElement, option: HTMLOptionElement, button: HTMLButtonElement, form: HTMLFormElement, label: HTMLLabelElement,
    a: HTMLAnchorElement, img: HTMLImageElement, template: HTMLTemplateElement, canvas: HTMLCanvasElement, details: HTMLDetailsElement, dialog: HTMLDialogElement, table: HTMLTableElement, tr: HTMLTableRowElement, tbody: HTMLTableSectionElement, thead: HTMLTableSectionElement, tfoot: HTMLTableSectionElement,
    audio: HTMLMediaElement, video: HTMLMediaElement,
  });
  for (const [t, name] of [['div', 'Div'], ['span', 'Span'], ['p', 'Paragraph'], ['ul', 'UList'], ['ol', 'OList'], ['li', 'LI'], ['body', 'Body'], ['head', 'Head'], ['html', 'Html'], ['style', 'Style'], ['script', 'Script'], ['link', 'Link'], ['meta', 'Meta'], ['title', 'Title'], ['h1', 'Heading'], ['pre', 'Pre'], ['br', 'BR'], ['hr', 'HR'], ['iframe', 'IFrame'], ['fieldset', 'FieldSet'], ['progress', 'Progress'], ['output', 'Output']]) {
    const C = class extends HTMLElement {}; Object.defineProperty(C, 'name', { value: 'HTML' + name + 'Element' }); ctorByTag[t] = C; g['HTML' + name + 'Element'] = C;
  }
  reflectStr(ctorByTag.script, 'src'); reflectStr(ctorByTag.script, 'type');
  Object.assign(g, { HTMLInputElement, HTMLTextAreaElement, HTMLSelectElement, HTMLOptionElement, HTMLButtonElement, HTMLFormElement, HTMLLabelElement, HTMLAnchorElement, HTMLImageElement, HTMLTemplateElement, HTMLCanvasElement, HTMLDetailsElement, HTMLDialogElement, HTMLTableElement, HTMLTableRowElement, HTMLTableSectionElement, HTMLMediaElement, HTMLCollection: Array, NodeList: Array });
  g.Image = function (w, h) { const i = document.createElement('img'); if (w !== undefined) i.setAttribute('width', w); if (h !== undefined) i.setAttribute('height', h); return i; };
  g.Option = function (text, value, def, sel) { const o = document.createElement('option'); if (text !== undefined) o.textContent = text; if (value !== undefined) o.setAttribute('value', value); if (def) o.setAttribute('selected', ''); if (sel) o.selected = true; return o; };

  class FormData {
    constructor(form) {
      this._e = [];
      if (form) for (const el of form.elements) {
        const name = el.getAttribute('name'); if (!name || el.disabled) continue;
        const t = el._tag === 'input' ? el.type : el._tag;
        if (t === 'submit' || t === 'button' || t === 'reset' || t === 'image' || t === 'file') continue;
        if ((t === 'checkbox' || t === 'radio') && !el.checked) continue;
        if (t === 'select') { for (const o of el.selectedOptions) this._e.push([name, o.value]); continue; }
        this._e.push([name, el.value]);
      }
    }
    append(k, v) { this._e.push([String(k), String(v)]); }
    set(k, v) { const i = this._e.findIndex((e) => e[0] === k); if (i < 0) this.append(k, v); else { this._e[i][1] = String(v); this._e = this._e.filter((e, j) => e[0] !== k || j === i); } }
    get(k) { const e = this._e.find((x) => x[0] === k); return e ? e[1] : null; }
    getAll(k) { return this._e.filter((x) => x[0] === k).map((x) => x[1]); }
    has(k) { return this._e.some((x) => x[0] === k); }
    delete(k) { this._e = this._e.filter((x) => x[0] !== k); }
    forEach(f, t) { for (const [k, v] of this._e) f.call(t, v, k, this); }
    entries() { return this._e.map((e) => [e[0], e[1]])[Symbol.iterator](); }
    keys() { return this._e.map((e) => e[0])[Symbol.iterator](); }
    values() { return this._e.map((e) => e[1])[Symbol.iterator](); }
    [Symbol.iterator]() { return this.entries(); }
  }
  g.FormData = FormData;

  // The activation of an element (a click without a pointer): listeners, then what the click does by itself.
  function activate(el) {
    const ev = new MouseEvent('click', { bubbles: true, cancelable: true });
    ev.isTrusted = false;
    const chain = []; for (let n = el; n; n = n.parentNode) chain.push(n);
    dispatchChain(ev, chain, el);
    if (ev.defaultPrevented) return;
    if (afterClick(el, ev)) return;
    N.defaultClick(el._id);
  }
  // After a click's listeners ran: a submit button starts the form's `submit` (cancelable). Returns true if the page prevented it.
  function afterClick(target, ev) {
    const btn = target.closest ? target.closest('button, input') : null;
    if (!btn || btn.disabled) return false;
    const t = btn._tag === 'button' ? btn.type : (btn._tag === 'input' ? btn.type : '');
    if (t !== 'submit' && t !== 'reset') return false;
    const form = btn.form; if (!form) return false;
    if (t === 'reset') { form.reset(); return true; }
    if (!form.noValidate && !form.checkValidity()) return true;
    const sev = new SubmitEvent('submit', { bubbles: true, cancelable: true, submitter: btn });
    sev.isTrusted = true;
    dispatchChainFrom(form, sev);
    return sev.defaultPrevented;
  }
  function dispatchChainFrom(el, ev) { const chain = []; for (let n = el; n; n = n.parentNode) chain.push(n); return dispatchChain(ev, chain, el); }

  // ---------- Document ----------
  const roots = N.roots();
  ROOT_ID = roots[3];
  class Document extends Node {
    get nodeName() { return '#document'; }
    get documentElement() { return wrap(roots[0]); }
    get head() { return wrap(roots[1]); }
    get body() { return wrap(roots[2]); }
    get parentNode() { return null; }
    get childNodes() { return toNodeList([this.documentElement]); }
    get firstChild() { return this.documentElement; }
    get lastChild() { return this.documentElement; }
    get children() { return toNodeList([this.documentElement]); }
    get isConnected() { return true; }
    get ownerDocument() { return null; }
    get defaultView() { return g; }
    get readyState() { return readyState; }
    get title() { const t = this.querySelector('title'); return t ? t.textContent.trim() : ''; }
    set title(v) { let t = this.querySelector('title'); if (!t) { t = this.createElement('title'); this.head.appendChild(t); } t.textContent = String(v); }
    get URL() { return N.docUrl(); }
    get documentURI() { return N.docUrl(); }
    get baseURI() { return N.docUrl(); }
    get location() { return g.location; }
    get contentType() { return 'text/html'; }
    get characterSet() { return 'UTF-8'; }
    get compatMode() { return 'CSS1Compat'; }
    get doctype() { return null; }
    get cookie() { return ''; }
    set cookie(v) {}
    get visibilityState() { return 'visible'; }
    get hidden() { return false; }
    get activeElement() { const a = wrap(N.activeElement()); return a || this.body; }
    get scrollingElement() { return this.documentElement; }
    get fonts() { return { ready: Promise.resolve(), load: () => Promise.resolve([]), check: () => true, addEventListener: noop }; }
    get styleSheets() { return []; }
    get currentScript() { return null; }
    get implementation() { return { createHTMLDocument: () => new DOMParserDoc('') , hasFeature: () => true }; }
    hasFocus() { return true; }
    createElement(t) { t = String(t); return wrap(N.createEl('html', t.toLowerCase())); }
    createElementNS(ns, t) { t = String(t); const lower = ns === 'http://www.w3.org/1999/xhtml' || ns == null; return wrap(N.createEl(ns == null ? 'html' : String(ns), lower ? t.toLowerCase() : t)); }
    createTextNode(s) { return wrap(N.createText(String(s))); }
    createComment(s) { return wrap(N.createComment(String(s))); }
    createDocumentFragment() { return newFragment(); }
    createEvent(t) { return new Event(''); }
    createRange() { return { setStart: noop, setEnd: noop, selectNodeContents: noop, collapse: noop, getBoundingClientRect: () => rectOf([0, 0, 0, 0]), cloneContents: newFragment, createContextualFragment(h) { const f = newFragment(); N.setHtml(f._id, String(h)); return f; }, commonAncestorContainer: null }; }
    createTreeWalker(root, what, filter) { return makeWalker(root, what, filter); }
    createNodeIterator(root, what, filter) { return makeWalker(root, what, filter); }
    importNode(n, deep) { return n.cloneNode(!!deep); }
    adoptNode(n) { return n; }
    getElementById(id) { return wrap(N.byId(String(id))); }
    querySelector(s) { return wrap(N.qs(-1, String(s))); }
    querySelectorAll(s) { return toNodeList(wrapAll(N.qsAll(-1, String(s)))); }
    getElementsByClassName(c) { return toNodeList(wrapAll(N.qsAll(-1, '.' + String(c).trim().split(/\s+/).map(cssEscape).join('.')))); }
    getElementsByTagName(t) { return toNodeList(wrapAll(N.qsAll(-1, t === '*' ? '*' : String(t)))); }
    getElementsByName(n) { return toNodeList(wrapAll(N.qsAll(-1, '[name="' + String(n).replace(/"/g, '\\"') + '"]'))); }
    elementFromPoint(x, y) { return wrap(N.elementFromPoint(x, y)); }
    elementsFromPoint(x, y) { return wrapAll(N.elementsFromPoint(x, y)); }
    getSelection() { return g.getSelection(); }
    execCommand() { return false; }
    queryCommandSupported() { return false; }
    open() {} close() {} write() { warnOnce('docwrite', 'document.write is not supported in pleamar'); } writeln() { this.write(); }
    exitFullscreen() { return Promise.resolve(); }
    get fullscreenElement() { return null; }
    get pointerLockElement() { return null; }
  }
  Document.prototype._t = 9;
  Object.defineProperty(Document.prototype, '_id', { value: ROOT_ID, writable: true });
  function makeWalker(root, what, filter) {
    const list = []; const walk = (n) => { for (const c of n.childNodes) { list.push(c); walk(c); } }; walk(root);
    const show = (n) => { if (what === undefined || what === 0xffffffff) return true; return !!((1 << (n.nodeType - 1)) & what); };
    const nodes = list.filter(show).filter((n) => { const f = typeof filter === 'function' ? filter(n) : filter && filter.acceptNode ? filter.acceptNode(n) : 1; return f === 1 || f === undefined; });
    let i = -1;
    return { root, currentNode: root, nextNode() { return nodes[++i] || null; }, previousNode() { return nodes[--i] || null; }, nextSibling() { return null; } };
  }
  class DOMParserDoc {
    constructor(html) { this.documentElement = document.createElement('html'); this.head = document.createElement('head'); this.body = document.createElement('body'); this.documentElement.append(this.head, this.body); this.body.innerHTML = html; this.nodeType = 9; }
    querySelector(s) { return this.documentElement.querySelector(s); }
    querySelectorAll(s) { return this.documentElement.querySelectorAll(s); }
    getElementById(id) { return this.documentElement.querySelector('#' + cssEscape(id)); }
    createElement(t) { return document.createElement(t); }
    get title() { const t = this.querySelector('title'); return t ? t.textContent : ''; }
  }
  g.DOMParser = class DOMParser { parseFromString(s, type) { if (/xml|svg/.test(type)) warnOnce('xml', 'DOMParser parses everything as HTML in pleamar'); const m = /<body[^>]*>([\s\S]*)<\/body>/i.exec(s); return new DOMParserDoc(m ? m[1] : s); } };
  g.XMLSerializer = class XMLSerializer { serializeToString(n) { return n.outerHTML !== undefined ? n.outerHTML : String(n.textContent); } };
  const document = new Document(ROOT_ID);
  g.document = document;
  g.Document = Document; g.HTMLDocument = Document;
  g.NodeFilter = { FILTER_ACCEPT: 1, FILTER_REJECT: 2, FILTER_SKIP: 3, SHOW_ALL: 0xffffffff, SHOW_ELEMENT: 1, SHOW_TEXT: 4, SHOW_COMMENT: 128 };
  let readyState = 'loading';

  // ---------- window ----------
  g.window = g; g.self = g; g.top = g; g.parent = g; g.frames = g; g.globalThis = g;
  function Window() {}
  const WindowProto = Object.create(EventTarget.prototype, { constructor: { value: Window, writable: true, configurable: true } });
  Window.prototype = WindowProto;
  Object.setPrototypeOf(g, WindowProto);
  const vp = () => N.viewport();
  for (const [name, f] of Object.entries({
    innerWidth: () => vp()[0], innerHeight: () => vp()[1], outerWidth: () => vp()[0], outerHeight: () => vp()[1], devicePixelRatio: () => vp()[2],
    scrollX: () => document.documentElement.scrollLeft, scrollY: () => document.documentElement.scrollTop, pageXOffset: () => document.documentElement.scrollLeft, pageYOffset: () => document.documentElement.scrollTop,
    screenX: () => 0, screenY: () => 0,
  })) Object.defineProperty(g, name, { get: f, configurable: true });
  g.screen = { get width() { return vp()[0]; }, get height() { return vp()[1]; }, get availWidth() { return vp()[0]; }, get availHeight() { return vp()[1]; }, colorDepth: 24, pixelDepth: 24, orientation: { type: 'landscape-primary', angle: 0 } };
  g.name = '';
  g.closed = false;
  g.scrollTo = (x, y) => document.documentElement.scrollTo(x, y);
  g.scroll = g.scrollTo;
  g.scrollBy = (x, y) => document.documentElement.scrollBy(x, y);
  g.focus = noop; g.blur = noop; g.close = noop; g.stop = noop; g.print = noop;
  g.open = unsupported('window.open', 'there are no other windows');
  g.alert = (m) => N.log('warn', 'alert: ' + m);
  g.confirm = (m) => { N.log('warn', 'confirm: ' + m + ' (answered false)'); return false; };
  g.prompt = (m) => { N.log('warn', 'prompt: ' + m + ' (answered null)'); return null; };
  g.getSelection = () => ({ toString: () => '', rangeCount: 0, removeAllRanges: noop, addRange: noop, getRangeAt: () => null, isCollapsed: true, anchorNode: null, focusNode: null, collapse: noop, selectAllChildren: noop });
  g.getComputedStyle = (el) => {
    if (!el || el._id === undefined) throw new TypeError("Failed to execute 'getComputedStyle' on 'Window': parameter 1 is not of type 'Element'.");
    const api = { getPropertyValue: (n) => N.computed(el._id, String(n)), getPropertyPriority: () => '', item: () => '', length: 0 };
    return new Proxy(api, { get(t, p) { if (p in t) return t[p]; if (typeof p !== 'string') return undefined; if (p === 'cssText') return ''; return N.computed(el._id, kebabProp(p)); } });
  };
  g.requestIdleCallback = (f) => setTimeout(() => f({ didTimeout: false, timeRemaining: () => 10 }), 1);
  g.cancelIdleCallback = (id) => clearTimeout(id);
  g.postMessage = (data) => { setTimeout(() => { const ev = new MessageEvent('message', { data, origin: 'null' }); ev.target = g; ev._path = [g]; runListeners(g, ev, 'bubble'); }, 0); };
  g.matchMedia = (q) => {
    q = String(q);
    const eval_ = () => {
      const v = vp(); const dark = v[3] === 1 || (N.theme() && JSON.parse(N.theme()).scheme === 'dark');
      const parts = q.split(/\s+and\s+/).map((s) => s.trim().replace(/^\(|\)$/g, ''));
      return parts.every((p) => {
        let m;
        if ((m = /^prefers-color-scheme\s*:\s*(\w+)/.exec(p))) return m[1] === (dark ? 'dark' : 'light');
        if ((m = /^(min|max)-width\s*:\s*([\d.]+)px/.exec(p))) return m[1] === 'min' ? v[0] >= +m[2] : v[0] <= +m[2];
        if ((m = /^(min|max)-height\s*:\s*([\d.]+)px/.exec(p))) return m[1] === 'min' ? v[1] >= +m[2] : v[1] <= +m[2];
        if ((m = /^orientation\s*:\s*(\w+)/.exec(p))) return m[1] === (v[0] >= v[1] ? 'landscape' : 'portrait');
        if (/^prefers-reduced-motion\s*:\s*no-preference/.test(p)) return true;
        if (/^prefers-reduced-motion\s*:\s*reduce/.test(p)) return false;
        if (/^(hover\s*:\s*hover|pointer\s*:\s*fine|any-hover\s*:\s*hover)/.test(p)) return true;
        if (/^(pointer\s*:\s*coarse|hover\s*:\s*none)/.test(p)) return false;
        if (p === 'screen' || p === 'all') return true;
        return false;
      });
    };
    const mql = { media: q, onchange: null, _l: [], get matches() { return eval_(); }, addEventListener(t, f) { if (t === 'change') mqls.add(mql); mql._l.push(f); }, removeEventListener(t, f) { mql._l = mql._l.filter((x) => x !== f); }, addListener(f) { this.addEventListener('change', f); }, removeListener(f) { this.removeEventListener('change', f); }, dispatchEvent: noop };
    mql._last = eval_();
    return mql;
  };
  const mqls = new Set();
  g.CSS = { supports: () => true, escape: cssEscape };
  g.crypto = { getRandomValues(a) { for (let i = 0; i < a.length; i++) a[i] = (Math.random() * 4294967296) >>> 0; return a; }, randomUUID() { return 'xxxxxxxx-xxxx-4xxx-yxxx-xxxxxxxxxxxx'.replace(/[xy]/g, (c) => { const r = (Math.random() * 16) | 0; return (c === 'x' ? r : (r & 3) | 8).toString(16); }); }, subtle: {} };
  g.navigator = { get language() { return N.locale(); }, get languages() { return [N.locale()]; }, userAgent: 'Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) pleamar', platform: 'Linux x86_64', vendor: '', hardwareConcurrency: 1, onLine: true, maxTouchPoints: 0, cookieEnabled: false, webdriver: false, clipboard: { writeText: () => Promise.reject(new DOMException('The clipboard is not available to a pleamar page', 'NotAllowedError')), readText: () => Promise.reject(new DOMException('The clipboard is not available to a pleamar page', 'NotAllowedError')) }, sendBeacon: () => false, vibrate: () => false, permissions: { query: () => Promise.resolve({ state: 'denied' }) } };
  const loc = { get href() { return N.docUrl(); }, get protocol() { return N.docUrl().split(':')[0] + ':'; }, get pathname() { try { return new g.URL(N.docUrl()).pathname; } catch (_) { return ''; } }, get search() { return ''; }, get hash() { return ''; }, get host() { return ''; }, get hostname() { return ''; }, get port() { return ''; }, get origin() { return 'null'; }, reload: noop, assign: noop, replace: noop, toString() { return N.docUrl(); } };
  g.location = loc;
  g.history = { length: 1, state: null, scrollRestoration: 'auto', pushState(s) { this.state = s; }, replaceState(s) { this.state = s; }, back: noop, forward: noop, go: noop };
  for (const [n, h] of [['fetch', 'the network is a permission the scene declares (hosts:)'], ['XMLHttpRequest', 'the network is a permission the scene declares (hosts:)'], ['WebSocket', 'the network is a permission the scene declares (hosts:)'], ['EventSource', 'the network is a permission the scene declares (hosts:)'], ['Worker', 'there are no workers'], ['SharedWorker', ''], ['indexedDB', ''], ['WebGLRenderingContext', 'no WebGL'], ['AudioContext', 'no Web Audio'], ['Notification', ''], ['BroadcastChannel', '']]) {
    const f = unsupported(n, h);
    if (n === 'fetch') g.fetch = (u) => Promise.reject(new TypeError('Failed to fetch ' + u + ': ' + h)); else if (n === 'indexedDB') g.indexedDB = undefined; else g[n] = function () { return f(); };
  }
  g.customElements = { define: unsupported('customElements.define', 'no custom elements'), get: () => undefined, whenDefined: () => Promise.reject(new DOMException('no custom elements', 'NotSupportedError')) };
  g.AbortController = class AbortController { constructor() { this.signal = new AbortSignal(); } abort(reason) { const s = this.signal; if (s.aborted) return; s.aborted = true; s.reason = reason === undefined ? new DOMException('This operation was aborted', 'AbortError') : reason; const ev = new Event('abort'); ev.target = s; runListeners(s, ev, 'bubble'); if (s.onabort) s.onabort(ev); } };
  class AbortSignal extends EventTarget { constructor() { super(); this.aborted = false; this.reason = undefined; this.onabort = null; } throwIfAborted() { if (this.aborted) throw this.reason; } static abort(r) { const c = new AbortController(); c.abort(r); return c.signal; } static timeout(ms) { const c = new AbortController(); setTimeout(() => c.abort(new DOMException('The operation timed out', 'TimeoutError')), ms); return c.signal; } }
  g.AbortSignal = AbortSignal;
  g.Storage = class Storage { constructor() { this._m = new Map(); } get length() { return this._m.size; } key(i) { return [...this._m.keys()][i] ?? null; } getItem(k) { return this._m.has(String(k)) ? this._m.get(String(k)) : null; } setItem(k, v) { this._m.set(String(k), String(v)); } removeItem(k) { this._m.delete(String(k)); } clear() { this._m.clear(); } };
  const mkStorage = () => { const s = new g.Storage(); return new Proxy(s, { get(t, p) { if (p in t) { const v = t[p]; return typeof v === 'function' ? v.bind(t) : v; } return typeof p === 'string' && t._m.has(p) ? t._m.get(p) : undefined; }, set(t, p, v) { t._m.set(String(p), String(v)); return true; }, deleteProperty(t, p) { t._m.delete(String(p)); return true; }, ownKeys(t) { return [...t._m.keys()]; }, getOwnPropertyDescriptor(t, p) { return t._m.has(p) ? { value: t._m.get(p), enumerable: true, configurable: true, writable: true } : undefined; } }); };
  g.localStorage = mkStorage(); g.sessionStorage = mkStorage();
  g.IntersectionObserver = class IntersectionObserver {
    constructor(cb, opts) { this._cb = cb; this._els = new Map(); this.root = (opts && opts.root) || null; this.rootMargin = (opts && opts.rootMargin) || '0px'; this.thresholds = [0]; ios.add(this); }
    observe(el) { if (!this._els.has(el)) { this._els.set(el, null); N.observing(true); Promise.resolve().then(() => this._check()); } }
    unobserve(el) { this._els.delete(el); }
    disconnect() { this._els.clear(); ios.delete(this); }
    takeRecords() { return []; }
    _check() {
      const v = vp(); const out = [];
      for (const [el, last] of this._els) {
        const r = N.rect(el._id); const vis = Math.max(0, Math.min(r[1] + r[3], v[1]) - Math.max(r[1], 0)) * Math.max(0, Math.min(r[0] + r[2], v[0]) - Math.max(r[0], 0));
        const area = r[2] * r[3]; const ratio = area > 0 ? vis / area : (vis > 0 ? 1 : 0); const inter = ratio > 0 || (area === 0 && r[1] >= 0 && r[1] <= v[1]);
        if (last === null || last !== inter) { this._els.set(el, inter); out.push({ target: el, isIntersecting: inter, intersectionRatio: ratio, boundingClientRect: rectOf(r), intersectionRect: rectOf(r), rootBounds: null, time: N.now() }); }
      }
      if (out.length) this._cb(out, this);
    }
  };
  const ios = new Set();
  g.ResizeObserver = class ResizeObserver {
    constructor(cb) { this._cb = cb; this._els = new Map(); ros.add(this); }
    observe(el) { if (!this._els.has(el)) { this._els.set(el, null); N.observing(true); } }
    unobserve(el) { this._els.delete(el); }
    disconnect() { this._els.clear(); ros.delete(this); }
    _check() {
      const out = [];
      for (const [el, last] of this._els) {
        const r = N.rect(el._id);
        if (!last || last[0] !== r[2] || last[1] !== r[3]) {
          this._els.set(el, [r[2], r[3]]);
          const box = [{ inlineSize: r[2], blockSize: r[3] }];
          out.push({ target: el, contentRect: rectOf([0, 0, r[2], r[3]]), contentBoxSize: box, borderBoxSize: box, devicePixelContentBoxSize: box });
        }
      }
      if (out.length) this._cb(out, this);
    }
  };
  const ros = new Set();
  g.PerformanceObserver = class { constructor() {} observe() {} disconnect() {} };
  g.performance = { now: () => N.now(), timeOrigin: N.wall() - N.now(), mark: noop, measure: noop, getEntriesByName: () => [], getEntriesByType: () => [], clearMarks: noop, clearMeasures: noop, toJSON: () => ({}) };
  g.atob = (s) => { const t = String(s).replace(/[\t\n\f\r =]/g, ''); const c = 'ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/'; let out = ''; let b = 0; let n = 0; for (const ch of t) { const i = c.indexOf(ch); if (i < 0) throw new DOMException('The string to be decoded is not correctly encoded.', 'InvalidCharacterError'); b = (b << 6) | i; n += 6; if (n >= 8) { n -= 8; out += String.fromCharCode((b >> n) & 255); } } return out; };
  g.btoa = (s) => { s = String(s); const c = 'ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/'; let out = ''; for (let i = 0; i < s.length; i += 3) { const a = s.charCodeAt(i), b = s.charCodeAt(i + 1), d = s.charCodeAt(i + 2); if (a > 255 || b > 255 || d > 255) throw new DOMException('The string to be encoded contains characters outside of the Latin1 range.', 'InvalidCharacterError'); out += c[a >> 2] + c[((a & 3) << 4) | ((b || 0) >> 4)] + (Number.isNaN(b) ? '=' : c[((b & 15) << 2) | ((d || 0) >> 6)]) + (Number.isNaN(d) ? '=' : c[d & 63]); } return out; };

  // `on…` properties of the common events (window, document and every element).
  const ON = ['click', 'dblclick', 'mousedown', 'mouseup', 'mousemove', 'mouseover', 'mouseout', 'mouseenter', 'mouseleave', 'contextmenu', 'wheel', 'pointerdown', 'pointerup', 'pointermove', 'pointerover', 'pointerout', 'pointerenter', 'pointerleave', 'pointercancel', 'touchstart', 'touchmove', 'touchend', 'keydown', 'keyup', 'keypress', 'input', 'change', 'focus', 'blur', 'focusin', 'focusout', 'submit', 'reset', 'scroll', 'resize', 'load', 'error', 'select', 'drag', 'dragstart', 'dragend', 'dragover', 'dragenter', 'dragleave', 'drop', 'message', 'hashchange', 'popstate', 'beforeunload', 'visibilitychange', 'animationend', 'transitionend', 'toggle', 'close', 'invalid'];
  const defineOn = (proto) => { for (const t of ON) Object.defineProperty(proto, 'on' + t, { get() { return (this._on && this._on[t] && this._on[t].f) || null; }, set(f) { this._on = this._on || Object.create(null); if (this._on[t]) this.removeEventListener(t, this._on[t].w); if (typeof f === 'function') { const w = function (e) { const r = f.call(this, e); if (r === false) e.preventDefault(); }; this._on[t] = { f, w }; this.addEventListener(t, w); } else this._on[t] = null; }, configurable: true }); };
  defineOn(Element.prototype); defineOn(Document.prototype); defineOn(WindowProto);

  // ---------- console, timers ----------
  const fmt = (a) => {
    let s = '';
    if (typeof a[0] === 'string' && a[0].includes('%') && a.length > 1) {
      let i = 1;
      s = a[0].replace(/%([sdifoOjc%])/g, (m, c) => { if (c === '%') return '%'; if (i >= a.length) return m; const v = a[i++]; return c === 's' ? String(v) : c === 'd' || c === 'i' ? String(c === 'i' ? parseInt(v, 10) : Number(v)) : c === 'f' ? String(parseFloat(v)) : c === 'c' ? '' : show(v); });
      for (; i < a.length; i++) s += ' ' + show(a[i]);
      return s;
    }
    return a.map(show).join(' ');
  };
  const show = (x) => {
    if (typeof x === 'string') return x;
    if (x instanceof Error) return x.stack || (x.name + ': ' + x.message);
    if (x instanceof Node) return x.nodeType === 1 ? '<' + x._tag + (x.id ? ' id=' + x.id : '') + '>' : x.nodeName;
    if (typeof x === 'function') return '[Function ' + (x.name || 'anonymous') + ']';
    if (typeof x === 'symbol') return x.toString();
    if (x && typeof x === 'object') { try { return JSON.stringify(x, (k, v) => (typeof v === 'bigint' ? v + 'n' : v instanceof Node ? show(v) : v), 0); } catch (_) { return Object.prototype.toString.call(x); } }
    return String(x);
  };
  const counts = new Map(); const timersLabel = new Map(); let indent = '';
  g.console = {
    log: (...a) => N.log('log', indent + fmt(a)), info: (...a) => N.log('info', indent + fmt(a)), debug: (...a) => N.log('debug', indent + fmt(a)),
    warn: (...a) => N.log('warn', indent + fmt(a)), error: (...a) => N.log('error', indent + fmt(a)),
    assert: (c, ...a) => { if (!c) N.log('error', 'Assertion failed' + (a.length ? ': ' + fmt(a) : '')); },
    trace: (...a) => N.log('log', 'Trace: ' + fmt(a) + '\n' + (new Error().stack || '')),
    dir: (x) => N.log('log', show(x)), dirxml: (x) => N.log('log', show(x)),
    table: (x) => N.log('log', show(x)),
    group: (...a) => { if (a.length) N.log('log', indent + fmt(a)); indent += '  '; }, groupCollapsed: (...a) => g.console.group(...a), groupEnd: () => { indent = indent.slice(2); },
    count: (l = 'default') => { counts.set(l, (counts.get(l) || 0) + 1); N.log('log', l + ': ' + counts.get(l)); }, countReset: (l = 'default') => counts.set(l, 0),
    time: (l = 'default') => timersLabel.set(l, N.now()), timeEnd: (l = 'default') => { N.log('log', l + ': ' + (N.now() - (timersLabel.get(l) || 0)).toFixed(1) + 'ms'); timersLabel.delete(l); }, timeLog: (l = 'default') => N.log('log', l + ': ' + (N.now() - (timersLabel.get(l) || 0)).toFixed(1) + 'ms'),
    clear: noop, profile: noop, profileEnd: noop, timeStamp: noop,
  };

  const timers = new Map();
  let tid = 1;
  g.setTimeout = (f, ms, ...a) => { if (typeof f !== 'function') { N.log('warn', 'setTimeout needs a function (a string of code is not run)'); return 0; } const id = tid++; timers.set(id, { f, a, repeat: false }); N.timer(id, +ms || 0, false); return id; };
  g.setInterval = (f, ms, ...a) => { if (typeof f !== 'function') { N.log('warn', 'setInterval needs a function (a string of code is not run)'); return 0; } const id = tid++; timers.set(id, { f, a, repeat: true }); N.timer(id, Math.max(1, +ms || 0), true); return id; };
  // Like a browser: any id is taken (undefined, null, a string of a number); one that is no timer does nothing.
  g.clearTimeout = g.clearInterval = (id) => { id = Number(id); if (!(id > 0) || !timers.has(id)) return; timers.delete(id); N.clearTimer(id); };
  g.setImmediate = (f, ...a) => g.setTimeout(f, 0, ...a);
  g.clearImmediate = g.clearTimeout;
  let rafs = []; let rafId = 1; let rafRun = null;
  g.requestAnimationFrame = (f) => { const id = rafId++; rafs.push({ id, f }); N.rafRequest(); return id; };
  g.cancelAnimationFrame = (id) => { rafs = rafs.filter((r) => r.id !== id); };
  g.queueMicrotask = (f) => { Promise.resolve().then(() => { try { f(); } catch (e) { reportError(e); } }); };

  // ---------- pleamar ----------
  const plListeners = Object.create(null);
  let plData;
  const pleamar = {
    emit(name, data) { N.emit(String(name), JSON.stringify(data === undefined ? null : data)); },
    on(name, fn) { (plListeners[name] = plListeners[name] || []).push(fn); return () => pleamar.off(name, fn); },
    off(name, fn) { const l = plListeners[name]; if (l) { const i = l.indexOf(fn); if (i >= 0) l.splice(i, 1); } },
    once(name, fn) { const off = pleamar.on(name, (d) => { off(); fn(d); }); return off; },
    state: { get() { const s = JSON.parse(N.stateGet()); return s === undefined ? null : s; }, set(o) { N.stateSet(JSON.stringify(o === undefined ? null : o)); } },
    get theme() { return JSON.parse(N.theme()); },
    get screen() { const v = vp(); return { index: 0, name: '', width: v[0], height: v[1], scale: v[2] }; },
    get data() { return plData; },
    ready() { N.emit('ready', 'null'); },
  };
  Object.defineProperty(g, 'pleamar', { value: pleamar, enumerable: true, configurable: true });

  // ---------- what the host calls ----------
  const MOUSE = new Set(['click', 'dblclick', 'contextmenu', 'mousedown', 'mouseup', 'mousemove', 'mouseenter', 'mouseleave', 'mouseover', 'mouseout']);
  const mkEvent = (name, p) => {
    let ev;
    if (name.startsWith('pointer') || name.endsWith('pointercapture')) ev = new PointerEvent(name, p);
    else if (MOUSE.has(name)) ev = new MouseEvent(name, p);
    else if (name === 'wheel') ev = new WheelEvent(name, p);
    else if (name === 'keydown' || name === 'keyup' || name === 'keypress') ev = new KeyboardEvent(name, p);
    else if (name === 'input') ev = new InputEvent(name, { bubbles: true, data: p.value, inputType: 'insertText' });
    else if (name === 'focus' || name === 'blur' || name === 'focusin' || name === 'focusout') ev = new FocusEvent(name, p);
    else if (name.startsWith('touch')) ev = new TouchEvent(name, p);
    else ev = new Event(name, p);
    ev.bubbles = !!p.bubbles; ev.cancelable = !!p.cancelable; ev.isTrusted = true; ev.timeStamp = p.now !== undefined ? p.now : ev.timeStamp;
    return ev;
  };
  const editedAtFocus = new WeakMap();
  const DISABLEABLE = { button: 1, input: 1, select: 1, textarea: 1 };
  const isTextControl = (el) => el && ((el._tag === 'input' && !['checkbox', 'radio', 'button', 'submit', 'reset', 'range', 'color', 'file', 'image'].includes(el.type)) || el._tag === 'textarea');
  const api = {
    // The chain comes from Blitz ([target … root]). Returns bits: 1 = preventDefault, 2 = stopPropagation.
    dispatch(name, ids, p) {
      const chain = ids.map(wrap).filter(Boolean);
      if (!chain.length) return 0;
      const target = chain[0];
      // A disabled control gets no mouse events at all (like a browser).
      if (target.nodeType === 1 && (name === 'click' || name === 'mousedown' || name === 'mouseup' || name === 'dblclick' || name === 'pointerdown' || name === 'pointerup') && DISABLEABLE[target._tag] && target.hasAttribute('disabled')) return 1;
      const ev = mkEvent(name, p);
      dispatchChain(ev, chain, target);
      let prevented = ev.defaultPrevented;
      // What a browser does around the event that Blitz does not tell the page about.
      if (!prevented) {
        if (name === 'click') { if (afterClick(target, ev)) prevented = true; }
        else if (name === 'input' && target.nodeType === 1) {
          const t = target._tag === 'input' ? target.type : '';
          if (t === 'checkbox' || t === 'radio' || target._tag === 'select') dispatchChainFrom(target, new Event('change', { bubbles: true }));
          else if (isTextControl(target)) target._chg = true;
        } else if ((name === 'blur' || name === 'focusout') && target._chg) { target._chg = false; dispatchChainFrom(target, new Event('change', { bubbles: true })); }
        else if (name === 'keydown' && ev.key === 'Enter' && target._tag === 'input' && isTextControl(target)) {
          if (target._chg) { target._chg = false; dispatchChainFrom(target, new Event('change', { bubbles: true })); }
          const form = target.form;
          if (form) {
            const sev = new SubmitEvent('submit', { bubbles: true, cancelable: true, submitter: null });
            sev.isTrusted = true;
            dispatchChainFrom(form, sev);
            if (sev.defaultPrevented) prevented = true;
          }
        }
      }
      return (prevented ? 1 : 0) | (ev._stop ? 2 : 0);
    },
    fireTimer(id) {
      const t = timers.get(id);
      if (!t) return;
      // A one-shot leaves the table once it ran (not before): a cut task puts it back with the host (`afterCut`).
      try { t.f(...t.a); } catch (e) { reportError(e); }
      if (!t.repeat && timers.get(id) === t) timers.delete(id);
    },
    // The task was cut: the frame callbacks it was running are still to run (the host puts the DOM back and tries again).
    afterCut() {
      if (rafRun) { rafs = rafRun.concat(rafs); rafRun = null; }
    },
    fireRaf(ts) {
      const run = rafs; rafs = []; rafRun = run;
      for (const r of run) { try { r.f(ts); } catch (e) { reportError(e); } }
      rafRun = null;
      for (const m of mqls) { const now = m.matches; if (now !== m._last) { m._last = now; const ev = new Event('change'); ev.matches = now; ev.media = m.media; for (const f of m._l.slice()) { try { f.call(m, ev); } catch (e) { reportError(e); } } if (m.onchange) m.onchange(ev); } }
    },
    // A message of the scene (`html.post`).
    deliver(name, json) {
      let msg; try { msg = JSON.parse(json); } catch (_) { msg = null; }
      if (name === 'data') plData = msg;
      for (const f of (plListeners[name] || []).slice()) { try { f(msg); } catch (e) { reportError(e); } }
      if (name === 'theme') { for (const m of mqls) { const now = m.matches; if (now !== m._last) { m._last = now; const ev = new Event('change'); ev.matches = now; ev.media = m.media; for (const f of m._l.slice()) { try { f.call(m, ev); } catch (e) { reportError(e); } } } } }
      if (name === 'resume') { const ev = new Event('visibilitychange'); ev.target = document; runListeners(document, ev, 'bubble'); }
    },
    // At load: the inline handlers of the document's markup.
    scan() {
      scanInline(roots[0]);
      // Named access: an element with an id is a global of the page (`window.box`), unless the page makes the name its own.
      for (const el of document.querySelectorAll('[id]')) {
        const id = el.id;
        if (!id || id in g) continue;
        Object.defineProperty(g, id, { configurable: true, enumerable: false, get() { return document.getElementById(id); }, set(v) { Object.defineProperty(g, id, { value: v, writable: true, configurable: true, enumerable: true }); } });
      }
    },
    loaded() {
      readyState = 'interactive';
      let ev = new Event('readystatechange'); ev.target = document; runListeners(document, ev, 'bubble');
      ev = new Event('DOMContentLoaded', { bubbles: true }); ev.target = document; ev._path = [document, g]; runListeners(document, ev, 'bubble'); runListeners(g, ev, 'bubble');
      readyState = 'complete';
      ev = new Event('readystatechange'); ev.target = document; runListeners(document, ev, 'bubble');
      ev = new Event('load'); ev.target = g; ev._path = [g]; runListeners(g, ev, 'bubble');
    },
    // After a task: ResizeObserver / IntersectionObserver look at the layout once.
    afterTask() {
      if (!ros.size && !ios.size) { N.observing(false); return; }
      for (const o of [...ros]) { try { o._check(); } catch (e) { reportError(e); } }
      for (const o of [...ios]) { try { o._check(); } catch (e) { reportError(e); } }
    },
    // After an undo: the nodes that moved may be in the wrong wrapper table.
    reclass(ids) {
      for (const id of ids) { if (N.connected(id)) promote([id]); else demote([id]); }
    },
  };
  g.Window = Window;
  return api;
})(globalThis);
