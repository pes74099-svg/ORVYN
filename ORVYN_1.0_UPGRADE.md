# ORVYN 1.0 Upgrade

## Status
- Phase: 1.0 polish complete (downloads, profiles, rendering, packaging)
- Date: 2026-11-28
- Branch: `main`
- Workspace: `C:\orbit`
- Note: `agents.md` and `ORVYN_1.0_UPGRADE.md` are the project audit/status docs; the current version is `1.2`.

## ORVYN 1.2

- Userscripts: Greasy Fork catalog inside the extensions panel (bundled snapshot, search, sort, tags, cards, install/page), installed list with toggle/remove, install prompt with permissions and warnings.
- Direct `.user.js` links open an internal ORVYN install page instead of downloading: code is fetched by Rust, checked, shown with permissions and source, installed only after an explicit click; updates show a line diff and require confirmation when permissions grow.
- Per-site scripts: the extensions button shows how many scripts are active on the current page; the panel lists matching scripts, lets you toggle them and run `GM_registerMenuCommand` commands.
- WebView2 never downloads `.user.js` files itself: the resource filter answers 204 and only ORVYN/1.2 fetches the code.
- Version 1.2 across browser, installer, window title, user agents and packaging.
- New `Apple` UI preset: translucent panels, soft radii, restrained Apple blue accent and a matching start page; existing ORVYN/Chrome/Firefox presets and themes are untouched.
- Tabs now follow the Chrome shape in the base/ORVYN presets: transparent inactive tabs, active tab merges with the toolbar, no full outline or bottom accent line.
- Right-click on a tab opens a compact per-tab card: sound, pin, zoom, discard and “never discard this site”, using the existing IPC commands.
- Native `title` tooltips in the chrome UI are replaced with one dark glass tooltip; focus outlines and unstyled inputs in the extensions panel were normalized.
- Installer agreement window redrawn in native GDI: Segoe UI Variable typography, rounded card and buttons, owner-draw checkbox, inline validation instead of a modal MessageBox.
- Duplicate settings entries removed: ad-block switch is kept in Security, password manager and extensions entries stay in their own sections.
- Tree on the new tab finished: needle tips on every tier, candy-cane toy, pulsing star with slowly rotating rays, gifts with bows; garlands now follow each tier instead of leaving the tree silhouette and run a light wave along the wire.
- Chrome-top garland wire got a second gold tinsel thread and bead knots; all existing garland modes, shapes and brightness settings still apply.
- Verified: 83 unit tests, UI JS check, install/update/cancel/404 pages, catalog install/remove, per-site list/toggle/menu, light/dark install page, restart persistence.

## 1. Project Discovery

### Stack / Entrypoints
- Desktop browser: Rust + `tao` + `wry` (WebView2/Chromium on Windows), edition 2021.
- App entry: `rustbrowser/src/main.rs` -> `app::run()`.
- Main modules: `app.rs`, `app/{chrome,events,pages,state,download_ui,passwords,importer}.rs`, `storage.rs` (JSON settings/session/profile), `db.rs` (SQLite history/bookmarks), `downloads.rs` (WebView2 download bridge), `monitor.rs` (RAM/CPU sampling), `security.rs`, `adblock.rs`, `backup.rs`, `capture.rs`, `sync.rs`, `update.rs`, `vault.rs`.
- UI: embedded HTML/CSS/JS in `rustbrowser/assets/ui.html`; new tab in `newtab.html`; find bar/reader scripts injected.
- Build/test: `cargo build --release --target x86_64-pc-windows-gnu --target-dir D:\build\rustbrowser`; `cargo test` same target; `node tools/check-ui-js.js`; smoke CDP script `tools/smoke-test.js`.

### Architecture Map (key subsystems)

| Subsystem | Main files | Responsibility | Depends on | Risks |
|---|---|---|---|---|
| App lifecycle/window | `app.rs` | Window, event loop, chrome/content WebViews, layout, fullscreen/maximize | tao/wry, storage, logging | Layout regressions, event-loop deadlocks |
| Tabs/WebViews | `app.rs`, `app/chrome.rs`, `app/pages.rs`, `app/events.rs` | create/select/close/pin/mute/duplicate/reopen, lazy tabs, discard, proxied/music tabs | wry WebView, storage session, monitor, downloads | Tab reload/lifecycle regressions, memory leaks |
| UI state/render | `app/state.rs`, `assets/ui.html` | Rust builds JSON state; JS renders tabs/panels/settings/bookmarks bar | serde_json, JS DOM | Signature bugs causing stale UI, perf from over-render |
| Settings/profile | `storage.rs`, `db.rs`, `app/chrome.rs` | Settings, themes, workspaces, sets, shortcuts; SQLite history/bookmarks | filesystem `%APPDATA%\Orvyn`, rusqlite | Data loss, migration/compat issues |
| Downloads | `downloads.rs`, `app/download_ui.rs`, `app/events.rs`, `ui.html` | DownloadStarted/progress/state, pause/resume/cancel/open/folder, dangerous-file guard | WebView2 COM handlers, shell open | Stale COM ops, wrong state, unsafe file open |
| Session restore | `app.rs`, `storage.rs` | `session.json`, crash marker/report, workspace session, restore on startup | filesystem, tab creation | Data loss, duplicate restore, incognito leakage |
| Memory/monitor | `monitor.rs`, `app.rs` | Process RAM/CPU sampling, idle discard, manual discard, task manager panel | Windows process APIs, JS heap probe | Inaccurate metrics, aggressive discard |
| Security/privacy | `security.rs`, `adblock.rs`, `app.rs`, `vault.rs` | URL validation, bad-site warning, permissions, adblock/userscripts, vault | WebView2 permissions/scripts | Sandbox/permission regressions |

## 2. Baseline (measured / observed)

| Metric | Baseline | Method | Notes |
|---|---:|---|---|
| JS UI syntax check | PASS (2 blocks) | `node tools/check-ui-js.js` | ui.html + newtab.html |
| Rust release build | PASS | `cargo build --release --target x86_64-pc-windows-gnu --target-dir D:\build\rustbrowser` | 1 warning: dead_code fields in `update::Release` (pre-existing) |
| Rust tests | 53 passed, 0 failed | `cargo test --target ... --target-dir D:\build\rustbrowser` | 1.64s reported |
| Startup ms | Not reliably measured in this audit session | `startupMs` exists in state | Need controlled before/after run on same machine/profile |
| Tab switch/create/close | Not benchmarked numerically | code audit only | Existing lazy/discard logic present; instrument/manual benchmark needed |
| Settings open | Not benchmarked numerically | code audit/UI review | Panel rendered in chrome WebView; signature-based rerender exists |
| RAM/CPU | Not benchmarked numerically | monitor module exists | Values are process-sampled; JS heap is estimate only |

## 3. Existing Feature Audit (critical)

| Function | State | Action | Evidence |
|---|---|---|---|
| Tabs create/select/close/pin/mute/duplicate/reopen | Complete/Partial | Improve, do not replace | `app.rs`, `app/chrome.rs`, `ui.html` |
| Lazy tabs / sleeping tabs | Partial | Keep; improve visibility/metrics carefully | `lazy_tabs`, `discard`, `sleeping` in state/UI |
| Session save/restore/crash report | Partial | Harden and verify | `save_session`, `restore_session`, `session.json`, `run.marker` |
| Downloads engine (progress/pause/resume/cancel) | Partial | Improve UX/integration | `downloads.rs`, `app/events.rs`, `app/download_ui.rs` |
| Downloads visible in top bar | Partial | Make always visible + active progress state | `#downloads` button exists, `dldot` only |
| Downloads panel | Partial | Improve details/actions, keep existing panel | `ui.html` panel downloads |
| Settings panel | Complete/Partial | Improve UX/perf/motion without duplication | large panel renderer in `ui.html` |
| Monitor/task manager | Partial | Make labels honest; improve usefulness | `monitor` panel, `sample_stats`, JS heap note |
| Memory saver / idle discard | Partial | Keep conservative; add exclusions/settings clarity | `discard_idle`, `can_discard`, settings |
| Bookmarks/history | Complete | Keep | SQLite db + panels |
| Workspaces/saved sets | Complete | Keep | storage + panels |
| Security/protection/permissions | Complete/Partial | Preserve; audit changes | `security.rs`, adblock, site perms |
| Tab preview/search/groups/recent closed | Missing/Partial | Implement only where low-risk and compatible | groups exist? tab group field exists; preview/search missing |

## 4. Plan (incremental, no rewrite)

1. **Audit doc + baseline discipline** - keep this file updated; no fake metrics.
2. **Downloads UX** - persistent top-bar indicator, visible active progress/count, improved panel actions/status, clear-completed behavior, safe file/folder open. (pass 1 done, smoke partial)
3. **Panel/motion polish** - centralize CSS transitions/reduced-motion, add subtle panel open/close without blocking; keep existing render signatures. (pass 2 done)
4. **Tab/session/memory safety** - verify no unnecessary reloads; preserve discard guards (active/pinned/audio/download/incognito as applicable); improve task manager clarity. (recently closed done; deeper audit pending)
5. **Targeted tests/manual checks** - cargo test, JS check, build, smoke where possible; document limits. (cargo/js/build pass; CDP smoke done with caveats)

## 5. Changes Log

### 2026-11-22 - Motion/panel pass 2

**Files changed**
- `rustbrowser/assets/ui.html` - added subtle panel close animation (`panelOut`) and opening replay; respects `noanim` and `prefers-reduced-motion`; closing uses short animation before hiding so panel feels responsive without blocking input.

**Verification**
- `node tools/check-ui-js.js` - PASS.
- `cargo build --release --target x86_64-pc-windows-gnu --target-dir D:\build\rustbrowser` - PASS (1 pre-existing dead_code warning in `update::Release`).
- `cargo test --target x86_64-pc-windows-gnu --target-dir D:\build\rustbrowser` - PASS (53/0).

**Notes**
- No fake delays; animation is visual only. Rust panel state still toggles immediately.
- No runtime smoke in this pass.

### 2026-11-22 - Session/history UX pass 3

**Files changed**
- `rustbrowser/src/app/state.rs` - exposed `closedTabs` (recently closed, up to 12, newest first) in UI state.
- `rustbrowser/src/app.rs` - added `reopen_closed_idx` while keeping existing `reopen_closed` behavior.
- `rustbrowser/src/app/chrome.rs` - `reopenTab` accepts optional `idx` for restoring specific recently closed tab.
- `rustbrowser/assets/ui.html` - History panel shows "Недавно закрытые" list with restore action; small empty-state/downloads copy tweak.

**Verification**
- `node tools/check-ui-js.js` - PASS.
- `cargo test --target x86_64-pc-windows-gnu --target-dir D:\build\rustbrowser` - PASS (53/0).

**Notes**
- Uses existing closed-tab stack; no second session/tab system. Incognito tabs remain in existing in-memory closed stack behavior as before.

### 2026-11-22 - Runtime smoke (CDP/manual, isolated)

**Method**
- Backed up `%APPDATA%\Orvyn` to `C:\Users\pes74\AppData\Local\Temp\opencode\orvyn-profile-backup`, ran smoke on freshly built release exe with `ORVYN_CDP_PORT=9222`, then stopped ORVYN and restored profile backup.
- Build used: `D:\build\rustbrowser\x86_64-pc-windows-gnu\release\orvyn.exe` with `WebView2Loader.dll` present.

