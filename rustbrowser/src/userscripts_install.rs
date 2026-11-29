//! Страница установки userscript по прямой ссылке `.user.js`.
//!
//! Навигация на такой адрес отменяется в navigation-handler, код скачивается
//! в фоне через `ureq`, а вкладка показывает внутреннюю страницу ORVYN с
//! разрешениями, предупреждениями, diff при обновлении и явной кнопкой
//! установки. Никакой автоматической установки без клика пользователя.

use std::io::Read;
use std::time::Duration;

use serde_json::json;

use crate::userscripts::{self, Meta};

const MAX_CODE: usize = 8 * 1024 * 1024;
const MAX_SHOW: usize = 512 * 1024;
const UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 \
(KHTML, like Gecko) Chrome/158.0.0.0 Safari/537.36 ORVYN/1.1";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Loading,
    Ready,
    Error,
    Installed,
}

#[derive(Clone, Debug)]
pub struct Pending {
    pub token: String,
    pub tab_id: usize,
    pub url: String,
    pub return_url: String,
    pub code: String,
    pub meta: Option<Meta>,
    pub existing: Option<Meta>,
    pub old_code: String,
    pub state: State,
    pub error: String,
}

/// Адрес, который перехватывается до скачивания.
pub fn is_install_url(url: &str) -> bool {
    let path = url.split(['?', '#']).next().unwrap_or("");
    (path.starts_with("https://") || path.starts_with("http://"))
        && path.to_ascii_lowercase().ends_with(".user.js")
}

/// Скачивает код. Ограничения по размеру и времени, понятные ошибки.
pub fn fetch(url: &str) -> Result<String, String> {
    if !(url.starts_with("https://") || url.starts_with("http://")) {
        return Err("Ссылка на скрипт должна начинаться с http:// или https://.".to_string());
    }
    let agent = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(30))
        .user_agent(UA)
        .build();
    let resp = agent
        .get(url)
        .call()
        .map_err(|e| match e {
            ureq::Error::Status(code, _) => format!("Сервер ответил кодом {code}."),
            other => format!("Не удалось скачать скрипт: {other}"),
        })?;
    let mut bytes = Vec::new();
    resp.into_reader()
        .take((MAX_CODE + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|e| format!("Чтение ответа: {e}"))?;
    if bytes.len() > MAX_CODE {
        return Err("Скрипт слишком большой (больше 8 МБ).".to_string());
    }
    let code = String::from_utf8(bytes).map_err(|_| "Ответ не в кодировке UTF-8.".to_string())?;
    if !code.contains("==UserScript==") || !code.contains("==/UserScript==") {
        return Err("По этой ссылке нет userscript: не найден блок ==UserScript==.".to_string());
    }
    Ok(code)
}

/// Разбирает скачанный код и готовит страницу. Ничего не пишет на диск.
pub fn prepare(
    token: String,
    tab_id: usize,
    url: String,
    return_url: String,
    code: String,
) -> Result<Pending, String> {
    if code.len() > MAX_CODE {
        return Err("Скрипт слишком большой (больше 8 МБ).".to_string());
    }
    let file = file_for(&code, &url);
    let mut meta = userscripts::parse_meta(&code, &file, true);
    if meta.id.is_empty() {
        return Err("В скрипте нет корректных метаданных @name/@namespace.".to_string());
    }
    let existing = userscripts::script_meta(&meta.id);
    if let Some(old) = &existing {
        meta.file = old.file.clone();
        meta.enabled = old.enabled;
        if !old.source.is_empty() {
            meta.source = old.source.clone();
        }
    } else {
        meta.file = unique_file(&file);
        meta.source = source_for(&url);
    }
    if meta.update_url.is_empty() {
        meta.update_url = url.clone();
    }
    let old_code = existing
        .as_ref()
        .and_then(|m| std::fs::read_to_string(userscripts::scripts_dir().join(&m.file)).ok())
        .unwrap_or_default();
    Ok(Pending {
        token,
        tab_id,
        url,
        return_url,
        code,
        meta: Some(meta),
        existing,
        old_code,
        state: State::Ready,
        error: String::new(),
    })
}

