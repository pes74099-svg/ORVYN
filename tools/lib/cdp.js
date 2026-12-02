// Minimal CDP helpers shared by QA scripts (Node 20+, global WebSocket/fetch).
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
    ws.onerror = (e) => reject(e);
    ws.onopen = () => resolve({
      send(method, params) {
        return new Promise((res) => {
          const n = ++id;
          pending.set(n, res);
          ws.send(JSON.stringify({ id: n, method, params: params || {} }));
        });
      },
      close() { try { ws.close(); } catch (_) {} },
      ws,
    });
  });
}

async function evalOn(tab, expression, opts = {}) {
  const c = await connect(tab.webSocketDebuggerUrl);
  try {
    const r = await c.send("Runtime.evaluate", {
      expression, returnByValue: true, awaitPromise: opts.awaitPromise !== false, userGesture: true,
    });
    if (r.result && r.result.exceptionDetails) {
      throw new Error(r.result.exceptionDetails.exception?.description || r.result.exceptionDetails.text || "JS error");
    }
    return r.result && r.result.result ? r.result.result.value : undefined;
  } finally { c.close(); }
}

async function targets(port) {
  const r = await fetch(`http://127.0.0.1:${port}/json/list`);
  if (!r.ok) throw new Error(`CDP ${r.status}`);
  return r.json();
}

async function findUi(port) {
  for (const t of await targets(port)) {
    if (t.type !== "page") continue;
    try { if ((await evalOn(t, "!!document.getElementById('panel')")) === true) return t; } catch (_) {}
  }
  return null;
}

async function uiCmd(ui, payload) {
  const json = JSON.stringify(payload);
  // ORVYN (wry) принимает IPC через window.ipc; chrome.webview — запасной путь.
  return evalOn(
    ui,
    `(() => { const s = ${JSON.stringify(json)};
       if (window.ipc && window.ipc.postMessage) window.ipc.postMessage(s);
       else window.chrome.webview.postMessage(s);
       return true; })()`
  );
}

module.exports = { sleep, connect, evalOn, targets, findUi, uiCmd };