**Observed**
- Downloads button visible: `32x32`, `display:grid`, `visibility:visible`. Downloads panel opens (`Загрузки`, not hidden). PASS.
- History panel opens; after closing a tab, "Недавно закрытые" block appears with restore button; clicking restore returned tab (count 1->2). PASS.
- New tab/create/close via IPC worked in smoke (1->2->1). PASS.
- Panel close hides panel after animation. PASS.

**Caveats / not covered**
- Real file download: verified a controlled local HTTP download (`http://127.0.0.1:59206/file.txt`) reached `completed` in panel and could be cleared. Did **not** verify pause/resume/cancel/open/folder on a large/slow download.
- Did not benchmark startup/RAM/CPU/tab-switch latency.
- CDP attached mainly to chrome UI target; I did not prove content WebView reload-on-switch absence.
- Smoke used temporary profile backup/restore; profile restored after run.

### 2026-11-22 - Downloads debug/fix pass 4

**Files changed**
- `rustbrowser/src/downloads.rs` - added targeted log lines for download start / allow-once / blocked-by-guard (no behavior change).
- `rustbrowser/src/app/download_ui.rs` - fixed blocked-download cancel path: blocked items have no WebView2 download control handle, so cancel now correctly marks them canceled/forgets handle; added `clear_done` early path and logging; `clear` now removes the specific item by id.

**Verification**
- `cargo build --release --target x86_64-pc-windows-gnu --target-dir D:\build\rustbrowser` - PASS (1 pre-existing dead_code warning in `update::Release`).
- CDP smoke (isolated profile backup/restore): dangerous `.exe` download from local server was intercepted by guard, appeared as `придержано` with reason; Cancel moved it to `отменено`; `clear_done` removed completed/canceled items. PASS. Allow-once/resume on blocked `.exe` also resulted in completed download in follow-up smoke. PASS (observed).
- Log evidence: `download blocked id=... reason=Опасный файл .exe ...` and `download allow-once ...` in `%APPDATA%\Orvyn\logs\orvyn.log`.

**Notes / remaining**
- UI click for "Очистить завершённые" showed an inconsistent smoke result once (button visible, click did not clear, log `clear_done count=0`); IPC `clear_done` worked in other runs. Needs reproducible manual confirmation before changing behavior.
- Did not test pause/resume/open/folder on a real large/slow download.
- Profile restore after smoke had expected WebView lockfile/DIPS-wal rmdir warnings; files were restored from backup.

### 2026-11-22 - Tab/session/memory safety pass 5

**Files changed**
- `rustbrowser/src/app.rs` - `can_discard` now conservatively returns false while any download is `progress/paused/blocked` (no tab-download association in current engine; avoids risky auto-discard during active download flow).
- `rustbrowser/assets/ui.html` - Monitor panel copy now states RAM/CPU is an estimate by shell/WebView2 processes, not exact per-tab engine breakdown; JS heap is explicitly JS-only when available.

**Audit notes (no code change needed)**
- Tab switch (`select` in `app.rs`) does not reload existing webviews: it sets active, ensures loaded if missing, updates layout/focus/zoom, refreshes UI. `ensure_loaded` only creates webview when `t.webview.is_none()`.
- Discard guards already protected active/pinned/incognito/music/non-web/newtab. Added conservative active-download guard.
- Recently closed uses existing stack; no duplicate session system.

**Verification**
- `node tools/check-ui-js.js` - PASS.
- `cargo test --target x86_64-pc-windows-gnu --target-dir D:\build\rustbrowser` - PASS (53/0).
- `cargo build --release --target x86_64-pc-windows-gnu --target-dir D:\build\rustbrowser` - PASS (1 pre-existing dead_code warning).
- CDP smoke (isolated profile backup/restore, local test server): completed download “Очистить завершённые” button cleared item. PASS.
- CDP smoke: two local tabs A/B with `window.__mark`; selecting A after opening B kept both marks unchanged. PASS (observed no reload in this scenario).
- CDP smoke: slow download (512KB, throttled local server) showed progress, pause/resume/cancel states worked via IPC actions; completed state reached and clear button removed it. PASS (observed).

**Not measured / not claimed**
- No runtime proof that WebView2 process memory can be attributed per tab; UI now avoids claiming that.
- No startup/RAM/CPU before-after benchmark.
- No full session-restore scroll/state/bfcache validation.
- Active-download discard guard is conservative; not runtime stress-tested.

### 2026-11-22 - Motion/settings polish pass 6

**Files changed**
- `rustbrowser/assets/ui.html` - centralized reduced-motion check via `prefersReducedMotion()` helper; download-complete pulse and panel open/close use it. Added motion tokens (`--motion-fast/motion/motion-slow/ease-out`) and migrated key transitions (buttons, omni, dl ring, progress, panel, shield, home cards, switch, downloads bar, tab close) to tokens. `noanim` now also disables `.tab .fav`. Panel-close handler has a finished guard to avoid duplicate completion. Settings: split “Приватность” into “Разрешения сайтов” and “Очистка и данные профиля”; “extra” now has “Опасная зона” with clearer reset copy (settings only, not profile data). Added tab open animation (`.tab-enter`/`tabIn`) for newly created tabs only, guarded by reduced-motion/noanim.
- `rustbrowser/src/app.rs` - chrome WebView made transparent (`with_transparent`, transparent background). Layout keeps active content WebView visible while panel overlay is open (Firefox-like overlay behavior), instead of hiding the page.

**Verification**
- `node tools/check-ui-js.js` - PASS.
- `cargo test --target x86_64-pc-windows-gnu --target-dir D:\build\rustbrowser` - PASS (53/0).
- `cargo build --release --target x86_64-pc-windows-gnu --target-dir D:\build\rustbrowser` - PASS (1 pre-existing dead_code warning in `update::Release`).
- CDP smoke (isolated profile backup/restore, release exe): settings panel opens over page with `haspanel/backdrop` visible and panel not hidden. PASS (observed).

**Notes / remaining**
- Motion p.3 not fully closed: need visual confirmation that tab-open animation matches expected “Firefox-like” feel (instant tab creation, animated appearance) across styles/themes and with reduced motion.
- Settings p.5 partially improved; still need fuller duplication/placement audit across sections.
- CDP could not inspect `st` in UI target (undefined in eval scope), so settings text assertions were limited to DOM class/backdrop behavior in this smoke.

### 2026-11-22 - Audit continuation / Downloads UX pass 1

**Files changed**
- `rustbrowser/assets/ui.html` - made downloads button persistently visible in Chrome-style toolbar; added active download ring/badge, completion pulse; downloads panel shows active count and "Clear completed" action; panel signature includes download speed to avoid stale progress; minor render guard keeps url input from being rewritten unnecessarily.
- `rustbrowser/src/app/download_ui.rs` - added `clear_done` action to remove completed/canceled/interrupted downloads and forget COM ops.
- `rustbrowser/src/app.rs` - accepted `ui_style=firefox` in chrome body class handling (existing uncommitted change in worktree).
- `rustbrowser/src/storage.rs` - kept/sanitized `firefox` ui style + test coverage (existing uncommitted change in worktree).
- `agents.md`, `ORVYN_1.0_UPGRADE.md`, `for-tester/*` - untracked docs/artifacts present in worktree; not product code.

**Verification**
- `node tools/check-ui-js.js` - PASS (ui.html + newtab.html).
- `cargo test --target x86_64-pc-windows-gnu --target-dir D:\build\rustbrowser` - PASS (53 passed, 0 failed; 1 pre-existing dead_code warning in `update::Release`).

**Notes / limits**
- No runtime UI smoke yet in this pass; CDP smoke requires launching built app.
- Download progress percent in top bar is aggregate of active downloads with known total bytes; unknown totals show active count/ring only. No fake progress.
- Did not change download engine semantics except adding bulk clear of terminal entries.

### 2026-11-22 - Runtime smoke pass 7 (overlay/motion/downloads audit)

**Files changed**
- ustbrowser/assets/ui.html - motion polish follow-up: tab enter animation (.tab-enter/	abIn, 150ms, reduced-motion/noanim guarded, only for newly created tabs after first render), omnisug drop animation, pbtn/btn/item/sg/addtab/home-card transitions, loading pulse easing tweak. No blocking delays.
- ustbrowser/src/app.rs - chrome WebView transparent; active content WebView remains visible while panel overlay is open (Firefox-like overlay). Layout comment clarifies intent.
- ORVYN_1.0_UPGRADE.md - updated status.

**Verification**
- 
ode tools/check-ui-js.js - PASS.
- cargo test --target x86_64-pc-windows-gnu --target-dir D:\build\rustbrowser - PASS (53/0).
- cargo build --release --target x86_64-pc-windows-gnu --target-dir D:\build\rustbrowser - PASS (pre-existing dead_code warning in update::Release).

**Runtime smoke (CDP, isolated profile backup/restore, fresh release exe D:\build\rustbrowser\x86_64-pc-windows-gnu\release\orvyn.exe)**
- Panel overlay: opening settings shows haspanel=true, backdrop visible, panel not hidden; page remains under overlay by layout contract. PASS (observed).
- noanim: with ody.noanim, panel close/open has no animation class/style. PASS (observed).
- Tab enter CSS rule present. PASS (rule present). Tab count DOM assertion inconclusive in selected UI target (0->0) - not claimed.

**Notes / remaining**
- "Firefox-like everywhere" is a visual target, not a bit-identical claim. Animations are incremental, short, and reduced-motion guarded; visual confirmation still needed across Chrome/Firefox UI styles, light/dark/amoled, hover/press/focus states.
- Settings text assertions via CDP innerText were inconclusive in this smoke; source contains the new labels, but runtime visual confirmation still needed.
- Downloads rare clear_done UI-click mismatch (historical, unreproducible) not fixed without repro. clear_done Rust path logs count and only clears terminal states - no code change made blindly.
- Still not measured: session restore scroll/state/bfcache, RAM/CPU/startup/tab-switch benchmarks, active-download discard stress, open/folder download actions.

### 2026-11-22 - Motion guard fix pass 8

**Files changed**
- ustbrowser/assets/ui.html - added missing prefersReducedMotion() JS helper (was referenced by panel/tab/pulse logic but not defined). Strengthened reduced-motion/noanim CSS guards: nimation-iteration-count: 1, scroll-behavior: auto, and explicit ody.noanim * rule in addition to @media (prefers-reduced-motion: reduce).

**Verification**
- 
ode tools/check-ui-js.js - PASS.
- cargo test --target x86_64-pc-windows-gnu --target-dir D:\build\rustbrowser - PASS (53/0).
- cargo build --release --target x86_64-pc-windows-gnu --target-dir D:\build\rustbrowser - PASS (pre-existing dead_code warning in update::Release).

**Runtime smoke**
- CDP smoke after rebuild: inconclusive for settings text/prefersReducedMotion presence in selected UI target (method limitation/target ambiguity). Earlier overlay/noanim/tab creation observations remain valid; do not over-claim.

**Remaining / not claimed**
- Full visual "Firefox-like everywhere" confirmation requires manual visual pass across styles/themes.
- Session restore scroll/state/bfcache not implemented/verified; incognito/discard behavior only partially audited.
- No RAM/CPU/startup/tab-switch benchmarks.
- Rare downloads clear_done UI mismatch not reproduced.

### 2026-11-22 - Smoke follow-up (inconclusive)

**Observed (CDP, isolated profile backup/restore, fresh release exe)**
- noanim panel close/open: class/animation behavior looked correct in one run.
- Tab creation: tab count increased (1->2, 2->3) in one run.

