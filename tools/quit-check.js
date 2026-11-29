// Send the UI `quit` command (UserEvent::Quit path) through the isolated CDP chrome target.
// Usage: node tools/quit-check.js --port 9343
const { findUi, evalOn } = require("./lib/cdp.js");
const args = process.argv.slice(2);
const i = args.indexOf("--port");
const PORT = Number(i >= 0 ? args[i + 1] : 9343);

(async () => {
  const ui = await findUi(PORT);
  if (!ui) throw new Error("UI target not found");
  await evalOn(ui, `window.ipc.postMessage(JSON.stringify({cmd:'quit'}))`);
  console.log("quit command sent");
})().catch((e) => { console.error(e); process.exit(1); });
