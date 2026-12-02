# RENAME AUDIT — Stage 12

**Статус:** только аудит. Ничего не переименовано — ни файлы, ни код, ни пути, ни реестр, ни артефакты.
**Решение не принято:** ORVYN vs Kovex — не выбрано. Ниже инвентарь и цена варианта «переименовать всё».

## 1. Инвентарь имени

### Код и сборка (внутреннее; часть видна в свойствах exe)
- `rustbrowser/Cargo.toml:2,7` — crate/bin `orvyn`; `rustbrowser-setup/Cargo.toml:2,7` — `orvyn-setup` / `OrvynSetup`.
- `rustbrowser/build.rs:4-7` — иконка `orvyn.ico`, ProductName/FileDescription/LegalCopyright «ORVYN»; `rustbrowser-setup/build.rs:4-8` — то же + манифест.
- `rustbrowser-setup/assets/orvyn-setup.manifest:3-4` — `ORVYN.Setup`; установщик кладёт `browser.exe` как `ORVYN.exe` (`setup/src/main.rs:36,49`).
- `instance.rs:19-21` — `BRAND`, мьютекс `Local\ORVYN.SingleInstance.v1`, заголовок `ORVYN 1.2`; `app.rs:7239` — поток `orvyn-watchdog`.
- Схема `orvyn://` — `app.rs`, `storage.rs`, `app/pages.rs`, `app/install_page.rs`, `security.rs`; миграция `orbit://`/`rustbrowser://` — `storage.rs:1692-1703`, `app.rs:4986-4996`.
- JS-идентификаторы `__orvyn*`, ключи `orvyn.*` — `adblock.rs` (~50), `app.rs`, `ui.html`, `newtab.html`, `passwords.js`, `findbar.js`, `reader.js`.
- Env: `ORVYN_DATA_DIR` (`storage.rs:1647`), `ORVYN_CDP_PORT`/`ORBIT_CDP_PORT` (`app.rs:7125`), `ORVYN_STARTUP_TRACE` (`app.rs:7085`).
- User-Agent `ORVYN/1.2` — `ai.rs:58,105`, `adblock.rs:426`, `userscripts*.rs`, `passwords.rs:746`, `update.rs:49` (видно сайтам).
- Апдейтер/репозиторий — `update.rs:10,72,82` (`pes74099-svg/ORVYN`, `OrvynSetup*`), `storage.rs:503`, бейдж в `README.md`.

### Установщик, реестр, ярлыки (видно пользователю)
- `setup/src/main.rs:41,43-49` — `APP_NAME`, `UNINSTALL_KEY`/`SUBKEY` = `HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\ORVYN`, `KEEP_FILES`.
- `main.rs:348,383,1708,1918` — «Установка ORVYN» / «Install ORVYN», заголовок `ORVYN 1.2 — …`.
- `main.rs:940-963,1956-1963` — папка по умолчанию `%LOCALAPPDATA%\Programs\ORVYN`; `2484-2496` — DisplayName/Publisher/DisplayIcon/InstallLocation/UninstallString.
- `main.rs:2467-2470,2579-2583` — ярлыки `ORVYN.lnk` (Desktop + Start Menu), описание «ORVYN — лёгкий браузер»; `2201-2231,2550` — удаление ярлыков/ключа.
- `main.rs:47,2225-2265` — legacy-миграция `ORBIT`, `Endervasya`, `RustBrowser`, `%APPDATA%\Orbit`.
- `main.rs:51-~300` — EULA и политика RU/EN: основная масса вхождений (100+ строк).