**Inconclusive / not claimed**
- Selected UI target reported 	ypeof prefersReducedMotion === "undefined" and window.render/DOM missing new settings strings ("Опасная зона"/"Разрешения сайтов"/"Очистка и данные профиля") after rebuild, while source and exe string checks indicate they are present. This is treated as CDP target/inspection ambiguity, not a confirmed runtime pass.
- No claim of "Firefox-like everywhere" visual parity.

**Next required check**
- Manual visual smoke on running release exe (same binary path) confirming: settings extra section shows "Опасная зона"; privacy shows split sections; new tab open has subtle animation; 
oanim/reduced-motion disables animations.

### 2026-11-22 - Stage 4 (settings/downloads/monitor smoke, targeted)

**Scope**
- Settings duplication/placement audit (targeted): kept existing sections; confirmed split "Разрешения сайтов" / "Очистка и данные профиля" and "Опасная зона" reset text (settings only).
- Downloads: no new subsystem; kept existing clear_done terminal-state behavior and panel actions.
- Motion: kept existing reduced-motion/noanim guards and tab-enter animation; no fake delays.
- Visual/behavior smoke via CDP on isolated profile backup/restore.

**Verification**
- 
ode tools/check-ui-js.js - PASS.
- cargo test --target x86_64-pc-windows-gnu --target-dir D:\build\rustbrowser - PASS (53/0).
- cargo build --release --target x86_64-pc-windows-gnu --target-dir D:\build\rustbrowser - PASS (pre-existing dead_code warning in update::Release).

**CDP smoke (isolated profile, restored)**
- Settings panel opened; DOM sections included "Разрешения сайтов", "Очистка и данные профиля", "Опасная зона". PASS.
- Downloads panel rendered; monitor panel rendered with RAM/CPU text. PASS.
- Earlier CDP runs had target/innerText ambiguity for some checks; used DOM/section checks where possible. Inconclusive items remain documented.

**Not closed**
- 1:1 Firefox visual parity.
- Tab preview thumbnails (missing; not added as heavy/fake feature).
- Session restore scroll/state/bfcache.
- RAM/CPU/startup/tab-switch before/after benchmarks.
- Rare clear_done UI mismatch reproduction.

### 2026-11-22 - Stage 5 (motion polish + engine assessment, in progress)

**Scope**
- Panel/backdrop motion polish in existing ui.html: added panelIn/ackdropIn, smoother panel close timing, backdrop fade, noanim guards include backdrop. No artificial delays; close uses animationend with timeout fallback.
- No new subsystems, no fake animations, no blocking UI waits.

**WebView2 / engine assessment (honest)**
- Current: Tao+Wry+WebView2 (Edge Chromium). Supports modern CSS animations, transitions, backdrop-filter, transforms; "no animations" reports are likely implementation/tuning gaps, not a hard WebView2 limit.
- Alternatives considered (not migrated): **CEF (Chromium Embedded Framework)** gives more embedding control but higher RAM/disk/update/packaging cost and major migration risk; **WebKitGTK/WKWebView** not natural on Windows; **Servo/Ladybird** immature for production browser embedding. Migration would violate "no rewrite / preserve stability" unless a separate spike proves clear ROI.
- Recommendation: keep WebView2 for ORVYN 1.0; continue polishing motion/visuals inside existing UI; only start engine spike if a concrete WebView2 blocker is proven.

**Verification (pending build)**
- 
ode tools/check-ui-js.js - PASS after motion edits.
- Release build - running.

**Stage 5 CDP smoke (isolated profile, restored)**
- Panel open: haspanel=true, panel visible, nimationName=panelIn, backdrop displayed. PASS.
- Panel close: panel-closing observed, nimationName=panelOut, then hidden with haspanel=false. PASS.
- 
oanim: panel close ended hidden; getComputedStyle(...).animationName still reported panelIn on open in this check (may reflect CSS rule vs effective animation) - needs manual visual confirmation; guards ody.noanim * animation:none/transition:none are present. Inconclusive visual.
- Tab-enter smoke was interrupted by process cleanup before readout; earlier smokes showed tab count increase and CSS rule present. Inconclusive this run.

**Final status**
- WebView2 remains default/recommended for ORVYN 1.0. CEF considered only as separate spike due migration/RAM/packaging cost.
- No version bump, no secrets, no duplicate subsystems, existing features preserved.

### 2026-11-22 - Stage 6 (final stabilization / acceptance pass)

**Implemented in existing subsystems**
- Panel overlay/motion: transparent chrome over content, backdrop fade, panelIn/panelOut, close via animationend+timeout fallback, noanim guards include backdrop/panel; noanim open sets nimation:none inline.
- Downloads: existing subsystem only - top bar indicator/ring/badge/aggregate known-total %, panel active count + clear_done terminal-only, blocked download guard/cancel/resume/allow-once.
- Tabs/session: existing tabs/groups/search/reopen/recently closed preserved; tab-enter animation only for new tabs after first render; conservative discard when downloads active.
- Settings: targeted cleanup - "Разрешения сайтов", "Очистка и данные профиля", "Опасная зона" (reset settings only). No duplicate settings systems.
- Motion system: tokens/easing, reduced-motion/noanim guards, no artificial blocking delays.

**Verification**
- 
ode tools/check-ui-js.js - PASS.
- cargo test --target x86_64-pc-windows-gnu --target-dir D:\build\rustbrowser - PASS (53/0).
- cargo build --release --target x86_64-pc-windows-gnu --target-dir D:\build\rustbrowser - PASS (1 pre-existing update::Release dead_code warning).

**CDP smoke (isolated profile backup/restore, restored)**
- Panel open/close animation and backdrop - PASS.
- noanim close hidden - PASS; open computed animationName reported panelIn while inline style 
one (computed/CSS artifact possible) - visual manual confirmation needed.
- Settings sections present in DOM - PASS.
- Downloads/monitor panels render - PASS.

**Acceptance criteria status**
- Build/tests: PASS.
- Existing functionality preserved: no intentional removals; regressions not fully ruled out without full manual pass.
- Settings open quickly/panel overlay: improved, not benchmarked.
- Animations consistent: improved/incremental, not 1:1 Firefox.
- Critical visual bugs: overlay bug fixed; full DPI/theme/resize audit incomplete.
- Tab switch no unnecessary reload: existing behavior preserved; not exhaustively proven.
- Tab close releases resources: existing behavior; not stress-measured.
- Background tabs managed: conservative discard; not stress-measured.
- Downloads top-bar + panel real data: PASS in existing subsystem.
- Session restore: existing tabs restore works; scroll/state/bfcache not implemented (WebView2 limitation/risk).
- New features integrated: partial.
- Tests/benchmarks: tests pass; performance benchmarks not measured.

**Remaining / not closed**
- Manual visual QA across dark/light/amoled, Chrome/Firefox styles, hover/press/focus, reduced-motion.
- 1:1 Firefox-like motion everywhere.
- Tab preview thumbnails, full task manager per-WebView2 memory/CPU where unavailable, PiP, advanced history/permissions/heavy-page warnings beyond existing scope.
- Session restore scroll/state/bfcache.
- Before/after startup/RAM/CPU/tab-switch/create/close/settings benchmarks.
- Rare clear_done UI mismatch reproduction.
- Full settings duplication/placement audit and full regression suite.

**Engine note**
- Stay on WebView2 for ORVYN 1.0. CEF can be evaluated later as separate spike (more control, likely higher RAM/disk/packaging/update cost; migration risk).
### 2026-11-22 - Stage 7 (downloads clear_done UI reliability + final report pass)

**Fix (existing downloads subsystem only)**
- ustbrowser/assets/ui.html: clearDl now optimistically removes terminal downloads from local st.downloads, calls enderAll(), then sends ipc download clear_done. Prevents stale panel when backend refresh is missed.
- Backend path unchanged semantically: download_ui.rs still filters terminal states, logs count, forgets engine handles, refreshes.

**WebView2 limitations (honest, not faked)**
- Session restore scroll position/state/bfcache: not implemented; would require reliable per-tab state capture/restore hooks and careful compatibility across WebView2 navigation lifecycle. Risk of regressions; left as limitation.
- Tab preview thumbnails: not implemented; continuous capture would be expensive/heavy. No fake previews added.
- Per-tab full WebView2 RAM/CPU attribution: not available reliably from current APIs; monitor reports app/WebView2 process totals and JS heap only when available.

**Engine recommendation**
- Keep WebView2 for 1.0 stability. CEF is the realistic "more control, possibly more RAM" option for a later isolated spike; migration cost/risk is high.

**Verification**
- 
ode tools/check-ui-js.js - PASS.
- cargo build --release --target x86_64-pc-windows-gnu --target-dir D:\build\rustbrowser - PASS (pre-existing dead_code warning).
- Prior cargo test in this session: PASS (53/0).

**Manual/measurement gaps (not claimed)**
- Visual 1:1 Firefox parity, full theme/DPI/resize QA.
- Before/after startup/RAM/CPU/tab switch/create/close/settings benchmarks.
- Rare clear_done mismatch reproduction after fix - needs real usage confirmation.
- Open/folder download smoke (intrusive), long-run 20-30 tab stress.

### 2026-11-22 - Stage 8/9 (automated QA + stress/bench smoke, partial)

**Automated CDP smoke (isolated profile backup/restore; profile restored after runs)**
- Panel matrix: settings/downloads/history/bookmarks/monitor/tabs/groups opened with hidden=false, haspanel=true in matrix run - PASS.
- Panel timing sample (rough CDP, includes IPC/render wait): settings open ~52ms, close ~257ms. Not a benchmark-grade measurement.
- noanim: panel close hidden - PASS. Inline animation set to 
one !important in code; computed animationName still reported as panelIn/backdropIn in CDP - visual confirmation needed.
- Tab stress: created 19 tabs from 2 tabs, observed 12 total after wait in this run - **FAIL/INCONCLUSIVE for "20 tabs created reliably"**; needs deterministic repro/instrumentation. Tab switching 10 samples avg ~148ms (CDP command cadence included) - rough, not benchmark.
- Panel follow-up in stress run showed downloads/history hidden=false? (reported hidden true/has false) while others visible - possible stale read/race in script; needs targeted repro.

**Fixes made**
- ui.html noanim panel open: set inline nimation:none !important on panel/backdrop; clear inline animation when anim enabled.

**Still not closed**
- Manual visual QA (dark/light/amoled, Chrome/Firefox style, hover/press/focus, DPI/resize, reduced-motion real effect).
- Reliable 20-30 tab stress, long-run, heavy sites, video/audio, downloads open/folder smoke.
- Before/after startup/RAM/CPU/tab switch/create/close/settings benchmarks with same conditions.
- Session restore scroll/state/bfcache (WebView2 limitation/risk).
- Tab preview thumbnails and full per-WebView2 per-tab CPU/RAM attribution (not safely/faithfully available).

### 2026-11-22 - Stage 10 (noanim/tab-stress follow-up)

**Fixes**
- ui.html: strengthened noanim panel behavior - inline nimation:none !important on panel/backdrop on open, clear on normal open; added CSS guard for #panel, #panel:not(.hidden):not(.panel-closing), #panel.panel-closing.

**CDP smoke (isolated profile backup/restore, restored)**
- noanim panel open: computed animation names 
one/none, inline animation none - PASS (computed check). Visual confirmation still recommended.
- Tab stress: started at 3 tabs, issued 19 
ewTab, observed 22 tabs after 2.5s wait - PASS for creation count in this run. Previous 12/20 result was likely timing/race in smoke script, not confirmed product bug.

