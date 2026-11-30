# ORVYN — Agent Guide

> Read this first in a new chat. Then read `ORVYN_1.0_UPGRADE.md` for audit status, baseline, and change log.

## Project

- **Name**: ORVYN (Windows desktop browser)
- **Version**: `1.2` (`rustbrowser/Cargo.toml`, `rustbrowser-setup/src/main.rs`, `tools/package-release.ps1`)
- **Repo**: `C:\orbit` (git repo, current branch observed: `main`)
- **Stack**: Rust 2021 + `tao 0.37` + `wry 0.57` (WebView2/Chromium on Windows). No Electron/Node runtime in app.
- **UI**: embedded HTML/CSS/JS assets loaded by Rust (`rustbrowser/assets/ui.html`, `newtab.html`, injected `findbar.js`, `reader.js`).
- **Data**: `%APPDATA%\Orvyn` (`store.json`, `store.backup.json`, `session.json`, `orvyn.db` SQLite WAL, `logs/orvyn.log`, `webview/`, `userscripts/`). Other profiles: `%APPDATA%\Orvyn\profiles\<id>`. Guest: `%TEMP%\orvyn-guest-<pid>-<time>` (`--guest`, deleted on exit).
- **Runtime dependency**: Microsoft Edge WebView2 Runtime. `WebView2Loader.dll` must sit next to `ORVYN.exe` for portable/run-from-folder builds.

## Real Architecture

### Entrypoints / crate layout

| Path | Role |
|---|---|
| `rustbrowser/src/main.rs` | App entry; single-instance guard, logging, WebView2 loader check, `app::run()` |
| `rustbrowser/src/app.rs` | Core app: window/event loop, chrome+content WebViews, tab lifecycle, layout, session, memory, settings handlers, navigation, capture |
| `rustbrowser/src/app/state.rs` | Builds JSON UI state (`state()`), pushes `window.render(...)` into chrome WebView |
| `rustbrowser/src/app/chrome.rs` | Handles IPC commands from chrome UI (`cmd`: tabs, panels, settings, downloads, etc.) |
| `rustbrowser/src/app/events.rs` | Handles runtime events: page load/title, downloads, WARP, AI, update, bad site, search done |
| `rustbrowser/src/app/pages.rs` | Handles messages from content pages (blocked, heap, gesture, key, newtab, proxytab, shortcuts, search, allowbad) |
| `rustbrowser/src/app/download_ui.rs` | Download panel actions (pause/resume/cancel/open/folder/clear, blocked-download resume) |
| `rustbrowser/src/storage.rs` | Settings/profile/session/theme/workspace/saved-set models, sanitize/defaults, JSON load/save, session file, backup paths |
| `rustbrowser/src/db.rs` | SQLite history/bookmarks (`orvyn.db`), WAL, backup/restore, migration/import from JSON |
| `rustbrowser/src/downloads.rs` | WebView2 download COM handlers; emits `Started/Danger/Progress`; pause/resume/cancel/forget |
| `rustbrowser/src/monitor.rs` | Windows process RAM/CPU sampling for browser processes |
| `rustbrowser/src/security.rs` | URL/origin checks, dangerous-download detection, suspicious-site warning page |
| `rustbrowser/src/adblock.rs` | Ad/tracker filtering rules, userscripts injection, cosmetic/script support |
| `rustbrowser/src/search.rs` | Own search/newtab search HTML and suggestions |
| `rustbrowser/src/backup.rs`, `sync.rs`, `vault.rs`, `import.rs`, `update.rs`, `capture.rs`, `music.rs`, `ai.rs`, `cleaner.rs` | Feature modules; inspect before changing behavior |
| `rustbrowser/assets/ui.html` | Main browser chrome UI (tab strip, toolbar, omnibox, panel system, settings/downloads/monitor/etc.), JS render/signature logic |
| `rustbrowser/assets/newtab.html` | New tab page |
| `rustbrowser-setup/` | Windows installer (`OrvynSetup`), embeds/copies browser + `WebView2Loader.dll` |
| `tools/` | `check-ui-js.js`, `smoke-test.js`, `package-release.ps1`, `INSTALL-template.txt`, CDP helpers |

### Runtime model

