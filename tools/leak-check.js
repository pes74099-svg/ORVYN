// ORVYN leak check: N open/navigate/close cycles through CDP, invariant each 10.
// Usage: node tools/leak-check.js --port 9337 --cycles 100
const { sleep, connect, findUi, evalOn } = require("./lib/cdp.js");

const args = process.argv.slice(2);
const opt = (n, d) => { const i = args.indexOf("--" + n); return i >= 0 ? args[i + 1] : d; };
const PORT = Number(opt("port", 9337));
const CYCLES = Number(opt("cycles", 100));

(async () => {
  const ui = await findUi(PORT);
  if (!ui) throw new Error("UI target not found");
  const c = await connect(ui.webSocketDebuggerUrl);
  const evaluate = async (expression) => {
    const r = await c.send("Runtime.evaluate", { expression, returnByValue: true, awaitPromise: true });
    if (r.result && r.result.exceptionDetails) throw new Error(r.result.exceptionDetails.text || "JS error");
    return r.result && r.result.result ? r.result.result.value : undefined;
  };
  let errors = 0;
  for (let i = 1; i <= CYCLES; i++) {
    try {
      await evaluate("window.chrome.webview.postMessage(JSON.stringify({cmd:'newTab',url:'about:blank'}));true");
      await sleep(220);
      const id = await evaluate("Number((document.querySelector('.tab.active')||{}).dataset?.tabId||0)");
      if (!id) throw new Error("no active tab id");
      await evaluate(`window.chrome.webview.postMessage(JSON.stringify({cmd:'navigate',text:'about:blank'}));true`);
      await sleep(180);
      await evaluate(`window.chrome.webview.postMessage(JSON.stringify({cmd:'closeTab',id:${id}}));true`);
      await sleep(180);
      if (i % 10 === 0) {
        const tabs = await evaluate("document.querySelectorAll('.tab').length");
        if (!(tabs > 0)) throw new Error("no tabs left");
        process.stdout.write(`cycle ${i}/${CYCLES} tabs=${tabs}\n`);
      }
    } catch (e) {
      errors++;
      console.error(`cycle ${i} failed: ${e.message || e}`);
    }
  }
  c.close();
  console.log(JSON.stringify({ cycles: CYCLES, errors }));
  process.exit(errors ? 1 : 0);
})().catch((e) => { console.error(e); process.exit(1); });
