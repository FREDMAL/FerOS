// APIs da página escritas em JavaScript sobre os nativos do motor: fetch/Response/Headers/Request,
// XMLHttpRequest, URL/URLSearchParams, FormData e AbortController. Roda uma vez quando o motor nasce.
(function (g) {
  'use strict';
  const req = g.__fer_request;
  // C24 (N2): os cabeçalhos da página vão junto (`nome: valor` separados por U+001E); o net-svc filtra os proibidos
  const hdrs = (h) => Object.keys(h._h).filter((k) => k !== 'content-type').map((k) => k + ': ' + h._h[k]).join('\u001e');

  // ── URLSearchParams / URL ──
  const dec = (s) => { try { return decodeURIComponent(s.replace(/\+/g, ' ')); } catch (e) { return s; } };
  const enc = (s) => encodeURIComponent(s).replace(/%20/g, '+');
  class URLSearchParams {
    constructor(init) {
      this._l = [];
      if (init == null) return;
      if (init instanceof URLSearchParams) { this._l = init._l.map((p) => p.slice()); return; }
      if (typeof init === 'object') {
        if (Array.isArray(init)) { for (const p of init) this.append(p[0], p[1]); }
        else { for (const k of Object.keys(init)) this.append(k, init[k]); }
        return;
      }
      let s = String(init);
      if (s[0] === '?') s = s.slice(1);
      for (const part of s.split('&')) {
        if (!part) continue;
        const i = part.indexOf('=');
        if (i < 0) this._l.push([dec(part), '']); else this._l.push([dec(part.slice(0, i)), dec(part.slice(i + 1))]);
      }
    }
    append(k, v) { this._l.push([String(k), String(v)]); if (this._u) this._u._sync(); }
    delete(k) { k = String(k); this._l = this._l.filter((p) => p[0] !== k); if (this._u) this._u._sync(); }
    get(k) { k = String(k); const p = this._l.find((p) => p[0] === k); return p ? p[1] : null; }
    getAll(k) { k = String(k); return this._l.filter((p) => p[0] === k).map((p) => p[1]); }
    has(k) { k = String(k); return this._l.some((p) => p[0] === k); }
    set(k, v) {
      k = String(k); v = String(v);
      const i = this._l.findIndex((p) => p[0] === k);
      if (i < 0) this._l.push([k, v]); else { this._l[i][1] = v; this._l = this._l.filter((p, j) => j <= i || p[0] !== k); }
      if (this._u) this._u._sync();
    }
    sort() { this._l.sort((a, b) => (a[0] < b[0] ? -1 : a[0] > b[0] ? 1 : 0)); if (this._u) this._u._sync(); }
    forEach(f, t) { for (const p of this._l) f.call(t, p[1], p[0], this); }
    keys() { return this._l.map((p) => p[0])[Symbol.iterator](); }
    values() { return this._l.map((p) => p[1])[Symbol.iterator](); }
    entries() { return this._l.map((p) => [p[0], p[1]])[Symbol.iterator](); }
    [Symbol.iterator]() { return this.entries(); }
    get size() { return this._l.length; }
    toString() { return this._l.map((p) => enc(p[0]) + '=' + enc(p[1])).join('&'); }
  }
  class URL {
    constructor(u, base) {
      u = String(u);
      let abs = u;
      if (!/^[a-zA-Z][a-zA-Z0-9+.-]*:/.test(u)) {
        if (base === undefined) throw new TypeError('URL inválida: ' + u);
        abs = g.__fer_resolve(String(base instanceof URL ? base.href : base), u);
      }
      const m = /^([a-zA-Z][a-zA-Z0-9+.-]*:)(?:\/\/(?:([^:@/]*)(?::([^@/]*))?@)?([^:/?#]*)(?::(\d+))?)?([^?#]*)(\?[^#]*)?(#.*)?$/.exec(abs);
      if (!m) throw new TypeError('URL inválida: ' + u);
      this.protocol = m[1].toLowerCase(); this.username = m[2] || ''; this.password = m[3] || '';
      this.hostname = (m[4] || '').toLowerCase(); this.port = m[5] || '';
      this.pathname = m[6] || (this.hostname ? '/' : ''); this.hash = m[8] && m[8] !== '#' ? m[8] : '';
      this.searchParams = new URLSearchParams(m[7] || ''); this.searchParams._u = this; this._search = m[7] && m[7] !== '?' ? m[7] : '';
    }
    _sync() { const s = this.searchParams.toString(); this._search = s ? '?' + s : ''; }
    get search() { return this._search; }
    set search(v) { v = String(v); this.searchParams = new URLSearchParams(v); this.searchParams._u = this; this._sync(); }
    get host() { return this.hostname + (this.port ? ':' + this.port : ''); }
    get origin() { return this.protocol + '//' + this.host; }
    get href() { return this.protocol + (this.hostname || this.protocol === 'file:' ? '//' : '') + (this.username ? this.username + (this.password ? ':' + this.password : '') + '@' : '') + this.host + this.pathname + this.search + this.hash; }
    set href(v) { const n = new URL(v); Object.assign(this, n); this.searchParams._u = this; }
    toString() { return this.href; }
    toJSON() { return this.href; }
    static createObjectURL() { return 'blob:fer/0'; }
    static revokeObjectURL() {}
  }

  // ── FormData / AbortController ──
  class FormData {
    constructor(form) {
      this._l = [];
      if (form && form.elements) {
        for (const el of form.elements) {
          const n = el.name; if (!n || el.disabled) continue;
          const t = (el.type || '').toLowerCase();
          if ((t === 'checkbox' || t === 'radio') && !el.checked) continue;
          if (t === 'submit' || t === 'button' || t === 'reset' || t === 'file') continue;
          this._l.push([n, String(el.value)]);
        }
      }
    }
    append(k, v) { this._l.push([String(k), String(v)]); }
    set(k, v) { this.delete(k); this.append(k, v); }
    get(k) { const p = this._l.find((p) => p[0] === String(k)); return p ? p[1] : null; }
    getAll(k) { return this._l.filter((p) => p[0] === String(k)).map((p) => p[1]); }
    has(k) { return this._l.some((p) => p[0] === String(k)); }
    delete(k) { this._l = this._l.filter((p) => p[0] !== String(k)); }
    forEach(f, t) { for (const p of this._l) f.call(t, p[1], p[0], this); }
    entries() { return this._l.map((p) => [p[0], p[1]])[Symbol.iterator](); }
    [Symbol.iterator]() { return this.entries(); }
  }
  class AbortSignal {
    constructor() { this.aborted = false; this.reason = undefined; this.onabort = null; this._l = []; }
    addEventListener(t, f) { if (t === 'abort') this._l.push(f); }
    removeEventListener(t, f) { this._l = this._l.filter((x) => x !== f); }
    throwIfAborted() { if (this.aborted) throw this.reason; }
    static timeout() { return new AbortSignal(); }
  }
  class AbortController {
    constructor() { this.signal = new AbortSignal(); }
    abort(reason) {
      const s = this.signal; if (s.aborted) return;
      s.aborted = true; s.reason = reason === undefined ? new Error('AbortError') : reason;
      if (s.reason instanceof Error && s.reason.name === 'Error') s.reason.name = 'AbortError';
      const e = { type: 'abort', target: s };
      if (typeof s.onabort === 'function') s.onabort(e);
      for (const f of s._l.slice()) f(e);
    }
  }

  // ── fetch ──
  class Headers {
    constructor(init) {
      this._h = {};
      if (!init) return;
      if (init instanceof Headers) { Object.assign(this._h, init._h); return; }
      if (Array.isArray(init)) { for (const p of init) this.append(p[0], p[1]); return; }
      for (const k of Object.keys(init)) this.append(k, init[k]);
    }
    append(k, v) { k = String(k).toLowerCase(); this._h[k] = k in this._h ? this._h[k] + ', ' + v : String(v); }
    set(k, v) { this._h[String(k).toLowerCase()] = String(v); }
    get(k) { k = String(k).toLowerCase(); return k in this._h ? this._h[k] : null; }
    has(k) { return String(k).toLowerCase() in this._h; }
    delete(k) { delete this._h[String(k).toLowerCase()]; }
    forEach(f, t) { for (const k of Object.keys(this._h)) f.call(t, this._h[k], k, this); }
    keys() { return Object.keys(this._h)[Symbol.iterator](); }
    values() { return Object.keys(this._h).map((k) => this._h[k])[Symbol.iterator](); }
    entries() { return Object.keys(this._h).map((k) => [k, this._h[k]])[Symbol.iterator](); }
    [Symbol.iterator]() { return this.entries(); }
  }
  const STATUS = { 200: 'OK', 201: 'Created', 204: 'No Content', 301: 'Moved Permanently', 302: 'Found', 304: 'Not Modified', 400: 'Bad Request', 401: 'Unauthorized', 403: 'Forbidden', 404: 'Not Found', 500: 'Internal Server Error', 502: 'Bad Gateway', 503: 'Service Unavailable' };
  class Response {
    constructor(body, init) {
      init = init || {};
      this._b = body == null ? '' : String(body);
      this.status = init.status === undefined ? 200 : init.status;
      this.statusText = init.statusText !== undefined ? init.statusText : (STATUS[this.status] || '');
      this.ok = this.status >= 200 && this.status < 300;
      this.headers = init.headers instanceof Headers ? init.headers : new Headers(init.headers);
      this.url = init.url || ''; this.redirected = false; this.type = 'basic'; this.bodyUsed = false;
    }
    text() { if (this.bodyUsed) return Promise.reject(new TypeError('o corpo já foi lido')); this.bodyUsed = true; return Promise.resolve(this._b); }
    json() { return this.text().then((t) => JSON.parse(t)); }
    arrayBuffer() { return this.text().then((t) => new TextEncoder().encode(t).buffer); }
    bytes() { return this.text().then((t) => new TextEncoder().encode(t)); }
    blob() { return this.text().then((t) => ({ size: t.length, type: this.headers.get('content-type') || '', text: () => Promise.resolve(t) })); }
    formData() { return this.text().then((t) => { const f = new FormData(); new URLSearchParams(t).forEach((v, k) => f.append(k, v)); return f; }); }
    clone() { return new Response(this._b, { status: this.status, statusText: this.statusText, headers: new Headers(this.headers), url: this.url }); }
    static json(d, init) { const h = new Headers((init && init.headers) || {}); if (!h.has('content-type')) h.set('content-type', 'application/json'); return new Response(JSON.stringify(d), Object.assign({}, init, { headers: h })); }
    static error() { const r = new Response(null, { status: 0 }); r.type = 'error'; return r; }
  }
  class Request {
    constructor(input, init) {
      init = init || {};
      this.url = input instanceof Request ? input.url : String(input);
      this.method = String(init.method || (input instanceof Request ? input.method : 'GET')).toUpperCase();
      this.headers = new Headers(init.headers || (input instanceof Request ? input.headers : undefined));
      this.body = init.body !== undefined ? init.body : (input instanceof Request ? input.body : null);
      this.signal = init.signal || (input instanceof Request ? input.signal : undefined);
      this.credentials = init.credentials || 'same-origin'; this.mode = init.mode || 'cors';
    }
    clone() { return new Request(this); }
  }
  // corpo do pedido como texto + tipo padrão
  function body(b, h) {
    if (b == null) return '';
    if (typeof b === 'string') { if (!h.has('content-type')) h.set('content-type', 'text/plain;charset=UTF-8'); return b; }
    if (b instanceof URLSearchParams) { if (!h.has('content-type')) h.set('content-type', 'application/x-www-form-urlencoded;charset=UTF-8'); return b.toString(); }
    if (b instanceof FormData) { if (!h.has('content-type')) h.set('content-type', 'application/x-www-form-urlencoded;charset=UTF-8'); return new URLSearchParams(b._l).toString(); }
    if (typeof b === 'object' && typeof b.length === 'number') return new TextDecoder().decode(b);
    return String(b);
  }
  const abortErr = () => { const e = new Error('The operation was aborted.'); e.name = 'AbortError'; return e; };
  g.fetch = function fetch(input, init) {
    const r = new Request(input, init);
    if (r.signal && r.signal.aborted) return Promise.reject(abortErr());
    const text = body(r.body, r.headers);
    return new Promise((ok, fail) => {
      let done = false;
      if (r.signal) r.signal.addEventListener('abort', () => { if (!done) { done = true; fail(abortErr()); } });
      req(r.method, r.url, r.headers.get('content-type') || '', text, hdrs(r.headers)).then((x) => {
        if (done) return; done = true;
        ok(new Response(x[2], { status: x[0], headers: { 'content-type': x[1] }, url: x[4] }));
      }, (e) => { if (!done) { done = true; fail(e); } });
    });
  };

  // ── XMLHttpRequest ──
  class XMLHttpRequest {
    constructor() {
      this.readyState = 0; this.status = 0; this.statusText = ''; this.responseText = ''; this.response = '';
      this.responseType = ''; this.responseURL = ''; this.responseXML = null; this.timeout = 0; this.withCredentials = false;
      this._h = {}; this._l = {}; this._ct = '';
      this.upload = { addEventListener() {}, removeEventListener() {} };
    }
    open(m, u) { this._m = String(m || 'GET').toUpperCase(); this._u = String(u); this._sent = false; this._aborted = false; this.readyState = 1; this._fire('readystatechange'); }
    setRequestHeader(k, v) { this._h[String(k).toLowerCase()] = String(v); }
    getResponseHeader(k) { return String(k).toLowerCase() === 'content-type' && this._ct ? this._ct : null; }
    getAllResponseHeaders() { return this._ct ? 'content-type: ' + this._ct + '\r\n' : ''; }
    overrideMimeType() {}
    abort() { if (this.readyState === 0 || this.readyState === 4) return; this._aborted = true; this.readyState = 4; this.status = 0; this._fire('readystatechange'); this._fire('abort'); this._fire('loadend'); this.readyState = 0; }
    addEventListener(t, f) { (this._l[t] = this._l[t] || []).push(f); }
    removeEventListener(t, f) { const l = this._l[t]; if (l) { const i = l.indexOf(f); if (i >= 0) l.splice(i, 1); } }
    dispatchEvent(e) { this._fire(e.type); return true; }
    _fire(t) {
      const n = this.responseText.length;
      const e = { type: t, target: this, currentTarget: this, loaded: n, total: n, lengthComputable: true, preventDefault() {}, stopPropagation() {} };
      const h = this['on' + t];
      if (typeof h === 'function') h.call(this, e);
      for (const f of (this._l[t] || []).slice()) f.call(this, e);
    }
    send(b) {
      if (this.readyState !== 1 || this._sent) throw new Error('InvalidStateError: chame open() antes de send()');
      this._sent = true;
      const h = new Headers(this._h);
      const text = this._m === 'GET' || this._m === 'HEAD' ? '' : body(b, h);
      this._fire('loadstart');
      req(this._m, this._u, h.get('content-type') || '', text, hdrs(h)).then((x) => {
        if (this._aborted) return;
        this.status = x[0]; this.statusText = STATUS[x[0]] || ''; this._ct = x[1]; this.responseURL = x[4];
        this.readyState = 2; this._fire('readystatechange');
        this.responseText = x[2];
        this.readyState = 3; this._fire('readystatechange'); this._fire('progress');
        if (this.responseType === 'json') { try { this.response = JSON.parse(x[2]); } catch (e) { this.response = null; } }
        else if (this.responseType === 'arraybuffer') this.response = new TextEncoder().encode(x[2]).buffer;
        else this.response = x[2];
        this.readyState = 4; this._fire('readystatechange'); this._fire('load'); this._fire('loadend');
      }, () => {
        if (this._aborted) return;
        this.readyState = 4; this.status = 0; this._fire('readystatechange'); this._fire('error'); this._fire('loadend');
      });
    }
  }
  for (const [k, v] of [['UNSENT', 0], ['OPENED', 1], ['HEADERS_RECEIVED', 2], ['LOADING', 3], ['DONE', 4]]) { XMLHttpRequest[k] = v; XMLHttpRequest.prototype[k] = v; }

  Object.assign(g, { URL, URLSearchParams, FormData, AbortController, AbortSignal, Headers, Response, Request, XMLHttpRequest });

  // ── C31: módulos ES ──
  // Cada módulo é baixado uma vez (`fetchOne`); o grafo é percorrido com um "já vi" próprio, então um ciclo
  // (A importa B, B importa A) não espera por ele mesmo. Depois de tudo baixado, `__fer_module_eval` liga e roda.
  const parsed = new Map();
  const fetchOne = (url, src) => {
    let p = parsed.get(url);
    if (p) return p;
    const go = (code) => g.__fer_module_parse(url, code);
    const known = g.__fer_module_deps(url);
    p = known ? Promise.resolve(known) : src !== undefined ? Promise.resolve().then(() => go(src))
      : req('GET', url, '', '', 'Accept: */*').then((r) => {
        if (!(r[0] >= 200 && r[0] < 300)) throw new TypeError('não consegui baixar o módulo ' + url + ' (' + r[0] + ')');
        return go(r[2]);
      });
    parsed.set(url, p);
    return p;
  };
  const loadGraph = async (root, src) => {
    const seen = new Set();
    const visit = async (u, s) => {
      if (seen.has(u)) return;
      seen.add(u);
      const deps = await fetchOne(u, s);
      await Promise.all(deps.map((d) => visit(d)));
    };
    await visit(root, src);
  };
  const hide = (k, v) => Object.defineProperty(g, k, { value: v, writable: false, enumerable: false, configurable: true });
  hide('__fer_import', (url) => loadGraph(url).then(() => g.__fer_module_eval(url)));
  // os `<script type="module">` da página: [[endereço, código ou undefined], …]; baixam juntos e rodam em ordem
  hide('__fer_module_page', (list) => {
    const loads = list.map(([u, s]) => loadGraph(u, s).then(() => null, (e) => e));
    (async () => {
      for (let i = 0; i < list.length; i++) {
        const err = await loads[i];
        try { if (err) throw err; g.__fer_module_eval(list[i][0]); }
        catch (e) { console.error('Uncaught ' + (e && e.name ? e.name + ': ' + e.message : String(e)) + ' (módulo ' + list[i][0] + ')'); }
      }
      g.__fer_modules_done();
    })();
  });
})(globalThis);
