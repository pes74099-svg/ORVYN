// Measure new-tab latency through the chrome UI (CDP). Usage: node tools/newtab-bench.js --port 9342 --count 10
const { sleep, findUi, evalOn } = require("./lib/cdp.js");
const args = process.argv.slice(2);
const opt = (n, d) => { const i = args.indexOf("--" + n); return i >= 0 ? args[i + 1] : d; };
const PORT = Number(opt("port", 9342));
const COUNT = Number(opt("count", 10));

(async () => {
  const ui = await findUi(PORT);
  if (!ui) throw new Error("UI target not found");
  const times = [];
  for (let i = 0; i < COUNT; i++) {
    const ms = await evalOn(ui, `new Promise((res) => {
      const before = document.querySelectorAll('.tab').length;
      const t0 = performance.now();
      window.chrome.webview.postMessage(JSON.stringify({cmd:'newTab',url:'about:blank#bench'}));
      const iv = setInterval(() => {
        if (document.querySelectorAll('.tab').length > before) {
          clearInterval(iv); res(Math.round(performance.now() - t0));
        }
      }, 4);
      setTimeout(() => { clearInterval(iv); res(-1); }, 5000);
    })`);
    times.push(ms);
    await sleep(60);
  }
  const ok = times.filter((x) => x >= 0).sort((a, b) => a - b);
  const p = (q) => ok.length ? ok[Math.min(ok.length - 1, Math.floor(ok.length * q))] : -1;
  console.log(JSON.stringify({ count: COUNT, failures: COUNT - ok.length, min: p(0), p50: p(0.5), p95: p(0.95), times }, null, 2));
  process.exit(ok.length === COUNT ? 0 : 1);
})().catch((e) => { console.error(e); process.exit(1); });
