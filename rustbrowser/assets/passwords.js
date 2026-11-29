/* ORVYN passwords: подстановка, сохранение и генератор на страницах.
   Скрипт запускается до кода сайта и общается с Rust только через IPC.
   Пароли приходят из Rust лишь после явного клика пользователя. */
(() => {
  "use strict";
  if (window.__orvynPwInit) return;
  window.__orvynPwInit = true;
  const loc = location;
  if (!/^https?:$/.test(loc.protocol)) return;

  const ORIGIN = loc.origin;
  const TOP = window.top === window;
  // В кросс-доменном iframe интерфейс не показываем: подстановка туда запрещена.
  let SAME_TOP = TOP;
  if (!TOP) {
    try { SAME_TOP = window.top.location.origin === ORIGIN; } catch (e) { SAME_TOP = false; }
  }
  if (!SAME_TOP) return;

  const SECRET = (typeof PW_SECRET !== "undefined") ? PW_SECRET : "";
  let cfg = {
    count: 0, locked: false, autofill: true, generator: true,
    saveOffer: true, private: false, privateFill: false, tip: false,
    theme: "dark",
  };
  let target = null;
  let lastSubmit = { at: 0, user: "", pass: "" };
  let pendingSubmit = null;
  let tipShown = false;

  // Захватываем встроенные функции до кода страницы: страница не должна
  // подменить JSON.stringify или window.ipc и подсмотреть секрет моста.
  const stringify = JSON.stringify;
  const ipcPost = (() => {
    try {
      const fn = window.ipc && window.ipc.postMessage;
      return fn ? fn.bind(window.ipc) : null;
    } catch (e) { return null; }
  })();

  const post = (op, extra) => {
    try {
      const text = stringify({ rb: "pw", op, origin: ORIGIN, secret: SECRET, ...(extra || {}) });
      if (ipcPost) ipcPost(text);
      else window.ipc.postMessage(text);
    } catch (e) {}
  };

  const visible = (el) => {
    if (!el || el.disabled || el.type === "hidden") return false;
    const r = el.getBoundingClientRect();
    if (r.width < 8 || r.height < 8) return false;
    const s = getComputedStyle(el);
    return s.visibility !== "hidden" && s.display !== "none" && s.opacity !== "0";
  };

  const passFields = () => Array.from(document.querySelectorAll('input[type="password"]')).filter(visible);

  const isNewPassword = (p) => {
    const ac = (p.getAttribute("autocomplete") || "").toLowerCase();
    if (ac.includes("new-password")) return true;
    const form = p.form || p.closest("form");
    if (!form) return false;
    return Array.from(form.querySelectorAll('input[type="password"]')).filter(visible).length >= 2;
  };

  const shouldShowKey = (p) => {
    if (cfg.private && !cfg.privateFill) return false;
    return cfg.count > 0 || (cfg.generator && isNewPassword(p));
  };

  const userField = (pass) => {
    const form = pass.form || pass.closest("form") || document;
    const all = Array.from(form.querySelectorAll('input:not([type="password"]):not([type="hidden"]):not([type="submit"]):not([type="button"])')).filter(visible);
    const score = (el) => {
      let n = 0;
      const ac = (el.getAttribute("autocomplete") || "").toLowerCase();
      const name = ((el.name || "") + " " + (el.id || "") + " " + (el.getAttribute("placeholder") || "")).toLowerCase();
      if (ac === "username" || ac === "email") n += 6;
      if (el.type === "email") n += 4;
      if (/user|login|email|mail|phone|account/.test(name)) n += 3;
      return n;
    };
    return all.sort((a, b) => score(b) - score(a))[0] || null;
  };

  const nativeSet = (el, value) => {
    if (!el) return false;
    const proto = el.constructor && el.constructor.prototype;
    const d = proto ? Object.getOwnPropertyDescriptor(proto, "value") : null;
    if (d && d.set) d.set.call(el, value); else el.value = value;
    el.dispatchEvent(new Event("input", { bubbles: true }));
    el.dispatchEvent(new Event("change", { bubbles: true }));
    return true;
  };

  const css = (dark) => `
    :host { all: initial; }
    .box { font: 13px/1.35 "Segoe UI", system-ui, sans-serif; color: ${dark ? "#e8eaed" : "#202124"};
      background: ${dark ? "#292a2d" : "#fff"}; border: 1px solid ${dark ? "#3c4043" : "#dadce0"};
      border-radius: 12px; box-shadow: 0 8px 26px rgba(0,0,0,.38); overflow: hidden; }
    .head { padding: 10px 12px 8px; font-weight: 600; font-size: 13px; display: flex; gap: 8px; align-items: center; }
    .sub { padding: 0 12px 8px; color: ${dark ? "#9aa0a6" : "#5f6368"}; font-size: 12px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
    .row { display: flex; gap: 8px; align-items: center; padding: 8px 12px; cursor: pointer; }
    .row:hover { background: ${dark ? "#35363a" : "#f1f3f4"}; }
    .av { width: 24px; height: 24px; border-radius: 50%; background: ${dark ? "#3c4043" : "#e8eaed"};
      display: grid; place-items: center; font-size: 12px; flex: 0 0 auto; }
    .u { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
    .muted { color: ${dark ? "#9aa0a6" : "#5f6368"}; font-size: 12px; }
    .btn { border: 0; border-radius: 7px; padding: 6px 12px; font: inherit; cursor: pointer;
      background: ${dark ? "#3c4043" : "#f1f3f4"}; color: inherit; }
    .btn.primary { background: #1a73e8; color: #fff; }
    .btn.primary:hover { background: #1765cc; }
    .btn:hover { filter: brightness(1.08); }
    .actions { display: flex; gap: 8px; justify-content: flex-end; padding: 10px 12px; border-top: 1px solid ${dark ? "#3c4043" : "#e8eaed"}; }
    .key { position: fixed; width: 24px; height: 24px; border: 0; border-radius: 50%; cursor: pointer;
      background: ${dark ? "rgba(32,33,36,.9)" : "rgba(255,255,255,.95)"}; color: ${dark ? "#e8eaed" : "#3c4043"};
      box-shadow: 0 1px 5px rgba(0,0,0,.28); display: grid; place-items: center; padding: 0; }
    .key:hover { background: ${dark ? "#3c4043" : "#f1f3f4"}; }
    .key svg { width: 15px; height: 15px; }
    .warn { color: #f9ab00; font-size: 12px; padding: 0 12px 8px; }
    .toast { position: fixed; right: 16px; bottom: 16px; z-index: 2147483647; }
  `;

  const makeHost = (id) => {
    let h = document.getElementById(id);
    if (h) return h;
    const root = document.documentElement || document.body;
    if (!root) return null;
    h = document.createElement("div");
    h.id = id;
    h.style.cssText = "all:initial;position:fixed;z-index:2147483647;left:0;top:0;width:0;height:0;";
    root.appendChild(h);
    h.attachShadow({ mode: "open" });
    return h;
  };

  // Скрипт внедряется до построения документа: <html> может ещё не быть.
  // Раньше создание слоёв падало здесь, и страница оставалась без ключей.
  let iconHost, iconRoot, styleEl, iconLayer;
  let menuHost, menuRoot, menuStyle, menuBox;
  let bubbleHost, bubbleRoot, bubbleStyle, bubbleBox;
  let domReady = false;

  const applyTheme = () => {
    const dark = cfg.theme !== "light";
    if (styleEl) styleEl.textContent = css(dark);
    if (menuStyle) menuStyle.textContent = css(dark);
    if (bubbleStyle) bubbleStyle.textContent = css(dark);
  };

  const initDom = () => {
    if (domReady || !document.documentElement) return;
    domReady = true;
    iconHost = makeHost("__orvynPwIcons");
    iconRoot = iconHost.shadowRoot;
    styleEl = document.createElement("style");
    iconRoot.appendChild(styleEl);
    iconLayer = document.createElement("div");
    iconRoot.appendChild(iconLayer);

    menuHost = makeHost("__orvynPwMenu");
    menuRoot = menuHost.shadowRoot;
    menuStyle = document.createElement("style");
    menuRoot.appendChild(menuStyle);
    menuBox = document.createElement("div");
    menuRoot.appendChild(menuBox);

    bubbleHost = makeHost("__orvynPwBubble");
    bubbleRoot = bubbleHost.shadowRoot;
    bubbleStyle = document.createElement("style");
    bubbleRoot.appendChild(bubbleStyle);
    bubbleBox = document.createElement("div");
    bubbleRoot.appendChild(bubbleBox);

    applyTheme();
    new MutationObserver(() => scan()).observe(document.documentElement, { childList: true, subtree: true });
    start();
  };

  const keySvg = '<svg viewBox="0 0 24 24" fill="currentColor" aria-hidden="true"><path d="M12.65 10A5.99 5.99 0 0 0 7 6a6 6 0 0 0 0 12 5.99 5.99 0 0 0 5.65-4H13l2 2 2-2 2 2 2-4.5V9h-8.35zM7 15a3 3 0 1 1 0-6 3 3 0 0 1 0 6z"/></svg>';

  const placeIcons = () => {
    if (!iconLayer) return;
    for (const b of Array.from(iconLayer.querySelectorAll("button.__k"))) {
      const inp = b.__inp;
      if (!inp || !document.contains(inp) || !visible(inp) || !shouldShowKey(inp)) {
        b.style.display = "none";
        continue;
      }
      const r = inp.getBoundingClientRect();
      if (r.bottom < 0 || r.top > innerHeight) { b.style.display = "none"; continue; }
      b.style.display = "grid";
      b.style.left = Math.round(r.right - 30) + "px";
      b.style.top = Math.round(r.top + r.height / 2 - 12) + "px";
    }
  };

  const closeMenu = () => { if (menuBox) menuBox.textContent = ""; };
  const closeBubble = () => { if (bubbleBox) bubbleBox.textContent = ""; };

  const openMenu = (input, payload) => {
    if (!domReady) return;
    target = input;
    const box = document.createElement("div");
    box.className = "box";
    box.style.position = "fixed";
    box.style.width = "300px";
    box.style.maxWidth = "calc(100vw - 16px)";
    const r = input.getBoundingClientRect();
    box.style.left = Math.max(8, Math.min(r.left, innerWidth - 316)) + "px";
    box.style.top = Math.min(r.bottom + 6, innerHeight - 260) + "px";
    const head = document.createElement("div");
    head.className = "head";
    head.textContent = "Пароли ORVYN";
    box.appendChild(head);
    const sub = document.createElement("div");
    sub.className = "sub";
    sub.textContent = ORIGIN;
    box.appendChild(sub);
    if (loc.protocol === "http:") {
      const w = document.createElement("div");
      w.className = "warn";
      w.textContent = "Соединение не защищено. Пароль может быть перехвачен.";
      box.appendChild(w);
    }
    const accounts = (payload && payload.accounts) || [];
    if (payload && payload.locked) {
      const row = document.createElement("div");
      row.className = "row";
      row.innerHTML = '<span class="av">🔒</span><span class="u">Хранилище закрыто</span>';
      row.onclick = () => { post("openPanel"); closeMenu(); };
      box.appendChild(row);
    } else if (!accounts.length) {
      const row = document.createElement("div");
      row.className = "row";
      row.innerHTML = '<span class="av">＋</span><span class="u">Нет сохранённых паролей</span>';
      box.appendChild(row);
    } else {
      for (const a of accounts) {
        const row = document.createElement("div");
        row.className = "row";
        const av = document.createElement("span");
        av.className = "av";
        av.textContent = (a.username || "?").trim().charAt(0).toUpperCase() || "?";
        const u = document.createElement("span");
        u.className = "u";
        u.textContent = a.username || a.title || "Без логина";
        row.appendChild(av);
        row.appendChild(u);
        row.onclick = () => { post("fill", { id: a.id }); closeMenu(); };
        box.appendChild(row);
      }
    }
    if (cfg.generator) {
      const gen = document.createElement("div");
      gen.className = "row";
      gen.innerHTML = '<span class="av">✦</span><span class="u">Сгенерировать пароль</span>';
      gen.onclick = () => { generateFor(input); closeMenu(); };
      box.appendChild(gen);
    }
    menuBox.textContent = "";
    menuBox.appendChild(box);
    setTimeout(() => {
      const off = (e) => {
        if (!e.composedPath().includes(menuHost)) {
          closeMenu();
          document.removeEventListener("pointerdown", off, true);
        }
      };
      document.addEventListener("pointerdown", off, true);
    }, 0);
  };

  const generate = (len) => {
    const chars = "ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz23456789!@#$%^&*-_=+";
    const n = len || 20;
    const out = [];
    const max = Math.floor(4294967296 / chars.length) * chars.length;
    while (out.length < n) {
      const buf = new Uint32Array(n - out.length);
      crypto.getRandomValues(buf);
      for (const v of buf) {
        if (v < max) out.push(chars[v % chars.length]);
      }
    }
    return out.join("");
  };

  const generateFor = (input) => {
    const p = input || passFields()[0];
    if (!p) return;
    const value = generate(20);
    const form = p.form || p.closest("form") || document;
    const all = Array.from(form.querySelectorAll('input[type="password"]')).filter(visible);
    for (const f of all) nativeSet(f, value);
    if (!all.length) nativeSet(p, value);
    p.focus();
    toast("Сильный пароль создан. Сохрани форму, чтобы ORVYN запомнил его.");
  };

  const toast = (text) => {
    if (!document.documentElement) return;
    let h = document.getElementById("__orvynPwToast");
    if (!h) {
      h = document.createElement("div");
      h.id = "__orvynPwToast";
      h.style.cssText = "all:initial;position:fixed;z-index:2147483647;left:0;top:0;width:0;height:0;";
      (document.documentElement || document.body).appendChild(h);
      h.attachShadow({ mode: "open" });
    }
    const r = h.shadowRoot;
    r.innerHTML = "";
    const st = document.createElement("style");
    st.textContent = css(cfg.theme !== "light");
    r.appendChild(st);
    const box = document.createElement("div");
    box.className = "box toast";
    const head = document.createElement("div");
    head.className = "head";
    head.textContent = text;
    box.appendChild(head);
    r.appendChild(box);
    clearTimeout(h.__t);
    h.__t = setTimeout(() => { r.innerHTML = ""; }, 4200);
  };

  const showPrompt = (payload) => {
    if (!domReady || !TOP || cfg.private || !cfg.saveOffer) return;
    const box = document.createElement("div");
    box.className = "box";
    box.style.position = "fixed";
    box.style.right = "12px";
    box.style.top = "8px";
    box.style.width = "340px";
    box.style.maxWidth = "calc(100vw - 24px)";
    const head = document.createElement("div");
    head.className = "head";
    head.textContent = payload.kind === "update" ? "Обновить пароль?" : "Сохранить пароль?";
    box.appendChild(head);
    const sub = document.createElement("div");
    sub.className = "sub";
    sub.textContent = payload.origin;
    box.appendChild(sub);
    const acc = document.createElement("div");
    acc.className = "row";
    acc.style.cursor = "default";
    const av = document.createElement("span");
    av.className = "av";
    av.textContent = "🔑";
    const who = document.createElement("span");
    who.className = "u";
    who.textContent = payload.username || "Без логина";
    const val = document.createElement("span");
    val.className = "u";
    val.style.flex = "1 1 auto";
    val.style.textAlign = "right";
    val.textContent = "••••••••";
    let shown = false;
    val.onclick = () => {
      shown = !shown;
      val.textContent = shown ? (payload.password || "") : "••••••••";
    };
    const eye = document.createElement("button");
    eye.className = "btn";
    eye.style.padding = "4px 8px";
    eye.textContent = "показать";
    eye.onclick = () => {
      shown = !shown;
      val.textContent = shown ? (payload.password || "") : "••••••••";
      eye.textContent = shown ? "скрыть" : "показать";
    };
    acc.appendChild(av);
    acc.appendChild(who);
    acc.appendChild(val);
    acc.appendChild(eye);
    box.appendChild(acc);
    const acts = document.createElement("div");
    acts.className = "actions";
    const never = document.createElement("button");
    never.className = "btn";
    never.textContent = "Никогда для этого сайта";
    never.onclick = () => { post("never"); closeBubble(); };
    const close = document.createElement("button");
    close.className = "btn";
    close.textContent = "Закрыть";
    close.onclick = () => { post("dismiss"); closeBubble(); };
    const save = document.createElement("button");
    save.className = "btn primary";
    save.textContent = payload.kind === "update" ? "Обновить" : "Сохранить";
    save.onclick = () => { post("save"); closeBubble(); };
    acts.appendChild(never);
    acts.appendChild(close);
    acts.appendChild(save);
    box.appendChild(acts);
    bubbleBox.textContent = "";
    bubbleBox.appendChild(box);
  };

  const submitPayload = (form) => {
    const fields = form
      ? Array.from(form.querySelectorAll('input[type="password"]')).filter(visible)
      : passFields();
    const p = fields[0];
    if (!p || !p.value) return null;
    const u = userField(p);
    return { field: p, username: u ? u.value : "", password: p.value };
  };

  const firePending = () => {
    if (!pendingSubmit) return;
    const d = pendingSubmit;
    pendingSubmit = null;
    post("submit", { username: d.username, password: d.password });
  };

  const checkPending = (d) => {
    if (pendingSubmit !== d) return;
    const f = d.field;
    const gone = !f || !document.contains(f) || !visible(f);
    if (gone) firePending();
  };

  // Chrome показывает пузырь после успешного входа: ждём, пока форма
  // исчезнет или страница начнёт переход, а не сохраняем при каждой отправке.
  const maybeSubmit = (form) => {
    const data = submitPayload(form);
    if (!data) return;
    const now = Date.now();
    if (now - lastSubmit.at < 4000 && lastSubmit.user === data.username && lastSubmit.pass === data.password) return;
    lastSubmit = { at: now, user: data.username, pass: data.password };
    pendingSubmit = { field: data.field, username: data.username, password: data.password, at: now };
    const d = pendingSubmit;
    setTimeout(() => checkPending(d), 600);
    setTimeout(() => checkPending(d), 1600);
    setTimeout(() => { if (pendingSubmit === d) pendingSubmit = null; }, 6000);
  };

  const scan = () => {
    if (!iconLayer) return;
    for (const b of Array.from(iconLayer.querySelectorAll("button.__k"))) {
      const inp = b.__inp;
      if (!inp || !document.contains(inp) || !cfg.autofill || !shouldShowKey(inp)) {
        if (inp) inp.__orvynKey = null;
        b.remove();
      }
    }
    if (!cfg.autofill) return;
    const fields = passFields();
    for (const p of fields) {
      if (!shouldShowKey(p)) continue;
      if (p.__orvynKey && document.contains(p.__orvynKey)) continue;
      const b = document.createElement("button");
      b.className = "key __k";
      b.type = "button";
      b.title = "Пароли ORVYN";
      b.innerHTML = keySvg;
      b.__inp = p;
      b.addEventListener("mousedown", (e) => { e.preventDefault(); e.stopPropagation(); });
      b.addEventListener("click", (e) => {
        e.preventDefault();
        e.stopPropagation();
        target = p;
        post("list");
      });
      p.__orvynKey = b;
      iconLayer.appendChild(b);
      const u = userField(p);
      if (u && !u.__orvynKey) {
        const b2 = document.createElement("button");
        b2.className = "key __k";
        b2.type = "button";
        b2.title = "Пароли ORVYN";
        b2.innerHTML = keySvg;
        b2.__inp = u;
        b2.addEventListener("mousedown", (e) => { e.preventDefault(); e.stopPropagation(); });
        b2.addEventListener("click", (e) => {
          e.preventDefault();
          e.stopPropagation();
          target = p;
          post("list");
        });
        u.__orvynKey = b2;
        iconLayer.appendChild(b2);
      }
    }
    placeIcons();
  };

  // --- сообщения из Rust -------------------------------------------------
  const api = {
    config(c) {
      cfg = Object.assign(cfg, c || {});
      applyTheme();
      if (cfg.tip && cfg.count > 0 && !tipShown && TOP) {
        tipShown = true;
        setTimeout(() => toast("У этого сайта " + cfg.count + " сохранённых паролей. Нажми ключ у поля входа."), 900);
      }
      scan();
    },
    accounts(payload) {
      const input = target && document.contains(target) ? target : passFields()[0];
      if (!input) return;
      openMenu(input, payload || { accounts: [] });
    },
    fill(payload) {
      if (!payload || payload.origin !== ORIGIN) return;
      const input = target && document.contains(target) ? target : passFields()[0];
      if (!input) return;
      const form = input.form || input.closest("form") || document;
      const p = Array.from(form.querySelectorAll('input[type="password"]')).filter(visible)[0] || input;
      const u = userField(p);
      if (u && payload.username) nativeSet(u, payload.username);
      if (payload.password) nativeSet(p, payload.password);
      (u || p).focus();
      toast("Логин и пароль подставлены");
    },
    prompt(payload) { showPrompt(payload || {}); },
    done(ok) {
      closeBubble();
      if (ok) toast("Пароль сохранён в ORVYN");
    },
    error(code) {
      if (code === "locked") toast("Открой хранилище паролей в ORVYN");
      else if (code === "private") toast("В приватном окне подстановка паролей выключена");
      else toast("Не удалось подставить пароль");
    },
  };
  Object.freeze(api);
  // Страница не должна подменить объект и подсмотреть аргументы подстановки.
  try {
    Object.defineProperty(window, "__orvynPw", {
      value: api, writable: false, configurable: false, enumerable: false,
    });
  } catch (e) {
    window.__orvynPw = api;
  }

  // --- события -----------------------------------------------------------
  document.addEventListener("submit", (e) => {
    if (e.target && e.target.tagName === "FORM") maybeSubmit(e.target);
  }, true);

  document.addEventListener("keydown", (e) => {
    if (e.key === "Enter" && e.target && e.target.type === "password") {
      const form = e.target.form || e.target.closest("form");
      if (form) maybeSubmit(form);
    }
    if (e.key === "Escape") { closeMenu(); closeBubble(); }
  }, true);

  document.addEventListener("click", (e) => {
    const b = e.target && e.target.closest && e.target.closest('button,input[type="submit"]');
    if (!b) return;
    const form = b.form || b.closest("form");
    if (form && form.querySelector('input[type="password"]')) maybeSubmit(form);
  }, true);

  addEventListener("pagehide", firePending);

  const start = () => {
    scan();
    post("hello");
    setTimeout(scan, 600);
    setTimeout(scan, 1800);
    setTimeout(scan, 4000);
  };

  // Ждём появления корня документа. MutationObserver на document работает и до
  // создания <html>, DOMContentLoaded — запасной путь.
  if (document.documentElement) {
    initDom();
  } else {
    const mo = new MutationObserver(() => {
      if (document.documentElement) {
        mo.disconnect();
        initDom();
      }
    });
    mo.observe(document, { childList: true, subtree: true });
    document.addEventListener("DOMContentLoaded", () => {
      mo.disconnect();
      initDom();
    }, { once: true });
  }

  addEventListener("scroll", placeIcons, { passive: true, capture: true });
  addEventListener("resize", placeIcons, { passive: true });

  // SPA: повторная проверка адреса без повторного запуска скрипта.
  let lastHref = loc.href;
  setInterval(() => {
    if (loc.href !== lastHref) {
      lastHref = loc.href;
      closeMenu();
      closeBubble();
      lastSubmit = { at: 0, user: "", pass: "" };
      pendingSubmit = null;
      post("hello");
      setTimeout(scan, 400);
    }
  }, 900);
})();
