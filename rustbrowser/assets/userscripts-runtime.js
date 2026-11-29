/* ORVYN userscripts runtime.
   Внедряется до кода страницы. Скрипты исполняются в замыкании, GM-объект
   доступен только им; страница не знает токены и не может вызвать мост. */
function __orvynGmBoot(SCRIPTS, SECRET) {
  "use strict";
  if (window.__orvynGmInit) return;
  window.__orvynGmInit = true;

  var W = window;
  var D = document;
  var stringify = JSON.stringify;
  var parse = JSON.parse;
  var defineProperty = Object.defineProperty;
  var FunctionCtor = Function;
  var hasOwn = Object.prototype.hasOwnProperty;
  var IS_TOP = (function () { try { return W.top === W; } catch (e) { return false; } })();
  var state = {
    scripts: [],
    ran: Object.create(null),
    values: Object.create(null),
    listeners: Object.create(null),
    menus: Object.create(null),
    xhr: Object.create(null),
    downloads: Object.create(null),
    openTabs: Object.create(null),
    resources: Object.create(null),
    seq: 0
  };

  // --- match-шаблоны -------------------------------------------------------
  function urlParts(u) {
    try {
      var x = new URL(u, location.href);
      return {
        scheme: x.protocol.replace(":", ""),
        host: x.hostname.toLowerCase(),
        port: x.port,
        path: x.pathname + x.search
      };
    } catch (e) { return null; }
  }
  function globMatch(text, pattern) {
    var t = String(text), p = String(pattern);
    var ti = 0, pi = 0, star = -1, mark = 0;
    while (ti < t.length) {
      if (pi < p.length && p.charAt(pi) === t.charAt(ti)) { ti++; pi++; }
      else if (pi < p.length && p.charAt(pi) === "*") { star = pi; mark = ti; pi++; }
      else if (star >= 0) { pi = star + 1; mark++; ti = mark; }
      else return false;
    }
    while (pi < p.length && p.charAt(pi) === "*") pi++;
    return pi === p.length;
  }
  function hostMatch(pattern, host) {
    var p = String(pattern).toLowerCase();
    if (p === "*") return true;
    if (p.indexOf("*.") === 0) {
      var rest = p.slice(2);
      return host === rest || host.slice(-(rest.length + 1)) === "." + rest;
    }
    return p === host;
  }
  function matchPattern(pattern, url) {
    var p = String(pattern || "").trim();
    if (p === "<all_urls>") return /^(https?|file):/.test(url);
    var m = /^(\*|https?|file|ftp):\/\/([^\/]*)(\/.*)?$/.exec(p);
    if (!m) return false;
    var u = urlParts(url);
    if (!u) return false;
    var ps = m[1];
    var schemeOk = (ps === "*" && (u.scheme === "http" || u.scheme === "https")) || ps === u.scheme;
    if (!schemeOk) return false;
    var pp = m[3] || "/";
    if (u.scheme === "file") return globMatch(u.path, pp);
    var ph = m[2] || "";
    var hostPort = u.host + (u.port ? ":" + u.port : "");
    var hostOk = ph.indexOf(":") >= 0 ? hostMatch(ph, hostPort) : hostMatch(ph, u.host);
    return hostOk && globMatch(u.path, pp);
  }
  function includeMatch(pattern, url) {
    var p = String(pattern || "").trim();
    if (p.length >= 2 && p.charAt(0) === "/" && p.charAt(p.length - 1) === "/") {
      try { return new RegExp(p.slice(1, -1)).test(url); } catch (e) { return false; }
    }
    return globMatch(url, p);
  }
  function matches(s, url) {
    if (s.legacy) return /^(https?|file):/.test(url);
    if ((!s.matches || !s.matches.length) && (!s.includes || !s.includes.length)) return false;
    var ok = false, i;
    for (i = 0; i < (s.matches || []).length; i++) if (matchPattern(s.matches[i], url)) { ok = true; break; }
    if (!ok) for (i = 0; i < (s.includes || []).length; i++) if (includeMatch(s.includes[i], url)) { ok = true; break; }
    if (!ok) return false;
    for (i = 0; i < (s.excludes || []).length; i++) if (includeMatch(s.excludes[i], url)) return false;
    for (i = 0; i < (s.excludeMatches || []).length; i++) if (matchPattern(s.excludeMatches[i], url)) return false;
    return true;
  }

  // --- имена и GM_info -----------------------------------------------------
  function pickLocalized(base, map) {
    if (!map) return base;
    var lang = (navigator.language || "ru").toLowerCase();
    var full = lang;
    var short = lang.split("-")[0];
    return map[full] || map[short] || base;
  }
  function makeInfo(s) {
    var info = {
      script: {
        name: pickLocalized(s.name, s.names),
        namespace: s.namespace || "",
        version: s.version || "",
        description: pickLocalized(s.description, s.descriptions),
        author: s.author || "",
        matches: s.matches || [],
        includes: s.includes || [],
        excludes: s.excludes || [],
        runAt: s.runAt,
        grants: s.grants || [],
        connects: s.connects || [],
        noframes: !!s.noframes,
        icon: s.icon || "",
        license: s.license || "",
        homepage: s.homepage || "",
        supportURL: s.support || "",
        updateURL: s.updateUrl || "",
        downloadURL: s.downloadUrl || ""
      },
      scriptHandler: "ORVYN",
      version: "1.0.0",
      scriptMetaStr: s.header || "",
      scriptWillUpdate: false
    };
    try { Object.freeze(info.script); Object.freeze(info); } catch (e) {}
    return info;
  }

  // --- мост ---------------------------------------------------------------
  function post(s, op, extra) {
    try {
      var msg = { rb: "gm", script: s.id, token: s.token, origin: location.origin, href: location.href, op: op };
      if (extra) for (var k in extra) if (hasOwn.call(extra, k)) msg[k] = extra[k];
      window.ipc.postMessage(stringify(msg));
    } catch (e) {}
  }
  function reportError(s, e) {
    var msg = "";
    try { msg = (e && (e.stack || e.message)) || String(e); } catch (x) { msg = "script error"; }
    try { console.error("[ORVYN:" + s.name + "]", e); } catch (x) {}
    post(s, "error", { message: String(msg).slice(0, 1000) });
  }

  // --- значения -----------------------------------------------------------
  function valueGet(s, key, dflt) {
    var c = state.values[s.id] || (state.values[s.id] = {});
    return hasOwn.call(c, key) ? c[key] : dflt;
  }
  function valueKeys(s) {
    var c = state.values[s.id] || {};
    var out = [];
    for (var k in c) if (hasOwn.call(c, k)) out.push(k);
    return out;
  }
  function notifyValue(s, key, oldValue, newValue, remote) {
    var list = state.listeners[s.id] || [];
    for (var i = 0; i < list.length; i++) {
      var l = list[i];
      if (l.key !== null && l.key !== key) continue;
      try { l.fn(key, oldValue, newValue, remote); } catch (e) { reportError(s, e); }
    }
  }
  function valueSet(s, key, value) {
    var c = state.values[s.id] || (state.values[s.id] = {});
    var oldValue = hasOwn.call(c, key) ? c[key] : undefined;
    c[key] = value === undefined ? null : value;
    notifyValue(s, key, oldValue, c[key], false);
    post(s, "setValue", { key: key, value: c[key] });
  }
  function valueDelete(s, key) {
    var c = state.values[s.id] || {};
    var oldValue = hasOwn.call(c, key) ? c[key] : undefined;
    delete c[key];
    notifyValue(s, key, oldValue, undefined, false);
    post(s, "deleteValue", { key: key });
  }

  // --- элементы и стили ---------------------------------------------------
  function appendToDoc(el) {
    var root = D.head || D.documentElement;
    if (root) { root.appendChild(el); return; }
    var mo = new MutationObserver(function () {
      var r = D.head || D.documentElement;
      if (r) { mo.disconnect(); r.appendChild(el); }
    });
    mo.observe(D, { childList: true, subtree: true });
  }
  function addStyle(css) {
    var el = D.createElement("style");
    el.textContent = String(css == null ? "" : css);
    appendToDoc(el);
    return el;
  }
  function addElement(a, b, c) {
    var parent, tag, attrs, text;
    if (typeof a === "string") { parent = D.head || D.documentElement; tag = a; attrs = b; text = c; }
    else { parent = a; tag = b; attrs = c; }
    var el = D.createElement(tag);
    if (attrs) for (var k in attrs) if (hasOwn.call(attrs, k)) {
      if (k === "textContent") el.textContent = attrs[k];
      else el.setAttribute(k, attrs[k]);
    }
    if (text != null) el.textContent = String(text);
    if (parent) parent.appendChild(el); else appendToDoc(el);
    return el;
  }

  // --- буфер обмена и уведомления ----------------------------------------
  function copyText(text) {
    var value = String(text == null ? "" : text);
    try {
      if (navigator.clipboard && navigator.clipboard.writeText) {
        return navigator.clipboard.writeText(value);
      }
    } catch (e) {}
    try {
      var ta = D.createElement("textarea");
      ta.value = value;
      ta.style.cssText = "position:fixed;left:-9999px;top:0;";
      (D.body || D.documentElement).appendChild(ta);
      ta.select();
      D.execCommand("copy");
      ta.remove();
      return Promise.resolve();
    } catch (e) { return Promise.reject(e); }
  }
  function toast(text) {
    var el = D.createElement("div");
    el.textContent = String(text || "");
    el.style.cssText = "all:initial;position:fixed;right:16px;bottom:16px;z-index:2147483647;" +
      "max-width:360px;padding:10px 14px;border-radius:10px;background:#292a2d;color:#e8eaed;" +
      "font:13px/1.35 'Segoe UI',system-ui,sans-serif;box-shadow:0 8px 26px rgba(0,0,0,.38);";
    appendToDoc(el);
    setTimeout(function () { el.remove(); }, 5200);
  }
  function notifyUser(s, details) {
    details = details || {};
    var title = details.title || s.name || "ORVYN";
    var text = details.text || "";
    var n = null;
    try {
      if (W.Notification && Notification.permission === "granted") {
        n = new Notification(title, { body: text, icon: details.image || s.icon || undefined });
      }
    } catch (e) {}
    if (!n) toast(title + (text ? ": " + text : ""));
    var closed = false;
    function done() {
      if (closed) return;
      closed = true;
      try { if (details.ondone) details.ondone(); } catch (e) { reportError(s, e); }
    }
    if (n) {
      n.onclick = function () {
        try { if (details.onclick) details.onclick(); } catch (e) { reportError(s, e); }
        try { n.close(); } catch (e) {}
      };
      n.onclose = done;
    } else if (details.onclick) {
      // Встроенная подсказка не кликабельна; обработчик вызываем сразу,
      // чтобы действие не потерялось.
      try { details.onclick(); } catch (e) { reportError(s, e); }
    }
    var ms = Number(details.timeout) || 0;
    if (ms > 0) setTimeout(done, ms);
    return { close: function () { try { if (n) n.close(); } catch (e) {} done(); } };
  }

  // --- ресурсы ------------------------------------------------------------
  function b64ToBytes(b64) {
    var bin = atob(String(b64 || ""));
    var out = new Uint8Array(bin.length);
    for (var i = 0; i < bin.length; i++) out[i] = bin.charCodeAt(i);
    return out;
  }
  function b64ToText(b64) {
    try { return new TextDecoder("utf-8").decode(b64ToBytes(b64)); } catch (e) { return atob(String(b64 || "")); }
  }
  function resourceText(s, name) {
    var r = (s.resources || {})[name];
    if (!r) return "";
    if (r.text != null) return r.text;
    if (r.b64 != null) return b64ToText(r.b64);
    return "";
  }
  function resourceUrl(s, name) {
    var key = s.id + "\n" + name;
    if (state.resources[key]) return state.resources[key];
    var r = (s.resources || {})[name];
    if (!r) return "";
    var bytes = r.text != null ? new TextEncoder().encode(r.text) : b64ToBytes(r.b64);
    var type = "application/octet-stream";
    if (/\.css($|\?)/i.test(name)) type = "text/css";
    else if (/\.js($|\?)/i.test(name)) type = "text/javascript";
    else if (/\.(png|jpe?g|gif|webp|svg)($|\?)/i.test(name)) type = name.indexOf("svg") >= 0 ? "image/svg+xml" : "image/" + name.split(".").pop().split("?")[0];
    var url = URL.createObjectURL(new Blob([bytes], { type: type }));
    state.resources[key] = url;
    return url;
  }

  // --- GM_xmlhttpRequest --------------------------------------------------
  function newRequestId(prefix) {
    state.seq++;
    return prefix + state.seq + "-" + Math.random().toString(36).slice(2, 8);
  }
  function decodeResponse(req, payload) {
    var type = req.responseType || "";
    var text = payload.text != null ? payload.text : "";
    if (type === "arraybuffer") {
      req.response = b64ToBytes(payload.b64).buffer;
      req.responseText = "";
    } else if (type === "blob") {
      req.response = new Blob([b64ToBytes(payload.b64)], { type: payload.contentType || "" });
      req.responseText = "";
    } else if (type === "json") {
      req.responseText = text;
      try { req.response = parse(text); } catch (e) { req.response = null; }
    } else {
      req.responseText = text;
      req.response = text;
    }
  }
  function xhr(s, details) {
    details = details || {};
    var id = newRequestId("x");
    var req = {
      readyState: 0, status: 0, statusText: "", response: null, responseText: "",
      responseType: details.responseType || "", responseURL: details.url || "",
      timeout: Number(details.timeout) || 0, withCredentials: !!details.cookies,
      onreadystatechange: details.onreadystatechange || null,
      onload: details.onload || null, onerror: details.onerror || null,
      ontimeout: details.ontimeout || null, onabort: details.onabort || null,
      onprogress: details.onprogress || null, onloadstart: details.onloadstart || null,
      onloadend: details.onloadend || null,
      getResponseHeader: function (name) {
        var h = this._headers || {};
        var k = String(name || "").toLowerCase();
        return hasOwn.call(h, k) ? h[k] : null;
      },
      abort: function () {
        var p = state.xhr[id];
        if (!p || p.done) return;
        p.aborted = true;
        p.done = true;
        this.readyState = 4;
        try { if (this.onabort) this.onabort.call(this, this); } catch (e) { reportError(s, e); }
        try { if (this.onloadend) this.onloadend.call(this, this); } catch (e) { reportError(s, e); }
        delete state.xhr[id];
      }
    };
    state.xhr[id] = { s: s, req: req, done: false, aborted: false, timer: null };
    if (req.timeout > 0) {
      state.xhr[id].timer = setTimeout(function () {
        var p = state.xhr[id];
        if (!p || p.done) return;
        p.done = true;
        req.readyState = 4;
        try { if (req.ontimeout) req.ontimeout.call(req, req); } catch (e) { reportError(s, e); }
        try { if (req.onloadend) req.onloadend.call(req, req); } catch (e) { reportError(s, e); }
        delete state.xhr[id];
      }, req.timeout);
    }
    var data = details.data;
    if (data != null && typeof data !== "string") data = stringify(data);
    post(s, "xhr", {
      reqId: id, url: details.url, method: details.method || "GET",
      headers: details.headers || {}, data: data == null ? "" : data,
      timeout: req.timeout, responseType: req.responseType,
      cookies: details.cookies === true || details.anonymous !== true,
      user: details.user || "", password: details.password || ""
    });
    req.readyState = 1;
    try { if (req.onloadstart) req.onloadstart.call(req, req); } catch (e) { reportError(s, e); }
    try { if (req.onreadystatechange) req.onreadystatechange.call(req, req); } catch (e) { reportError(s, e); }
    return req;
  }
  function xhrEvent(payload) {
    var p = state.xhr[payload.reqId];
    if (!p || p.done) return;
    var req = p.req;
    var ev = payload.event;
    if (ev === "headers") {
      req.status = payload.status || 0;
      req.statusText = payload.statusText || "";
      req.responseURL = payload.finalUrl || req.responseURL;
      req._headers = payload.headers || {};
      var lines = [];
      for (var k in req._headers) if (hasOwn.call(req._headers, k)) lines.push(k + ": " + req._headers[k]);
      req.responseHeaders = lines.join("\r\n");
      req.readyState = 2;
      try { if (req.onreadystatechange) req.onreadystatechange.call(req, req); } catch (e) { reportError(p.s, e); }
    } else if (ev === "progress") {
      req.readyState = 3;
      try { if (req.onprogress) req.onprogress.call(req, { lengthComputable: payload.total > 0, loaded: payload.loaded || 0, total: payload.total || 0 }); } catch (e) { reportError(p.s, e); }
      try { if (req.onreadystatechange) req.onreadystatechange.call(req, req); } catch (e) { reportError(p.s, e); }
    } else if (ev === "load") {
      clearTimeout(p.timer);
      p.done = true;
      req.status = payload.status || 0;
      req.statusText = payload.statusText || "";
      req.responseURL = payload.finalUrl || req.responseURL;
      req._headers = payload.headers || {};
      decodeResponse(req, payload);
      req.readyState = 4;
      try { if (req.onload) req.onload.call(req, req); } catch (e) { reportError(p.s, e); }
      try { if (req.onreadystatechange) req.onreadystatechange.call(req, req); } catch (e) { reportError(p.s, e); }
      try { if (req.onloadend) req.onloadend.call(req, req); } catch (e) { reportError(p.s, e); }
      delete state.xhr[payload.reqId];
    } else if (ev === "error" || ev === "timeout") {
      clearTimeout(p.timer);
      p.done = true;
      req.readyState = 4;
      req.status = 0;
      req.error = payload.error || ev;
      var fn = ev === "timeout" ? req.ontimeout : req.onerror;
      try { if (fn) fn.call(req, req); } catch (e) { reportError(p.s, e); }
      try { if (req.onreadystatechange) req.onreadystatechange.call(req, req); } catch (e) { reportError(p.s, e); }
      try { if (req.onloadend) req.onloadend.call(req, req); } catch (e) { reportError(p.s, e); }
      delete state.xhr[payload.reqId];
    }
  }

  // --- GM_download --------------------------------------------------------
  function download(s, details) {
    details = details || {};
    var id = newRequestId("d");
    var handle = {
      abort: function () {
        var p = state.downloads[id];
        if (!p || p.done) return;
        p.done = true;
        delete state.downloads[id];
      }
    };
    state.downloads[id] = { s: s, details: details, done: false };
    post(s, "download", {
      reqId: id, url: details.url, name: details.name || "",
      headers: details.headers || {}, saveAs: !!details.saveAs
    });
    return handle;
  }
  function downloadEvent(payload) {
    var p = state.downloads[payload.reqId];
    if (!p || p.done) return;
    var d = p.details;
    if (payload.event === "progress") {
      try { if (d.onprogress) d.onprogress({ lengthComputable: payload.total > 0, loaded: payload.loaded || 0, total: payload.total || 0 }); } catch (e) { reportError(p.s, e); }
    } else if (payload.event === "load") {
      p.done = true;
      try { if (d.onload) d.onload({ finalUrl: payload.finalUrl || d.url, path: payload.path || "" }); } catch (e) { reportError(p.s, e); }
      delete state.downloads[payload.reqId];
    } else {
      p.done = true;
      var fn = payload.event === "timeout" ? d.ontimeout : d.onerror;
      try { if (fn) fn({ error: payload.error || payload.event }); } catch (e) { reportError(p.s, e); }
      delete state.downloads[payload.reqId];
    }
  }

  // --- вкладки, меню ------------------------------------------------------
  function openInTab(s, url, options) {
    var id = newRequestId("t");
    var opts = options === true ? { active: true } : (options || {});
    var tab = {
      id: null,
      close: function () { if (tab.id != null) post(s, "closeTab", { id: tab.id }); }
    };
    state.openTabs[id] = { s: s, tab: tab, resolve: null };
    post(s, "openTab", { reqId: id, url: url, active: opts.active !== false, insert: !!opts.insert, setParent: !!opts.setParent });
    setTimeout(function () {
      var p = state.openTabs[id];
      if (!p) return;
      delete state.openTabs[id];
      if (p.resolve) p.resolve(tab);
    }, 5000);
    return tab;
  }
  function registerMenu(s, caption, onclick) {
    state.seq++;
    var id = "m" + state.seq;
    (state.menus[s.id] || (state.menus[s.id] = [])).push({ id: id, caption: String(caption), onclick: onclick });
    post(s, "menu", { id: id, caption: String(caption) });
    return id;
  }
  function unregisterMenu(s, id) {
    var list = state.menus[s.id] || [];
    state.menus[s.id] = list.filter(function (x) { return x.id !== id; });
    post(s, "menuRemove", { id: id });
  }
  function runMenu(s, id) {
    var list = state.menus[s.id] || [];
    for (var i = 0; i < list.length; i++) if (list[i].id === id) {
      try { list[i].onclick(); } catch (e) { reportError(s, e); }
      return;
    }
  }

  // --- GM-объект ----------------------------------------------------------
  function granted(s, name) {
    var want = String(name).toLowerCase();
    for (var i = 0; i < (s.grants || []).length; i++) {
      var g = String(s.grants[i]).toLowerCase().replace(/^gm\./, "gm_");
      if (g === "*" || g === want) return true;
    }
    return false;
  }
  function makeGM(s) {
    var GM = {};
    if (granted(s, "GM_getValue")) GM.GM_getValue = function (k, d) { return valueGet(s, String(k), d); };
    if (granted(s, "GM_setValue")) GM.GM_setValue = function (k, v) { valueSet(s, String(k), v); };
    if (granted(s, "GM_deleteValue")) GM.GM_deleteValue = function (k) { valueDelete(s, String(k)); };
    if (granted(s, "GM_listValues")) GM.GM_listValues = function () { return valueKeys(s); };
    if (granted(s, "GM_addValueChangeListener")) GM.GM_addValueChangeListener = function (k, fn) {
      state.seq++;
      var id = state.seq;
      (state.listeners[s.id] || (state.listeners[s.id] = [])).push({ id: id, key: k == null ? null : String(k), fn: fn });
      return id;
    };
    if (granted(s, "GM_removeValueChangeListener")) GM.GM_removeValueChangeListener = function (id) {
      state.listeners[s.id] = (state.listeners[s.id] || []).filter(function (x) { return x.id !== id; });
    };
    if (granted(s, "GM_addStyle")) GM.GM_addStyle = function (css) { return addStyle(css); };
    if (granted(s, "GM_addElement")) GM.GM_addElement = function (a, b, c) { return addElement(a, b, c); };
    if (granted(s, "GM_xmlhttpRequest")) GM.GM_xmlhttpRequest = function (d) { return xhr(s, d); };
    if (granted(s, "GM_download")) GM.GM_download = function (d) { return download(s, d); };
    if (granted(s, "GM_openInTab")) GM.GM_openInTab = function (u, o) { return openInTab(s, u, o); };
    if (granted(s, "GM_setClipboard")) GM.GM_setClipboard = function (t) { copyText(t).catch(function () {}); };
    if (granted(s, "GM_notification")) GM.GM_notification = function (d) { return notifyUser(s, d); };
    if (granted(s, "GM_registerMenuCommand")) GM.GM_registerMenuCommand = function (c, fn) { return registerMenu(s, c, fn); };
    if (granted(s, "GM_unregisterMenuCommand")) GM.GM_unregisterMenuCommand = function (id) { unregisterMenu(s, id); };
    if (granted(s, "GM_getResourceText")) GM.GM_getResourceText = function (n) { return resourceText(s, n); };
    if (granted(s, "GM_getResourceURL")) GM.GM_getResourceURL = function (n) { return resourceUrl(s, n); };
    if (granted(s, "GM_log")) GM.GM_log = function () {
      try { console.log.apply(console, ["[ORVYN:" + s.name + "]"].concat(Array.prototype.slice.call(arguments))); } catch (e) {}
    };
    var info = makeInfo(s);
    GM.GM_info = info;
    // Promise-версии GM.*
    var P = { info: info };
    if (GM.GM_getValue) P.getValue = function (k, d) { return Promise.resolve(valueGet(s, String(k), d)); };
    if (GM.GM_setValue) P.setValue = function (k, v) { valueSet(s, String(k), v); return Promise.resolve(); };
    if (GM.GM_deleteValue) P.deleteValue = function (k) { valueDelete(s, String(k)); return Promise.resolve(); };
    if (GM.GM_listValues) P.listValues = function () { return Promise.resolve(valueKeys(s)); };
    if (GM.GM_addValueChangeListener) P.addValueChangeListener = function (k, fn) { return Promise.resolve(GM.GM_addValueChangeListener(k, fn)); };
    if (GM.GM_removeValueChangeListener) P.removeValueChangeListener = function (id) { GM.GM_removeValueChangeListener(id); return Promise.resolve(); };
    if (GM.GM_addStyle) P.addStyle = function (css) { return Promise.resolve(GM.GM_addStyle(css)); };
    if (GM.GM_addElement) P.addElement = function (a, b, c) { return Promise.resolve(GM.GM_addElement(a, b, c)); };
    if (GM.GM_xmlhttpRequest) P.xmlHttpRequest = function (d) {
      return new Promise(function (resolve, reject) {
        var opts = {};
        for (var k in d) if (hasOwn.call(d, k)) opts[k] = d[k];
        var onload = opts.onload, onerror = opts.onerror, ontimeout = opts.ontimeout, onabort = opts.onabort;
        opts.onload = function (r) { try { if (onload) onload(r); } finally { resolve(r); } };
        opts.onerror = function (r) { try { if (onerror) onerror(r); } finally { reject(r); } };
        opts.ontimeout = function (r) { try { if (ontimeout) ontimeout(r); } finally { reject(r); } };
        opts.onabort = function (r) { try { if (onabort) onabort(r); } finally { reject(r); } };
        GM.GM_xmlhttpRequest(opts);
      });
    };
    if (GM.GM_download) P.download = function (d) {
      return new Promise(function (resolve, reject) {
        var opts = {};
        for (var k in d) if (hasOwn.call(d, k)) opts[k] = d[k];
        var onload = opts.onload, onerror = opts.onerror;
        opts.onload = function (r) { try { if (onload) onload(r); } finally { resolve(r); } };
        opts.onerror = function (r) { try { if (onerror) onerror(r); } finally { reject(r); } };
        GM.GM_download(opts);
      });
    };
    if (GM.GM_openInTab) P.openInTab = function (u, o) {
      return new Promise(function (resolve) {
        var id = newRequestId("t");
        var opts = o === true ? { active: true } : (o || {});
        var tab = { id: null, close: function () { if (tab.id != null) post(s, "closeTab", { id: tab.id }); } };
        state.openTabs[id] = { s: s, tab: tab, resolve: resolve };
        post(s, "openTab", { reqId: id, url: u, active: opts.active !== false, insert: !!opts.insert, setParent: !!opts.setParent });
        setTimeout(function () {
          var p = state.openTabs[id];
          if (!p) return;
          delete state.openTabs[id];
          if (p.resolve) p.resolve(tab);
        }, 5000);
      });
    };
    if (GM.GM_setClipboard) P.setClipboard = function (t) { return copyText(t); };
    if (GM.GM_notification) P.notification = function (d) { return Promise.resolve(GM.GM_notification(d)); };
    if (GM.GM_registerMenuCommand) P.registerMenuCommand = function (c, fn) { return Promise.resolve(GM.GM_registerMenuCommand(c, fn)); };
    if (GM.GM_unregisterMenuCommand) P.unregisterMenuCommand = function (id) { GM.GM_unregisterMenuCommand(id); return Promise.resolve(); };
    if (GM.GM_getResourceText) P.getResourceText = function (n) { return Promise.resolve(GM.GM_getResourceText(n)); };
    if (GM.GM_getResourceURL) P.getResourceUrl = function (n) { return Promise.resolve(GM.GM_getResourceURL(n)); };
    P.info = info;
    GM.GM = P;
    return GM;
  }
  // --- исполнение ---------------------------------------------------------
  function runScript(s, reason) {
    if (state.ran[s.id]) return;
    if (s.noframes && !IS_TOP) return;
    if (!matches(s, location.href)) return;
    state.ran[s.id] = true;
    var GM = makeGM(s);
    var info = makeInfo(s);
    var source = "";
    var requires = s.requires || [];
    for (var i = 0; i < requires.length; i++) source += requires[i] + "\n;\n";
    source += s.code + "\n//# sourceURL=orvyn-userscript://" + encodeURIComponent(s.id) + "/" + encodeURIComponent(s.file || "script.js");
    var win = W;
    var unsafe = W;
    // Для скриптов с GM-правами делаем оконный прокси: у каждого свой
    // onurlchange, как в песочнице Tampermonkey.
    try {
      win = new Proxy(W, {
        get: function (t, p) {
          if (p === "onurlchange") return s._onUrlChange || null;
          return t[p];
        },
        set: function (t, p, v) {
          if (p === "onurlchange") { s._onUrlChange = v; return true; }
          t[p] = v; return true;
        }
      });
    } catch (e) { win = W; }
    // Tampermonkey отдаёт GM_* и как свойства GM, и как глобальные имена.
    // Передаём их параметрами new Function: страница их не видит.
    var names = ["GM", "GM_info", "unsafeWindow", "window", "document"];
    var vals = [GM, info, unsafe, win, D];
    var all = (s.grants || []).indexOf("*") >= 0;
    var supported = ["GM_getValue", "GM_setValue", "GM_deleteValue", "GM_listValues",
      "GM_addValueChangeListener", "GM_removeValueChangeListener", "GM_addStyle",
      "GM_addElement", "GM_xmlhttpRequest", "GM_download", "GM_openInTab",
      "GM_setClipboard", "GM_notification", "GM_registerMenuCommand",
      "GM_unregisterMenuCommand", "GM_getResourceText", "GM_getResourceURL", "GM_log"];
    for (var gi = 0; gi < supported.length; gi++) {
      var gn = supported[gi];
      if ((all || granted(s, gn)) && typeof GM[gn] === "function") {
        names.push(gn);
        vals.push(GM[gn]);
      }
    }
    try {
      var fn = FunctionCtor.apply(null, names.concat([source]));
      fn.apply(win, vals);
    } catch (e) {
      reportError(s, e);
    }
  }
  function schedule(s) {
    function run() { runScript(s, s.runAt); }
    if (s.runAt === "document-start") { run(); return; }
    if (s.runAt === "document-body") {
      if (D.body) { run(); return; }
      var mo = new MutationObserver(function () {
        if (D.body) { mo.disconnect(); run(); }
      });
      mo.observe(D, { childList: true, subtree: true });
      return;
    }
    if (s.runAt === "document-end") {
      if (D.readyState === "loading") D.addEventListener("DOMContentLoaded", run, { once: true });
      else run();
      return;
    }
    if (D.readyState === "complete") setTimeout(run, 0);
    else W.addEventListener("load", function () { setTimeout(run, 0); }, { once: true });
  }

  // --- SPA ----------------------------------------------------------------
  var lastHref = location.href;
  function checkUrl() {
    if (location.href === lastHref) return;
    lastHref = location.href;
    for (var i = 0; i < state.scripts.length; i++) {
      var s = state.scripts[i];
      if (!state.ran[s.id]) {
        if (matches(s, location.href)) schedule(s);
        continue;
      }
      var handler = s._onUrlChange || (s.grants && s.grants.length ? null : W.onurlchange);
      if (typeof handler === "function") {
        try { handler({ url: location.href }); } catch (e) { reportError(s, e); }
      }
    }
  }
  try {
    var push = history.pushState;
    var replace = history.replaceState;
    history.pushState = function () {
      var r = push.apply(this, arguments);
      setTimeout(checkUrl, 0);
      return r;
    };
    history.replaceState = function () {
      var r = replace.apply(this, arguments);
      setTimeout(checkUrl, 0);
      return r;
    };
  } catch (e) {}
  W.addEventListener("popstate", checkUrl);
  W.addEventListener("hashchange", checkUrl);
  setInterval(checkUrl, 700);

  // --- приём событий из Rust ---------------------------------------------
  function byId(id) {
    for (var i = 0; i < state.scripts.length; i++) if (state.scripts[i].id === id) return state.scripts[i];
    return null;
  }
  function dispatch(payload) {
    if (!payload || typeof payload !== "object") return;
    var s;
    if (payload.type === "value") {
      s = byId(payload.script);
      if (!s) return;
      var c = state.values[s.id] || (state.values[s.id] = {});
      var oldValue = hasOwn.call(c, payload.key) ? c[payload.key] : undefined;
      if (payload.deleted) delete c[payload.key];
      else c[payload.key] = payload.value;
      notifyValue(s, payload.key, oldValue, payload.value, true);
    } else if (payload.type === "xhr") {
      xhrEvent(payload);
    } else if (payload.type === "download") {
      downloadEvent(payload);
    } else if (payload.type === "openTab") {
      var p = state.openTabs[payload.reqId];
      if (p) {
        p.tab.id = payload.id;
        delete state.openTabs[payload.reqId];
        if (p.resolve) p.resolve(p.tab);
      }
    } else if (payload.type === "menuCommand") {
      s = byId(payload.script);
      if (s) runMenu(s, payload.id);
    } else if (payload.type === "run") {
      s = byId(payload.script);
      if (s && !state.ran[s.id]) schedule(s);
    }
  }
  try {
    defineProperty(W, "__orvynGmDispatch", {
      value: function (secret, payload) {
        if (secret !== SECRET) return;
        dispatch(payload);
      },
      writable: false, configurable: false, enumerable: false
    });
    defineProperty(W, "__orvynGmAdd", {
      value: function (secret, script) {
        if (secret !== SECRET || !script || !script.id) return;
        if (byId(script.id)) return;
        state.scripts.push(script);
        state.values[script.id] = script.values || {};
        if (matches(script, location.href)) schedule(script);
      },
      writable: false, configurable: false, enumerable: false
    });
  } catch (e) {}

  // --- старт --------------------------------------------------------------
  for (var si = 0; si < (SCRIPTS || []).length; si++) {
    var ss = SCRIPTS[si];
    if (!ss || !ss.id) continue;
    state.scripts.push(ss);
    state.values[ss.id] = ss.values || {};
  }
  function startAll() {
    var extra = W.__orvynGmValues || null;
    if (extra) {
      for (var id in extra) if (hasOwn.call(extra, id)) {
        var s0 = byId(id);
        if (s0) {
          var c0 = state.values[id] || (state.values[id] = {});
          var ev0 = extra[id] || {};
          for (var k0 in ev0) if (hasOwn.call(ev0, k0)) c0[k0] = ev0[k0];
        }
      }
    }
    for (var i = 0; i < state.scripts.length; i++) {
      var s = state.scripts[i];
      if (!s || !s.id) continue;
      schedule(s);
    }
  }
  if (W.__orvynGmValues) {
    startAll();
  } else {
    // Скрипты обновления значений добавляются WebView2 после основного
    // бандла; ждём их в таймере 0, чтобы document-start увидел свежие GM_*.
    setTimeout(startAll, 0);
  }
}