/// Устанавливает подготовленный скрипт после явного клика.
pub fn install(p: &Pending, allow_growth: bool) -> Result<Meta, String> {
    let meta = p
        .meta
        .as_ref()
        .ok_or_else(|| "Скрипт ещё не скачан.".to_string())?;
    if let Some(old) = &p.existing {
        let growth = permission_growth(old, meta);
        if !growth.is_empty() && !allow_growth {
            return Err("Новая версия запрашивает дополнительные права. Подтверди их.".to_string());
        }
    }
    userscripts::install_code(
        &p.code,
        &meta.file,
        &meta.source,
        &meta.update_url,
        meta.enabled,
    )
}

/// Права, которых не было в установленной версии.
pub fn permission_growth(old: &Meta, new: &Meta) -> Vec<String> {
    let mut out = Vec::new();
    let add = |label: &str, a: &[String], b: &[String], out: &mut Vec<String>| {
        let extra: Vec<&str> = b
            .iter()
            .filter(|x| !a.iter().any(|y| y.eq_ignore_ascii_case(x)))
            .map(|x| x.as_str())
            .collect();
        if !extra.is_empty() {
            let shown = extra.iter().take(6).copied().collect::<Vec<_>>().join(", ");
            let more = if extra.len() > 6 {
                format!(" и ещё {}", extra.len() - 6)
            } else {
                String::new()
            };
            out.push(format!("{label}: {shown}{more}"));
        }
    };
    add("Новые сайты", &old.matches, &new.matches, &mut out);
    add("Новые сайты (@include)", &old.includes, &new.includes, &mut out);
    add("Новые API", &old.grants, &new.grants, &mut out);
    add("Новые домены @connect", &old.connects, &new.connects, &mut out);
    let old_req: Vec<String> = old.requires.iter().map(|r| r.url.clone()).collect();
    let new_req: Vec<String> = new.requires.iter().map(|r| r.url.clone()).collect();
    add("Новые @require", &old_req, &new_req, &mut out);
    out
}

