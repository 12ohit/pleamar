// Canvas 2D for a live document: what the page sees (`CanvasRenderingContext2D`, gradients, patterns, `ImageData`,
// `Path2D`, `DOMMatrix`, `createImageBitmap`) over the primitives `__n.cv*` (canvas.rs), which keep the bitmap.
// Evaluated before the prelude (it keeps `__n` for itself and hands the prelude one function, `__cv.make(canvas)`).
(function (g) {
  'use strict';
  const N = g.__n;
  const DOMException = function (m, n) { const e = new Error(m); e.name = n || 'Error'; return e; };
  const num = (v) => { v = +v; return v; };
  const finite = (...a) => { for (let i = 0; i < a.length; i++) if (!Number.isFinite(a[i])) return false; return true; };
  const warned = new Set();
  const warnOnce = (key, msg) => { if (!warned.has(key)) { warned.add(key); N.log('warn', msg); } };

  // ---------- DOMMatrix (what getTransform() answers; a small one) ----------
  class DOMMatrix {
    constructor(init) {
      const a = Array.isArray(init) ? init : [1, 0, 0, 1, 0, 0];
      [this.a, this.b, this.c, this.d, this.e, this.f] = a;
      this.m11 = this.a; this.m12 = this.b; this.m21 = this.c; this.m22 = this.d; this.m41 = this.e; this.m42 = this.f;
      this.is2D = true; this.isIdentity = a[0] === 1 && a[1] === 0 && a[2] === 0 && a[3] === 1 && a[4] === 0 && a[5] === 0;
    }
    transformPoint(p) { p = p || {}; const x = p.x || 0, y = p.y || 0; return { x: this.a * x + this.c * y + this.e, y: this.b * x + this.d * y + this.f, z: 0, w: 1 }; }
    inverse() { const d = this.a * this.d - this.b * this.c; if (!d) return new DOMMatrix([NaN, NaN, NaN, NaN, NaN, NaN]); return new DOMMatrix([this.d / d, -this.b / d, -this.c / d, this.a / d, (this.c * this.f - this.d * this.e) / d, (this.b * this.e - this.a * this.f) / d]); }
    multiply(o) { return new DOMMatrix([this.a * o.a + this.c * o.b, this.b * o.a + this.d * o.b, this.a * o.c + this.c * o.d, this.b * o.c + this.d * o.d, this.a * o.e + this.c * o.f + this.e, this.b * o.e + this.d * o.f + this.f]); }
    translate(x, y) { return this.multiply(new DOMMatrix([1, 0, 0, 1, x || 0, y || 0])); }
    scale(x, y) { return this.multiply(new DOMMatrix([x, 0, 0, y === undefined ? x : y, 0, 0])); }
    rotate(deg) { const r = (deg || 0) * Math.PI / 180, c = Math.cos(r), s = Math.sin(r); return this.multiply(new DOMMatrix([c, s, -s, c, 0, 0])); }
    toString() { return 'matrix(' + [this.a, this.b, this.c, this.d, this.e, this.f].join(', ') + ')'; }
  }
  if (typeof g.DOMMatrix === 'undefined') { g.DOMMatrix = DOMMatrix; g.DOMMatrixReadOnly = DOMMatrix; }

  // ---------- ImageData ----------
  class ImageData {
    constructor(a, b, c, d) {
      let data, w, h;
      if (typeof a === 'number') { w = a >>> 0; h = b >>> 0; if (!w || !h) throw DOMException('The source width / height is zero or not a number.', 'IndexSizeError'); data = new Uint8ClampedArray(w * h * 4); }
      else {
        data = a; w = b >>> 0;
        if (!(data instanceof Uint8ClampedArray)) throw new TypeError('Failed to construct \'ImageData\': parameter 1 is not of type \'Uint8ClampedArray\'.');
        if (!w || data.length % (4 * w)) throw DOMException('The input data length is not a multiple of (4 * width).', 'InvalidStateError');
        h = c !== undefined ? c >>> 0 : data.length / 4 / w;
      }
      this.width = w; this.height = h; this.data = data; this.colorSpace = 'srgb';
    }
  }
  g.ImageData = ImageData;

  // ---------- gradients and patterns ----------
  class CanvasGradient {
    constructor(kind, coords) { this._k = kind; this._c = coords; this._s = []; }
    addColorStop(offset, colour) {
      offset = +offset;
      if (!(offset >= 0 && offset <= 1)) throw DOMException('The provided value is outside the range (0.0 to 1.0).', 'IndexSizeError');
      this._s.push([offset, String(colour)]);
    }
    _spec() { return JSON.stringify({ k: this._k, c: this._c, s: this._s }); }
  }
  class CanvasPattern { constructor(src, rep) { this._src = src; this._rep = rep || 'repeat'; } setTransform() { warnOnce('pattern-transform', 'CanvasPattern.setTransform is not supported in pleamar'); } }
  g.CanvasGradient = CanvasGradient;
  g.CanvasPattern = CanvasPattern;

  // ---------- Path2D: the calls recorded, played into the context's path when it is used ----------
  class Path2D {
    constructor(p) {
      this._o = [];
      if (p instanceof Path2D) this._o = p._o.slice();
      else if (typeof p === 'string') this._o.push(['addSvg', [], p]);
    }
    addPath(p) { for (const o of p._o) this._o.push(o); }
    closePath() { this._o.push(['closePath', []]); }
    moveTo(x, y) { this._o.push(['moveTo', [+x, +y]]); }
    lineTo(x, y) { this._o.push(['lineTo', [+x, +y]]); }
    bezierCurveTo(a, b, c, d, e, f) { this._o.push(['bezierCurveTo', [+a, +b, +c, +d, +e, +f]]); }
    quadraticCurveTo(a, b, c, d) { this._o.push(['quadraticCurveTo', [+a, +b, +c, +d]]); }
    arc(x, y, r, a0, a1, ccw) { this._o.push(['arc', [+x, +y, +r, +a0, +a1, ccw ? 1 : 0]]); }
    arcTo(a, b, c, d, r) { this._o.push(['arcTo', [+a, +b, +c, +d, +r]]); }
    ellipse(x, y, rx, ry, rot, a0, a1, ccw) { this._o.push(['ellipse', [+x, +y, +rx, +ry, +rot, +a0, +a1, ccw ? 1 : 0]]); }
    rect(x, y, w, h) { this._o.push(['rect', [+x, +y, +w, +h]]); }
    roundRect(x, y, w, h, r) { this._o.push(['roundRect', [+x, +y, +w, +h].concat(radii(r))]); }
  }
  g.Path2D = Path2D;

  // The four radii of `roundRect(…, r)` for a number, or a list of 1-4 numbers / `{x,y}` / DOMPoint-likes.
  function radii(r) {
    if (r === undefined) return [0, 0, 0, 0];
    const one = (v) => (typeof v === 'object' && v !== null ? +v.x || 0 : +v || 0);
    if (!Array.isArray(r)) { const v = one(r); return [v, v, v, v]; }
    const a = r.map(one);
    if (a.length === 1) return [a[0], a[0], a[0], a[0]];
    if (a.length === 2) return [a[0], a[1], a[0], a[1]];
    if (a.length === 3) return [a[0], a[1], a[2], a[1]];
    return [a[0], a[1], a[2], a[3]];
  }

  // What a `drawImage` / `createPattern` source is, as a primitive can take it.
  const isNode = (s) => s && typeof s === 'object' && s._id !== undefined && (s._tag === 'canvas' || s._tag === 'img');
  const bytesOf = (d) => new Uint8Array(d.data.buffer, d.data.byteOffset, d.data.byteLength);

  const FONT_DEFAULT = '10px sans-serif';
  // The properties the context keeps for itself (getters) and sends down (setters), with what a bad value leaves alone.
  const STR = { lineCap: 'butt', lineJoin: 'miter', font: FONT_DEFAULT, textAlign: 'start', textBaseline: 'alphabetic', globalCompositeOperation: 'source-over', direction: 'inherit', imageSmoothingQuality: 'low', fontKerning: 'auto', fontStretch: 'normal', fontVariantCaps: 'normal', textRendering: 'auto', wordSpacing: '0px', letterSpacing: '0px', filter: 'none', shadowColor: 'rgba(0, 0, 0, 0)' };
  const NUM = { lineWidth: 1, miterLimit: 10, globalAlpha: 1, lineDashOffset: 0, shadowBlur: 0, shadowOffsetX: 0, shadowOffsetY: 0 };

  class CanvasRenderingContext2D {
    constructor(canvas) {
      Object.defineProperty(this, '_cv', { value: canvas, writable: true });
      Object.defineProperty(this, '_id', { value: canvas._id, writable: true });
      Object.defineProperty(this, '_st', { value: null, writable: true });
      Object.defineProperty(this, '_stack', { value: [], writable: true });
      Object.defineProperty(this, '_dash', { value: [], writable: true });
      this._reset();
    }
    _reset() {
      this._st = Object.assign({ fillStyle: '#000000', strokeStyle: '#000000', imageSmoothingEnabled: true }, STR, NUM);
      this._stack = []; this._dash = [];
    }
    get canvas() { return this._cv; }
    getContextAttributes() { return { alpha: true, desynchronized: false, colorSpace: 'srgb', willReadFrequently: false }; }

    // --- state
    save() { this._stack.push([Object.assign({}, this._st), this._dash]); N.cv(this._id, 'save', [], ''); }
    restore() { const s = this._stack.pop(); if (s) { this._st = s[0]; this._dash = s[1]; } N.cv(this._id, 'restore', [], ''); }
    reset() { N.cv(this._id, 'reset', [], ''); this._reset(); }
    isContextLost() { return false; }

    // --- transform
    scale(x, y) { x = +x; y = +y; if (finite(x, y)) N.cv(this._id, 'scale', [x, y], ''); }
    rotate(a) { a = +a; if (finite(a)) N.cv(this._id, 'rotate', [a], ''); }
    translate(x, y) { x = +x; y = +y; if (finite(x, y)) N.cv(this._id, 'translate', [x, y], ''); }
    transform(a, b, c, d, e, f) { a = +a; b = +b; c = +c; d = +d; e = +e; f = +f; if (finite(a, b, c, d, e, f)) N.cv(this._id, 'transform', [a, b, c, d, e, f], ''); }
    setTransform(a, b, c, d, e, f) {
      if (a !== null && typeof a === 'object') { const m = a; a = m.a; b = m.b; c = m.c; d = m.d; e = m.e; f = m.f; }
      if (a === undefined) { N.cv(this._id, 'resetTransform', [], ''); return; }
      a = +a; b = +b; c = +c; d = +d; e = +e; f = +f;
      if (finite(a, b, c, d, e, f)) N.cv(this._id, 'setTransform', [a, b, c, d, e, f], '');
    }
    resetTransform() { N.cv(this._id, 'resetTransform', [], ''); }
    getTransform() { return new DOMMatrix(N.cvTransform(this._id)); }

    // --- rects
    clearRect(x, y, w, h) { x = +x; y = +y; w = +w; h = +h; if (finite(x, y, w, h)) N.cv(this._id, 'clearRect', [x, y, w, h], ''); }
    fillRect(x, y, w, h) { x = +x; y = +y; w = +w; h = +h; if (finite(x, y, w, h)) N.cv(this._id, 'fillRect', [x, y, w, h], ''); }
    strokeRect(x, y, w, h) { x = +x; y = +y; w = +w; h = +h; if (finite(x, y, w, h)) N.cv(this._id, 'strokeRect', [x, y, w, h], ''); }

    // --- path
    beginPath() { N.cv(this._id, 'beginPath', [], ''); }
    closePath() { N.cv(this._id, 'closePath', [], ''); }
    moveTo(x, y) { N.cv(this._id, 'moveTo', [+x, +y], ''); }
    lineTo(x, y) { N.cv(this._id, 'lineTo', [+x, +y], ''); }
    bezierCurveTo(a, b, c, d, e, f) { N.cv(this._id, 'bezierCurveTo', [+a, +b, +c, +d, +e, +f], ''); }
    quadraticCurveTo(a, b, c, d) { N.cv(this._id, 'quadraticCurveTo', [+a, +b, +c, +d], ''); }
    arc(x, y, r, a0, a1, ccw) {
      if (+r < 0) throw DOMException('The radius provided (' + r + ') is negative.', 'IndexSizeError');
      N.cv(this._id, 'arc', [+x, +y, +r, +a0, +a1, ccw ? 1 : 0], '');
    }
    arcTo(a, b, c, d, r) {
      if (+r < 0) throw DOMException('The radius provided (' + r + ') is negative.', 'IndexSizeError');
      N.cv(this._id, 'arcTo', [+a, +b, +c, +d, +r], '');
    }
    ellipse(x, y, rx, ry, rot, a0, a1, ccw) {
      if (+rx < 0 || +ry < 0) throw DOMException('The radius provided is negative.', 'IndexSizeError');
      N.cv(this._id, 'ellipse', [+x, +y, +rx, +ry, +rot, +a0, +a1, ccw ? 1 : 0], '');
    }
    rect(x, y, w, h) { N.cv(this._id, 'rect', [+x, +y, +w, +h], ''); }
    roundRect(x, y, w, h, r) { N.cv(this._id, 'roundRect', [+x, +y, +w, +h].concat(radii(r)), ''); }

    // A path argument (Path2D) is played as the current path for that call only.
    _with(path, fn) {
      if (path instanceof Path2D) {
        N.cv(this._id, 'savePath', [], '');
        for (const o of path._o) N.cv(this._id, o[0], o[1], o[2] || '');
        try { return fn(); } finally { N.cv(this._id, 'restorePath', [], ''); }
      }
      return fn();
    }
    fill(a, b) {
      const path = a instanceof Path2D ? a : undefined; const rule = (path ? b : a) === 'evenodd' ? 'evenodd' : 'nonzero';
      this._with(path, () => N.cv(this._id, 'fill', [], rule));
    }
    stroke(path) { this._with(path, () => N.cv(this._id, 'stroke', [], '')); }
    clip(a, b) {
      const path = a instanceof Path2D ? a : undefined; const rule = (path ? b : a) === 'evenodd' ? 'evenodd' : 'nonzero';
      this._with(path, () => N.cv(this._id, 'clip', [], rule));
    }
    isPointInPath(a, b, c, d) {
      if (a instanceof Path2D) return !!this._with(a, () => N.cv(this._id, 'isPointInPath', [+b, +c], ''));
      return !!N.cv(this._id, 'isPointInPath', [+a, +b], '');
    }
    isPointInStroke(a, b, c) {
      if (a instanceof Path2D) return !!this._with(a, () => N.cv(this._id, 'isPointInStroke', [+b, +c], ''));
      return !!N.cv(this._id, 'isPointInStroke', [+a, +b], '');
    }

    // --- line dash
    setLineDash(a) {
      a = Array.from(a || [], Number);
      if (a.some((v) => !Number.isFinite(v) || v < 0)) return;
      this._dash = a; N.cv(this._id, 'setLineDash', a, '');
    }
    getLineDash() { const d = this._dash.slice(); return d.length % 2 ? d.concat(d) : d; }

    // --- text
    fillText(t, x, y, mw) { x = +x; y = +y; if (finite(x, y)) N.cv(this._id, 'fillText', mw === undefined ? [x, y] : [x, y, +mw], String(t)); }
    strokeText(t, x, y, mw) { x = +x; y = +y; if (finite(x, y)) N.cv(this._id, 'strokeText', mw === undefined ? [x, y] : [x, y, +mw], String(t)); }
    measureText(t) {
      const m = N.cvMeasure(this._id, String(t));
      return { width: m[0], actualBoundingBoxAscent: m[1], actualBoundingBoxDescent: m[2], actualBoundingBoxLeft: m[3], actualBoundingBoxRight: m[4], fontBoundingBoxAscent: m[5], fontBoundingBoxDescent: m[6], emHeightAscent: m[5], emHeightDescent: m[6], alphabeticBaseline: 0, hangingBaseline: m[5] * 0.8, ideographicBaseline: -m[6] };
    }

    // --- gradients, patterns
    createLinearGradient(x0, y0, x1, y1) { return new CanvasGradient('linear', [+x0, +y0, +x1, +y1]); }
    createRadialGradient(x0, y0, r0, x1, y1, r1) { return new CanvasGradient('radial', [+x0, +y0, +r0, +x1, +y1, +r1]); }
    createConicGradient(a, x, y) { return new CanvasGradient('conic', [+a, +x, +y]); }
    createPattern(img, rep) {
      if (img === null || (!isNode(img) && !(img instanceof ImageData) && !(img instanceof ImageBitmap))) return null;
      return new CanvasPattern(img, rep === null || rep === undefined ? 'repeat' : String(rep));
    }
    _paint(fill, v) {
      if (v instanceof CanvasGradient) return N.cvGradient(this._id, fill, v._spec());
      if (v instanceof CanvasPattern) {
        const s = v._src;
        if (isNode(s)) return N.cvPatternNode(this._id, fill, s._id, v._rep);
        const d = s instanceof ImageBitmap ? s._d : s;
        return N.cvPatternData(this._id, fill, bytesOf(d), d.width, d.height, v._rep);
      }
      return false;
    }

    // --- images
    drawImage(img, a, b, c, d, e, f, h, i) {
      const n = arguments.length;
      let r;
      if (n === 3) r = [0, 0, 0, 0, +a, +b, 0, 0];
      else if (n === 5) r = [0, 0, 0, 0, +a, +b, +c, +d];
      else if (n === 9) r = [+a, +b, +c, +d, +e, +f, +h, +i];
      else throw new TypeError("Failed to execute 'drawImage' on 'CanvasRenderingContext2D': Valid arities are: [3, 5, 9], but " + n + ' arguments provided.');
      if (!r.every(Number.isFinite)) return;
      if (isNode(img)) { N.cvDrawNode(this._id, img._id, r); return; }
      const d2 = img instanceof ImageBitmap ? img._d : img instanceof ImageData ? img : null;
      if (d2) { N.cvDrawData(this._id, bytesOf(d2), d2.width, d2.height, r); return; }
      throw new TypeError("Failed to execute 'drawImage' on 'CanvasRenderingContext2D': The provided value is not of type '(CSSImageValue or HTMLImageElement or SVGImageElement or HTMLVideoElement or HTMLCanvasElement or ImageBitmap or OffscreenCanvas or VideoFrame)'.");
    }
    createImageData(a, b) {
      if (a instanceof ImageData) return new ImageData(a.width, a.height);
      return new ImageData(Math.abs(a), Math.abs(b));
    }
    getImageData(x, y, w, h) {
      x = Math.trunc(+x); y = Math.trunc(+y); w = Math.trunc(+w); h = Math.trunc(+h);
      if (!w || !h) throw DOMException('The source width / height is 0.', 'IndexSizeError');
      if (w < 0) { x += w; w = -w; } if (h < 0) { y += h; h = -h; }
      return new ImageData(new Uint8ClampedArray(N.cvGet(this._id, x, y, w, h)), w, h);
    }
    putImageData(d, dx, dy, sx, sy, sw, sh) {
      dx = Math.trunc(+dx); dy = Math.trunc(+dy);
      if (sx === undefined) { N.cvPut(this._id, bytesOf(d), d.width, d.height, dx, dy); return; }
      sx = Math.trunc(sx); sy = Math.trunc(sy); sw = Math.trunc(sw); sh = Math.trunc(sh);
      if (sw < 0) { sx += sw; sw = -sw; } if (sh < 0) { sy += sh; sh = -sh; }
      sx = Math.max(0, sx); sy = Math.max(0, sy); sw = Math.min(sw, d.width - sx); sh = Math.min(sh, d.height - sy);
      if (sw <= 0 || sh <= 0) return;
      const out = new Uint8Array(sw * sh * 4);
      for (let row = 0; row < sh; row++) out.set(bytesOf(d).subarray(((sy + row) * d.width + sx) * 4, ((sy + row) * d.width + sx + sw) * 4), row * sw * 4);
      N.cvPut(this._id, out, sw, sh, dx + sx, dy + sy);
    }
    // Not supported: said with their names, not a silent nothing.
    drawFocusIfNeeded() {}
    scrollPathIntoView() {}
    drawImageFromRect() { throw DOMException('CanvasRenderingContext2D.drawImageFromRect is not supported in pleamar', 'NotSupportedError'); }
  }

  // The properties: a setter that sends down and keeps what was taken.
  const prop = (name, kind) => Object.defineProperty(CanvasRenderingContext2D.prototype, name, {
    get() { return this._st[name]; },
    set(v) {
      if (kind === 'num') { v = +v; if (!Number.isFinite(v)) return; if (N.cvSet(this._id, name, v, '')) this._st[name] = v; }
      else { v = String(v); if (N.cvSet(this._id, name, 0, v)) this._st[name] = v; }
    },
    enumerable: true, configurable: true,
  });
  for (const k of Object.keys(NUM)) prop(k, 'num');
  for (const k of Object.keys(STR)) prop(k, 'str');
  for (const style of ['fillStyle', 'strokeStyle']) Object.defineProperty(CanvasRenderingContext2D.prototype, style, {
    get() { return this._st[style]; },
    set(v) {
      if (typeof v === 'object' && v !== null) { if (this._paint(style === 'fillStyle', v)) this._st[style] = v; return; }
      v = String(v);
      if (N.cvSet(this._id, style, 0, v)) this._st[style] = v;
    },
    enumerable: true, configurable: true,
  });
  Object.defineProperty(CanvasRenderingContext2D.prototype, 'imageSmoothingEnabled', {
    get() { return this._st.imageSmoothingEnabled; },
    set(v) { v = !!v; N.cvSet(this._id, 'imageSmoothingEnabled', v ? 1 : 0, ''); this._st.imageSmoothingEnabled = v; },
    enumerable: true, configurable: true,
  });
  g.CanvasRenderingContext2D = CanvasRenderingContext2D;

  // ---------- ImageBitmap ----------
  class ImageBitmap { constructor(d) { this._d = d; this.width = d.width; this.height = d.height; } close() { this._d = null; this.width = 0; this.height = 0; } }
  g.ImageBitmap = ImageBitmap;
  g.createImageBitmap = function (src) {
    return new Promise((resolve, reject) => {
      if (src instanceof ImageData) { resolve(new ImageBitmap(new ImageData(new Uint8ClampedArray(src.data), src.width, src.height))); return; }
      if (src instanceof ImageBitmap) { resolve(new ImageBitmap(src._d)); return; }
      if (isNode(src)) {
        const s = N.cvNodeSize(src._id);
        if (!s[0] || !s[1]) { reject(DOMException('The image source is not decoded.', 'InvalidStateError')); return; }
        resolve(new ImageBitmap(new ImageData(new Uint8ClampedArray(N.cvNodePixels(src._id)), s[0], s[1])));
        return;
      }
      reject(new TypeError('createImageBitmap: the source is not supported in pleamar'));
    });
  };

  // What the prelude's `HTMLCanvasElement` uses.
  g.__cv = {
    // The 2D context of a canvas element (one per element: asking again gives the same).
    get(el, type) {
      if (type !== '2d') {
        if (type === 'webgl' || type === 'webgl2' || type === 'experimental-webgl' || type === 'bitmaprenderer') warnOnce('ctx-' + type, 'canvas.getContext(\'' + type + '\') is not supported in pleamar (only \'2d\')');
        return null;
      }
      if (el._ctx2d) return el._ctx2d;
      if (!N.cvEnsure(el._id)) return null;
      return (el._ctx2d = new CanvasRenderingContext2D(el));
    },
    // `canvas.width = …` clears the canvas and starts the state again.
    reset(el) { if (el._ctx2d) el._ctx2d._reset(); },
    toDataURL(el, type, q) { return N.cvEnsure(el._id) ? N.cvToDataURL(el._id, type || 'image/png', q === undefined ? 0.92 : +q) : 'data:,'; },
    imgSize(el) { return N.imgSize(el._id); },
    // 0 still loading, 1 loaded, 2 it did not come (nothing in 3 s of the page's time).
    imgHold(el) { N.imgHold(el._id); },
    imgRelease(el) { N.imgRelease(el._id); },
    imgState(el, t0) { const s = N.imgState(el._id); return s === 1 ? 1 : (N.now() - t0 > 3000 ? 2 : 0); },
  };
})(globalThis);
