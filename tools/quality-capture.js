// Capture the 40-shot ORVYN quality baseline through CDP + whole-window PNG.
// Requires a running ORVYN with ORVYN_CDP_PORT. Driven by tools/quality-diff.ps1.
const fs = require("fs");
const path = require("path");
const { execFileSync } = require("child_process");

const PORT = process.env.ORVYN_CDP_PORT || "9333";
const BASE = `http://127.0.0.1:${PORT}`;
const OUT = process.argv[2] || path.join("qa", "quality-current");
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

function connect(url) {
  return new Promise((resolve, reject) => {
    const ws = new WebSocket(url);
    let id = 0;
    const pending = new Map();
    ws.onmessage = (ev) => {
      const m = JSON.parse(ev.data);
      if (m.id && pending.has(m.id)) { pending.get(m.id)(m); pending.delete(m.id); }
    };
    ws.onerror = reject;
    ws.onopen = () => resolve({
      send(method, params) {
        return new Promise((res) => {
          const n = ++id;
          pending.set(n, res);
          ws.send(JSON.stringify({ id: n, method, params: params || {} }));
        });
      },
      close() { ws.close(); },
    });
  });
}

async function evalOn(tab, expression) {
  const c = await connect(tab.webSocketDebuggerUrl);
  const r = await c.send("Runtime.evaluate", { expression, returnByValue: true, awaitPromise: true });
  c.close();
  if (r.result && r.result.exceptionDetails) throw new Error(r.result.exceptionDetails.text || "JS error");
  return r.result && r.result.result ? r.result.result.value : undefined;
}

async function findUi() {
  const list = await (await fetch(`${BASE}/json/list`)).json();
  for (const t of list) {
    if (t.type !== "page") continue;
    try {
      if ((await evalOn(t, "!!document.getElementById('panel')")) === true) return t;
    } catch (_) {}
  }
  return null;
}

let ui = null;
async function cmd(payload) {
  const json = JSON.stringify(payload);
  await evalOn(ui, `window.chrome.webview.postMessage(${JSON.stringify(json)}); true`);
}

async function shot(name) {
  const file = path.join(OUT, name + ".png");
  // ctfmon Fail Fast может всплыть в любой момент и перекрыть окно ORVYN.
  execFileSync("powershell.exe", ["-NoProfile", "-ExecutionPolicy", "Bypass", "-File",
    path.join(__dirname, "close-failfast.ps1")], { stdio: "ignore" });
  execFileSync("powershell.exe", ["-NoProfile", "-ExecutionPolicy", "Bypass", "-File",
    path.join(__dirname, "capture-window.ps1"), "-Out", path.resolve(file)], { stdio: ["ignore", "ignore", "inherit"] });
  process.stdout.write(".");
}

(async () => {
  fs.mkdirSync(OUT, { recursive: true });
  ui = await findUi();
  if (!ui) throw new Error("ORVYN UI target not found; start ORVYN with ORVYN_CDP_PORT=" + PORT);

  const states = ["newtab", "settings", "downloads", "bookmarks", "history", "menu", "shield", "about"];
  const themes = ["dark", "light", "amoled"];
  const presets = ["firefox", "apple"];

  await cmd({ cmd: "themePreset", id: "chrome" });
  // Seasonal decorations off: baseline 1.3.2 снят вне зимнего сезона, а
  // снег/ёлка/гирлянда/частицы ещё и анимированы. Для сравнения нужен
  // стабильный базовый интерфейс, иначе каждый кадр отличается.
  for (const [key, value] of [
    ["winterAuto", false], ["winterOn", false], ["garlandMode", "off"],
    ["treeOn", false], ["countdownOn", false], ["frostOn", false],
    ["particles", false], ["decorSettle", false],
  ]) {
    await cmd({ cmd: "set", key, value });
  }
  await sleep(400);
  // Даем newtab-анимации (сезонный бейдж) стабилизироваться до первого кадра.
  await sleep(2000);

  for (const theme of themes) {
    await cmd({ cmd: "set", key: "theme", value: theme });
    await sleep(500);
    for (const state of states) {
      await cmd({ cmd: "panel", name: "" });
      await sleep(120);
      if (state === "newtab") {
        await cmd({ cmd: "navigate", text: "orvyn://newtab" });
        await sleep(650);
      } else {
        await cmd({ cmd: "panel", name: state });
        await sleep(450);
      }
      await shot(`chrome-${theme}-${state}`);
    }
  }

  for (const preset of presets) {
    await cmd({ cmd: "themePreset", id: preset });
    await sleep(500);
    await cmd({ cmd: "set", key: "theme", value: "dark" });
    await sleep(500);
    for (const state of states) {
      await cmd({ cmd: "panel", name: "" });
      await sleep(120);
      if (state === "newtab") {
        await cmd({ cmd: "navigate", text: "orvyn://newtab" });
        await sleep(650);
      } else {
        await cmd({ cmd: "panel", name: state });
        await sleep(450);
      }
      await shot(`${preset}-dark-${state}`);
    }
  }

  await cmd({ cmd: "panel", name: "" });
  console.log(`\nSAVED ${3 * states.length + 2 * states.length} shots to ${OUT}`);
})().catch((e) => { console.error(e); process.exit(1); });