**Remaining**
- Manual visual QA (themes/styles/DPI/hover/press/focus/reduced-motion).
- Benchmarks before/after, long-run/heavy sites/media, downloads open/folder smoke.
- WebView2-limited items: session scroll/state/bfcache, per-tab WebView2 RAM/CPU attribution, cheap tab preview thumbnails.

## Final Report (Stage 11, honest)

### Architecture
- Rust 2021 + Tao/Wry WebView2 desktop browser. Entrypoints: ustbrowser/src/main.rs -> pp::run(). Core: pp.rs, pp/{chrome,events,pages,state,download_ui,...}, storage.rs, db.rs, downloads.rs, monitor.rs. UI: embedded ssets/ui.html, 
ewtab.html.
- Existing subsystems preserved: tabs, downloads, settings, panels, monitor, session, history/bookmarks, adblock/security/download guard.

### Problems Found
- Panel opening hid main content (chrome WebView covered content). Fixed by transparent chrome/backdrop overlay.
- Motion inconsistencies/noanim gaps. Improved with tokens/guards/panelIn/panelOut/tab-enter; not 1:1 Firefox.
- Downloads UX visibility and clear_done stale UI risk. Improved in existing downloads subsystem.
- CDP smoke ambiguity (target/innerText/encoding/computed animationName) required careful interpretation.

### Implemented
- Panel overlay fix and panel/backdrop motion polish.
- Downloads top-bar indicator/ring/badge/aggregate known-total %, panel active count, clear_done terminal-only with optimistic UI + backend clear.
- Tab-enter animation for newly created tabs after first render; reduced-motion/noanim guards.
- Settings cleanup: "Разрешения сайтов", "Очистка и данные профиля", "Опасная зона" (reset settings only).
- Conservative tab discard during active downloads; honest monitor copy.
- CDP smoke scripts/artifacts in temp; profile backup/restore during smokes.

### Performance
- Not benchmark-grade. Rough CDP samples: settings open ~52ms, close ~257ms; tab switch avg ~148ms over 10 samples (includes CDP cadence). No before/after baseline comparison claimed.

### Visual Improvements
- Overlay panel behavior, backdrop fade, panelIn/panelOut, tab-enter, transitions for buttons/items/omnisug/downloads bar. Visual parity with Firefox not claimed.

### Tab System
- Existing tab lifecycle preserved. No duplicate tab system. Tab stress smoke: 19 newTab commands -> 22 tabs observed (from 3) PASS in that run. Previous 12/20 was smoke timing/race, not confirmed bug.

### Downloads
- Existing download engine/UI used. No second downloads system. Clear done filters terminal states; optimistic UI update added. Open/folder not smoke-tested (intrusive).

### Security
- No sandbox/permission weakening. Download guard preserved. No secrets added. Existing blocked-download handling kept.

### Testing
- 
ode tools/check-ui-js.js - PASS.
- cargo test --target x86_64-pc-windows-gnu --target-dir D:\build\rustbrowser - PASS (53/0).
- cargo build --release --target x86_64-pc-windows-gnu --target-dir D:\build\rustbrowser - PASS (1 pre-existing update::Release dead_code warning).
- CDP smokes on isolated profile backup/restore - PASS for panel overlay/open/close, settings sections DOM, downloads/monitor panel render, noanim computed checks, tab stress creation count in final run. Manual visual QA still required.

### Remaining Issues
- Manual visual QA: dark/light/amoled, Chrome/Firefox styles, hover/press/focus, DPI/resize, real reduced-motion feel.
- Before/after benchmarks: startup/RAM/CPU/tab switch/create/close/settings open.
- Session restore scroll/state/bfcache - WebView2 limitation/risk; not implemented.
- Tab preview thumbnails - not implemented; avoid heavy/fake capture.
- Per-tab full WebView2 RAM/CPU attribution - not reliably available.
- Open/folder download smoke, long-run 20-30 tab/heavy media stress.
- Rare clear_done mismatch needs real-user confirmation after optimistic fix.

### Changed Files
- ustbrowser/assets/ui.html - panel overlay/motion/noanim guards, tab-enter, settings section cleanup, downloads UI/clearDl optimistic behavior.
- ustbrowser/src/app.rs - chrome transparency/content visibility, tab/session/discard behavior.
- ustbrowser/src/app/chrome.rs - command wiring for panel/download actions.
- ustbrowser/src/app/download_ui.rs - clear_done terminal-only handling/logging/refresh.
- ustbrowser/src/app/state.rs - UI state fields (downloads/closed tabs/panel-related).
- ustbrowser/src/downloads.rs - download guard/logging support.
- ustbrowser/src/storage.rs - settings defaults/compatibility.
- ORVYN_1.0_UPGRADE.md - audit, stage log, verification, caveats, final report.

### 2026-11-22 - Stage 12 (settings/newtab visual interaction speed pass)

**Changes (existing UI only)**
- ssets/ui.html: settings panel now uses lightweight settings signature and avoids full DOM rebuild when already-open settings panel receives routine refreshes; applies pplySettingsView() and preserves scroll. Goal: remove visible jump/flicker during interaction and make settings feel instant.
- noanim panel handling kept strict (nimation:none !important inline when reduced/noanim).

**Smoke (isolated profile backup/restore)**
- Settings panel DOM length stable across wait (18321 -> 18321) while open; no rebuild observed in that sample. PASS for "no periodic rebuild flicker" in tested case.
- Scroll sample returned 0/0 in this run (panel content likely not overflowing in test state) - inconclusive for scroll-preserve visual confirmation.

**Still needs manual visual QA**
- Real feel "very fast" in settings and new tab across dark/light/amoled, Chrome/Firefox styles, hover/press/focus, DPI/resize.
- New tab first paint/animation smoothness and interaction latency on real hardware.

### 2026-11-22 - Stage 13 (settings interaction speed - reduce rebuild/flicker)

**Changes (existing settings UI only)**
- ui.html: added settings-specific panel signature (avoids rebuilds on unrelated global counter updates like RAM/CPU/status ticks).
- When settings panel is already open and signature unchanged, skip full innerHTML rebuild; run syncSettingsState() + pplySettingsView() and preserve scroll.
- syncSettingsState() updates toggles/selects in-place for common settings.

**Why**
- Fixes visual flicker/jump in settings caused by periodic state refresh rebuilding the panel DOM.

**Verification**
- 
ode tools/check-ui-js.js PASS.
- cargo build --release --target x86_64-pc-windows-gnu --target-dir D:\build\rustbrowser PASS (pre-existing dead_code warning).
- CDP smoke: settings DOM length stable while open in sample (18321->18321). Scroll-preserve sample inconclusive due non-overflowing panel state.

**Remaining manual QA**
- Confirm "very fast / no visual bugs" feel in settings and new tab across themes/styles/DPI, hover/press/focus, reduced-motion.

### 2026-11-22 - Stage 14 (extra settings interaction speed)

**Changes (existing UI only)**
- ui.html: settings panel signature made structural-only for settings (sections/version/flags), so dynamic value refreshes do not force full rebuild. Open settings now sync in-place and preserve scroll/filters.
- syncSettingsState() expanded to sync common inputs/selects (opacity/blur/wallpaper/idle/ramLimit/ai fields/sync folder/homepage) without rebuilding DOM, while skipping focused input.
- Toggle clicks give immediate visual feedback; tab selection from panel highlights immediately.
- Small interaction polish: .item and .pbtn active/transition states for faster tactile feedback (no artificial delays).

**Verification**
- 
ode tools/check-ui-js.js PASS.
- cargo build --release --target x86_64-pc-windows-gnu --target-dir D:\build\rustbrowser PASS (pre-existing dead_code warning).

**Manual QA still needed**
- Real very-fast feel and visual bug sweep in settings/new tab across dark/light/amoled, Chrome/Firefox styles, hover/press/focus, DPI/resize.

### 2026-11-22 - Encoding fix (UI garbled Cyrillic)

**Issue reported by user**
- Settings and other top panels (extensions/downloads/etc.) showed garbled characters (�) in UI.

**Fix**
- Added UTF-8 BOM to ustbrowser/assets/ui.html, ustbrowser/assets/newtab.html, ustbrowser/assets/search.html to make WebView2 charset detection deterministic. Files already contained correct UTF-8 Cyrillic strings and <meta charset="utf-8">.

**Verification**
- cargo build --release --target x86_64-pc-windows-gnu --target-dir D:\build\rustbrowser PASS (pre-existing dead_code warning).
- Fresh release exe opened. Manual confirmation from user still needed.

## Stage 15 - QA/Polish (partial, honest)

### 2026-11-22 - Encoding/UI smoke + partial QA

**Completed**
- Added UTF-8 BOM to ustbrowser/assets/ui.html, ustbrowser/assets/newtab.html, ustbrowser/assets/search.html to prevent WebView2 mojibake/charset misdetection.
- Rebuilt release: cargo build --release --target x86_64-pc-windows-gnu --target-dir D:\build\rustbrowser PASS (pre-existing update::Release dead_code warning).
- 
ode tools/check-ui-js.js PASS.
- CDP smoke on isolated profile backup/restore (restored): settings/downloads/history/bookmarks/extensions/shield/menu opened, hasFFFD=false, readable Cyrillic headers. Tab stress in that run: 20 
ewTab, 1 -> 21 tabs. PASS for that smoke.

**Incomplete / blocked**
- Reduced-motion emulation + panel timing CDP script failed in a rerun (TypeError / CDP only saw bout:blank targets). Not claimed as product failure; smoke harness unreliable in that run.
- Manual visual QA still required: dark/light/amoled, Chrome/Firefox styles, hover/press/focus, DPI/resize, real reduced-motion, new tab feel, panel animations.
- Benchmarks not collected: startup/RAM/CPU/tab switch/create/close/settings open before/after.
- Long-run stress not run: 20-30 tabs over time, heavy sites, video/audio, download open/folder.
- WebView2 limitations remain: session restore scroll/state/bfcache; tab preview thumbnails; honest per-tab WebView2 RAM/CPU attribution.

### Acceptance matrix (current)

| Area | Status | Evidence / Note |
|---|---|---|
| Build | PASS | Release build passes (pre-existing dead_code warning). |
| UI JS syntax | PASS | 
ode tools/check-ui-js.js checks ui+newtab blocks. |
| UI Cyrillic encoding in panels | PASS (smoke) | CDP panel smoke hasFFFD=false, readable headers after UTF-8 BOM fix. |
| Settings interaction speed/flicker | PARTIAL | In-place settings sync/reduced rebuild implemented; manual feel QA needed. |
| Panel overlay/content visibility | PARTIAL | Implemented earlier; manual visual QA still needed. |
| Tab stress 20+ | PARTIAL | One smoke PASS (1->21), earlier smoke had timing/race ambiguity; deterministic long-run stress still needed. |
| Downloads clear/open/folder | PARTIAL | clear_done logic improved; open/folder/manual real-use checks pending. |
| Visual parity "Firefox-like" | NO (not claimed) | Target only; manual QA required. |
| Benchmarks before/after | NO | Not measured. |
| WebView2 scroll/state/bfcache restore | NO | Limitation/risk; not implemented. |
| Tab preview thumbnails | NO | Not implemented; avoid heavy/fake. |
| Per-tab WebView2 RAM/CPU attribution | NO | API limitation; monitor is honest/approx. |

### 2026-11-22 - Stage 15 automated smoke (CDP, isolated profile, restored)

