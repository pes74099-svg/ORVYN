// Проверка контекстного меню пресета Firefox (пункт 2).
//
// Запуск при работающем ORVYN с CDP:
//   set ORVYN_CDP_PORT=9222  (в песочнице — 9455)
//   node tools/ctx-test.js
//
// Скрипт сам переключает пресет на Firefox и обратно, поэтому запускайте его
// только на изолированном профиле (D:\build\sandbox), не на рабочем.

const { sleep, connect, evalOn, targets, findUi, uiCmd } = require("./lib/cdp.js");
const { execSync } = require("child_process");

const PORT = process.env.ORVYN_CDP_PORT || "9222";
let failures = 0;

function check(name, ok, detail) {
  console.log(`${ok ? "OK  " : "FAIL"} ${name}${detail ? " — " + detail : ""}`);
  if (!ok) failures++;
}

async function close(ui) {
  await evalOn(ui, "window.__orvynHideCtxMenu && window.__orvynHideCtxMenu(); true");
  await sleep(120);
}

async function keyOn(target, key, code, vk) {
  const c = await connect(target.webSocketDebuggerUrl);
  try {
    await c.send("Input.dispatchKeyEvent", {
      type: "keyDown", key, code, windowsVirtualKeyCode: vk, nativeVirtualKeyCode: vk,
    });
    await c.send("Input.dispatchKeyEvent", {
      type: "keyUp", key, code, windowsVirtualKeyCode: vk, nativeVirtualKeyCode: vk,
    });
  } finally {
    c.close();
  }
}

async function rightClick(target, x, y) {
  const c = await connect(target.webSocketDebuggerUrl);
  try {
    await c.send("Input.dispatchMouseEvent", { type: "mouseMoved", x, y, button: "none" });
    await c.send("Input.dispatchMouseEvent", {
      type: "mousePressed", x, y, button: "right", buttons: 2, clickCount: 1,
    });
    await c.send("Input.dispatchMouseEvent", {
      type: "mouseReleased", x, y, button: "right", buttons: 0, clickCount: 1,
    });
  } finally {
    c.close();
  }
}

async function leftClick(target, x, y) {
  const c = await connect(target.webSocketDebuggerUrl);
  try {
    await c.send("Input.dispatchMouseEvent", { type: "mouseMoved", x, y, button: "none" });
    await c.send("Input.dispatchMouseEvent", {
      type: "mousePressed", x, y, button: "left", buttons: 1, clickCount: 1,
    });
    await c.send("Input.dispatchMouseEvent", {
      type: "mouseReleased", x, y, button: "left", buttons: 0, clickCount: 1,
    });
  } finally {
    c.close();
  }
}

async function clickItem(ui, label) {
  return evalOn(ui, `(() => {
    const el = [...document.querySelectorAll("#ctxmenu .ci")]
      .find((e) => e.textContent === ${JSON.stringify(label)});
    if (!el) return false;
    el.dispatchEvent(new PointerEvent("pointerdown", { bubbles: true, cancelable: true, button: 0 }));
    return true;
  })()`);
}

async function menuState(ui) {
  const raw = await evalOn(ui, `(() => {
    const el = document.getElementById("ctxmenu");
    if (!el) return JSON.stringify({ exists: false });
    const r = el.getBoundingClientRect();
    return JSON.stringify({
      exists: true,
      open: !el.classList.contains("hidden") && el.classList.contains("open"),
      items: [...el.querySelectorAll(".ci")].map((e) => ({
        text: e.textContent, dis: e.classList.contains("dis"),
      })),
      rect: [r.left, r.top, r.right, r.bottom],
      vw: window.innerWidth, vh: window.innerHeight,
    });
  })()`);
  return JSON.parse(raw);
}

