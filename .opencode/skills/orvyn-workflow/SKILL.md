---
name: ORVYN Workflow
description: Build, test, check UI JS, smoke-test, debug, and package the ORVYN Windows browser (Rust + tao/wry + WebView2) at C:\orbit. Use when changing, building, testing, diagnosing, or releasing ORVYN; includes architecture map, data locations, and non-negotiable project rules.
---

# ORVYN Workflow

Use this skill whenever you change, build, test, diagnose, or package ORVYN.

## Ground truth

- Read `AGENTS.md` first, then `ORVYN_1.0_UPGRADE.md` for status and change log.
- Stack: Rust 2021, `tao 0.37`, `wry 0.57` (WebView2 on Windows). UI is plain HTML/CSS/JS in `rustbrowser/assets/ui.html`.
- Do **not** bump versions in `Cargo.toml`, setup, or packaging scripts unless explicitly asked.
- Use `D:` for toolchains/build artifacts; don't install large deps on `C:`.

## Build, test, package

```powershell
$env:PATH = "D:\mingw\mingw64\bin;D:\Rust\cargo\bin;$env:PATH"
cd C:\orbit\rustbrowser
cargo build --release --target x86_64-pc-windows-gnu --target-dir D:\build\rustbrowser
cargo test --target x86_64-pc-windows-gnu --target-dir D:\build\rustbrowser
```
Build output: `D:\build\rustbrowser\x86_64-pc-windows-gnu\release\orvyn.exe`.

```powershell
cd C:\orbit
node tools\check-ui-js.js
```

Smoke test (needs running ORVYN with CDP):
```powershell
$env:ORVYN_CDP_PORT = "9222"
& "D:\build\rustbrowser\x86_64-pc-windows-gnu\release\orvyn.exe"
# another shell:
cd C:\orbit
node tools\smoke-test.js
```

Packaging (review the script first — hardcoded version/paths/toolchain assumptions):
```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File C:\orbit\tools\package-release.ps1
```

## Architecture map

- **Two WebView layers**: chrome WebView (`ui.html`) for browser UI; per-tab content WebViews for pages/internal pages.
- **IPC**: chrome/content JS sends JSON via `window.ipc.postMessage`; Rust parses in `on_chrome` (`app/chrome.rs`, `cmd`) and `on_page` (`app/pages.rs`, `rb` kind). Never trust arbitrary JSON; validate fields.
- **State flow**: Rust mutates `App` + `Store` -> `App::state()` (`app/state.rs`) serializes JSON -> `chrome.evaluate_script("window.render(...)")`. JS uses signature guards (`tabsSignature`, `panelSignature`, `lastBarSig`, `lastSkin`) to avoid unnecessary DOM work. If you add state that must re-render, check the relevant guard.
- **Tabs**: `Tab { id, webview: Option<WebView>, pid, title, url, loading, zoom, kind, proxied, pinned, incognito, muted, last_active, heap_mb, private_mb, group }`. Lazy tabs have no WebView until selected; discard removes the WebView but keeps metadata/URL.
- **Session**: `session.json` via `save_session`; `restore_session`; `storage::begin_run`/`end_run` + `run.marker` detect crashes; `report_crash` shows a recovery panel.
- **Downloads**: WebView2 download COM handlers -> `UserEvent::Download` -> `App.downloads`; `downloads.rs` keeps COM ops in a thread-local map and calls `forget` on terminal states.
- **Memory**: `monitor::sample` sums `PrivateUsage` for shell + WebView2 processes; `monitor::private_bytes` samples one tab's process; page JS heap arrives as `heap` messages (`performance.memory`), an estimate — not full WebView memory.
- **Security**: URL/origin checks, dangerous-download detection, suspicious-site warning. Do not weaken these.

## Key files

- `rustbrowser/src/main.rs` — entry, single-instance guard, WebView2Loader check, DPI.
- `rustbrowser/src/app.rs` — window/event loop, tabs, layout, session, memory, settings.
- `rustbrowser/src/app/state.rs` — JSON UI state (`state()`/`refresh()`).
- `rustbrowser/src/app/chrome.rs` — IPC `cmd` handlers.
- `rustbrowser/src/app/events.rs`, `pages.rs` — runtime/page events.
- `rustbrowser/src/storage.rs`, `db.rs` — persistence, SQLite history/bookmarks.
- `rustbrowser/src/monitor.rs` — process RAM/CPU sampling.
- `rustbrowser/src/downloads.rs`, `download_ui.rs` — download COM + UI actions.
- `rustbrowser/assets/ui.html`, `newtab.html` — UI.

## Data locations (`%APPDATA%\Orvyn`)

`store.json`, `store.backup.json`, `session.json`, `orvyn.db` (SQLite WAL), `logs/orvyn.log`, `webview/`, `userscripts/`, `run.marker`.

## Debugging

- **Log**: `%APPDATA%\Orvyn\logs\orvyn.log`. Add `crate::logging::info/warn/error` for diagnosis.
- **CDP**: set `ORVYN_CDP_PORT` and use `tools/smoke-test.js` / CDP helpers.
- **Crash recovery**: a leftover `run.marker` means the previous run did not exit cleanly; `report_crash` runs on next start.
- **UI not updating**: check the JS signature guards and `check-ui-js.js`.
- **WebView2 window issues**: verify `WebView2Loader.dll` sits next to the exe; check `webview_loader::report()` in the log.

## Common pitfalls

- tao/wry must be driven on the UI thread; don't block the event loop with heavy work (keep `tick` cheap).
- Keep the chrome layer transparent and the z-order correct; panels must not hide the content WebView.
- Avoid black flash on tab open: WebView2 background must match the page background.
- Changing `state()` shape requires matching updates in `ui.html` render logic.
- Preserve data compatibility when touching storage/db formats.

## Non-negotiable rules

- Stability > correctness > performance > UX > visual polish.
- No rewrite: improve existing subsystems, don't delete working features for style.
- Preserve data compatibility: `store.json`, `store.backup.json`, `session.json`, `orvyn.db`, workspaces, vault.
- Security unchanged or better: never weaken sandbox/permission/IPC checks.
- No fake behavior: never fake metrics, speeds, progress, tests, or completion.
- Keep `WebView2Loader.dll` next to `ORVYN.exe` in packaged/test dirs.
- No secrets in logs, docs, or commits. User data stays in `%APPDATA%\Orvyn`.

## Before finishing changes

1. Run `node tools\check-ui-js.js`.
2. Run `cargo build` (and `cargo test`) for the affected target.
3. Report exactly what was run and what was not.