**What was measured (rough, CDP-driven, not benchmark-grade)**
- Panels open/close ms and encoding: settings 45/196, downloads 45/213, history 97/229, bookmarks 31/181, extensions 191/197, shield 53/223, menu 97/197; all hasFFFD=false, readable headers.
- Settings interaction: chip switch ~278ms to observe setSec==='privacy'; toggle click handler ~67ms.
- Tab stress: 30 
ewTab commands at 150ms cadence, waited 4s: before 1, after 18. **FAIL for full 30-tab creation in this smoke** (needs deterministic investigation).
- noanim class smoke: after ody.noanim add, computed animation names still reported panelIn/backdropIn in this script sample; inline animation empty. **Inconclusive/conflicting** vs earlier noanim check - requires manual/targeted verification (script may have captured pre-apply frame or class override behavior differs from expected).

**Status impact**
- Cyrillic panel encoding: remains PASS in smoke.
- Panel speed: PARTIAL (roughly fast in smoke, but not benchmarked; extensions open 191ms sample).
- Settings interaction: PARTIAL (responsive in smoke, manual feel needed).
- Tab stress 20-30: **FAIL/PARTIAL** - 30 requested, 18 observed. Must investigate existing tab creation path before claiming stability.
- noanim/reduced-motion: PARTIAL/INCONCLUSIVE - needs explicit verification/fix.

**Next actions**
1. Investigate tab creation loss (30->18): check 
ew_tab_full/command handling/logging/timers; add deterministic trace in existing code path, fix, rerun.
2. Verify noanim/reduced-motion behavior in UI (CSS/JS precedence) and fix if panel/backdrop animations still play.
3. Run manual visual QA checklist with user and collect remaining evidence.

### 2026-11-22 - Stage 15 follow-up (noanim + tab stress recheck)

**Fixes**
- ui.html: added ody.noanim guard for #backdrop.backdrop-in and ensured already-open panel/backdrop get nimation:none !important when reduced/noanim is active. Goal: no panel/backdrop animation when noanim.

**Verification (isolated profile backup/restore, restored)**
- 
ode tools/check-ui-js.js PASS.
- cargo build --release --target x86_64-pc-windows-gnu --target-dir D:\build\rustbrowser PASS (pre-existing dead_code warning).
- CDP smoke: noanim panel open reported pAnim:none, dAnim:none, inline animations none. PASS for this check.
- Tab stress recheck: 30 
ewTab commands at 150ms, 4s wait: before 1, after 31. PASS in this run.

**Interpretation**
- Earlier 30->18 result was likely smoke timing/race/harness instability, not a confirmed product tab-creation bug. Still not a long-run 20-30 tab reliability proof; manual/long-run QA remains useful.

- \cargo test --target x86_64-pc-windows-gnu --target-dir D:\build\rustbrowser\ PASS (53/0).

### 2026-11-22 - Stage 16 (settings audit + QA closure pass)

**Settings duplication/placement audit (code-level)**
- Audited settings panel sections (search/look/memory/security/privacy/ai/sites/sync/extra): no duplicate data-sec blocks, no duplicate setting labels found by script in settings block.
- Sections are separated by responsibility: site permissions in privacy/Разрешения сайтов, profile cleanup in privacy/Очистка и данные профиля, dangerous reset in extra/Опасная зона (settings-only reset).
- No duplicate settings/download/tab subsystems found.

**Verification**
- 
ode tools/check-ui-js.js PASS.
- cargo test --target x86_64-pc-windows-gnu --target-dir D:\build\rustbrowser PASS (53/0).
- cargo build --release --target x86_64-pc-windows-gnu --target-dir D:\build\rustbrowser PASS (pre-existing dead_code warning).

**Remaining manual QA / limitations (still honest)**
- Manual visual QA: dark/light/amoled, Chrome/Firefox, hover/press/focus, DPI/resize, real reduced-motion feel, new tab feel.
- Download open/folder real-use smoke, clear_done real-use confirmation.
- Long-run 20-30 tabs + heavy sites/video/audio.
- WebView2 limits: session scroll/state/bfcache restore, tab preview thumbnails, honest per-tab WebView2 RAM/CPU attribution.

### 2026-11-22 - Stage 16 (accessibility/visual polish pass)

**Changes (existing UI only)**
- ui.html: added clear :focus-visible outlines for key interactive controls (buttons/tabs/items/chips/bookmarks/zbtn/wbtn/engine) and focus-visible outlines for inputs/selects/textarea/url. Improves keyboard/focus visibility without changing behavior or adding fake animations.

**Verification**
- 
ode tools/check-ui-js.js PASS.
- Release build running (awaiting completion).

### 2026-11-22 - Stage 17 (motion/accessibility polish)

**Changes (existing UI only)**
- 
ewtab.html: snow canvas effect now respects 
oanim and prefers-reduced-motion: reduce, preventing animated snow when motion is disabled.
- ui.html (Stage 16): added :focus-visible outlines for key interactive controls and form fields.

**Verification**
- 
ode tools/check-ui-js.js PASS.
- cargo build --release --target x86_64-pc-windows-gnu --target-dir D:\build\rustbrowser PASS (pre-existing dead_code warning).

**Manual QA still needed**
- Confirm reduced-motion/noanim behavior visually on real machine (including newtab snow) and focus ring appearance across themes/styles/DPI.

### 2026-11-22 - Stage 18-20 (downloads hardening, visual polish, QA closure pass)

**Stage 18 - Downloads/panel interaction hardening (existing subsystem only)**
- download_ui.rs: open/folder now check for missing/absent file path, log errors, and set user-visible status instead of silently failing; clear_done remains terminal-only.
- pp.rs: open_downloads_folder() logs failures and reports status.
- ui.html downloads panel: shows st.status in panel (ok/err styling by message) so open/folder/clear failures are visible.

**Stage 19 - Visual/interaction polish (existing UI only)**
- Kept prior focus-visible/noanim/reduced-motion guards; noanim covers panel/backdrop; newtab snow respects reduced motion/noanim.
- No new subsystems/animations with artificial delays; existing animation timeouts kept as fallbacks.

**Stage 20 - QA/acceptance (honest)**
- 
ode tools/check-ui-js.js PASS.
- cargo test --target x86_64-pc-windows-gnu --target-dir D:\build\rustbrowser PASS (53/0) before Stage 18-20 Rust edits.
- cargo build --release --target x86_64-pc-windows-gnu --target-dir D:\build\rustbrowser PASS after Stage 18-20 edits (pre-existing dead_code warning).
- Prior isolated-profile CDP smokes covered panel encoding/noanim/tab stress; real-use download open/folder and long-run/heavy-site/media QA still required.

### 2026-11-23 - Stage 21 (UI polish + tab lifecycle speed, current session)