(async () => {
  const port = PORT;
  const ui = await findUi(port);
  if (!ui) throw new Error(`ui не найден на CDP ${port}`);
  await uiCmd(ui, { cmd: "set", key: "uiStyle", value: "firefox" });
  await sleep(900);

  // Контентная вкладка с настоящей http-страницей: на newtab меню Chromium.
  const list = await targets(port);
  let content = list.find((t) => t.type === "page" && /^https?:/i.test(t.url));
  if (!content) {
    content = list.find((t) => t.type === "page" && t.id !== ui.id);
    if (!content) throw new Error("нет контентной вкладки — откройте https://example.com");
    const c = await connect(content.webSocketDebuggerUrl);
    try {
      await c.send("Page.navigate", { url: "https://example.com/" });
    } finally {
      c.close();
    }
    await sleep(2500);
  }
  console.log(`content: ${content.url}`);

  // 1. ПКМ по ссылке: Firefox-меню ссылки, а не меню Chromium.
  const link = JSON.parse(await evalOn(content, `(() => {
    const a = document.querySelector("a[href]");
    if (!a) return "null";
    a.scrollIntoView({ block: "center" });
    const r = a.getBoundingClientRect();
    return JSON.stringify({ x: Math.round(r.left + Math.min(24, r.width / 2)),
                            y: Math.round(r.top + r.height / 2) });
  })()`));
  if (!link) throw new Error("на странице нет ссылки для теста");
  await rightClick(content, link.x, link.y);
  await sleep(500);
  let m = await menuState(ui);
  check("ПКМ по ссылке открывает наше меню", !!m.open);
  const linkItems = (m.items || []).map((i) => i.text);
  check("меню ссылки содержит «Открыть ссылку в новой вкладке»",
    linkItems.includes("Открыть ссылку в новой вкладке"), linkItems.join(" | "));
  check("меню ссылки содержит «Копировать ссылку»",
    linkItems.includes("Копировать ссылку"));
  check("меню в пределах окна", m.open && m.rect[0] >= 0 && m.rect[1] >= 0 &&
    m.rect[2] <= m.vw && m.rect[3] <= m.vh,
    m.open ? `rect=${m.rect.join(",")} vw=${m.vw} vh=${m.vh}` : "меню закрыто");

  // 2. Escape закрывает и снимает оверлей.
  await keyOn(ui, "Escape", "Escape", 27);
  await sleep(220);
  m = await menuState(ui);
  check("Escape закрывает меню", !m.open);

  // 3. Переворот у нижнего/правого края.
  const vp = JSON.parse(await evalOn(content,
    "JSON.stringify({w: innerWidth, h: innerHeight})"));
  await rightClick(content, Math.max(4, vp.w - 20), Math.max(4, vp.h - 16));
  await sleep(500);
  m = await menuState(ui);
  check("ПКМ у края открывает меню", !!m.open);
  check("меню перевёрнуто и остаётся в окне", m.open &&
    m.rect[0] >= 0 && m.rect[1] >= 0 && m.rect[2] <= m.vw + 1 && m.rect[3] <= m.vh + 1,
    m.open ? `rect=${m.rect.join(",")} vw=${m.vw} vh=${m.vh}` : "меню закрыто");
  await close(ui);

  // 3.5. Действия меню: клипборд, закрытие кликом, открытие ссылки.
  const l2 = JSON.parse(await evalOn(content, `(() => {
    const a = document.querySelector("a[href]");
    a.scrollIntoView({ block: "center" });
    const r = a.getBoundingClientRect();
    return JSON.stringify({ url: a.href,
      x: Math.round(r.left + Math.min(16, r.width / 2)), y: Math.round(r.top + r.height / 2) });
  })()`));
  await rightClick(content, l2.x, l2.y);
  await sleep(450);
  check("меню ссылки открыто для действий", !!(await menuState(ui)).open);
  await clickItem(ui, "Копировать ссылку");
  await sleep(500);
  let clip = "";
  try { clip = execSync("powershell -NoProfile -Command Get-Clipboard").toString().trim(); } catch (_) {}
  check("«Копировать ссылку» пишет URL в клипборд", clip === l2.url, clip.slice(0, 90));

  await rightClick(content, 500, 300);
  await sleep(450);
  check("меню открыто перед кликом по странице", !!(await menuState(ui)).open);
  await leftClick(content, 500, 300);
  await sleep(400);
  check("левый клик по странице закрывает меню", !(await menuState(ui)).open);

  const tabsBefore = await evalOn(ui, `document.querySelectorAll(".tab").length`);
  await rightClick(content, l2.x, l2.y);
  await sleep(450);
  await clickItem(ui, "Открыть ссылку в новой вкладке");
  await sleep(1700);
  const tabsAfter = await evalOn(ui, `document.querySelectorAll(".tab").length`);
  check("«Открыть ссылку в новой вкладке» создаёт вкладку",
    tabsAfter === tabsBefore + 1, `tabs ${tabsBefore}->${tabsAfter}`);

  // 4. Заблокированные пункты серые (Назад/Вперёд без истории).
  await evalOn(ui, `window.__orvynCtxOpen({
    tab: 0, x: 40, y: 120, kind: 0, link: "", src: "", sel: "", editable: false,
    page: "https://example.com/", back: false, forward: false,
    engine: "google", engineName: "Google", paste: false, _mock: true
  }); true`);
  await sleep(200);
  m = await menuState(ui);
  const back = (m.items || []).find((i) => i.text === "Назад");
  const fwd = (m.items || []).find((i) => i.text === "Вперёд");
  check("«Назад»/«Вперёд» серые без истории", !!back && back.dis && !!fwd && fwd.dis);
  await keyOn(ui, "ArrowDown", "ArrowDown", 40);
  await sleep(120);
  const selText = await evalOn(ui,
    "(() => { const e = document.querySelector('#ctxmenu .ci.sel'); return e ? e.textContent : ''; })()");
  check("стрелка вниз выбирает первый доступный пункт",
    selText === "Обновить", `выбрано: ${selText || "ничего"}`);
  await close(ui);

  // 5. В пресете Chrome своё меню не появляется.
  await uiCmd(ui, { cmd: "set", key: "uiStyle", value: "chrome" });
  await sleep(900);
  const active2 = (await targets(port)).find((t) => t.type === "page" && /iana\.org/.test(t.url)) || content;
  await rightClick(active2, 100, 100);
  await sleep(500);
  m = await menuState(ui);
  check("в пресете Chrome меню Firefox не открывается", !m.open);
  // Нативное меню/меню страницы закрываем Escape в контент.
  await keyOn(active2, "Escape", "Escape", 27);
  await uiCmd(ui, { cmd: "set", key: "uiStyle", value: "firefox" });
  await sleep(700);

  console.log(failures ? `\nПРОВАЛЕНО: ${failures}` : "\nВСЕ ПРОВЕРКИ ПРОЙДЕНЫ");
  process.exit(failures ? 1 : 0);
})().catch((e) => {
  console.error("ОШИБКА:", e.message || e);
  process.exit(1);
});
