// Авто-тест раскладки ORVYN: контентный WebView должен начинаться ровно
// под верхней строкой (chrome_rows), для всех пресетов, при включённой и
// выключенной полосе закладок и после resize окна.
//
// Тест только читает состояние и меняет настройки через штатный IPC
// (window.ipc.postMessage), без SendInput и без фокуса окна. Поэтому его
// можно гонять, пока пользователь работает в другой программе.
//
// Запуск:
//   $env:ORVYN_CDP_PORT="9455"
//   node tools/layout-test.js
//   node tools/layout-test.js --self-check      # проверка, что тест падает при расхождении
//   node tools/layout-test.js --pid 1234        # окно для resize (иначе ищется сам)
//
// Код возврата: 0 — все проверки прошли, 1 — есть расхождения.

const { execFileSync } = require("child_process");
const fs = require("fs");
const path = require("path");

const PORT = process.env.ORVYN_CDP_PORT || "9222";
const BASE = `http://127.0.0.1:${PORT}`;
const HELPER =
  process.env.ORVYN_PERF_HELPER || "D:\\build\\perf\\bin\\PerfInput.exe";
const OUT =
  process.env.ORVYN_LAYOUT_OUT || "D:\\build\\qa\\layout-test.json";
const TOL = 1.5; // px: WebView2 округляет границы до целых пикселей

const argv = process.argv.slice(2);
const flag = (name) => argv.includes("--" + name);
const opt = (name, def) => {
  const i = argv.indexOf("--" + name);
  return i >= 0 && argv[i + 1] ? argv[i + 1] : def;
};
const SELF_CHECK = flag("self-check");
const PID_ARG = Number(opt("pid", "0")) || 0;

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const r1 = (v) => Math.round(v * 10) / 10;

// ---------------------------------------------------------------- CDP

function connect(url) {
  return new Promise((resolve, reject) => {
    const ws = new WebSocket(url);
    let id = 0;
    const pending = new Map();
    ws.onmessage = (ev) => {
      const m = JSON.parse(ev.data);
      if (m.id && pending.has(m.id)) {
        pending.get(m.id)(m);
        pending.delete(m.id);
      }
    };
    ws.onerror = () => reject(new Error("CDP websocket error"));
    ws.onopen = () =>
      resolve({
        send(method, params) {
          return new Promise((res) => {
            const n = ++id;
            pending.set(n, res);
            ws.send(JSON.stringify({ id: n, method, params: params || {} }));
          });
        },
        close() {
          ws.close();
        },
      });
  });
}

async function evalOn(tab, expression, timeoutMs) {
  const timer = new Promise((_, rej) =>
    setTimeout(() => rej(new Error("CDP eval timeout")), timeoutMs || 5000)
  );
  const c = await Promise.race([connect(tab.webSocketDebuggerUrl), timer]);
  try {
    const r = await Promise.race([
      c.send("Runtime.evaluate", {
        expression,
        returnByValue: true,
        awaitPromise: true,
      }),
      timer,
    ]);
    if (r.result && r.result.exceptionDetails) {
      throw new Error(
        r.result.exceptionDetails.exception?.description ||
          r.result.exceptionDetails.text ||
          "JS error"
      );
    }
    return r.result && r.result.result ? r.result.result.value : undefined;
  } finally {
    c.close();
  }
}

async function targets() {
  const list = await (await fetch(`${BASE}/json/list`)).json();
  return list.filter((t) => t.type === "page");
}

async function findUi() {
  for (const t of await targets()) {
    try {
      if (await evalOn(t, "!!document.getElementById('panel')", 3000)) return t;
    } catch (e) {
      // не интерфейс или страница ещё грузится
    }
  }
  throw new Error(
    `интерфейс ORVYN не найден на CDP ${PORT}; запусти браузер с ORVYN_CDP_PORT`
  );
}

