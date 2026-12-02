// ORVYN chaos runner: random UI input + IPC for N minutes, invariant checks.
// Usage: node tools/chaos.js --port 9336 --minutes 120 --log D:\build\qa\chaos.jsonl
const fs = require("fs");
const { spawn } = require("child_process");
const { sleep, connect, findUi } = require("./lib/cdp.js");

const args = process.argv.slice(2);
const opt = (name, def) => { const i = args.indexOf("--" + name); return i >= 0 ? args[i + 1] : def; };
const PORT = Number(opt("port", 9336));
const MINUTES = Number(opt("minutes", 120));
const LOG = opt("log", "D:\\build\\qa\\chaos.jsonl");
const RUN_ROOT = opt("data", "D:\\build\\qa\\chaos-run");
const EXE = opt("exe", RUN_ROOT + "\\bin\\ORVYN.exe");
const PANELS = ["", "settings", "downloads", "bookmarks", "history", "menu", "shield", "about", "tabs", "groups", "performance", "extensions", "profile", "clean", "import", "custom"];

fs.mkdirSync(require("path").dirname(LOG), { recursive: true });
const log = fs.createWriteStream(LOG, { flags: "a" });

let ui = null, client = null, exceptions = 0, errors = 0, actions = 0;
const t0 = Date.now();
const endAt = t0 + MINUTES * 60000;

function write(obj) { log.write(JSON.stringify({ ts: new Date().toISOString(), ...obj }) + "\n"); }

// Свёрнутый запуск: окно не забирает фокус у игры. Нужен, если хаос-клик
// всё-таки закрыл браузер (меню «Выход») — тест продолжается, а не падает.
function launchApp() {
  const env = Object.assign({}, process.env, {
    ORVYN_DATA_DIR: RUN_ROOT + "\\data",
    APPDATA: RUN_ROOT + "\\appdata",
    LOCALAPPDATA: RUN_ROOT + "\\localappdata",
    ORVYN_CDP_PORT: String(PORT),
  });
  const ps = `Start-Process -FilePath '${EXE}' -ArgumentList '--profile','chaos' -WorkingDirectory '${RUN_ROOT}\\bin' -WindowStyle Minimized`;
  try { spawn("powershell", ["-NoProfile", "-Command", ps], { env, stdio: "ignore", windowsHide: true }); } catch (_) {}
}

async function attachWithRelaunch() {
  for (let i = 0; i < 90; i++) {
    try {
      return await attach();
    } catch (e) {
      if (i % 10 === 0) { write({ event: "relaunch", attempt: i / 10, error: String(e.message || e) }); launchApp(); }
      await sleep(1000);
    }
  }
  return null;
}

// Точка под курсором: не жмём «Выход», «Закрыть окно», «Свернуть/Развернуть».
async function safePoint() {
  const dims = (await evaluate("({w: innerWidth, h: innerHeight})")) || { w: 1280, h: 800 };
  for (let t = 0; t < 6; t++) {
    const x = Math.round(dims.w * (0.08 + Math.random() * 0.84));
    const y = Math.round(dims.h * (0.12 + Math.random() * 0.72));
    let info = null;
    try {
      info = await withTimeout(
        evaluate(`(() => { const e = document.elementFromPoint(${x}, ${y}); if (!e) return null;
          const a = e.closest('[data-a]'); const b = e.closest('button');
          return { a: a ? a.getAttribute('data-a') : '', id: e.id || '',
                   txt: (b ? b.innerText : '').slice(0, 40) }; })()`),
        2000, "hit"
      );
    } catch (_) {}
    const s = JSON.stringify(info || {});
    if (!/winClose|winMin|winMax|quit/i.test(s) && !/Выход|Закрыть окно|Свернуть|Развернуть/i.test(s)) {
      return { x, y };
    }
  }
  return null;
}

async function attach() {
  ui = await findUi(PORT);
  if (!ui) throw new Error("UI target not found");
  client = await connect(ui.webSocketDebuggerUrl);
  await client.send("Runtime.enable");
  client.ws.addEventListener("message", (ev) => {
    try { const m = JSON.parse(ev.data); if (m.method === "Runtime.exceptionThrown") exceptions++; } catch (_) {}
  });
  const size = await evaluate("({w:innerWidth,h:innerHeight})");
  return size || { w: 1280, h: 800 };
}

async function evaluate(expression) {
  if (!client) return undefined;
  const r = await client.send("Runtime.evaluate", { expression, returnByValue: true, awaitPromise: true, userGesture: true });
  if (r.result && r.result.exceptionDetails) throw new Error(r.result.exceptionDetails.text || "JS error");
  return r.result && r.result.result ? r.result.result.value : undefined;
}

