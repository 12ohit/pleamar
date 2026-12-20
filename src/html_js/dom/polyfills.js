// What QuickJS-NG lacks of the web platform and a page (or Chart.js) takes for granted: a small `Intl`,
// TextEncoder/TextDecoder, URL/URLSearchParams, structuredClone. Plain JS, no access to the document.
(function (g) {
  'use strict';
  const N = g.__n;
  const def = (o, k, v) => Object.defineProperty(o, k, { value: v, writable: true, configurable: true, enumerable: false });

  // ================= Intl =================
  if (typeof g.Intl === 'undefined') {
    const L = {
      en: { dec: '.', grp: ',', minGrp: 1, months: ['January', 'February', 'March', 'April', 'May', 'June', 'July', 'August', 'September', 'October', 'November', 'December'], days: ['Sunday', 'Monday', 'Tuesday', 'Wednesday', 'Thursday', 'Friday', 'Saturday'], am: 'AM', pm: 'PM', h12: true },
      es: { dec: ',', grp: '.', minGrp: 2, months: ['enero', 'febrero', 'marzo', 'abril', 'mayo', 'junio', 'julio', 'agosto', 'septiembre', 'octubre', 'noviembre', 'diciembre'], days: ['domingo', 'lunes', 'martes', 'miércoles', 'jueves', 'viernes', 'sábado'], am: 'a. m.', pm: 'p. m.', h12: false },
      de: { dec: ',', grp: '.', minGrp: 1, months: ['Januar', 'Februar', 'März', 'April', 'Mai', 'Juni', 'Juli', 'August', 'September', 'Oktober', 'November', 'Dezember'], days: ['Sonntag', 'Montag', 'Dienstag', 'Mittwoch', 'Donnerstag', 'Freitag', 'Samstag'], am: 'AM', pm: 'PM', h12: false },
      fr: { dec: ',', grp: '\u202f', minGrp: 1, months: ['janvier', 'février', 'mars', 'avril', 'mai', 'juin', 'juillet', 'août', 'septembre', 'octobre', 'novembre', 'décembre'], days: ['dimanche', 'lundi', 'mardi', 'mercredi', 'jeudi', 'vendredi', 'samedi'], am: 'AM', pm: 'PM', h12: false },
      pt: { dec: ',', grp: '.', minGrp: 1, months: ['janeiro', 'fevereiro', 'março', 'abril', 'maio', 'junho', 'julho', 'agosto', 'setembro', 'outubro', 'novembro', 'dezembro'], days: ['domingo', 'segunda-feira', 'terça-feira', 'quarta-feira', 'quinta-feira', 'sexta-feira', 'sábado'], am: 'AM', pm: 'PM', h12: false },
      it: { dec: ',', grp: '.', minGrp: 2, months: ['gennaio', 'febbraio', 'marzo', 'aprile', 'maggio', 'giugno', 'luglio', 'agosto', 'settembre', 'ottobre', 'novembre', 'dicembre'], days: ['domenica', 'lunedì', 'martedì', 'mercoledì', 'giovedì', 'venerdì', 'sabato'], am: 'AM', pm: 'PM', h12: false },
    };
    const curSym = { USD: '$', EUR: '€', GBP: '£', JPY: '¥', CNY: 'CN¥', INR: '₹', KRW: '₩', MXN: 'MX$', BRL: 'R$', CAD: 'CA$', AUD: 'A$', CHF: 'CHF' };
    const curDigits = { JPY: 0, KRW: 0 };
    const pickLocale = (l) => { l = Array.isArray(l) ? l[0] : l; l = String(l || N.locale() || 'en-US'); return { tag: l, base: L[l.slice(0, 2).toLowerCase()] ? l.slice(0, 2).toLowerCase() : 'en' }; };
    const pad = (n, w) => String(n).padStart(w, '0');

    class NumberFormat {
      constructor(locales, o) {
        o = Object.assign({}, o);
        const loc = pickLocale(locales);
        this._loc = loc; this._o = o;
        this._style = o.style || 'decimal';
        const cd = this._style === 'currency' ? (curDigits[o.currency] ?? 2) : 0;
        let minF = o.minimumFractionDigits, maxF = o.maximumFractionDigits;
        const dMin = this._style === 'currency' ? cd : 0;
        const dMax = this._style === 'currency' ? cd : this._style === 'percent' ? 0 : 3;
        if (minF === undefined && maxF === undefined) { minF = dMin; maxF = dMax; }
        else if (minF === undefined) { minF = Math.min(dMin, maxF); }
        else if (maxF === undefined) { maxF = Math.max(dMax, minF); }
        if (minF > maxF) throw new RangeError('maximumFractionDigits value is out of range.');
        this._minF = minF; this._maxF = maxF;
        this._minI = o.minimumIntegerDigits || 1;
        this._maxSig = o.maximumSignificantDigits; this._minSig = o.minimumSignificantDigits;
        this._grp = o.useGrouping === undefined ? true : o.useGrouping !== false && o.useGrouping !== 'false';
        this._notation = o.notation || 'standard';
        this._sign = o.signDisplay || 'auto';
      }
      resolvedOptions() { return { locale: this._loc.tag, numberingSystem: 'latn', style: this._style, currency: this._o.currency, minimumIntegerDigits: this._minI, minimumFractionDigits: this._minF, maximumFractionDigits: this._maxF, useGrouping: this._grp ? 'auto' : false, notation: this._notation, signDisplay: this._sign, roundingMode: 'halfExpand' }; }
      _digits(x) {
        if (this._maxSig !== undefined || this._minSig !== undefined) {
          const maxS = this._maxSig || 21; if (x === 0) return '0';
          let s = Number(x.toPrecision(maxS)).toString(); if (/e/.test(s)) s = Number(s).toFixed(0);
          if (this._minSig) { const have = s.replace('.', '').replace(/^0+/, '').length; if (have < this._minSig) s += (s.includes('.') ? '' : '.') + '0'.repeat(this._minSig - have); }
          return s;
        }
        const f = Math.pow(10, this._maxF);
        let s = (Math.round((Math.abs(x) + Number.EPSILON * Math.abs(x)) * f) / f).toFixed(this._maxF);
        if (/e/.test(s)) s = Math.abs(x).toFixed(this._maxF);
        if (s.includes('.')) { let [i, fr] = s.split('.'); while (fr.length > this._minF && fr.endsWith('0')) fr = fr.slice(0, -1); s = fr.length ? i + '.' + fr : i; }
        return s;
      }
      _parts(v) {
        if (typeof v === 'bigint') v = Number(v);
        v = Number(v);
        const ld = L[this._loc.base];
        const parts = [];
        if (Number.isNaN(v)) return [{ type: 'nan', value: 'NaN' }];
        const neg = v < 0 || Object.is(v, -0);
        let x = Math.abs(v);
        if (this._style === 'percent') x *= 100;
        let suffix = '';
        if (this._notation === 'compact') {
          const u = [[1e12, 'T', ' billones'], [1e9, 'B', ' mil millones'], [1e6, 'M', ' M'], [1e3, 'K', ' mil']];
          for (const [lim, en, es] of u) if (x >= lim) { x = x / lim; suffix = this._loc.base === 'es' ? es : en; break; }
          if (this._maxF === 3 && this._o.maximumFractionDigits === undefined) { this._maxF = x < 100 && suffix ? 1 : 0; this._minF = 0; }
        }
        if (!Number.isFinite(x)) { parts.push({ type: 'infinity', value: '∞' }); }
        else {
          let s = this._digits(x);
          let [i, fr] = s.split('.');
          i = i.padStart(this._minI, '0');
          const showGrp = this._grp && i.length >= 3 + ld.minGrp;
          if (showGrp) { const gs = []; for (let k = i.length; k > 0; k -= 3) gs.unshift(i.slice(Math.max(0, k - 3), k)); gs.forEach((p, k) => { if (k) parts.push({ type: 'group', value: ld.grp }); parts.push({ type: 'integer', value: p }); }); }
          else parts.push({ type: 'integer', value: i });
          if (fr) { parts.push({ type: 'decimal', value: ld.dec }); parts.push({ type: 'fraction', value: fr }); }
          if (Number(s) === 0 && neg && this._sign === 'auto') { /* -0 shows its sign in browsers */ }
        }
        if (suffix) parts.push({ type: 'compact', value: suffix });
        const isZero = parts.every((p) => p.type !== 'integer' || /^0+$/.test(p.value)) && !parts.some((p) => p.type === 'fraction' && /[1-9]/.test(p.value));
        let sign = '';
        if (this._sign === 'never') sign = '';
        else if (neg && !(isZero && this._sign === 'auto' && false)) sign = isZero && this._sign !== 'negative' && !Object.is(v, -0) ? '' : '-';
        if (this._sign === 'always' || (this._sign === 'exceptZero' && !isZero)) sign = neg ? '-' : '+';
        if (neg && isZero && this._sign === 'exceptZero') sign = '';
        const out = [];
        if (sign) out.push({ type: sign === '-' ? 'minusSign' : 'plusSign', value: sign });
        if (this._style === 'currency') {
          const code = this._o.currency;
          if (!code) throw new TypeError('Currency code is required with currency style.');
          const disp = this._o.currencyDisplay;
          const sym = disp === 'code' ? code : disp === 'name' ? code : (curSym[code] || code);
          const after = ld === L.es || ld === L.de || ld === L.fr || ld === L.it || ld === L.pt;
          if (after && this._loc.base !== 'pt') { out.push(...parts); out.push({ type: 'literal', value: '\u00a0' }); out.push({ type: 'currency', value: sym }); }
          else { out.push({ type: 'currency', value: sym }); if (/^[A-Z]{3}$/.test(sym)) out.push({ type: 'literal', value: '\u00a0' }); out.push(...parts); }
        } else if (this._style === 'percent') {
          out.push(...parts);
          if (this._loc.base !== 'en') out.push({ type: 'literal', value: '\u00a0' });
          out.push({ type: 'percentSign', value: '%' });
        } else if (this._style === 'unit') {
          out.push(...parts); const u = { kilometer: 'km', meter: 'm', second: 's', minute: 'min', hour: 'h', celsius: '°C', percent: '%', byte: 'byte', kilobyte: 'kB', megabyte: 'MB', gigabyte: 'GB', liter: 'L', kilogram: 'kg', gram: 'g' }[this._o.unit] || this._o.unit;
          out.push({ type: 'literal', value: ' ' }, { type: 'unit', value: u });
        } else out.push(...parts);
        return out;
      }
      format(v) { return this._parts(v).map((p) => p.value).join(''); }
      formatToParts(v) { return this._parts(v); }
      formatRange(a, b) { return this.format(a) + '–' + this.format(b); }
      static supportedLocalesOf(l) { return Array.isArray(l) ? l : l ? [l] : []; }
    }

    const wk = (loc, i, short) => { const n = L[loc.base].days[i]; return short ? n.slice(0, 3) : n; };
    const mn = (loc, i, short) => { const n = L[loc.base].months[i]; return short ? (n.length > 4 ? n.slice(0, 3) : n) : n; };
    class DateTimeFormat {
      constructor(locales, o) {
        this._loc = pickLocale(locales);
        o = Object.assign({}, o);
        if (o.dateStyle || o.timeStyle) {
          const ds = o.dateStyle, ts = o.timeStyle;
          if (ds === 'full') Object.assign(o, { weekday: 'long', year: 'numeric', month: 'long', day: 'numeric' });
          else if (ds === 'long') Object.assign(o, { year: 'numeric', month: 'long', day: 'numeric' });
          else if (ds === 'medium') Object.assign(o, { year: 'numeric', month: 'short', day: 'numeric' });
          else if (ds === 'short') Object.assign(o, { year: '2-digit', month: 'numeric', day: 'numeric' });
          if (ts) Object.assign(o, { hour: 'numeric', minute: '2-digit' }, ts === 'short' ? {} : { second: '2-digit' });
        }
        const any = o.weekday || o.year || o.month || o.day || o.hour || o.minute || o.second;
        this._defaultDate = false;
        if (!any) { Object.assign(o, { year: 'numeric', month: 'numeric', day: 'numeric' }); this._defaultDate = true; }
        this._o = o;
        this._utc = o.timeZone && /^(utc|gmt|etc\/utc)$/i.test(o.timeZone);
      }
      resolvedOptions() { return Object.assign({ locale: this._loc.tag, calendar: 'gregory', numberingSystem: 'latn', timeZone: this._utc ? 'UTC' : (g.process && g.process.env && g.process.env.TZ) || 'UTC' }, this._o); }
      _p(d) {
        d = d === undefined ? new Date() : new Date(d);
        if (Number.isNaN(d.getTime())) throw new RangeError('Invalid time value');
        const u = this._utc;
        return { Y: u ? d.getUTCFullYear() : d.getFullYear(), M: u ? d.getUTCMonth() : d.getMonth(), D: u ? d.getUTCDate() : d.getDate(), W: u ? d.getUTCDay() : d.getDay(), h: u ? d.getUTCHours() : d.getHours(), m: u ? d.getUTCMinutes() : d.getMinutes(), s: u ? d.getUTCSeconds() : d.getSeconds(), ms: u ? d.getUTCMilliseconds() : d.getMilliseconds() };
      }
      formatToParts(date) {
        const o = this._o; const p = this._p(date); const b = this._loc.base; const ld = L[b];
        const parts = []; const lit = (v) => parts.push({ type: 'literal', value: v });
        const textMonth = o.month === 'long' || o.month === 'short' || o.month === 'narrow';
        const wd = o.weekday ? (o.weekday === 'long' ? wk(this._loc, p.W) : wk(this._loc, p.W, true)) : null;
        const yr = o.year ? (o.year === '2-digit' ? pad(p.Y % 100, 2) : String(p.Y)) : null;
        const dy = o.day ? (o.day === '2-digit' ? pad(p.D, 2) : String(p.D)) : null;
        const mo = o.month ? (textMonth ? (o.month === 'narrow' ? mn(this._loc, p.M).slice(0, 1).toUpperCase() : mn(this._loc, p.M, o.month === 'short')) : (o.month === '2-digit' ? pad(p.M + 1, 2) : String(p.M + 1))) : null;
        const push = (type, v) => parts.push({ type, value: v });
        if (o.year || o.month || o.day || o.weekday) {
          if (textMonth) {
            if (b === 'en') { if (wd) { push('weekday', wd); lit(', '); } push('month', mo); if (dy) { lit(' '); push('day', dy); } if (yr) { lit(dy ? ', ' : ' '); push('year', yr); } }
            else if (b === 'de') { if (wd) { push('weekday', wd); lit(', '); } if (dy) { push('day', dy); lit('. '); } push('month', mo); if (yr) { lit(' '); push('year', yr); } }
            else { if (wd) { push('weekday', wd); lit(b === 'fr' ? ' ' : ', '); } if (dy) { push('day', dy); lit(b === 'fr' || b === 'it' ? ' ' : ' de '); } push('month', mo); if (yr) { lit(b === 'fr' || b === 'it' ? ' ' : ' de '); push('year', yr); } }
          } else {
            if (wd) { push('weekday', wd); lit(', '); }
            const sep = b === 'de' ? '.' : b === 'en' ? '/' : '/';
            const seq = b === 'en' ? [['month', mo], ['day', dy], ['year', yr]] : [['day', dy], ['month', mo], ['year', yr]];
            let first = true;
            for (const [t, v] of seq) if (v !== null) { if (!first) lit(sep); push(t, v); first = false; }
          }
        }
        if (o.hour !== undefined || o.minute !== undefined || o.second !== undefined) {
          if (parts.length) lit(b === 'en' || b === 'es' ? ', ' : ' ');
          const h12 = o.hour12 !== undefined ? o.hour12 : o.hourCycle ? /h1[12]/.test(o.hourCycle) : ld.h12;
          let h = p.h; let ap = null;
          if (h12) { ap = h >= 12 ? ld.pm : ld.am; h = h % 12; if (h === 0) h = 12; }
          if (o.hour) push('hour', o.hour === '2-digit' || (!h12 && (o.minute || o.second)) ? pad(h, 2) : String(h));
          if (o.minute) { if (o.hour) lit(':'); push('minute', o.hour || o.minute === '2-digit' ? pad(p.m, 2) : String(p.m)); }
          if (o.second) { if (o.hour || o.minute) lit(':'); push('second', o.hour || o.minute || o.second === '2-digit' ? pad(p.s, 2) : String(p.s)); }
          if (o.fractionalSecondDigits) { lit('.'); push('fractionalSecond', pad(p.ms, 3).slice(0, o.fractionalSecondDigits)); }
          if (ap && o.hour) { lit(' '); push('dayPeriod', ap); }
        }
        if (o.timeZoneName) { lit(' '); push('timeZoneName', this._utc ? 'UTC' : 'GMT'); }
        return parts;
      }
      format(d) { return this.formatToParts(d).map((p) => p.value).join(''); }
      formatRange(a, b) { return this.format(a) + ' – ' + this.format(b); }
      static supportedLocalesOf(l) { return Array.isArray(l) ? l : l ? [l] : []; }
    }

    class PluralRules {
      constructor(locales, o) { this._loc = pickLocale(locales); this._type = (o && o.type) || 'cardinal'; }
      select(n) {
        n = Number(n); const b = this._loc.base; const i = Math.abs(n);
        if (this._type === 'ordinal') { if (b !== 'en') return 'other'; const m10 = i % 10, m100 = i % 100; if (m10 === 1 && m100 !== 11) return 'one'; if (m10 === 2 && m100 !== 12) return 'two'; if (m10 === 3 && m100 !== 13) return 'few'; return 'other'; }
        if (b === 'fr' || b === 'pt') return i >= 0 && i < 2 ? 'one' : 'other';
        if (b === 'es' || b === 'it') return i === 1 ? 'one' : (i !== 0 && i % 1000000 === 0 ? 'many' : 'other');
        return i === 1 && Number.isInteger(i) ? 'one' : 'other';
      }
      resolvedOptions() { return { locale: this._loc.tag, type: this._type }; }
      static supportedLocalesOf(l) { return Array.isArray(l) ? l : l ? [l] : []; }
    }

    class RelativeTimeFormat {
      constructor(locales, o) { this._loc = pickLocale(locales); this._numeric = (o && o.numeric) || 'always'; }
      format(v, unit) {
        unit = String(unit).replace(/s$/, ''); v = Number(v); const b = this._loc.base;
        const auto = { en: { day: { '-1': 'yesterday', 0: 'today', 1: 'tomorrow' }, year: { '-1': 'last year', 0: 'this year', 1: 'next year' }, month: { '-1': 'last month', 0: 'this month', 1: 'next month' }, week: { '-1': 'last week', 0: 'this week', 1: 'next week' }, second: { 0: 'now' } }, es: { day: { '-1': 'ayer', 0: 'hoy', 1: 'mañana' }, year: { '-1': 'el año pasado', 0: 'este año', 1: 'el próximo año' }, month: { '-1': 'el mes pasado', 0: 'este mes', 1: 'el próximo mes' }, week: { '-1': 'la semana pasada', 0: 'esta semana', 1: 'la próxima semana' }, second: { 0: 'ahora' } } };
        const t = auto[b] || auto.en;
        if (this._numeric === 'auto' && t[unit] && t[unit][v] !== undefined) return t[unit][v];
        const a = Math.abs(v);
        if (b === 'es') { const nm = { second: 'segundo', minute: 'minuto', hour: 'hora', day: 'día', week: 'semana', month: 'mes', year: 'año' }[unit] || unit; const pl = a === 1 ? nm : (nm === 'mes' ? 'meses' : nm + 's'); return v < 0 || Object.is(v, -0) ? 'hace ' + a + ' ' + pl : 'dentro de ' + a + ' ' + pl; }
        const pl = a === 1 ? unit : unit + 's';
        return v < 0 || Object.is(v, -0) ? a + ' ' + pl + ' ago' : 'in ' + a + ' ' + pl;
      }
    }
    class ListFormat {
      constructor(locales, o) { this._loc = pickLocale(locales); this._o = o || {}; }
      format(list) {
        const a = Array.from(list); const b = this._loc.base; const word = this._o.type === 'disjunction' ? (b === 'es' ? 'o' : 'or') : (b === 'es' ? 'y' : 'and');
        if (a.length <= 1) return a.join(''); if (a.length === 2) return a[0] + ' ' + word + ' ' + a[1];
        return a.slice(0, -1).join(', ') + (b === 'en' ? ', ' : ' ') + word + ' ' + a[a.length - 1];
      }
    }
    class Collator {
      constructor(locales, o) { this._o = o || {}; this._loc = pickLocale(locales); this.compare = this.compare.bind(this); }
      compare(a, b) {
        a = String(a); b = String(b);
        const sens = this._o.sensitivity;
        const norm = (s) => { if (sens === 'base') return s.normalize('NFD').replace(/[\u0300-\u036f]/g, '').toLowerCase(); if (sens === 'accent') return s.toLowerCase(); return s; };
        a = norm(a); b = norm(b);
        if (this._o.numeric) { const re = /(\d+)|(\D+)/g; const pa = a.match(re) || [], pb = b.match(re) || []; for (let i = 0; i < Math.min(pa.length, pb.length); i++) { const x = pa[i], y = pb[i]; if (/^\d/.test(x) && /^\d/.test(y)) { if (+x !== +y) return +x < +y ? -1 : 1; } else { const c = x.localeCompare(y); if (c) return c < 0 ? -1 : 1; } } return pa.length === pb.length ? 0 : pa.length < pb.length ? -1 : 1; }
        const c = a.localeCompare(b); return c < 0 ? -1 : c > 0 ? 1 : 0;
      }
      resolvedOptions() { return Object.assign({ locale: this._loc.tag, usage: 'sort', sensitivity: 'variant' }, this._o); }
    }
    class Segmenter {
      constructor(l, o) { this._g = (o && o.granularity) || 'grapheme'; }
      segment(s) {
        s = String(s); const out = [];
        if (this._g === 'word') { const re = /[\p{L}\p{N}_']+|\s+|[^\p{L}\p{N}_'\s]/gu; let m; while ((m = re.exec(s))) out.push({ segment: m[0], index: m.index, input: s, isWordLike: /[\p{L}\p{N}]/u.test(m[0]) }); }
        else if (this._g === 'sentence') { const re = /[^.!?]+[.!?]*\s*/g; let m; while ((m = re.exec(s))) out.push({ segment: m[0], index: m.index, input: s }); }
        else { let i = 0; for (const ch of s) { out.push({ segment: ch, index: i, input: s }); i += ch.length; } }
        return { [Symbol.iterator]: () => out[Symbol.iterator](), containing: (i) => out.find((x) => i >= x.index && i < x.index + x.segment.length) };
      }
    }
    class DisplayNames { constructor(l, o) { this._o = o || {}; } of(c) { return c; } }
    class Locale { constructor(t) { this.baseName = String(t); const [l, r] = String(t).split('-'); this.language = l; this.region = r; } toString() { return this.baseName; } }
    g.Intl = { NumberFormat, DateTimeFormat, PluralRules, RelativeTimeFormat, ListFormat, Collator, Segmenter, DisplayNames, Locale, getCanonicalLocales: (l) => (Array.isArray(l) ? l : l ? [l] : []), supportedValuesOf: () => [] };
    // NumberFormat and DateTimeFormat can be called without `new`
    for (const k of ['NumberFormat', 'DateTimeFormat', 'Collator']) { const C = g.Intl[k]; const F = function (...a) { return new C(...a); }; F.prototype = C.prototype; F.supportedLocalesOf = C.supportedLocalesOf; Object.defineProperty(F, 'name', { value: k }); g.Intl[k] = F; }

    const nf = (l, o) => new g.Intl.NumberFormat(l, o);
    def(Number.prototype, 'toLocaleString', function (l, o) { return nf(l, o).format(this.valueOf()); });
    def(BigInt.prototype, 'toLocaleString', function (l, o) { return nf(l, o).format(Number(this)); });
    def(Date.prototype, 'toLocaleDateString', function (l, o) { return new g.Intl.DateTimeFormat(l, Object.assign({}, o, o && (o.dateStyle || o.year || o.month || o.day || o.weekday) ? {} : { year: 'numeric', month: 'numeric', day: 'numeric' })).format(this); });
    def(Date.prototype, 'toLocaleTimeString', function (l, o) { return new g.Intl.DateTimeFormat(l, Object.assign({}, o && (o.timeStyle || o.hour || o.minute || o.second) ? o : Object.assign({}, o, { hour: 'numeric', minute: '2-digit', second: '2-digit' }))).format(this); });
    def(Date.prototype, 'toLocaleString', function (l, o) { return new g.Intl.DateTimeFormat(l, Object.assign({}, o && (o.dateStyle || o.timeStyle || o.hour || o.year || o.month || o.day || o.weekday) ? o : Object.assign({}, o, { year: 'numeric', month: 'numeric', day: 'numeric', hour: 'numeric', minute: '2-digit', second: '2-digit' }))).format(this); });
  }

  // ================= TextEncoder / TextDecoder =================
  if (typeof g.TextEncoder === 'undefined') {
    g.TextEncoder = class TextEncoder {
      get encoding() { return 'utf-8'; }
      encode(s) {
        s = String(s === undefined ? '' : s); const out = [];
        for (let i = 0; i < s.length; i++) {
          let c = s.codePointAt(i); if (c > 0xffff) i++;
          if (c >= 0xd800 && c <= 0xdfff) c = 0xfffd;
          if (c < 0x80) out.push(c); else if (c < 0x800) out.push(0xc0 | (c >> 6), 0x80 | (c & 63)); else if (c < 0x10000) out.push(0xe0 | (c >> 12), 0x80 | ((c >> 6) & 63), 0x80 | (c & 63)); else out.push(0xf0 | (c >> 18), 0x80 | ((c >> 12) & 63), 0x80 | ((c >> 6) & 63), 0x80 | (c & 63));
        }
        return new Uint8Array(out);
      }
      encodeInto(s, dest) { const b = this.encode(s); const n = Math.min(b.length, dest.length); dest.set(b.subarray(0, n)); return { read: s.length, written: n }; }
    };
    g.TextDecoder = class TextDecoder {
      constructor(label, o) { this._enc = String(label || 'utf-8').toLowerCase(); this._fatal = !!(o && o.fatal); this._ignoreBOM = !!(o && o.ignoreBOM); if (!/^(utf-?8|utf-?16le|latin1|iso-8859-1|ascii|us-ascii|windows-1252)$/.test(this._enc)) throw new RangeError("The encoding label provided ('" + label + "') is invalid."); }
      get encoding() { return this._enc.replace('utf8', 'utf-8'); }
      get fatal() { return this._fatal; }
      get ignoreBOM() { return this._ignoreBOM; }
      decode(buf) {
        if (buf === undefined) return '';
        const b = buf instanceof ArrayBuffer ? new Uint8Array(buf) : new Uint8Array(buf.buffer, buf.byteOffset, buf.byteLength);
        if (/^(latin1|iso-8859-1|ascii|us-ascii|windows-1252)$/.test(this._enc)) { let s = ''; for (let i = 0; i < b.length; i++) s += String.fromCharCode(b[i]); return s; }
        if (/utf-?16le/.test(this._enc)) { let s = ''; for (let i = 0; i + 1 < b.length; i += 2) s += String.fromCharCode(b[i] | (b[i + 1] << 8)); return s; }
        let s = ''; let i = 0;
        if (!this._ignoreBOM && b[0] === 0xef && b[1] === 0xbb && b[2] === 0xbf) i = 3;
        while (i < b.length) {
          const c = b[i++];
          if (c < 0x80) s += String.fromCharCode(c);
          else {
            const n = c >= 0xf0 ? 3 : c >= 0xe0 ? 2 : c >= 0xc0 ? 1 : -1;
            if (n < 0 || i + n > b.length) { if (this._fatal) throw new TypeError('The encoded data was not valid for encoding utf-8'); s += '\ufffd'; continue; }
            let cp = c & (0x3f >> n);
            let ok = true; for (let k = 0; k < n; k++) { const x = b[i + k]; if ((x & 0xc0) !== 0x80) { ok = false; break; } cp = (cp << 6) | (x & 63); }
            if (!ok) { if (this._fatal) throw new TypeError('The encoded data was not valid for encoding utf-8'); s += '\ufffd'; continue; }
            i += n; s += String.fromCodePoint(cp);
          }
        }
        return s;
      }
    };
  }

  // ================= URL / URLSearchParams =================
  if (typeof g.URL === 'undefined') {
    const enc = (s) => encodeURIComponent(s).replace(/%20/g, '+').replace(/[!'()~]/g, (c) => '%' + c.charCodeAt(0).toString(16).toUpperCase());
    const dec = (s) => { try { return decodeURIComponent(s.replace(/\+/g, ' ')); } catch (_) { return s; } };
    class URLSearchParams {
      constructor(init) {
        this._l = []; this._url = null;
        if (init == null) return;
        if (typeof init === 'string') { if (init[0] === '?') init = init.slice(1); for (const p of init.split('&')) { if (!p) continue; const i = p.indexOf('='); this._l.push([dec(i < 0 ? p : p.slice(0, i)), dec(i < 0 ? '' : p.slice(i + 1))]); } }
        else if (typeof init[Symbol.iterator] === 'function') for (const [k, v] of init) this._l.push([String(k), String(v)]);
        else for (const k of Object.keys(init)) this._l.push([k, String(init[k])]);
      }
      _upd() { if (this._url) this._url._search = this._l.length ? '?' + this.toString() : ''; }
      get size() { return this._l.length; }
      append(k, v) { this._l.push([String(k), String(v)]); this._upd(); }
      delete(k) { this._l = this._l.filter((e) => e[0] !== k); this._upd(); }
      get(k) { const e = this._l.find((x) => x[0] === k); return e ? e[1] : null; }
      getAll(k) { return this._l.filter((x) => x[0] === k).map((x) => x[1]); }
      has(k) { return this._l.some((x) => x[0] === k); }
      set(k, v) { k = String(k); const i = this._l.findIndex((e) => e[0] === k); if (i < 0) this._l.push([k, String(v)]); else { this._l[i][1] = String(v); this._l = this._l.filter((e, j) => e[0] !== k || j === i); } this._upd(); }
      sort() { this._l.sort((a, b) => (a[0] < b[0] ? -1 : a[0] > b[0] ? 1 : 0)); this._upd(); }
      forEach(f, t) { for (const [k, v] of this._l) f.call(t, v, k, this); }
      entries() { return this._l.map((e) => [e[0], e[1]])[Symbol.iterator](); }
      keys() { return this._l.map((e) => e[0])[Symbol.iterator](); }
      values() { return this._l.map((e) => e[1])[Symbol.iterator](); }
      [Symbol.iterator]() { return this.entries(); }
      toString() { return this._l.map(([k, v]) => enc(k) + '=' + enc(v)).join('&'); }
    }
    const SPECIAL = { 'http:': '80', 'https:': '443', 'ftp:': '21', 'ws:': '80', 'wss:': '443', 'file:': '' };
    const normPath = (p) => { const out = []; for (const seg of p.split('/')) { if (seg === '..') { if (out.length > 1) out.pop(); } else if (seg !== '.') out.push(seg); } let r = out.join('/'); if (/\/(\.\.?)$/.test(p)) r += '/'; return r; };
    class URL {
      constructor(url, base) {
        url = String(url).trim();
        let m = /^([a-zA-Z][a-zA-Z0-9+.-]*:)(.*)$/.exec(url);
        let b = null;
        if (!m) { if (base === undefined) throw new TypeError("Failed to construct 'URL': Invalid URL"); b = base instanceof URL ? base : new URL(String(base)); }
        let proto, user = '', pass = '', host = '', port = '', path = '', search = '', hash = '';
        const split = (rest) => { let h = ''; let s = ''; let i = rest.indexOf('#'); if (i >= 0) { h = rest.slice(i); rest = rest.slice(0, i); } i = rest.indexOf('?'); if (i >= 0) { s = rest.slice(i); rest = rest.slice(0, i); } return [rest, s, h]; };
        if (m) {
          proto = m[1].toLowerCase(); let rest = m[2];
          if (SPECIAL[proto] !== undefined && !rest.startsWith('//') && b === null) rest = '//' + rest.replace(/^\/*/, '');
          if (rest.startsWith('//')) {
            const [r, s, h] = split(rest.slice(2)); search = s; hash = h;
            let i = r.indexOf('/'); let auth = i < 0 ? r : r.slice(0, i); path = i < 0 ? '' : r.slice(i);
            const at = auth.lastIndexOf('@'); if (at >= 0) { const ui = auth.slice(0, at); auth = auth.slice(at + 1); const c = ui.indexOf(':'); user = c < 0 ? ui : ui.slice(0, c); pass = c < 0 ? '' : ui.slice(c + 1); }
            const pm = /^(.*?)(?::(\d*))?$/.exec(auth); host = (pm[1] || '').toLowerCase(); port = pm[2] || '';
            if (SPECIAL[proto] !== undefined && proto !== 'file:' && !host) throw new TypeError("Failed to construct 'URL': Invalid URL");
            if (port === SPECIAL[proto]) port = '';
            if (SPECIAL[proto] !== undefined && !path) path = '/';
            if (SPECIAL[proto] !== undefined) path = normPath(path);
          } else { const [r, s, h] = split(rest); path = r; search = s; hash = h; }
        } else {
          proto = b.protocol; user = b.username; pass = b.password; host = b.hostname; port = b.port;
          const [r, s, h] = split(url);
          if (url.startsWith('//')) return new URL(proto + url, undefined);
          if (r === '') { path = b.pathname; search = url.startsWith('?') || s ? s : b.search; hash = h; if (url.startsWith('#')) search = b.search; }
          else { path = r.startsWith('/') ? r : b.pathname.replace(/[^/]*$/, '') + r; path = normPath(path); search = s; hash = h; }
        }
        this._proto = proto; this._user = user; this._pass = pass; this._host = host; this._port = port; this._path = path; this._search = search === '?' ? '' : search; this._hash = hash === '#' ? '' : hash;
        this._sp = new URLSearchParams(this._search); this._sp._url = this;
      }
      static canParse(u, b) { try { new URL(u, b); return true; } catch (_) { return false; } }
      static parse(u, b) { try { return new URL(u, b); } catch (_) { return null; } }
      static createObjectURL() { throw new DOMException('URL.createObjectURL is not supported in pleamar', 'NotSupportedError'); }
      static revokeObjectURL() {}
      get protocol() { return this._proto; } set protocol(v) { this._proto = String(v).replace(/:?$/, ':'); }
      get username() { return this._user; } set username(v) { this._user = String(v); }
      get password() { return this._pass; } set password(v) { this._pass = String(v); }
      get hostname() { return this._host; } set hostname(v) { this._host = String(v).toLowerCase(); }
      get port() { return this._port; } set port(v) { this._port = String(v) === SPECIAL[this._proto] ? '' : String(v); }
      get host() { return this._host + (this._port ? ':' + this._port : ''); } set host(v) { const [h, p] = String(v).split(':'); this._host = h.toLowerCase(); this._port = p || ''; }
      get origin() { return SPECIAL[this._proto] !== undefined && this._proto !== 'file:' ? this._proto + '//' + this.host : 'null'; }
      get pathname() { return this._path; } set pathname(v) { v = String(v); this._path = v.startsWith('/') ? v : '/' + v; }
      get search() { return this._search; } set search(v) { v = String(v); this._search = v && v[0] !== '?' ? '?' + v : v === '?' ? '' : v; this._sp = new URLSearchParams(this._search); this._sp._url = this; }
      get hash() { return this._hash; } set hash(v) { v = String(v); this._hash = v && v[0] !== '#' ? '#' + v : v; }
      get searchParams() { return this._sp; }
      get href() { const auth = this._user ? this._user + (this._pass ? ':' + this._pass : '') + '@' : ''; const hasAuth = SPECIAL[this._proto] !== undefined || this._host; return this._proto + (hasAuth ? '//' + auth + this.host : '') + this._path + this._search + this._hash; }
      set href(v) { const u = new URL(v); Object.assign(this, u); this._sp._url = this; }
      toString() { return this.href; }
      toJSON() { return this.href; }
    }
    g.URL = URL; g.URLSearchParams = URLSearchParams;
  }

  // ================= structuredClone =================
  if (typeof g.structuredClone === 'undefined') {
    g.structuredClone = function structuredClone(v) {
      const seen = new Map();
      const fail = (what) => { throw new g.DOMException(what + ' could not be cloned.', 'DataCloneError'); };
      const walk = (x) => {
        if (x === null || typeof x !== 'object') { if (typeof x === 'function') fail('function'); if (typeof x === 'symbol') fail('Symbol()'); return x; }
        if (seen.has(x)) return seen.get(x);
        let r;
        if (x instanceof Date) r = new Date(x.getTime());
        else if (x instanceof RegExp) r = new RegExp(x.source, x.flags);
        else if (x instanceof Map) { r = new Map(); seen.set(x, r); for (const [k, val] of x) r.set(walk(k), walk(val)); return r; }
        else if (x instanceof Set) { r = new Set(); seen.set(x, r); for (const k of x) r.add(walk(k)); return r; }
        else if (x instanceof ArrayBuffer) r = x.slice(0);
        else if (ArrayBuffer.isView(x)) { const C = x.constructor; r = new C(x.buffer.slice(x.byteOffset, x.byteOffset + x.byteLength)); }
        else if (x instanceof Error) { r = new (g[x.name] || Error)(x.message); r.stack = x.stack; }
        else if (typeof g.Node === 'function' && x instanceof g.Node) fail('#<Node>');
        else if (Array.isArray(x)) { r = new Array(x.length); seen.set(x, r); for (let i = 0; i < x.length; i++) if (i in x) r[i] = walk(x[i]); return r; }
        else if (x instanceof Boolean || x instanceof Number || x instanceof String) r = Object(x.valueOf());
        else { r = {}; seen.set(x, r); for (const k of Object.keys(x)) r[k] = walk(x[k]); return r; }
        seen.set(x, r);
        return r;
      };
      return walk(v);
    };
  }
})(globalThis);