const HOOK = `(() => {
  if (window.__layoutPrev) return window.__layoutSeq || 0;
  window.__layoutPrev = window.render;
  window.__layoutSeq = window.__layoutSeq || 0;
  window.render = function (s) {
    try {
      window.__layoutSeq++;
      window.__layoutState = {
        seq: window.__layoutSeq,
        tabbar: Number(s.chromeTabbar) || 0,
        toolbar: Number(s.chromeToolbar) || 0,
        bookmarks: Number(s.chromeBookmarks) || 0,
        uiStyle: s.uiStyle || "",
        bookmarksBar: !!s.bookmarksBar,
        toolbarHidden: !!s.toolbarHidden,
        addressRow: !!s.addressRow,
        at: Date.now()
      };
    } catch (e) {}
    return window.__layoutPrev.apply(this, arguments);
  };
  return window.__layoutSeq || 0;
})()`;

async function installHook(ui) {
  return evalOn(ui, HOOK, 5000);
}

function ipc(ui, obj) {
  const payload = JSON.stringify(obj).replace(/\\/g, "\\\\").replace(/'/g, "\\'");
  return evalOn(
    ui,
    `(() => { window.ipc.postMessage('${payload}'); return true; })()`,
    5000
  );
}

async function waitState(ui, pred, timeoutMs) {
  const t0 = Date.now();
  while (Date.now() - t0 < (timeoutMs || 5000)) {
    const st = await evalOn(
      ui,
      "window.__layoutState ? JSON.parse(JSON.stringify(window.__layoutState)) : null",
      3000
    );
    if (st && pred(st)) return st;
    await sleep(60);
  }
  return null;
}

async function waitSeqAfter(ui, seq, timeoutMs) {
  return waitState(ui, (st) => st.seq > seq, timeoutMs);
}

// ---------------------------------------------------------------- измерения

const UI_MEASURE = `(() => {
  const box = (id) => {
    const el = document.getElementById(id);
    if (!el) return null;
    const r = el.getBoundingClientRect();
    const cs = getComputedStyle(el);
    return {
      h: r.height,
      top: r.top,
      bottom: r.bottom,
      styleH: el.style.height,
      display: cs.display,
      boxSizing: cs.boxSizing
    };
  };
  return JSON.parse(JSON.stringify({
    seq: window.__layoutSeq || 0,
    rows: window.__layoutState || null,
    ih: innerHeight,
    iw: innerWidth,
    dpr: devicePixelRatio,
    tabbar: box("tabbar"),
    toolbar: box("toolbar"),
    bookmarksbar: box("bookmarksbar"),
    bmClass: document.body.classList.contains("bm-visible"),
    panelOpen: !!(document.getElementById("panel") && document.getElementById("panel").classList.contains("open"))
  }));
})()`;

async function measure(ui) {
  const u = await evalOn(ui, UI_MEASURE, 5000);
  if (!u || !u.rows) throw new Error("состояние раскладки не получено (hook?)");

  const contents = [];
  for (const t of await targets()) {
    if (t.id === ui.id) continue;
    try {
      const c = await evalOn(
        t,
        "({vis: document.visibilityState, ih: innerHeight, iw: innerWidth, dpr: devicePixelRatio, url: location.href, rs: document.readyState})",
        3000
      );
      if (c && c.ih > 0) contents.push(Object.assign({ title: t.title }, c));
    } catch (e) {
      // вкладка закрылась/грузится — не участвует
    }
  }

  let content = contents.find((c) => c.vis === "visible");
  let contentNote = content ? "" : "нет visible-вкладки, взята первая доступная";
  if (!content) content = contents[0] || null;
  if (!content) throw new Error("активная контентная вкладка не найдена");

  return { ui: u, content, contents, contentNote };
}

// ---------------------------------------------------------------- проверки

const results = [];

function check(name, ok, detail) {
  results.push({ name, ok: !!ok, detail: detail || "" });
  console.log(`${ok ? "OK  " : "FAIL"} ${name}${detail ? " — " + detail : ""}`);
  return !!ok;
}

function verifyLayout(label, m) {
  const u = m.ui;
  const st = u.rows;
  const c = m.content;
  const rowsSum = st.tabbar + st.toolbar + st.bookmarks;
  const domHeights = [u.tabbar, u.toolbar, u.bookmarksbar]
    .map((b) => (b ? b.h : 0))
    .reduce((a, b) => a + b, 0);
  const scale = c.dpr / u.dpr; // WebView2 zoom активной вкладки
  const expH = (u.ih - rowsSum) / scale;
  const expW = u.iw / scale;
  const dH = c.ih - expH;
  const dW = c.iw - expW;
  const dDom = domHeights - rowsSum;

  const stackOk =
    !!u.tabbar &&
    !!u.toolbar &&
    Math.abs(u.tabbar.top) <= TOL &&
    Math.abs(u.toolbar.top - (u.tabbar.top + u.tabbar.h)) <= TOL &&
    !!u.bookmarksbar &&
    (st.bookmarks === 0 ||
      Math.abs(u.bookmarksbar.top - (u.toolbar.top + u.toolbar.h)) <= TOL);

  const bmOk = st.bookmarks > 0 ? u.bookmarksbar.display !== "none" : u.bookmarksbar.display === "none";

  check(
    `${label}: контент начинается под строкой`,
    Math.abs(dH) <= TOL && Math.abs(dW) <= TOL,
    `окно ui=${u.iw}x${u.ih}, строка=${r1(rowsSum)}px, контент=${c.iw}x${c.ih}, ожидалось=${r1(expW)}x${r1(expH)}, Δh=${r1(dH)} Δw=${r1(dW)}`
  );
  check(
    `${label}: высоты DOM = chrome_rows`,
    Math.abs(dDom) <= 0.6,
    `DOM=${r1(domHeights)}px, state=${r1(rowsSum)}px, Δ=${r1(dDom)}`
  );
  check(
    `${label}: ряды стоят друг под другом`,
    stackOk,
    `tabbar=${r1(u.tabbar.h)}@${r1(u.tabbar.top)}, toolbar=${r1(u.toolbar.h)}@${r1(u.toolbar.top)}, bm=${r1(u.bookmarksbar.h)}@${r1(u.bookmarksbar.top)}`
  );
  check(
    `${label}: видимость полосы закладок`,
    bmOk,
    `bookmarks=${r1(st.bookmarks)}px, display=${u.bookmarksbar.display}, bm-visible=${u.bmClass}`
  );

  return {
    label,
    preset: st.uiStyle,
    bookmarksBar: st.bookmarksBar,
    rows: { tabbar: st.tabbar, toolbar: st.toolbar, bookmarks: st.bookmarks },
    ui: { ih: u.ih, iw: u.iw, dpr: u.dpr },
    content: { ih: c.ih, iw: c.iw, dpr: c.dpr, url: c.url, zoom: r1(scale * 100) / 100 },
    domSum: r1(domHeights),
    expected: { h: r1(expH), w: r1(expW) },
    delta: { h: r1(dH), w: r1(dW) },
  };
}

// ---------------------------------------------------------------- resize

function helper(args, timeoutMs) {
  try {
    const out = execFileSync(HELPER, args, {
      encoding: "utf8",
      timeout: timeoutMs || 8000,
    }).trim();
    const line = out.split(/\r?\n/).filter(Boolean).pop() || "";
    return JSON.parse(line);
  } catch (e) {
    return { ok: false, err: String(e.message || e) };
  }
}

function discoverPid() {
  if (PID_ARG) return PID_ARG;
  try {
    const out = execFileSync(
      "powershell",
      [
        "-NoProfile",
        "-Command",
        "@(Get-Process ORVYN -ErrorAction SilentlyContinue | Where-Object { $_.MainWindowHandle -ne 0 } | Select-Object -ExpandProperty Id) -join ','",
      ],
      { encoding: "utf8", timeout: 15000 }
    ).trim();
    const ids = out
      .split(",")
      .map((s) => Number(s.trim()))
      .filter(Boolean);
    if (ids.length === 1) return ids[0];
    if (ids.length > 1)
      console.log(
        `  внимание: найдено несколько окон ORVYN (${ids.join(", ")}), resize пропущен; задай --pid`
      );
  } catch (e) {
    // нет helper/прав — resize пропускаем
  }
  return 0;
}

// SetWindowPos задаёт внешний прямоугольник вместе с невидимыми рамками,
// а DWM-bounds их не включает. Поэтому подгоняем клиентский размер итеративно:
// 2–3 шага сходятся к нужному client rect при любом DPI.
async function resizeClient(pid, cw, ch) {
  for (let i = 0; i < 4; i++) {
    const win = helper(["wrect", String(pid)]);
    const cli = helper(["client", String(pid)]);
    if (!win.ok || !cli.ok) return null;
    if (Math.abs(cli.w - cw) <= 1 && Math.abs(cli.h - ch) <= 1) return cli;
    helper([
      "resize",
      String(pid),
      String(win.w + (cw - cli.w)),
      String(win.h + (ch - cli.h)),
    ]);
    await sleep(180);
  }
  return helper(["client", String(pid)]);
}

async function resizeCheck(ui, pid) {
  if (!fs.existsSync(HELPER)) {
    check("resize: окно меняет размер и контент следует за ним", false, `нет ${HELPER}`);
    return null;
  }
  const cli0 = helper(["client", String(pid)]);
  if (!cli0.ok) {
    check("resize: окно меняет размер и контент следует за ним", false, "окно по PID не найдено");
    return null;
  }
  const targetCW = Math.max(900, cli0.w - 160);
  const targetCH = Math.max(600, cli0.h - 140);

  const before = await measure(ui);
  const got = await resizeClient(pid, targetCW, targetCH);
  if (!got) {
    check("resize: окно меняет размер", false, "resize не выполнился");
    return null;
  }

  let after = null;
  const t0 = Date.now();
  while (Date.now() - t0 < 4000) {
    after = await measure(ui);
    if (after.ui.iw !== before.ui.iw || after.ui.ih !== before.ui.ih) break;
    await sleep(100);
  }
  const resized = after && (after.ui.iw !== before.ui.iw || after.ui.ih !== before.ui.ih);
  check(
    "resize: окно меняет размер",
    !!resized,
    `client ${cli0.w}x${cli0.h} -> ${got.w}x${got.h}, ui ${before.ui.iw}x${before.ui.ih} -> ${after ? after.ui.iw + "x" + after.ui.ih : "?"}`
  );
  let evidence = null;
  if (resized) evidence = verifyLayout("resize", after);

  // вернуть исходный клиентский размер
  await resizeClient(pid, cli0.w, cli0.h);
  await sleep(300);
  return evidence;
}

// ---------------------------------------------------------------- сценарии

async function apply(ui, key, value) {
  const before = await evalOn(ui, "window.__layoutSeq || 0", 3000);
  await ipc(ui, { cmd: "set", key, value });
  const st = await waitSeqAfter(ui, before, 5000);
  if (!st) throw new Error(`настройка ${key} не применилась (нет нового render)`);
  return st;
}

async function selfCheck(ui) {
  console.log("\n-- self-check: тест обязан заметить расхождение --");
  const m = await measure(ui);
  const st = m.ui.rows;
  const bogus = Math.round(st.toolbar) + 26;
  await evalOn(
    ui,
    `(() => { const el = document.getElementById("toolbar"); el.style.height = "${bogus}px"; return true; })()`,
    3000
  );
  await sleep(120);
  const broken = await measure(ui);
  const rowsSum = st.tabbar + st.toolbar + st.bookmarks;
  const domSum =
    (broken.ui.tabbar ? broken.ui.tabbar.h : 0) +
    (broken.ui.toolbar ? broken.ui.toolbar.h : 0) +
    (broken.ui.bookmarksbar ? broken.ui.bookmarksbar.h : 0);
  const dDom = domSum - rowsSum;
  check(
    "self-check: подмена высоты тулбара ловится",
    Math.abs(dDom) > 0.6,
    `DOM=${r1(domSum)}px, chrome_rows=${r1(rowsSum)}px, Δ=${r1(dDom)}`
  );

  // вернуть настоящую высоту повторным render
  const before = await evalOn(ui, "window.__layoutSeq || 0", 3000);
  await ipc(ui, { cmd: "set", key: "uiStyle", value: st.uiStyle });
  await waitSeqAfter(ui, before, 5000);
  await sleep(150);
  const restored = await measure(ui);
  const dH2 =
    restored.content.ih -
    (restored.ui.ih - (st.tabbar + st.toolbar + st.bookmarks)) /
      (restored.content.dpr / restored.ui.dpr);
  check("self-check: после восстановления раскладка снова верна", Math.abs(dH2) <= TOL, `Δ=${r1(dH2)}`);
}

async function main() {
  console.log(`layout-test: CDP ${PORT}`);
  const ui = await findUi();
  await installHook(ui);

  // Исходные настройки — чтобы вернуть их в конце. Пресет не трогаем:
  // переключаем только полосу закладок (toggle), иначе тест затирал бы
  // выбранный пользователем пресет (был реальный баг: всегда возвращал orvyn).
  let seq0 = await evalOn(ui, "window.__layoutSeq || 0", 3000);
  await ipc(ui, { cmd: "toggle", name: "bookmarksBar" });
  let st = await waitSeqAfter(ui, seq0, 5000);
  if (!st) throw new Error("render не приходит после toggle bookmarksBar");
  const original = {
    uiStyle: st.uiStyle,
    bookmarksBar: !st.bookmarksBar,
    toolbarHidden: st.toolbarHidden,
  };
  seq0 = st.seq;
  await ipc(ui, { cmd: "toggle", name: "bookmarksBar" });
  st = await waitState(ui, (s) => s.seq > seq0 && s.bookmarksBar === original.bookmarksBar, 5000);

  if (original.toolbarHidden) await ipc(ui, { cmd: "toggle", name: "toolbarHidden" });
  st = await waitState(ui, (s) => !s.toolbarHidden, 5000);

  console.log(
    `  исходно: пресет=${original.uiStyle}, закладки=${original.bookmarksBar}, тулбар скрыт=${original.toolbarHidden}`
  );

  const evidence = [];
  const presets = ["orvyn", "chrome", "firefox", "apple", "helium"];

  for (const preset of presets) {
    for (const bm of [false, true]) {
      const s = await apply(ui, "uiStyle", preset);
      const seq = s.seq;
      await ipc(ui, { cmd: "set", key: "bookmarksBar", value: bm });
      const got = await waitState(
        ui,
        (x) => x.seq > seq && x.uiStyle === preset && x.bookmarksBar === bm,
        5000
      );
      if (!got) {
        check(`${preset}/закладки ${bm ? "вкл" : "выкл"}: состояние применилось`, false, "нет render");
        continue;
      }
      await sleep(180);
      const m = await measure(ui);
      const label = `${preset}, закладки ${bm ? "вкл" : "выкл"}`;
      evidence.push(verifyLayout(label, m));
    }
  }

  const pid = discoverPid();
  if (pid) {
    await apply(ui, "uiStyle", original.uiStyle);
    await ipc(ui, { cmd: "set", key: "bookmarksBar", value: true });
    await sleep(250);
    const e = await resizeCheck(ui, pid);
    if (e) evidence.push(e);
  } else {
    check("resize: окно меняет размер и контент следует за ним", false, "PID окна не найден");
  }

  if (SELF_CHECK) await selfCheck(ui);

  // вернуть исходные настройки
  await apply(ui, "uiStyle", original.uiStyle);
  await ipc(ui, { cmd: "set", key: "bookmarksBar", value: original.bookmarksBar });
  await sleep(150);
  if (original.toolbarHidden) await ipc(ui, { cmd: "toggle", name: "toolbarHidden" });
  const back = await waitState(
    ui,
    (s) => s.uiStyle === original.uiStyle && s.bookmarksBar === original.bookmarksBar,
    5000
  );
  check(
    "настройки возвращены как были",
    !!back,
    `пресет=${back ? back.uiStyle : "?"}, закладки=${back ? back.bookmarksBar : "?"}`
  );

  fs.mkdirSync(path.dirname(OUT), { recursive: true });
  fs.writeFileSync(
    OUT,
    JSON.stringify(
      {
        started: new Date().toISOString(),
        port: PORT,
        pid,
        tolerancePx: TOL,
        original,
        evidence,
        checks: results,
        passed: results.filter((r) => r.ok).length,
        failed: results.filter((r) => !r.ok).length,
      },
      null,
      2
    )
  );
  console.log(`\nсохранено: ${OUT}`);

  const failed = results.filter((r) => !r.ok);
  console.log(
    `\n${failed.length ? "ПРОВАЛЕНО: " + failed.length : "ВСЕ ПРОВЕРКИ ПРОЙДЕНЫ"} (${results.length} проверок)`
  );
  process.exit(failed.length ? 1 : 0);
}

main().catch((e) => {
  console.error("ОШИБКА:", e.message || e);
  process.exit(1);
});