- **Two WebView layers**: chrome WebView (`ui.html`) for browser UI; per-tab content WebViews for pages/internal pages.
- **IPC**: chrome/content JS sends JSON via `window.ipc.postMessage`; Rust parses in `on_chrome` / `on_page`.
- **State flow**: Rust mutates `App` + `Store` -> `App::state()` serializes JSON -> `chrome.evaluate_script("window.render(...)")`. JS uses signature guards (`tabsSignature`, `panelSignature`, `lastBarSig`, `lastSkin`) to avoid unnecessary DOM work.
- **Tabs**: `Tab` has `id, webview Option<WebView>, title, url, loading, zoom, kind, proxied, pinned, incognito, muted, last_active, heap_mb, group`. Lazy tabs can have no WebView until selected. Discard removes WebView but keeps tab metadata/URL.
- **Session**: `session.json` written by `save_session`; restore reads session file/store settings. Incognito/search tabs excluded from normal session persistence as implemented. Crash marker/report handled in app/storage/logging flow.
- **Downloads**: WebView2 download events -> `UserEvent::Download` -> `App.downloads` -> UI panel. `downloads.rs` keeps COM operations in thread-local map; `forget` on terminal states.
- **Memory/monitor**: `monitor::sample` gives process RAM/CPU; page JS heap sampled separately (`heap` messages) and is an estimate, not full WebView memory.
- **Security**: do not weaken sandbox/permissions/IPC checks. Dangerous downloads can be blocked with one-time user override.

## Build / Test / Run Commands

Run from repo root unless noted. Prefer D: for build artifacts/caches; do not install toolchains on C:.

### Known working Windows GNU build (this machine)

```powershell
$env:PATH = "D:\mingw\mingw64\bin;D:\Rust\cargo\bin;$env:PATH"
cd C:\orbit\rustbrowser
cargo build --release --target x86_64-pc-windows-gnu --target-dir D:\build\rustbrowser
cargo test --target x86_64-pc-windows-gnu --target-dir D:\build\rustbrowser
```

Build output: `D:\build\rustbrowser\x86_64-pc-windows-gnu\release\orvyn.exe`.

### UI JS check

```powershell
cd C:\orbit
node tools\check-ui-js.js
```

### Smoke test (requires running ORVYN with CDP)

```powershell
$env:ORVYN_CDP_PORT = "9222"
& "D:\build\rustbrowser\x86_64-pc-windows-gnu\release\orvyn.exe"
# in another shell:
cd C:\orbit
node tools\smoke-test.js
```

For portable/manual test run, copy `rustbrowser-setup/WebView2Loader.dll` next to the exe.

### Packaging script

```powershell
powershell -NoProfile -ExecutionPolicy Bypass -File C:\orbit\tools\package-release.ps1
# or -SkipTests
```

Caution: script has hardcoded version/paths/toolchain assumptions; review before use. It kills running `orvyn/OrvynSetup`, builds, assembles release, zips, hashes.

## Project Rules

- **No rewrite.** Improve existing ORVYN; do not delete working features for style.
- **Audit before adding.** Check whether a feature already exists; prefer extending current subsystem over creating parallel one.
- **Preserve data compatibility.** Settings/session/bookmarks/history/workspaces/vault formats must remain compatible or be migrated safely.
- **Stability first.** Priority: stability > correctness > performance > UX > visual polish.
- **No fake behavior.** Do not fake metrics, speeds, progress, tests, or completion.
- **Security unchanged or better.** No disabling sandbox/safe checks for convenience.
- **WebView2 constraints.** Some browser-engine behavior is limited by WebView2/Chromium embedding; document limitations instead of claiming unsupported features.
- **UI changes** go through existing `ui.html`/assets and Rust state/handlers; keep signatures/render logic efficient.
- **Downloads**: never expose unsafe file execution paths; keep `WebView2Loader.dll` beside exe in packaged/test dirs.
- **Do not bump versions** in `Cargo.toml`, setup, package scripts unless explicitly requested.
- **No secrets** in logs/docs/commits. User profile data stays in `%APPDATA%\Orvyn`.
- **Disk rule**: do not install/download large dependencies to C:; use D: for toolchains/build outputs/caches.
- **Before finishing changes**: run relevant checks (`node tools/check-ui-js.js`, cargo build/test for affected target), report what was/wasn't run.

## Current Work Pointers

- Audit/status log: `ORVYN_1.0_UPGRADE.md`
- Handoff/context: `for-tester/HANDOFF.md`
- Current modified files at time of writing: `rustbrowser/assets/ui.html`, `rustbrowser/src/app.rs`, `rustbrowser/src/storage.rs`, `for-tester/*` untracked. Always re-check `git status`.
- Known local build artifact: `D:\build\rustbrowser\x86_64-pc-windows-gnu\release\orvyn.exe`; test copy used: `D:\build\orvyn-test\ORVYN.exe`.
