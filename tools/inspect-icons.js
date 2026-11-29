const { findUi, evalOn } = require("./lib/cdp.js");
(async () => {
  const u = await findUi(9344);
  const r = await evalOn(u, `JSON.stringify({
    menu: document.querySelector("#menu svg").outerHTML,
    avatar: document.querySelector("#profilebtn .avatar").outerHTML,
    download: document.querySelector("#downloads svg").outerHTML.slice(0, 200)
  })`);
  console.log(r);
})().catch((e) => { console.error(e); process.exit(1); });