async function withTimeout(p, ms, label) {
  let timer;
  const timeout = new Promise((_, rej) => { timer = setTimeout(() => rej(new Error("timeout: " + label)), ms); });
  try { return await Promise.race([p, timeout]); } finally { clearTimeout(timer); }
}

async function key(key, code, vk, modifiers = 0) {
  await client.send("Input.dispatchKeyEvent", { type: "keyDown", key, code, windowsVirtualKeyCode: vk, nativeVirtualKeyCode: vk, modifiers });
  await client.send("Input.dispatchKeyEvent", { type: "keyUp", key, code, windowsVirtualKeyCode: vk, nativeVirtualKeyCode: vk, modifiers });
}

async function click(x, y) {
  await client.send("Input.dispatchMouseEvent", { type: "mouseMoved", x, y, button: "none" });
  await client.send("Input.dispatchMouseEvent", { type: "mousePressed", x, y, button: "left", clickCount: 1 });
  await client.send("Input.dispatchMouseEvent", { type: "mouseReleased", x, y, button: "left", clickCount: 1 });
}

(async () => {
  let size = await attachWithRelaunch();
  if (!size) throw new Error("UI target not found after relaunch attempts");
  write({ event: "start", port: PORT, minutes: MINUTES });
  while (Date.now() < endAt) {
    if (!client || !ui) {
      size = await attachWithRelaunch();
      if (!size) throw new Error("UI target lost");
    }
    const roll = Math.random();
    let action = "click", detail = "";
    try {
      if (roll < 0.45) {
        const pt = await safePoint();
        if (!pt) { detail = "skipped-guard"; }
        else {
          await withTimeout(click(pt.x, pt.y), 3000, "click");
          detail = `${pt.x},${pt.y}`;
        }
      } else if (roll < 0.62) {
        const keys = [["t", "KeyT", 84, 2], ["w", "KeyW", 87, 2], ["Tab", "Tab", 9, 2], ["Escape", "Escape", 27, 0], ["F5", "F5", 116, 0], ["T", "KeyT", 84, 3], ["l", "KeyL", 76, 2]];
        const k = keys[Math.floor(Math.random() * keys.length)];
        if (k[0] === "w") {
          const n = await evaluate("document.querySelectorAll('.tab').length");
          if (n <= 1) { await key("t", "KeyT", 84, 2); }
        }
        await withTimeout(key(...k), 3000, "key");
        detail = k[0];
      } else if (roll < 0.72) {
        const panel = PANELS[Math.floor(Math.random() * PANELS.length)];
        await withTimeout(evaluate(`window.ipc.postMessage(JSON.stringify({cmd:'panel',name:${JSON.stringify(panel)}}));true`), 3000, "panel");
        detail = panel || "close";
      } else if (roll < 0.82) {
        await withTimeout(evaluate(`window.ipc.postMessage(JSON.stringify({cmd:'newTab',url:'about:blank'}));true`), 3000, "newTab");
        detail = "newTab";
      } else if (roll < 0.9) {
        const theme = ["dark", "light", "amoled"][Math.floor(Math.random() * 3)];
        await withTimeout(evaluate(`window.ipc.postMessage(JSON.stringify({cmd:'set',key:'theme',value:${JSON.stringify(theme)}}));true`), 3000, "theme");
        detail = "theme:" + theme;
      } else if (roll < 0.95) {
        const on = Math.random() < 0.5;
        await withTimeout(evaluate(`window.ipc.postMessage(JSON.stringify({cmd:'set',key:'bookmarksBar',value:${on}}));true`), 3000, "bookmarksBar");
        detail = "bookmarksBar:" + on;
      } else {
        const url = Math.random() < 0.5 ? "about:blank" : "orvyn://newtab";
        await withTimeout(evaluate(`window.ipc.postMessage(JSON.stringify({cmd:'navigate',text:'${url}'}));true`), 3000, "navigate");
        detail = url;
      }
      actions++;
      if (actions % 10 === 0) {
        const ok = await withTimeout(evaluate("document.readyState"), 2500, "invariant");
        if (!ok) throw new Error("empty readyState");
      }
      write({ event: "action", action, detail, ok: true, actions, exceptions });
    } catch (e) {
      errors++;
      write({ event: "action", action, detail, ok: false, error: String(e.message || e), actions, exceptions });
      try { client.close(); } catch (_) {}
      client = null; ui = null;
      size = await attachWithRelaunch();
      if (!size) { await sleep(1000); }
    }
    await sleep(350 + Math.random() * 900);
  }
  const summary = { event: "summary", minutes: MINUTES, actions, errors, exceptions, seconds: Math.round((Date.now() - t0) / 1000) };
  write(summary);
  console.log(JSON.stringify(summary));
  log.end();
  process.exit(errors > 0 ? 1 : 0);
})().catch((e) => { write({ event: "fatal", error: String(e.message || e) }); console.error(e); process.exit(1); });