### Данные и совместимость (критично для миграции)
- `%APPDATA%\Orvyn` — `storage.rs:1711-1735`; профили `…\Orvyn\profiles\<id>` (`1836-1861`); `profiles.json` (`1878`).
- `orvyn.db` + `.bak`/`-wal`/`-shm` — `db.rs:28-32,88,105,120-121`; лог `logs\orvyn.log` — `logging.rs:3,24`.
- Гость `%TEMP%\orvyn-guest-*` — `storage.rs:1757-1759,1796,1823`.
- Сейф: magic `ORVYNPW1`, DPAPI entropy `ORVYN-passwords-v1` — `vault.rs:25,31` (смена = потеря доступа к паролям).
- Маркер `app:"ORVYN"` — `backup.rs:24,49`, `sync.rs:15,30,51-52` (старые файлы перестанут приниматься без миграции).
- Снимки `Downloads\ORVYN`, `Pictures\ORVYN` — `capture.rs:56-71`; userscripts — `userscripts_catalog.rs:435`.

### UI и ассеты (видно пользователю)
- `assets/ui.html` — 97 вхождений: `BRAND` (:2249), «О браузере» (:5799-5805), настройки/панели/монитор/чистка/AI, пресет `orvyn`.
- `assets/newtab.html` — 26: wordmark (:1099), подпись (:1124), «Настроить ORVYN» (:1128), своя выдача (:1949).
- `assets/search.html:48` — «поиск ORVYN»; `security.rs:272` — страница блокировки; `app/state.rs:152`; `storage.rs:1249` — «ORVYN AI».
- Диалоги файлов: `app.rs:4388-4413,4679-4700,4600`, `app/passwords.rs:470-471` — имена `orvyn-*.json/csv`.
- Иконки: `assets/orvyn.ico`, `orvyn-icon.png`, `orvyn-256.png` (окно, `app.rs:7061`), `setup/assets/orvyn.ico`.
- `main.rs:94-104` — ошибка WebView2 «рядом с ORVYN.exe»; `instance.rs:21` — `ORVYN 1.2`.

### Скрипты, релизы, документация
- `tools/package-release.ps1:23,64,75,79-124` — `releases\ORVYN-<ver>`, `ORVYN.exe`, `OrvynSetup-<ver>.exe`, ZIP, SHA256.
- `tools/lib/orvyn-test.ps1` + ~15 QA-скриптов (`cycle-close`, `chaos`, `leak-check`, `perf-suite`, `installed-smoke` и др.); `tools/INSTALL-template.txt`, `tools/README.md`.
- Артефакты `releases/ORVYN-1.1*` (бинарь, ZIP, исходники).
- Док/мета: `README.md`, `AGENTS.md`, `ORVYN_1.0_UPGRADE.md`, `docs/*.md` (12), `for-tester/*.md` (5).

## 2. Оценка стоимости

| Работа | Объём | Оценка |
|---|---|---|
| Код: crate/bin, UA, env, mutex, схема, JS-ids | ~30 файлов Rust + 6 JS/HTML, 335+ вхождений | 2–3 дня, риск регрессий IPC |
| Данные: store/session/db/webview/profiles/logs | `%APPDATA%\Orvyn` → новая папка | 2–4 дня: миграция, откат, тесты |
| Совместимость: vault, backup/sync, guest, `orvyn://` | 4 модуля + миграции | 1–2 дня |
| Установщик/удаление: EULA, реестр, ярлыки, legacy | `setup/src/main.rs` | 1–2 дня + чистая VM |
| Подпись | не настроена: в `package-release.ps1` нет signtool/cert | 0 сейчас; после ренейма — новые сертификаты |
| Иконки/бренд | 4 файла + wordmark | 0.5–1 день |
| Документация/скрипты/релизы | ~20 md + 18 скриптов + артефакты | 1–2 дня |

**Итого:** ~8–14 рабочих дней. Наибольший риск — миграция `%APPDATA%` и форматов vault/backup/sync;
«переименовать только UI» невозможно без рассинхрона путей и обновления.

## 3. Итог

- **Ничего не переименовано:** ни кода, ни файлов, ни путей, ни реестра, ни релизов.
- **ORVYN vs Kovex — не решено.** При выборе Kovex нужен отдельный план миграции, а не замена строк.