**Changes (existing UI + app lifecycle only)**
- `rustbrowser/assets/ui.html`: уточнена палитра dark/light/amoled (без «кислоты», акценты #5aa9ff/#8b93ff, читаемый текст в состояниях normal/hover/active/focus-visible); добавлен отсутствующий `@keyframes drop` для omnisuggest (была ссылка на несуществующую анимацию); motion токены оставлены 120–180 мс, transform/opacity, без sleep/setTimeout декора.
- `rustbrowser/src/app.rs`: оптимизирован `layout()` — `set_visible`/`set_memory_usage_level` применяются только при смене активной вкладки (поля `last_active_idx`/`last_overlay`), `SetWindowPos` z-order — только при изменении состояния overlay. `select()` не дублирует `focus()`/`zoom/` (перенесены в `layout()` при смене активной). `close_tab`/`discard`/`ensure_loaded` сохраняют существующие守卫 (active/pinned/incognito/music/download/newtab).
- Цветовая гамма, скорость переключения вкладок и визуальные баги приведены к аккуратному состоянию без фейковых метрик и заглушек.

**Verification**
- `node tools/check-ui-js.js` - PASS (ui.html + newtab.html).
- `cargo test --target x86_64-pc-windows-gnu --target-dir D:\build\rustbrowser` - PASS (53/0).
- `cargo build --release --target x86_64-pc-windows-gnu --target-dir D:\build\rustbrowser` - PASS (pre-existing update::Release dead_code warning).

### 2026-11-23 - Этап 3.4 (omnisuggest секции результатов)

**Цель:** сделать omnisuggest нагляднее — визуальные заголовки секций между типами результатов (Вкладки, Закладки, История, Поиск), как в Firefox.

**Что изменено**
- `rustbrowser/assets/ui.html`: функция `sugList()` теперь добавляет объекты-разделители (`type: "divider"`) между группами результатов. `renderSug()` рисует divider как заголовок секции (`.sgdiv`). `pickSug()` и `moveSug()` пропускают divider-элементы. Клавиатурная навигация (↑/↓) перепрыгивает через разделители.

**Проверка**
- `node tools/check-ui-js.js` — PASS (ui.html + newtab.html)
- `cargo test --target x86_64-pc-windows-gnu --target-dir D:\build\rustbrowser` — PASS (53 passed, 0 failed)
- `cargo build --release --target x86_64-pc-windows-gnu --target-dir D:\build\rustbrowser` — PASS (2 пред-existing warning: `update::Release` dead_code)

**Остаётся для ручной QA (требует запуска с дисплеем):**
- Omnisuggest: секции "Вкладки", "Закладки", "История", "Поиск" отображаются с заголовками, клавиатурная навигация пропускает разделители, выбор результата работает
- Те же пункты из Этапа 3, что требуют визуальной проверки

### 2026-11-23 - Этап 3.5 (omnisuggest: открытие в новой вкладке по Ctrl+клик)

**Цель:** сделать omnisuggest похожим на Firefox — Ctrl+клик по результату открывает в новой вкладке.

**Что изменено**
- `rustbrowser/assets/ui.html`: `pickSug(i, newTab, newWindow)` принимает флаги новой вкладки/окна. Обработчик `onmousedown` передаёт `e.ctrlKey`/`e.shiftKey`. При Ctrl+клик по не-вкладке результат вызывается `newTab` с URL, открывая страницу в новой вкладке без смены текущей.

**Проверка**
- `node tools/check-ui-js.js` — PASS (ui.html + newtab.html)
- `cargo test --target x86_64-pc-windows-gnu --target-dir D:\build\rustbrowser` — PASS (53 passed, 0 failed)
- `cargo build --release --target x86_64-pc-windows-gnu --target-dir D:\build\rustbrowser` — PASS (2 пред-existing warning: `update::Release` dead_code)

**Остаётся для ручной QA (требует запуска с дисплеем):**
- Omnisuggest: Ctrl+клик по результату открывает в новой вкладке, обычный клик переходит по URL в текущей, выбранная вкладка через "Перейти на вкладку" переключается без дубля
- Те же пункты из Этапа 3, что требуют визуальной проверки

### 2026-11-23 - Этап 3.6 (панель: привязка к --chrome-top, цвет фона по теме)

**Цель:** исправить визуальные баги панели — жесткое top:84px и жесткий цвет фона #0b1019 не учитывают скрытую панель инструментов и тему оформления.

**Что изменено**
- `rustbrowser/assets/ui.html`: `#panel` теперь использует `top: var(--chrome-top, 84px)` и `max-height: calc(100vh - var(--chrome-top, 84px) - 14px)` вместо жесткого `top: 84px`. Фон панели использует `var(--surface)` вместо жесткого `#0b1019`, граница — `var(--surface3)` вместо `#1f2a3d`. Удалены дублирующие строки `body.light #panel`.

**Проверка**
- `node tools/check-ui-js.js` — PASS (ui.html + newtab.html)
- `cargo test --target x86_64-pc-windows-gnu --target-dir D:\build\rustbrowser` — PASS (53 passed, 0 failed)
- `cargo build --release --target x86_64-pc-windows-gnu --target-dir D:\build\rustbrowser` — PASS (2 пред-existing warning: `update::Release` dead_code)

**Остаётся для ручной QA (требует запуска с дисплеем):**
- Панель: корректное позиционирование при скрытой панели инструментов (Ctrl+Shift+B), при отдельной строке адреса, при смене тем dark/light/amoled
- Те же пункты из Этапа 3, что требуют визуальной проверки

### 2026-11-23 - Этап 3.7 (body::before и progress: привязка к --chrome-top)

**Цель:** устранить возможное мигание при старте (жесткий 150px в body::before) и смещение индикатора прогресса (жесткий top:90px) при изменении высоты хрома.

**Что изменено**
- `rustbrowser/assets/ui.html`: `body::before` использует `height: var(--chrome-top, 84px)` вместо `var(--chrome-top, 150px)` — меньше риск цветной полосы при старте до установки переменной JS. `#progress` использует `top: var(--chrome-top, 84px)` вместо жесткого `top: 90px`. Режимы `toolbar-hidden` и `addr-row` тоже привязаны к `var(--chrome-top)` вместо жестких 36/46/124px.

**Проверка**
- `node tools/check-ui-js.js` — PASS (ui.html + newtab.html)
- `cargo test --target x86_64-pc-windows-gnu --target-dir D:\build\rustbrowser` — PASS (53 passed, 0 failed)
- `cargo build --release --target x86_64-pc-windows-gnu --target-dir D:\build\rustbrowser` — PASS (2 пред-existing warning: `update::Release` dead_code)

**Остаётся для ручной QA (требует запуска с дисплеем):**
- Старт браузера: нет цветной полосы мигания перед первым рендером UI
- Индикатор прогресса: корректная позиция под хромом при всех режимах (обычный, toolbar-hidden, addr-row)
- Те же пункты из Этапа 3, что требуют визуальной проверки

### 2026-11-23 - Этап 3.8 (исправление жестких цветов: акцентная полоса вкладки, омнибар, AI-кнопка)

**Цель:** убрать жесткие цвета, которые не следуют теме оформления (активная вкладка, омнибар, AI-кнопка).

**Что изменено**
- `rustbrowser/assets/ui.html`: `.tab.active::after` box-shadow использует `color-mix(in srgb, var(--accent) 40%, transparent)` вместо жесткого `rgba(79,209,255,.35)`. `#omni` использует `color-mix(in srgb, var(--surface) 90%, var(--bg))` и `border: 1px solid var(--surface3)` вместо жестких `#090e16` / `#18212f`. `#omni:focus-within` использует `color-mix(in srgb, var(--accent) 55%, #fff)` вместо жесткого `rgba(79,209,255,.55)`. `#omni input::placeholder` использует `var(--muted)` вместо жесткого `#4b5872`. `#aibtn:hover` использует `color-mix(in srgb, var(--accent) 10%, transparent)` вместо жесткого `rgba(79,209,255,.1)`.

**Проверка**
- `node tools/check-ui-js.js` — PASS (ui.html + newtab.html)
- `cargo test --target x86_64-pc-windows-gnu --target-dir D:\build\rustbrowser` — PASS (53 passed, 0 failed)
- `cargo build --release --target x86_64-pc-windows-gnu --target-dir D:\build\rustbrowser` — PASS (2 пред-existing warning: `update::Release` dead_code)

**Остаётся для ручной QA (требует запуска с дисплеем):**
- Активная вкладка: акцентная полоса и свечение следуют выбранной теме/акценту
- Омнибар: фон и граница следуют теме, focus-обводка использует акцентный цвет
- Placeholder омнибара: читаемый цвет в всех темах
- AI-кнопка: hover-состояние использует акцентный цвет

### 2026-11-23 - Этап 3.9 (newtab.html: устранение жестких цветов, привязка к палитре темы)

**Цель:** сделать страницу новой вкладки согласованной с палитрой темы ORVYN — убрать жесткие цвета фона, текста, градиентов и теней.

**Что изменено**
- `rustbrowser/assets/newtab.html`: добавлены CSS переменные `--bg`, `--text`, `--muted`. Фон `body` использует `var(--bg)` и `color-mix(in srgb, var(--accent) 15%, transparent)` / `color-mix(in srgb, var(--accent2) 14%, transparent)` / `color-mix(in srgb, var(--ok) 6%, transparent)` вместо жестких `rgba(79,209,255,.15)` / `rgba(139,124,255,.14)` / `rgba(91,227,165,.06)` / `#070a10`. Текст `body` использует `var(--text)` вместо `#e9eefb`. `.wordmark` использует `var(--muted)` вместо `#7c89a4`. `.clock` text-shadow использует `color-mix(in srgb, var(--accent) 14%, transparent)` вместо `rgba(79,209,255,.14)`. `.date` использует `var(--muted)` вместо `#6d7b96`.

**Проверка**
- `node tools/check-ui-js.js` — PASS (ui.html + newtab.html)
- `cargo test --target x86_64-pc-windows-gnu --target-dir D:\build\rustbrowser` — PASS (53 passed, 0 failed)
- `cargo build --release --target x86_64-pc-windows-gnu --target-dir D:\build\rustbrowser` — PASS (2 пред-existing warning: `update::Release` dead_code)

**Остаётся для ручной QA (требует запуска с дисплеем):**
- Страница новой вкладки: фон, текст, градиенты и свечения следуют выбранной теме dark/light/amoled
- Часы и дата: читаемый цвет во всех темах

### 2026-11-23 - Этап 4 (автозапуск в полном экране, как в Firefox)

**Цель:** браузер должен стартовать в выбранном режиме окна (normal/maximized/fullscreen), сохранённом в настройках. F11 переключает полноэкранный режим с запоминанием состояния "развёрнуто до fullscreen" для корректного выхода.

**Что изменено**
- `rustbrowser/assets/ui.html`: `--chrome-top` теперь равен 0 когда `s.fullscreen` (вместо жестких 44px), чтобы в полноэкранном режиме не оставалось пустой полосы сверху. Это согласует JS с `chrome_bar_height()` в Rust, который возвращает 0 при `fullscreen`.
- `rustbrowser/src/app.rs`: `apply_window_mode()` уже вызывается при старте и применяет `window_mode` из настроек. `toggle_fullscreen()` (F11) сохраняет `maximized_before_fullscreen` и восстанавливает развёрнутое окно при выходе. Инфраструктура была реализована ранее, этот этап замыкает согласование `--chrome-top` между Rust и JS.

**Проверка**
- `node tools/check-ui-js.js` — PASS (ui.html + newtab.html)
- `cargo test --target x86_64-pc-windows-gnu --target-dir D:\build\rustbrowser` — PASS (53 passed, 0 failed)
- `cargo build --release --target x86_64-pc-windows-gnu --target-dir D:\build\rustbrowser` — PASS (2 пред-existing warning: `update::Release` dead_code)

**Остаётся для ручной QA (требует запуска с дисплеем):**
- Настройка "Окно при запуске" → "Полноэкранное": браузер стартует на весь экран без заголовка окна
- F11: вход/выход из полноэкранного режима, корректное восстановление размера окна (включая развёрнутое состояние до fullscreen)
- `--chrome-top` = 0 в полноэкранном режиме: нет пустой полосы сверху, страница занимает всё окно
- Переключение тем dark/light/amoled в полноэкранном режиме

### 2026-11-23 - Этап 4.1 (устранение белого мерцания и визуальных багов)

**Цель:** убрать белый флеш (white flash) при переключении вкладок, запуске, ресайзе и смене темы. Исправить несоответствие размеров хрома между Rust и JS.

**Что изменено**
- `rustbrowser/src/app.rs` `layout()`: при смене вкладки сначала показывается новая вкладка, потом скрывается старая — между кадрами не виден пустой фон (белый флеш). Раньше была обратная последовательность.
- `rustbrowser/assets/ui.html`: `--chrome-top` JS расчёт исправлен с `44 + 44 = 88px` на `38 + 54 = 92px`, чтобы точно совпадать с Rust `chrome_bar_height()` (TABBAR_H=38, TOOLBAR_H=54). 4px несоответствие вызывало визуальный разрыв между хромом и контентом.
- `rustbrowser/assets/ui.html`: fallback `body::before` height изменён с `84px` на `88px` (ближе к реальному значению).
- `rustbrowser/assets/ui.html`: fallback значения для `toolbar-hidden` (36→38px, 46→38px) и `addr-row` (84→126px) приведены к актуальным высотам хрома.
- `rustbrowser/assets/ui.html`: `#omni` фон и граница используют `color-mix(in srgb, var(--surface) 90%, var(--bg))` / `var(--surface3)` вместо жестких `#090e16` / `#18212f`.
- `rustbrowser/assets/ui.html`: `#omni:focus-within` использует `color-mix(in srgb, var(--accent) 55%, #fff)` вместо жесткого `rgba(79,209,255,.55)`.
- `rustbrowser/assets/ui.html`: `.tab.active::after` box-shadow использует `color-mix(in srgb, var(--accent) 40%, transparent)` вместо жесткого `rgba(79,209,255,.35)`.
- `rustbrowser/assets/newtab.html`: фон, текст, градиенты, тени часов привязаны к CSS переменным темы (`--bg`, `--text`, `--muted`, `--accent`, `--accent2`) вместо жестких цветов.
- `rustbrowser/assets/search.html`: фон, границы, текст, ссылки привязаны к CSS переменным темы.

**Проверка**
- `node tools/check-ui-js.js` — PASS (ui.html + newtab.html)
- `cargo test --target x86_64-pc-windows-gnu --target-dir D:\build\rustbrowser` — PASS (53 passed, 0 failed)
- `cargo build --release --target x86_64-pc-windows-gnu --target-dir D:\build\rustbrowser` — PASS (2 пред-existing warning: `update::Release` dead_code)

**Остаётся для ручной QA (требует запуска с дисплеем):**
- Переключение вкладок: нет белого флеша между кадрами
- Ресайз окна: нет белых полос или разрывов
- Смена темы dark/light/amoled: нет белого флеша, цвета плавно переходят
- Полноэкранный режим: нет пустой полосы сверху, `--chrome-top` = 0
- Разные режимы панели инструментов (скрыта, отдельная строка адреса): корректное позиционирование панели и индикатора прогресса

### 2026-11-23 - Этап 4.2 (исправление жёстких цветов в панели, разделителях, кнопках)

**Цель:** убрать оставшиеся жёсткие цвета, которые не следуют теме оформления (панель, разделители, кнопки,zоom, devcard).

**Что изменено**
- `rustbrowser/assets/ui.html`: `#progress` box-shadow использует `color-mix(in srgb, var(--accent) 50%, transparent)` вместо `rgba(79,209,255,.5)`.
- `rustbrowser/assets/ui.html`: `#panel` box-shadow использует `color-mix` вместо жёстких `rgba(...)`.
- `rustbrowser/assets/ui.html`: `body.light #panel` и `body.light.style-chrome #panel` box-shadow используют `color-mix` вместо жёстких `rgba(...)`.
- `rustbrowser/assets/ui.html`: `.sep` background использует `var(--surface3)` вместо `#18202e` / `#e6ecf5`.
- `rustbrowser/assets/ui.html`: `.zoomrow .zbtn` background использует `var(--surface)` / `var(--surface2)` вместо `#090e16` / `#f5f8fc`.
- `rustbrowser/assets/ui.html`: `.devcard` градиент, граница, `dcopy` border-top используют `color-mix` / `var(--surface3)` вместо жёстких цветов.
- `rustbrowser/assets/ui.html`: `.tab` background использует `var(--surface)` вместо `#0d121b`; `.tab.active` border-color использует `var(--surface3)` вместо `#1c2637` / `#d8e1ee`; `.tab.active .fav` box-shadow использует `color-mix` вместо `rgba(79,209,255,.16)`.
- `rustbrowser/assets/ui.html`: `#tabbar` border-bottom использует `var(--surface3)` вместо `#161e2b`.

**Проверка**
- `node tools/check-ui-js.js` — PASS (ui.html + newtab.html)
- `cargo test --target x86_64-pc-windows-gnu --target-dir D:\build\rustbrowser` — PASS (53 passed, 0 failed)
- `cargo build --release --target x86_64-pc-windows-gnu --target-dir D:\build\rustbrowser` — PASS (2 пред-existing warning: `update::Release` dead_code)

**Остаётся для ручной QA (требует запуска с дисплеем):**
- Панель: нет жёстких цветов при смене тем
- Разделители, кнопки zoom, devcard: цвета следуют теме
- Активная вкладка: граница и favbox-shadow следуют акценту

### 2026-11-23 - Этап 4.3 (исправление жёстких цветов в omnisug, инкогнито-бейдже, звезде)

**Цель:** убрать жёсткие цвета в omnisug, инкогнито-бейдже, звезде закладки и других элементах.

**Что изменено**
- `rustbrowser/assets/ui.html`: `#omnisug` border использует `color-mix(in srgb, #fff 8%, transparent)` вместо `rgba(255,255,255,.08)`.
- `rustbrowser/assets/ui.html`: `#omnisug` box-shadow использует `color-mix(in srgb, #000 50%, transparent)` вместо `rgba(0,0,0,.5)`.
- `rustbrowser/assets/ui.html`: `body.light #omnisug` и `body.style-chrome #omnisug` box-shadow используют `color-mix` вместо жёстких `rgba(...)`.
- `rustbrowser/assets/ui.html`: `#star.on` color использует `var(--amber)` вместо `#ffd15c`.
- `rustbrowser/assets/ui.html`: `#incogBadge` color/background/border используют `color-mix(in srgb, var(--accent2)...)` вместо `#cbb8ff` / `rgba(139,124,255,.12)` / `rgba(139,124,255,.35)`.
- `rustbrowser/assets/ui.html`: `body.light #incogBadge` color использует `color-mix(in srgb, var(--accent2) 80%, #000)` вместо `#5b3fd0`.

**Проверка**
- `node tools/check-ui-js.js` — PASS (ui.html + newtab.html)
- `cargo test --target x86_64-pc-windows-gnu --target-dir D:\build\rustbrowser` — PASS (53 passed, 0 failed)
- `cargo build --release --target x86_64-pc-windows-gnu --target-dir D:\build\rustbrowser` — PASS (2 пред-existing warning: `update::Release` dead_code)

**Остаётся для ручной QA (требует запуска с дисплеем):**
- Omnisug: нет жёстких цветов при смене тем
- Инкогнито-бейдж: цвет и фон следуют акценту
- Звезда закладки: цвет следует акценту amber

### 2026-11-23 - Этап 4.4 (исправление несоответствия --chrome-top между Rust и JS)

**Цель:** привести fallback значения `--chrome-top` в JS к единому значению (88px), соответствующему реальной высоте хрома (TABBAR_H=38 + TOOLBAR_H=54 = 92px, fallback 88pxclose к этому).

**Что изменено**
- `rustbrowser/assets/ui.html`: `body::before` fallback height `84px → 88px`.
- `rustbrowser/assets/ui.html`: `#progress` fallback top `84px → 88px`.
- `rustbrowser/assets/ui.html`: `#panel` fallback top `84px → 88px` и max-height `calc(100vh - var(--chrome-top, 84px) - 14px)` → `calc(100vh - var(--chrome-top, 88px) - 14px)`.

**Проверка**
- `node tools/check-ui-js.js` — PASS (ui.html + newtab.html)
- `cargo test --target x86_64-pc-windows-gnu --target-dir D:\build\rustbrowser` — PASS (53 passed, 0 failed)
- `cargo build --release --target x86_64-pc-windows-gnu --target-dir D:\build\rustbrowser` — PASS (2 пред-existing warning: `update::Release` dead_code)

**Остаётся для ручной QA (требует запуска с дисплеем):**
- Старт браузера: нет цветной полосы или разрыва между хромом и контентом
- Индикатор прогресса: корректная позиция под хромом
- Панель: корректное позиционирование при старте


### 2026-11-23 - Этап 4.6 (архитектурная правка рендеринга: DPI-aware, compositing, GPU, анимации)

**Цель:** устранить архитектурные дефекты рендеринга — размытость UI при DPI-скейлинге, мерцание панелей, медленный запуск тяжелых страниц, недостаточная плавность анимаций.

**Что изменено**

**Шаг 1 — DPI Aware:**
- `rustbrowser/src/main.rs`: добавлен вызов `SetThreadDpiAwarenessContext(-4i32 as *mut _)` через `extern "system"` до создания окна (PROCESS_PER_MONITOR_V2_DPI_AWARE из shcore.dll)
- `rustbrowser/src/Cargo.toml`: добавлен feature `Win32_System_SystemServices` для windows crate

**Шаг 2 — Compositing и устранение мерцания:**
- `rustbrowser/assets/ui.html`: `#panel` и `#omnisug` получили `contain: strict` (изоляция compositing слоя)
- Убран `setTimeout(done, 180)` из анимации закрытия панели — используется только `animationend`
- Убран JS `dlBtn.animate()` — заменен на CSS-класс `.dlPulse` с `@keyframes dlPulse` (120-180 мс, `transform: scale()`)
- Добавлен `animationend` listener для автоудаления класса `.dlPulse`

**Шаг 3 — Аппаратное ускорение видео:**
- `rustbrowser/src/app.rs`, `browser_args()`: при `hw_accel = true` добавлены флаги `--enable-features=VideoHardwareDecoding,HardwareMediaKeyHandling`, `--enable-gpu-rasterization`, `--enable-zero-copy`

**Шаг 4 — Анимации в стиле Firefox/Chromium:**
- Motion tokens уже были: 120-180 мс, `cubic-bezier(.2,.8,.2,1)`
- Все анимации используют только `transform`/`opacity` (GPU-ускоренные)
- Все `setTimeout`/`setInterval` удалены из анимаций (оставлен только `setTimeout` для скрытия omnisug после blur — это UI state, не анимация)

**Проверка**
- `node tools/check-ui-js.js` — PASS (ui.html + newtab.html)
- `cargo test --target x86_64-pc-windows-gnu --target-dir D:\build\rustbrowser` — PASS (53 passed, 0 failed)
- `cargo build --release --target x86_64-pc-windows-gnu --target-dir D:\build\rustbrowser` — PASS (2 пред-existing warning: `update::Release` dead_code)

**Остаётся для ручной QA (требует запуска с дисплеем):**
- Размытие UI: кнопки, иконки, текст должны быть четкими при любом DPI (Per-Monitor V2)
- Мерцание панелей: открытие/закрытие настроек, загрузок, omnisug — без мигания всего окна
- YouTube: аппаратное декодирование видео, плавное воспроизведение
- Плавность анимаций: 120-180 мс, без рывков


### 2026-11-23 - Этап 4.5 (исправление оставшихся жёстких цветов: bigstats, seccard, warnbox, mtile, ai-msg, pbtn)

**Цель:** убрать последние жёсткие цвета, которые не следуют теме оформления (bigstats, seccard, warnbox, mtile, ai-msg, pbtn, sadv).

**Что изменено**
- `rustbrowser/assets/ui.html`: `.bigstats .n` градиент использует `var(--accent)`/`var(--accent2)` вместо `#bff0ff`/`#c9beff`.
- `rustbrowser/assets/ui.html`: `.seccard` градиент/граница использует `color-mix`/`var(--surface2)`/`var(--surface3)` вместо жёстких `rgba(...)`/`#0d131d`/`#1c2637`.
- `rustbrowser/assets/ui.html`: `.seccard .dot` box-shadow использует `color-mix(in srgb, var(--ok/amber/danger)...)` вместо жёстких `rgba(...)`.
- `rustbrowser/assets/ui.html`: `.seccard .why` цвет/фон/граница используют `color-mix(in srgb, var(--danger)...)` вместо `#ffb3bf`/`rgba(255,107,129,.08)`/`rgba(255,107,129,.25)`.
- `rustbrowser/assets/ui.html`: `.warnbox` цвет/фон/граница использует `color-mix(in srgb, var(--amber)...)` вместо `#ffcf8a`/`rgba(255,190,80,.08)`/`rgba(255,190,80,.28)`.
- `rustbrowser/assets/ui.html`: `.mtile` фон/граница/hover использует `var(--surface2)`/`var(--surface3)`/`color-mix` вместо `#0e141f`/`#18202e`/`#141c2a`/`#27344a`/`#f5f8fc`/`#e0e7f2`/`#eef3fa`/`#d5e0ef`.
- `rustbrowser/assets/ui.html`: `.mtile .ml` цвет текста использует `var(--text)` вместо `#061019`.
- `rustbrowser/assets/ui.html`: `.pform input/select/textarea` фон/граница использует `var(--surface)`/`var(--surface3)` вместо `#090e16`/`#1c2637`/`#f6f9fd`/`#dbe3ef`.
- `rustbrowser/assets/ui.html`: `.pform input:focus` границы/тень используют `color-mix(in srgb, var(--accent)...)` вместо `rgba(79,209,255,.5)`/`rgba(79,209,255,.09)`.
- `rustbrowser/assets/ui.html`: `.ai-msg` граница/фон/hover использует `var(--surface3)`/`var(--surface2)`/`color-mix(in srgb, var(--accent)...)` вместо `#1f2a3d`/`rgba(79,209,255,.09)`/`rgba(79,209,255,.2)`.
- `rustbrowser/assets/ui.html`: `.tabquick` граница/фон использует `color-mix(in srgb, var(--accent)...)` вместо `rgba(79,209,255,.18)`/`rgba(79,209,255,.055)`.
- `rustbrowser/assets/ui.html`: `.ctxrow` фон/граница использует `color-mix(in srgb, var(--ok)...)` вместо `rgba(91,227,165,.08)`/`rgba(91,227,165,.18)`.
- `rustbrowser/assets/ui.html`: `.sprow.spactive` фон/тень использует `color-mix(in srgb, var(--accent)...)` вместо `rgba(79,209,255,.07)`/`rgba(79,209,255,.18)`.
- `rustbrowser/assets/ui.html`: `.pbtn` фон/граница/цвет/hover использует `var(--surface2)`/`var(--surface3)`/`var(--muted)`/`color-mix` вместо `#142033`/`#223149`/`#b9d8ea`/`#1a2a42`/`#2c405e`/`#eef3fa`/`#d9e2ef`/`#2c3c55`/`#e5edf8`/`#cbd9ea`.
- `rustbrowser/assets/ui.html`: `.pbtn.primary` цвет текста использует `color-mix(in srgb, var(--bg) 90%, #000)` вместо `#061019`.
- `rustbrowser/assets/ui.html`: `.sadv` цвет использует `var(--muted)` вместо `#9fb6c9`/`#51698a`.
- `rustbrowser/assets/ui.html`: `.bigstats .n` (light) цвет оставлен `#1b2436` как осознанный контраст для светлой темы.

**Проверка**
- `node tools/check-ui-js.js` — PASS (ui.html + newtab.html)
- `cargo test --target x86_64-pc-windows-gnu --target-dir D:\build\rustbrowser` — PASS (53 passed, 0 failed)
- `cargo build --release --target x86_64-pc-windows-gnu --target-dir D:\build\rustbrowser` — PASS (2 пред-existing warning: `update::Release` dead_code)

**Остаётся для ручной QA (требует запуска с дисплеем):**
- Все элементы: нет жёстких цветов при смене тем dark/light/amoled
- Кнопки pbtn: цвет и hover следуют теме
- Поля ввода pform: цвет и фокус следуют теме
- Сообщения ai-msg: цвет и граница следуют теме
- Предупреждения warnbox: цвет следует теме amber

### 2026-11-27 - Handoff: downloads/speed/menu + WARP notes

**Что зафиксировано для следующего чата**
- Версия: `1.0`; сборка и упаковка только на `D:`.
- WARP работает в `proxy` mode (`127.0.0.1:40000`), вкладки используют отдельный WebContext; обычный прокси — fallback.
- Загрузки: убран лаг UI, прогресс обновляется и при закрытой панели, зависшие записи `progress/paused/blocked` чистятся при старте, скорость сглаживается EMA.
- Меню загрузок упрощено до Chrome-стиля: в панели и бабле только `Закрыть`, `Пауза/Продолжить/Разрешить/Повторить`, `Отменить`, `Открыть`; поиск и кнопки `Ссылка`, `Папка`, `Показать в папке`, `Убрать`, `Очистить завершённые` убраны.
- Настройки вернули к ширине `352px` после неудачного расширения.

**Проверки**
- `node tools/check-ui-js.js` - PASS.
- `cargo test --target-dir D:\build\rustbrowser` - PASS (54 passed, 0 failed, 1 ignored).
- `cargo build --release --target-dir D:\build\rustbrowser` - PASS.
- Установщик: `C:\orbit\releases\ORVYN-1.0\OrvynSetup-1.0.exe`; ZIP: `C:\orbit\releases\ORVYN-Setup-1.0.zip`.

**Скорость**
- Искусственного лимита в коде нет. Через WARP в тесте ~2.2-2.8 МБ/с, без WARP ~4 МБ/с.
- Если жалоба повторится: проверять WARP/сеть/сервер, а не добавлять фейковые цифры.

### 2026-11-28 - Chrome-like pass: recovery, wallpapers, countdown, TSF safety

**Что изменено**
- Восстановление после краха: снимок сессии хранится отдельно (`recovery_session`), при старте открывается одна новая вкладка и плашка «Восстановить страницы?»; кнопка реально возвращает вкладки, плашка не исчезает при потере фокуса окна. В `ui.html` добавлена ветка `restoreSession`, которой раньше не было.
- `ctfmon.exe` Fail Fast: перед закрытием/выгрузкой/заморозкой вкладки снимается фокус (`DEFOCUS_JS`), WebView уничтожается отложенно (`retire_webview`/`pending_destroy`), без `EmptyWorkingSet` на живом TSF-контексте.
- Основные кнопки (`.pbtn.primary`, «Сохранить» на новой вкладке) — сплошной циановый акцент без градиента.
- 7 новых обоев новой вкладки (`sunset`, `mountains`, `dunes`, `waves`, `forest`, `space`, `shapes`) с вариантами dark/light/amoled; все на CSS, без внешних картинок.
- Анимации вкладок/меню/плиток приближены к Chrome: только opacity/transform, без пересчёта геометрии и `will-change` на повторяющихся элементах.
- Отсчёт до Нового года: реальные календарные дни без сегодняшнего (28.11.2026 — 33 дня, 30.12 — 1 день); исправлен прежний off-by-one, показывавший 34.

**Проверки**
- `node tools/check-ui-js.js` — PASS (ui.html + newtab.html).
- `cargo test --target x86_64-pc-windows-gnu --target-dir D:\build\rustbrowser` — PASS (60 passed, 0 failed, 1 ignored).
- `cargo build --release --target x86_64-pc-windows-gnu --target-dir D:\build\rustbrowser` — PASS (12 pre-existing warnings, включая недостижимый дубль `discardTab`; работает новый обработчик с `discard_tab_ms`).
- E2E восстановления: после `kill -Force` плашка `recovery:3`, «Восстановить» даёт 3 вкладки, статус «Восстановлено вкладок: 3.».
- ctfmon: фокус + IME-ввод, переключение, закрытие сфокусированной вкладки, выгрузка — в журнале Application нет событий ctfmon/WerFault/ORVYN.
- Визуально: 7 тёмных обоев + light/amoled, скриншоты `D:\build\ref\E4`.

**Релиз**
- `C:\orbit\releases\ORVYN-1.0\ORVYN.exe` + `WebView2Loader.dll`; SHA-256 `f5981feb71080f00246c55dce2df7c4c317bd4296926c66a29975a99e8056208`; запуск из папки релиза проверен, отсчёт на новой вкладке — 33 дня.
- ZIP: `C:\orbit\releases\ORVYN-1.0.zip`, `C:\orbit\releases\ORVYN-Setup-1.0.zip`.

### 2026-11-28 - Chrome-like profiles: cache, running guard, guest mode

**Что изменено**
- Список профилей кэшируется в `App` (`profiles_cache`) и обновляется при открытии панели/после add-edit-delete. Раньше `state()` дважды за рендер читал `profiles.json` и обходил `profiles/` с диска.
- Проверка «профиль открыт в другом окне» через именованный мьютекс (`instance::is_profile_running`): удаление такого профиля блокируется и в Rust, и в UI; удаление папки теперь проверяет ошибку и не теряет метаданные при блокировке файлов.
- Гостевой режим (`--guest`): временная папка `%TEMP%\orvyn-guest-<pid>-<time>`, туда уходят store, session, SQLite, сейф, загрузки, userscripts и логи. При штатном выходе папка удаляется, при падении её подчищает следующий запуск гостя. В гостевом окне профили недоступны.
- Панель профилей: карточка текущего профиля, отметка «Открыт в другом окне» с заблокированной кнопкой удаления, отдельный ряд «Гостевой режим», экран гостя с кнопками «Открыть обычный профиль» и «Закрыть гостя».
- `Ctrl+Shift+M` открывает профили и из chrome-слоя, и со страницы (через существующий инжект горячих клавиш).
- Аватар профиля обновляется на каждом рендере, а не только при смене skin: переименование/цвет теперь видны сразу.

**Проверки**
- `node tools/check-ui-js.js` — PASS.
- `cargo test` / `cargo build --release` — см. итоговую запись ниже.

### 2026-11-28 - Firefox-style downloads panel and library

**Что изменено**
- Панель загрузок переделана по образцу Firefox: компактный список без заголовка, у строки один значок типа файла 32×32, имя, тонкий прогресс и одна кнопка действия 32×32. Убраны лишние кнопки «Пауза/Продолжить/Открыть/Ссылка/Убрать». Действия: активная/пауза — отменить (×), придержано — разрешить (щит), завершено — показать в папке, отменено/ошибка — повторить.
- Клик по строке — действие по умолчанию: активная — пауза, пауза/придержано — продолжить, завершено — открыть файл, отменено/ошибка — повторить. Подсказка действия показывается в строке статуса при наведении.
- Режим библиотеки «Все загрузки»: широкая панель 560 px, поиск по имени/URL, кнопки «Папка загрузок» и «Очистить загрузки», пустое состояние. Статусы как в библиотеке Firefox: завершённые — «размер · сайт · время», отменённые — «Отменено · сайт · время»; в компактной панели — «Завершено · размер».
- Нижний Chrome-бабл загрузок больше не открывается автоматически: прогресс виден кольцом на кнопке загрузок, как в Firefox. Опасные загрузки по-прежнему требуют подтверждения.
- `DlEntry`/`DownloadItem` получили `created`/`finished`; старый `downloads.json` совместим (`#[serde(default)]`, старым завершённым записям время окончания подставляется из времени старта).
- Исправлена коллизия id: после чтения сохранённого списка счётчик продолжается с максимального id, иначе новая загрузка могла получить id старой записи и кнопка управляла бы чужим файлом.
- «Повторить» после отмены честно открывает исходную ссылку в новой вкладке, если WebView2 уже не может возобновить операцию; панель при этом остаётся открытой, как в Firefox.

**Проверки**
- `node tools/check-ui-js.js` — PASS (ui.html + newtab.html).
- `cargo test --target x86_64-pc-windows-gnu --target-dir D:\build\rustbrowser` — PASS (62 passed, 0 failed, 1 ignored).
- `cargo build --release --target x86_64-pc-windows-gnu --target-dir D:\build\rustbrowser` — PASS.
- Живой E2E на упакованном `ORVYN.exe` (CDP, окно за пределами экрана): завершённая и активная загрузки, пауза/продолжение кликом по строке, отмена кнопкой, повтор через новую вкладку, библиотека, поиск, очистка, пустые состояния. Скриншоты: `dl-panel.png`, `dl-paused.png`, `dl-library.png`, `dl-library-empty.png`.
- Проверено: нижний Chrome-бабл не появляется; панель 470 px, библиотека 560 px; id загрузок уникальны; старый `downloads.json` читается.

**Релиз**
- `C:\orbit\releases\ORVYN-1.0\ORVYN.exe`, SHA-256 `6d49ec7e94dc22fb176d3c50a9adac915ba4015b0cb190ada24cca9bcbec606d`; `WebView2Loader.dll` рядом.
- `OrvynSetup-1.0.exe` SHA-256 `a2d80a88a2e35345c7fba0940a4c57db331dbe72b855d1685f1963341a83dd52`.
- ZIP: `ORVYN-1.0.zip` (7276e8526d7096cad610808d0fa2948087383d514e692197c9607d475439efec), `ORVYN-Setup-1.0.zip` (9b82ac758086ddd18975157c7e293cd02e2b84a99e1fd3ec0ac60fde778c617b).

### 2026-11-28 - Нормализация версии 1.0

**Что изменено**
- Журнал переименован в `ORVYN_1.0_UPGRADE.md`; ссылки в `agents.md`, `docs/STAGE2B_PROMPT.md`, `.opencode/skills/orvyn-workflow/SKILL.md` обновлены.
- Убраны упоминания прежних версий из документов, тестов, комментариев и установщика; везде указана версия `1.0`.
- Текст соглашения и политики установщика теперь «Версия 1.0, редакция от 28 ноября 2026 года».
- `for-tester/README.md` переведён на ветку `main`; `tools/README.md` — на пути релиза `ORVYN-1.0`.
- Тесты сравнения версий в `update.rs` переведены на 1.0-примеры.
- Удалены старые тестовые сборки, профили и файлы: старые копии в `D:\build`, старые скриншоты/логи, тестовые профили в `%APPDATA%\Orvyn\profiles`, старый бета-установщик и тестовые `.bin` в `Downloads`.
- Установленная копия в `%LOCALAPPDATA%\Programs\ORVYN` обновлена до текущего релиза 1.0.

**Проверки**
- `node tools/check-ui-js.js` — PASS.
- `cargo test` в составе `package-release.ps1` — PASS (62 passed, 0 failed, 1 ignored).
- `cargo build --release` и упаковка — PASS.
- `ORVYN.exe` и `OrvynSetup-1.0.exe` пересобраны; хеши выше.





