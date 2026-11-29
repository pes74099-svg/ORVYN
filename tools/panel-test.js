// Panel stress test: 20 open/close cycles per panel, Escape and outside click.
// Usage: node tools/panel-test.js --port 9338 [--cycles 20]
const { sleep, findUi, evalOn } = require("./lib/cdp.js");

const args = process.argv.slice(2);
const opt = (n, d) => { const i = args.indexOf("--" + n); return i >= 0 ? args[i + 1] : d; };
const PORT = Number(opt("port", 9338));
const CYCLES = Number(opt("cycles", 20));
const PANELS = ["settings", "downloads", "bookmarks", "history", "menu", "shield", "about", "tabs", "groups", "performance", "extensions", "profile", "adblock", "qr"];

(async () => {
  const ui = await findUi(PORT);
  if (!ui) throw new Error("UI target not found");
  const { connect } = require("./lib/cdp.js");
  const c = await connect(ui.webSocketDebuggerUrl);
  const evaluate = async (expression) => {
    const r = await c.send("Runtime.evaluate", { expression, returnByValue: true, awaitPromise: true });
    if (r.result && r.result.exceptionDetails) throw new Error(r.result.exceptionDetails.text || "JS error");
    return r.result && r.result.result ? r.result.result.value : undefined;
  };
  const cmd = (name) => evaluate(`window.chrome.webview.postMessage(JSON.stringify({cmd:'panel',name:${JSON.stringify(name)}}));true`);
  const state = () => evaluate(`(()=>{const p=document.getElementById('panel');if(!p)return null;const r=p.getBoundingClientRect();return {hidden:p.classList.contains('hidden'),open:p.classList.contains('panel-open'),w:Math.round(r.width),h:Math.round(r.height),bottom:Math.round(r.bottom),vw:innerWidth,vh:innerHeight};})()`);
  const key = async (key, code, vk) => {
    await c.send("Input.dispatchKeyEvent", { type: "keyDown", key, code, windowsVirtualKeyCode: vk, nativeVirtualKeyCode: vk });
    await c.send("Input.dispatchKeyEvent", { type: "keyUp", key, code, windowsVirtualKeyCode: vk, nativeVirtualKeyCode: vk });
  };
  const click = async (x, y) => {
    await c.send("Input.dispatchMouseEvent", { type: "mousePressed", x, y, button: "left", clickCount: 1 });
    await c.send("Input.dispatchMouseEvent", { type: "mouseReleased", x, y, button: "left", clickCount: 1 });
  };
  const waitState = async (wantHidden, ms = 1200) => {
    const t0 = Date.now();
    while (Date.now() - t0 < ms) {
      const s = await state();
      if (s && s.hidden === wantHidden) return { s, ms: Date.now() - t0 };
      await sleep(20);
    }
    return { s: await state(), ms: ms };
  };

  const failures = [];
  const latencies = [];
  for (const name of PANELS) {
    for (let i = 1; i <= CYCLES; i++) {
      try {
        await cmd(name);
        const opened = await waitState(false);
        if (!opened.s || opened.s.hidden) throw new Error("did not open");
        if (opened.s.h < 40) throw new Error(`too small h=${opened.s.h}`);
        if (opened.s.bottom > opened.s.vh + 1) throw new Error(`overflows bottom ${opened.s.bottom}>${opened.s.vh}`);
        if (opened.s.w > opened.s.vw + 1) throw new Error(`overflows width ${opened.s.w}>${opened.s.vw}`);
        latencies.push(opened.ms);
        await cmd(name);
        const closed = await waitState(true);
        if (!closed.s || !closed.s.hidden) throw new Error("repeat click did not close");
      } catch (e) {
        failures.push({ panel: name, cycle: i, method: "repeat", error: String(e.message || e) });
      }
      if (i % 5 === 0) process.stdout.write(`${name} ${i}/${CYCLES}\n`);
    }
    for (const method of ["escape", "outside"]) {
      try {
        await cmd(name);
        await waitState(false);
        if (method === "escape") await key("Escape", "Escape", 27);
        else await click(8, (await evaluate("innerHeight")) - 8);
        const closed = await waitState(true);
        if (!closed.s || !closed.s.hidden) throw new Error(`${method} did not close`);
      } catch (e) {
        failures.push({ panel: name, cycle: 0, method, error: String(e.message || e) });
      }
    }
  }
  c.close();
  latencies.sort((a, b) => a - b);
  const p = (q) => latencies.length ? latencies[Math.min(latencies.length - 1, Math.floor(latencies.length * q))] : 0;
  const summary = { panels: PANELS.length, cycles: CYCLES, opens: PANELS.length * CYCLES, failures: failures.length, openP50Ms: p(0.5), openP95Ms: p(0.95), failed: failures.slice(0, 30) };
  console.log(JSON.stringify(summary, null, 2));
  process.exit(failures.length ? 1 : 0);
})().catch((e) => { console.error(e); process.exit(1); });