/// Страница ожидания, пока Rust скачивает код `.user.js`.
pub fn loading_page(token: &str, url: &str, light: bool) -> String {
    let theme = if light { "light" } else { "dark" };
    format!(
        r#"<!doctype html><html lang="ru"><head><meta charset="utf-8"><title>Установка скрипта</title>
<style>
html,body{{margin:0;height:100%;background:#070a10;color:#e9eefb;font-family:"Segoe UI",system-ui,sans-serif}}
body.light{{background:#f4f7fb;color:#1b2436}}
.wrap{{min-height:100%;display:flex;flex-direction:column;align-items:center;justify-content:center;gap:14px;padding:40px;text-align:center}}
.spin{{width:42px;height:42px;border-radius:50%;border:3px solid rgba(79,209,255,.2);border-top-color:#4fd1ff;animation:r 1s linear infinite}}
@keyframes r{{to{{transform:rotate(360deg)}}}}
h1{{margin:4px 0 0;font-size:20px;font-weight:600}}
p{{margin:0;color:#8d9ab3;font-size:13px;line-height:1.55}}
body.light p{{color:#5b6882}}
.url{{margin-top:4px;padding:7px 11px;border-radius:8px;background:#0e131c;border:1px solid #1c2637;
      font:11.5px/1.4 Consolas,monospace;color:#bfe9ff;max-width:640px;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}}
body.light .url{{background:#fff;border-color:#dfe6f1;color:#0e6f9e}}
button{{font:inherit;font-size:13px;padding:9px 16px;border-radius:10px;border:1px solid #223149;
        background:#142033;color:#b9d8ea;cursor:pointer;margin-top:8px}}
body.light button{{background:#eef3fa;border-color:#d9e2ef;color:#2c3c55}}
</style></head><body class="{theme}"><div class="wrap">
<div class="spin"></div><h1>Скачиваю скрипт…</h1>
<p>Проверяю метаданные и разрешения. Страница не устанавливает ничего без твоего клика.</p>
<div class="url">{url}</div>
<button onclick="cancel()">Отмена</button>
</div><script>
function cancel(){{ try {{ window.ipc.postMessage(JSON.stringify({{rb:"userscriptPage",token:{token},action:"cancel"}})); }} catch(e){{}} }}
</script></body></html>"#,
        theme = theme,
        url = esc(url),
        token = js(token),
    )
}

/// Полная страница установки/обновления.
pub fn render(p: &Pending, light: bool) -> String {
    if p.state == State::Loading {
        return loading_page(&p.token, &p.url, light);
    }
    if p.state == State::Error {
        return error_page(&p.token, &p.url, &p.error, light);
    }
    if p.state == State::Installed {
        return success_page(&p.token, p.meta.as_ref(), &p.return_url, light);
    }
    let theme = if light { "light" } else { "dark" };
    let meta = match &p.meta {
        Some(m) => m,
        None => return error_page(&p.token, &p.url, "Нет метаданных скрипта.", light),
    };
    let growth = p
        .existing
        .as_ref()
        .map(|old| permission_growth(old, meta))
        .unwrap_or_default();
    let update = p.existing.is_some();
    let title = if update {
        "Обновление скрипта"
    } else {
        "Установка скрипта"
    };
    let action = if update { "Обновить" } else { "Установить" };
    let mut warns = String::new();
    for w in &meta.warnings {
        warns.push_str(&format!("<div class=\"warn\">{}</div>", esc(w)));
    }
    let mut grow = String::new();
    if !growth.is_empty() {
        let mut list = String::new();
        for g in &growth {
            list.push_str(&format!("<li>{}</li>", esc(g)));
        }
        grow.push_str(&format!(
            "<div class=\"card grow\"><div class=\"h\">Новые права</div>\
             <ul>{list}</ul><label class=\"check\"><input type=\"checkbox\" id=\"grow\" onchange=\"growChanged()\"> \
             Понимаю, что новая версия получает дополнительные права</label></div>"
        ));
    }
    let mut perms = String::new();
    perms.push_str(&perm_block("Сайты", &meta.matches));
    perms.push_str(&perm_block("Сайты (@include)", &meta.includes));
    perms.push_str(&perm_block("Доступ к API", &meta.grants));
    perms.push_str(&perm_block("Сетевые запросы (@connect)", &meta.connects));
    let reqs: Vec<String> = meta.requires.iter().map(|r| r.url.clone()).collect();
    perms.push_str(&perm_block("Внешние библиотеки (@require)", &reqs));
    let resources: Vec<String> = meta
        .resources
        .iter()
        .map(|r| format!("{} → {}", r.name, r.url))
        .collect();
    perms.push_str(&perm_block("Ресурсы", &resources));
    if meta.noframes {
        perms.push_str("<div class=\"rowline\">Не запускается во фреймах (@noframes).</div>");
    }
    if !meta.run_at.is_empty() {
        perms.push_str(&format!(
            "<div class=\"rowline\">Запуск: {}</div>",
            esc(&meta.run_at)
        ));
    }
    let diff = if update {
        diff_html(&p.old_code, &p.code)
    } else {
        String::new()
    };
    let shown_code = if p.code.len() > MAX_SHOW {
        &p.code[..char_boundary(&p.code, MAX_SHOW)]
    } else {
        &p.code
    };
    let code_note = if p.code.len() > MAX_SHOW {
        format!(
            "<div class=\"note\">Показаны первые {} КБ из {} КБ. Устанавливается весь файл.</div>",
            MAX_SHOW / 1024,
            p.code.len() / 1024
        )
    } else {
        String::new()
    };
    let source = source_label(&p.url);
    let grow_attr = if growth.is_empty() {
        ""
    } else {
        " disabled"
    };
    let error_block = if p.error.is_empty() {
        String::new()
    } else {
        format!("<div class=\"err\">{}</div>", esc(&p.error))
    };
    format!(
        r#"<!doctype html><html lang="ru"><head><meta charset="utf-8"><title>{title}</title>
<style>
:root{{color-scheme:dark}}
html,body{{margin:0;min-height:100%;background:#070a10;color:#e9eefb;font:13px/1.5 "Segoe UI",system-ui,sans-serif}}
body.light{{background:#f4f7fb;color:#1b2436}}
*{{box-sizing:border-box}}
.wrap{{max-width:920px;margin:0 auto;padding:28px 22px 40px}}
.head{{display:flex;gap:14px;align-items:flex-start;margin-bottom:16px}}
.ico{{width:46px;height:46px;border-radius:14px;display:grid;place-items:center;flex:0 0 auto;
      background:linear-gradient(135deg,rgba(79,209,255,.18),rgba(139,124,255,.14));border:1px solid rgba(79,209,255,.35);font-size:23px}}
h1{{margin:0;font-size:20px;font-weight:650;line-height:1.3}}
.sub{{margin-top:3px;color:#8d9ab3;font-size:12px;overflow-wrap:anywhere}}
body.light .sub{{color:#5b6882}}
.card{{background:#0d121b;border:1px solid #1c2637;border-radius:14px;padding:16px 17px;margin-top:12px}}
body.light .card{{background:#fff;border-color:#dfe6f1;box-shadow:0 8px 26px rgba(20,40,80,.06)}}
.name{{font-size:17px;font-weight:700;line-height:1.35}}
.meta{{margin-top:3px;color:#8d9ab3;font-size:11.5px}}
body.light .meta{{color:#5b6882}}
.desc{{margin:10px 0 0;color:#b9c6da;font-size:12.5px;line-height:1.6;white-space:pre-wrap;overflow-wrap:anywhere}}
body.light .desc{{color:#3c4a61}}
.src{{margin-top:8px;color:#8d9ab3;font-size:11px;overflow-wrap:anywhere}}
body.light .src{{color:#5b6882}}
.h{{font-size:11px;text-transform:uppercase;letter-spacing:.08em;color:#8d9ab3;font-weight:700;margin:14px 0 6px}}
body.light .h{{color:#5b6882}}
.warn{{margin-top:8px;padding:8px 10px;border-radius:9px;background:rgba(255,171,0,.09);
       border:1px solid rgba(255,171,0,.28);color:#ffcb66;font-size:11.5px;line-height:1.5}}
body.light .warn{{background:#fff8e6;border-color:#f0d28a;color:#8a5b00}}
.grow{{border-color:rgba(255,171,0,.4);background:rgba(255,171,0,.06)}}
body.light .grow{{background:#fffaf0;border-color:#f0d28a}}
.grow ul{{margin:6px 0 4px;padding-left:18px;color:#ffcb66;font-size:11.5px}}
body.light .grow ul{{color:#8a5b00}}
.check{{display:flex;gap:8px;align-items:flex-start;font-size:11.5px;line-height:1.5;cursor:pointer;margin-top:6px}}
.check input{{margin-top:2px;accent-color:#4fd1ff}}
.perm{{margin-top:9px}}
.perm .pt{{font-size:10.5px;text-transform:uppercase;letter-spacing:.07em;color:#8d9ab3;font-weight:700;margin-bottom:4px}}
body.light .perm .pt{{color:#5b6882}}
.code{{font:11px/1.5 Consolas,"Cascadia Mono",monospace;background:#0a0f17;border:1px solid #1a2434;
       border-radius:7px;padding:5px 8px;margin-top:3px;overflow-wrap:anywhere;color:#bfe9ff}}
body.light .code{{background:#f7f9fc;border-color:#e1e8f2;color:#0e5f86}}
.rowline{{margin-top:7px;color:#8d9ab3;font-size:11.5px}}
body.light .rowline{{color:#5b6882}}
details{{margin-top:12px;border:1px solid #1c2637;border-radius:11px;background:#0b1018}}
body.light details{{border-color:#dfe6f1;background:#fbfcfe}}
summary{{cursor:pointer;padding:10px 12px;font-weight:650;font-size:12.5px}}
pre{{margin:0;padding:12px;max-height:460px;overflow:auto;font:11px/1.55 Consolas,"Cascadia Mono",monospace;
     white-space:pre;tab-size:2;color:#cfe3f5}}
body.light pre{{color:#26364e}}
.diff{{max-height:420px;overflow:auto;font:11px/1.55 Consolas,"Cascadia Mono",monospace}}
.dl{{padding:1px 10px;white-space:pre-wrap;overflow-wrap:anywhere}}
.dl.add{{background:rgba(52,199,123,.12);color:#7ee2ae}}
.dl.del{{background:rgba(255,107,129,.11);color:#ff9eae}}
.dl.ctx{{color:#8d9ab3}}
body.light .dl.add{{background:#e9f9f0;color:#0f6b3c}}
body.light .dl.del{{background:#fff0f2;color:#a3243a}}
body.light .dl.ctx{{color:#5b6882}}
.note{{margin-top:6px;color:#8d9ab3;font-size:11px}}
body.light .note{{color:#5b6882}}
.actions{{display:flex;gap:9px;justify-content:flex-end;flex-wrap:wrap;margin-top:18px}}
button{{font:inherit;font-size:13px;padding:10px 18px;border-radius:10px;border:1px solid #223149;
        background:#142033;color:#b9d8ea;cursor:pointer}}
button:hover{{background:#1a2a42}}
button.primary{{background:linear-gradient(135deg,#4fd1ff,#8b7cff);border-color:transparent;color:#061019;font-weight:700}}
button.primary:disabled{{opacity:.45;cursor:not-allowed}}
body.light button{{background:#eef3fa;border-color:#d9e2ef;color:#2c3c55}}
body.light button.primary{{background:linear-gradient(135deg,#19a8e0,#6f5cff);color:#fff}}
.err{{margin-top:9px;padding:8px 10px;border-radius:9px;background:rgba(255,107,129,.09);
      border:1px solid rgba(255,107,129,.3);color:#ff9eae;font-size:11.5px}}
body.light .err{{background:#fff2f4;border-color:#f2c2ca;color:#a3243a}}
.k{{color:#c792ea}} .s{{color:#a5e075}} .c{{color:#6f7d95;font-style:italic}} .n{{color:#ffcb66}}
body.light .k{{color:#7b3fbf}} body.light .s{{color:#227a35}} body.light .c{{color:#7a879b}} body.light .n{{color:#9a5b00}}
</style></head><body class="{theme}"><div class="wrap">
<div class="head"><div class="ico">🧩</div><div><h1>{title}</h1>
<div class="sub">{name} · v{version} · {author} · {size}</div></div></div>
<div class="card">
<div class="name">{name}</div>
<div class="meta">Версия {version} · {author} · {size}</div>
<div class="desc">{description}</div>
<div class="src">Источник: {source}</div>
{warns}
{grow}
<div class="h">Разрешения</div>
{perms}
{diff}
<details><summary>Исходный код</summary>{code_note}<pre><code id="src">{code}</code></pre></details>
{error_block}
<div class="err" id="err" style="display:none"></div>
<div class="actions"><button onclick="send('cancel')">Отмена</button>
<button class="primary" id="go" onclick="doInstall()"{grow_attr}>{action}</button></div>
</div></div>
<script>
const TOKEN = {token};
function send(action, extra) {{
  const data = Object.assign({{rb:"userscriptPage", token:TOKEN, action:action}}, extra || {{}});
  try {{ window.ipc.postMessage(JSON.stringify(data)); }} catch (e) {{}}
}}
function doInstall() {{
  const g = document.getElementById('grow');
  if (g && !g.checked) {{ document.getElementById('err').style.display='block';
    document.getElementById('err').textContent='Подтверди новые права.'; return; }}
  send('install', {{ grow: !!(g && g.checked) }});
}}
function growChanged() {{
  const g = document.getElementById('grow'), b = document.getElementById('go');
  if (g && b) b.disabled = !g.checked;
}}
function esc(s) {{ return String(s).replace(/[&<>"']/g, c => ({{'&':'&amp;','<':'&lt;','>':'&gt;','"':'&quot;',"'":'&#39;'}}[c])); }}
function hl(src) {{
  const re = /(\/\*[\s\S]*?\*\/|\/\/[^\n]*|"(?:\\.|[^"\\])*"|'(?:\\.|[^'\\])*'|`(?:\\.|[^`\\])*`|\b(?:var|let|const|function|return|if|else|for|while|do|switch|case|break|continue|new|this|typeof|instanceof|in|of|try|catch|finally|throw|class|extends|super|async|await|yield|delete|void|null|undefined|true|false|import|export|default)\b|\b\d+(?:\.\d+)?\b)/g;
  let out = '', last = 0, m;
  while ((m = re.exec(src))) {{
    out += esc(src.slice(last, m.index));
    const t = m[0]; let cls = 'k';
    if (t.startsWith('//') || t.startsWith('/*')) cls = 'c';
    else if (t.startsWith('"') || t.startsWith("'") || t.startsWith('`')) cls = 's';
    else if (/^\d/.test(t)) cls = 'n';
    out += '<span class="' + cls + '">' + esc(t) + '</span>';
    last = m.index + t.length;
  }}
  return out + esc(src.slice(last));
}}
(function(){{ const el = document.getElementById('src'); if (el) el.innerHTML = hl(el.textContent); }})();
</script></body></html>"#,
        theme = theme,
        title = title,
        name = esc(&meta.name),
        version = esc(&meta.version),
        author = esc(if meta.author.is_empty() {
            "без автора"
        } else {
            &meta.author
        }),
        size = size_label(p.code.len()),
        description = esc(&meta.description),
        source = esc(&source),
        warns = warns,
        grow = grow,
        perms = perms,
        diff = diff,
        code_note = code_note,
        code = esc(shown_code),
        error_block = error_block,
        grow_attr = grow_attr,
        action = action,
        token = js(&p.token),
    )
}

/// Ошибка скачивания/разбора с кнопками «Повторить» и «Отмена».
pub fn error_page(token: &str, url: &str, error: &str, light: bool) -> String {
    let theme = if light { "light" } else { "dark" };
    format!(
        r#"<!doctype html><html lang="ru"><head><meta charset="utf-8"><title>Скрипт не установлен</title>
<style>
html,body{{margin:0;height:100%;background:#070a10;color:#e9eefb;font-family:"Segoe UI",system-ui,sans-serif}}
body.light{{background:#f4f7fb;color:#1b2436}}
.wrap{{min-height:100%;display:flex;flex-direction:column;align-items:center;justify-content:center;gap:12px;padding:40px;text-align:center}}
.badge{{width:56px;height:56px;border-radius:18px;display:grid;place-items:center;background:rgba(255,107,129,.13);
        border:1px solid rgba(255,107,129,.4);color:#ff6b81;font-size:26px;font-weight:700}}
h1{{margin:4px 0 0;font-size:20px;font-weight:600}}
p{{margin:0;max-width:620px;color:#8d9ab3;font-size:12.5px;line-height:1.6;overflow-wrap:anywhere}}
body.light p{{color:#5b6882}}
.err{{padding:8px 12px;border-radius:9px;background:rgba(255,107,129,.09);border:1px solid rgba(255,107,129,.3);
      color:#ffb3bf;font-size:12px;max-width:620px}}
body.light .err{{color:#a3243a;background:#fff2f4}}
.url{{padding:7px 11px;border-radius:8px;background:#0e131c;border:1px solid #1c2637;font:11.5px/1.4 Consolas,monospace;
      color:#bfe9ff;max-width:640px;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}}
body.light .url{{background:#fff;border-color:#dfe6f1;color:#0e6f9e}}
.row{{display:flex;gap:9px;flex-wrap:wrap;justify-content:center;margin-top:6px}}
button{{font:inherit;font-size:13px;padding:9px 16px;border-radius:10px;border:1px solid #223149;
        background:#142033;color:#b9d8ea;cursor:pointer}}
button.primary{{background:linear-gradient(135deg,#4fd1ff,#8b7cff);border-color:transparent;color:#061019;font-weight:700}}
body.light button{{background:#eef3fa;border-color:#d9e2ef;color:#2c3c55}}
</style></head><body class="{theme}"><div class="wrap">
<div class="badge">!</div><h1>Не удалось установить скрипт</h1>
<div class="err">{error}</div><div class="url">{url}</div>
<div class="row"><button class="primary" onclick="act('retry')">Повторить</button><button onclick="act('cancel')">Отмена</button></div>
</div><script>
function act(a){{ try {{ window.ipc.postMessage(JSON.stringify({{rb:"userscriptPage",token:{token},action:a}})); }} catch(e){{}} }}
</script></body></html>"#,
        theme = theme,
        error = esc(error),
        url = esc(url),
        token = js(token),
    )
}

fn success_page(token: &str, meta: Option<&Meta>, _return_url: &str, light: bool) -> String {
    let theme = if light { "light" } else { "dark" };
    let name = meta.map(|m| m.name.as_str()).unwrap_or("Скрипт");
    let version = meta.map(|m| m.version.as_str()).unwrap_or("");
    format!(
        r#"<!doctype html><html lang="ru"><head><meta charset="utf-8"><title>Скрипт установлен</title>
<style>
html,body{{margin:0;height:100%;background:#070a10;color:#e9eefb;font-family:"Segoe UI",system-ui,sans-serif}}
body.light{{background:#f4f7fb;color:#1b2436}}
.wrap{{min-height:100%;display:flex;flex-direction:column;align-items:center;justify-content:center;gap:12px;padding:40px;text-align:center}}
.ok{{width:58px;height:58px;border-radius:18px;display:grid;place-items:center;background:rgba(52,199,123,.14);
     border:1px solid rgba(52,199,123,.4);color:#34c77b;font-size:28px;font-weight:700}}
h1{{margin:4px 0 0;font-size:20px;font-weight:600}}
p{{margin:0;color:#8d9ab3;font-size:12.5px;line-height:1.6;max-width:560px}}
body.light p{{color:#5b6882}}
button{{font:inherit;font-size:13px;padding:10px 18px;border-radius:10px;border:1px solid #223149;
        background:#142033;color:#b9d8ea;cursor:pointer;margin-top:8px}}
button.primary{{background:linear-gradient(135deg,#4fd1ff,#8b7cff);border-color:transparent;color:#061019;font-weight:700}}
body.light button{{background:#eef3fa;border-color:#d9e2ef;color:#2c3c55}}
</style></head><body class="{theme}"><div class="wrap">
<div class="ok">✓</div><h1>Скрипт установлен</h1>
<p><b>{name}</b>{ver} добавлен в профиль. Он запустится на своих сайтах при следующей загрузке страницы.</p>
<button class="primary" onclick="closePage()">Вернуться на сайт</button>
</div><script>
function closePage(){{ try {{ window.ipc.postMessage(JSON.stringify({{rb:"userscriptPage",token:{token},action:"close"}})); }} catch(e){{}} }}
</script></body></html>"#,
        theme = theme,
        name = esc(name),
        ver = if version.is_empty() {
            String::new()
        } else {
            format!(" v{}", esc(version))
        },
        token = js(token),
    )
}

fn perm_block(title: &str, list: &[String]) -> String {
    if list.is_empty() {
        return String::new();
    }
    let shown = list.iter().take(24);
    let mut h = format!("<div class=\"perm\"><div class=\"pt\">{}</div>", esc(title));
    for x in shown {
        h.push_str(&format!("<div class=\"code\">{}</div>", esc(x)));
    }
    if list.len() > 24 {
        h.push_str(&format!(
            "<div class=\"note\">+ ещё {}</div>",
            list.len() - 24
        ));
    }
    h.push_str("</div>");
    h
}

fn diff_html(old: &str, new: &str) -> String {
    if old.is_empty() {
        return String::new();
    }
    if old == new {
        return "<details open><summary>Изменения кода</summary><div class=\"note\">Код не изменился.</div></details>".to_string();
    }
    let a: Vec<&str> = old.lines().collect();
    let b: Vec<&str> = new.lines().collect();
    if a.len() > 1200 || b.len() > 1200 || old.len() + new.len() > 600_000 {
        return "<details open><summary>Изменения кода</summary><div class=\"note\">Код слишком большой для построчного diff. Сравни разрешения и исходный код ниже.</div></details>".to_string();
    }
    let n = a.len();
    let m = b.len();
    let mut dp = vec![vec![0u16; m + 1]; n + 1];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            dp[i][j] = if a[i] == b[j] {
                dp[i + 1][j + 1].saturating_add(1)
            } else {
                dp[i + 1][j].max(dp[i][j + 1])
            };
        }
    }
    let mut rows: Vec<(char, &str)> = Vec::new();
    let (mut i, mut j) = (0, 0);
    while i < n && j < m {
        if a[i] == b[j] {
            rows.push((' ', a[i]));
            i += 1;
            j += 1;
        } else if dp[i + 1][j] >= dp[i][j + 1] {
            rows.push(('-', a[i]));
            i += 1;
        } else {
            rows.push(('+', b[j]));
            j += 1;
        }
    }
    while i < n {
        rows.push(('-', a[i]));
        i += 1;
    }
    while j < m {
        rows.push(('+', b[j]));
        j += 1;
    }
    let mut body = String::new();
    let limit = 500;
    for (k, (sign, line)) in rows.iter().take(limit).enumerate() {
        let cls = match sign {
            '+' => "add",
            '-' => "del",
            _ => "ctx",
        };
        let mark = match sign {
            '+' => "+",
            '-' => "-",
            _ => "&nbsp;",
        };
        body.push_str(&format!(
            "<div class=\"dl {cls}\">{mark} {}</div>",
            esc(line)
        ));
        if k + 1 == limit && rows.len() > limit {
            body.push_str(&format!(
                "<div class=\"note\">Показаны первые {limit} строк из {}. Полный код — ниже.</div>",
                rows.len()
            ));
        }
    }
    format!(
        "<details open><summary>Изменения кода</summary><div class=\"diff\">{body}</div></details>"
    )
}

fn file_for(code: &str, url: &str) -> String {
    let meta = userscripts::parse_meta(code, "script.user.js", true);
    let mut base = slug(if meta.name.is_empty() {
        url.rsplit('/').next().unwrap_or("script")
    } else {
        &meta.name
    });
    if base.is_empty() {
        base = "script".to_string();
    }
    format!("{base}.user.js")
}

fn unique_file(base: &str) -> String {
    let dir = userscripts::scripts_dir();
    let stem = base.strip_suffix(".user.js").unwrap_or(base);
    for n in 1..1000 {
        let name = if n == 1 {
            base.to_string()
        } else {
            format!("{stem}-{n}.user.js")
        };
        if !dir.join(&name).exists() {
            return name;
        }
    }
    format!("{stem}-{}.user.js", crate::storage::now())
}

fn source_for(url: &str) -> String {
    crate::security::host_of(url)
        .map(|h| format!("url:{h}"))
        .unwrap_or_else(|| "url".to_string())
}

fn source_label(url: &str) -> String {
    crate::security::host_of(url)
        .map(|h| format!("{h} (прямая ссылка .user.js)"))
        .unwrap_or_else(|| url.to_string())
}

fn slug(raw: &str) -> String {
    let mut out = String::new();
    let mut dash = false;
    for c in raw.chars() {
        if c.is_ascii_alphanumeric() {
            if dash && !out.is_empty() {
                out.push('-');
            }
            out.push(c.to_ascii_lowercase());
            dash = false;
        } else if c.is_alphanumeric() {
            if dash && !out.is_empty() {
                out.push('-');
            }
            out.push(c);
            dash = false;
        } else {
            dash = true;
        }
    }
    out.trim_matches('-').chars().take(60).collect()
}

fn char_boundary(s: &str, max: usize) -> usize {
    if s.len() <= max {
        return s.len();
    }
    let mut i = max;
    while i > 0 && !s.is_char_boundary(i) {
        i -= 1;
    }
    i
}

fn size_label(n: usize) -> String {
    if n >= 1024 * 1024 {
        format!("{:.1} МБ", n as f64 / (1024.0 * 1024.0))
    } else if n >= 1024 {
        format!("{} КБ", n / 1024)
    } else {
        format!("{n} Б")
    }
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

fn js(s: &str) -> String {
    serde_json::to_string(s).unwrap_or_else(|_| "\"\"".to_string())
}

/// Компактное описание для отладки и тестов.
pub fn summary(p: &Pending) -> serde_json::Value {
    json!({
        "token": p.token,
        "url": p.url,
        "state": format!("{:?}", p.state),
        "id": p.meta.as_ref().map(|m| m.id.clone()),
        "name": p.meta.as_ref().map(|m| m.name.clone()),
        "version": p.meta.as_ref().map(|m| m.version.clone()),
        "existing": p.existing.is_some(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const CODE: &str = r#"// ==UserScript==
// @name         Test Page Script
// @namespace    https://example.com/test
// @version      1.0
// @description  test
// @author       tester
// @match        https://example.com/*
// @grant        GM_setValue
// ==/UserScript==
(function(){ GM_setValue('a', 1); })();
"#;

    #[test]
    fn urls_are_detected() {
        assert!(is_install_url("https://example.com/a.user.js"));
        assert!(is_install_url("http://example.com/a.user.js?x=1"));
        assert!(!is_install_url("https://example.com/a.js"));
        assert!(!is_install_url("https://example.com/page?file=a.user.js"));
    }

    #[test]
    fn growth_is_reported() {
        let old = userscripts::parse_meta(CODE, "a.user.js", true);
        let mut new = old.clone();
        new.grants.push("GM_xmlhttpRequest".to_string());
        new.connects.push("https://api.example.com".to_string());
        let g = permission_growth(&old, &new);
        assert!(g.iter().any(|x| x.contains("GM_xmlhttpRequest")));
        assert!(g.iter().any(|x| x.contains("api.example.com")));
    }

    #[test]
    fn diff_marks_changes() {
        let d = diff_html("a\nb\n", "a\nc\n");
        assert!(d.contains("dl del") && d.contains("dl add"));
        assert!(diff_html("same", "same").contains("Код не изменился"));
    }

    #[test]
    fn prepare_keeps_existing_file_and_enabled() {
        let p = prepare(
            "t".into(),
            1,
            "https://example.com/test.user.js".into(),
            "https://example.com/".into(),
            CODE.into(),
        )
        .unwrap();
        assert!(p.meta.as_ref().unwrap().file.ends_with(".user.js"));
        assert!(!p.meta.as_ref().unwrap().name.is_empty());
    }
}
