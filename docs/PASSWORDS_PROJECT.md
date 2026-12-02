# Пароли ORVYN — проект этапа 11

Статус: только разведка и проект, код не менялся. Ветка `wip/master-plan`, дата 2026-12-02.
Цель: довести существующий менеджер паролей до этапа 11 без переписывания и без ослабления защиты.

## 1. Текущее состояние

Уже есть рабочий локальный сейф, а не заготовка:

- `rustbrowser/src/vault.rs` — модель `Credential`, `Vault`, `SavePrompt`; `create/open/open_auto`, `save_at`, `load_entries_at`, `remove`, `origin_match`, `strength`; AES-256-GCM `encrypt/decrypt`; DPAPI `dpapi_protect/dpapi_unprotect`; master-wrap `save_master_wrap_at/unwrap_master_at`; Windows Hello `confirm_action`, `confirm_windows_password`, `session_locked`.
- `rustbrowser/src/app/passwords.rs` — команды `vault_create/unlock/lock/save_entry/delete_many/undo_delete/reveal/fill/fill_current/export_csv/import_csv/set_master/change_master/remove_master/reset/never_add/never_remove/breach_check`; мост `on_password_message` (`hello/list/fill/submit/save/never/dismiss/openPanel`) и `pw_eval`.
- `rustbrowser/src/app/chrome.rs` — IPC-команды `vault*`; `app/state.rs` — поля `vault`, `vaultExists`, `vaultOpen`, `vaultMaster`, `vaultEntries`; `app.rs` — таймеры `vault_last_use`, `vault_revealed` (30 с), `vault_prompt` (180 с), `session_locked` (каждые 2 с); `app/pages.rs` — сообщение `rb:"pw"`; `app/importer.rs` — импорт из CSV.
- UI: `assets/ui.html` — панель `passwords`, меню `pwmenu`, раздел настроек `data-sec="passwords"`, команды `vault*`; `assets/passwords.js` — ключ у поля, меню, генератор, пузырь сохранения; внедряется через `adblock::inject_script_ex` вместе с `PW_SECRET`.
- Настройки `storage.rs`: `password_save_offer`, `password_autofill`, `password_generator`, `password_private_fill`, `password_autolock_min` (0–120, по умолчанию 10), `password_breach_check`, `password_tip_shown`, `password_autofill_single`, `password_subdomains`; в `store.json` только флаги, без секретов.
- Уже реализованы: создание/разблокировка, основной пароль, DPAPI, автозаполнение, сохранение после формы, генератор, импорт/экспорт CSV, проверка утечек, «никогда», отмена удаления, Windows Hello, блокировка при Win+L.
- Ограничения текущего кода: `password_autolock_min` срабатывает только при основном пароле (`master_open`), DPAPI-сейф по таймеру не закрывается; `password_autofill` управляет только показом ключа, а `vault_fill` из панели работает и при выключенном автозаполнении; `password_autofill_single` по умолчанию выключен, но при включении заполняет без жеста.

## 2. Хранилище

| Файл | Что внутри |
|---|---|
| `passwords.db` (SQLite, WAL) | `entries`: `id, origin, title, username, password, note, created, updated, last_used`; `never`: origin |
| `passwords.db.bak` | копия БД после каждого `save_at`; используется в `open_db_with_backup` при сбое |
| `passwords.db-wal`, `passwords.db-shm` | WAL/SHM SQLite; при восстановлении из `.bak` удаляются |
| `passwords.key` | 32-байтовый ключ данных, зашифрованный DPAPI (`KEY_MAGIC = "ORVYNPW1"`) |
| `passwords.master` | `MasterWrap {v,salt,nonce,cipher,m,t,p}` — ключ данных, обёрнутый Argon2id+AES-GCM |
| `vault.json` | старый формат; только чтение и миграция, затем `vault.json.migrated` |

Расположение: `vault::base_dir()` берёт `db::path().parent()`; для профиля по умолчанию это `%APPDATA%\Orvyn`, для остальных — `%APPDATA%\Orvyn\profiles\<id>`, для гостя — `%TEMP%\orvyn-guest-<pid>-<time>`. У каждого профиля свой сейф; пароли не синхронизируются (`sync.rs` их не содержит, `backup.rs` тоже).

Ключевая схема: случайный 32-байтовый ключ данных шифрует **поля** `username`, `password`, `note` по отдельности AES-256-GCM (12-байтовый nonce + ciphertext, base64). `origin`, `title`, `created/updated/last_used` и таблица `never` лежат открыто — это осознанная утечка метаданных. DPAPI-режим защищает ключ средствами Windows (текущий пользователь и ПК; `CryptProtectData` с entropy `ORVYN-passwords-v1`, без `CRYPTPROTECT_LOCAL_MACHINE`). Режим основного пароля: Argon2id (m=19456 КиБ, t=2, p=1, salt 16 байт) выводит KEK, которым AES-256-GCM оборачивает ключ данных; сам пароль и KEK на диск не пишутся. Параметры совпадают с минимумом OWASP для Argon2id.

Резервные копии: `.bak` — та же зашифрованная БД, не расшифровка. `vault::remove` удаляет `passwords.db`, `passwords.key`, `passwords.master`, WAL/SHM и `.bak`, но **не** удаляет `vault.json`/`vault.json.migrated`; если сейф был только legacy, сброс фактически ничего не стирает. Это надо исправить до этапа 11.

## 3. Автозаполнение в WebView2

Технически доступно:

- `AddScriptToExecuteOnDocumentCreated` — скрипт до HTML и до скриптов страницы, применяется ко всем top-level и child-frame навигациям ([WebView2 docs](https://learn.microsoft.com/en-us/microsoft-edge/webview2/reference/win32/icorewebview2#addscripttoexecuteondocumentcreated), [frames](https://learn.microsoft.com/en-us/microsoft-edge/webview2/concepts/frames)). В ORVYN это инициализационный скрипт wry (`with_initialization_script`) и `passwords.js` внутри `adblock::inject_script_ex`.
- `ExecuteScript` — только top-level документ ([WebView2 docs](https://learn.microsoft.com/en-us/microsoft-edge/webview2/reference/win32/icorewebview2#executescript)); для конкретного iframe нужен `ICoreWebView2Frame2::ExecuteScript` ([docs](https://learn.microsoft.com/en-us/microsoft-edge/webview2/reference/win32/icorewebview2frame2#executescript)). Сейчас кросс-доменные iframe явно исключены (`SAME_TOP`), same-origin обрабатываются.
- Детект форм: `input[type="password"]` + видимость, эвристика логина по `autocomplete`, `type=email`, `name/id/placeholder`; установка через нативный setter и события `input/change`; MutationObserver + опрос `location.href` раз в 900 мс для SPA. Поля внутри Shadow DOM (open и closed) и custom elements не находятся.
- Сопоставление origin: Rust берёт `security::origin_of(tab.url)` + `vault::canon_origin`, по умолчанию точное совпадение scheme/host/port; `password_subdomains` включает правило `origin_match` (родительский домен работает на поддоменах, но не наоборот). `location.origin` страницы — только вторая проверка в `on_password_message`; доверять только ей нельзя.
- Сохранение: `submit`/Enter/клик, ожидание исчезновения формы; пароль остаётся в Rust в `vault_prompt` до явного «Сохранить». Это правильнее, чем отправлять его в UI сразу.

Риски autofill (обязательно учесть в этапе 11):

1. **Жест не проверяется.** Кнопка ключа и строки меню — обычные DOM-элементы в open shadow root; страница может вызвать `.click()` на `#__orvynPwIcons`/`#__orvynPwMenu`, получить `post("list")` и нажать строку → Rust сделает `fill`, а страница прочитает значение из своего поля. Нужен `event.isTrusted` и/или одноразовый токен жеста, проверяемый в Rust.
2. **XSS на самом сайте** всё равно прочитает пароль после подстановки; это не устраняется браузером. Дополнительно `password_autofill_single` заполняет без действия пользователя — по умолчанию оставить выключенным.
3. **Origin-спуфинг/фишинг**: похожие домены, punycode/IDN, разный регистр, порт, trailing dot; `canon_origin` не делает IDNA/PSL-нормализацию. Показывать полный origin и предупреждать о punycode; для поддоменов нужен Public Suffix List.
4. **Устаревший `tab.url`**: проверка идёт по URL вкладки, а не по `Source`/`NavigationStarting` в момент заполнения. При гонке навигации возможна подстановка не той странице; перед `evaluate_script` брать актуальный `Source` и сверять с `NavigationStarting`.
5. **HTTP и сторонние iframe**: `origin_of` разрешает `http://`; предупреждение в меню есть, но подстановка не блокируется. Кросс-доменные iframe не заполняются — это безопасный дефолт, не «баг».
6. **Строка с паролем в `evaluate_script`**: пароль попадает в JS-литерал; при компрометации renderer/DevTools его видно. `window.__orvynPw` защищён `Object.freeze` и `defineProperty`, но fallback-ветка `catch` слабее. Никогда не логировать эту строку.

## 4. Генератор, импорт, экспорт, блокировка, сброс

- Генератор: `passwords.js::generate()` и `ui.html::randomString()` используют `crypto.getRandomValues` с rejection sampling, 20 символов, без похожих `I/O/l/1/0`; это корректно. Добавить выбор длины/набора и не заменять на `Math.random`.
- Импорт: `import::parse_passwords_csv` понимает Chrome/Edge (`name,url,username,password,note`) и Firefox (`url,username,password,...`) по заголовкам. Два пути расходятся: `vault_import_csv` пропускает дубликат только при совпадении origin+username+password, `app/importer.rs::import_passwords_csv` обновляет запись по origin+username. Нужен один предсказуемый алгоритм, предпросмотр и zeroize всех копий CSV-строк.
- Экспорт: `vault_export_csv` пишет `name,url,username,password,note` открытым текстом, требует основной пароль или Windows Hello/пароль Windows и предупреждает. Это главный канал утечки: не обещать «безопасный экспорт», предлагать удаление файла и не писать CSV в sync-папку.
- Блокировка: `password_autolock_min` (0–120, по умолчанию 10) применяется только к сейфу с основным паролем; `session_locked` проверяется каждые 2 с; `vault_revealed` живёт 30 с, `vault_prompt` — 180 с; ручная блокировка — `vault_manual_lock`. Для DPAPI-сейфа таймер нужно либо распространить (закрывать и требовать Windows Hello), либо честно писать, что он не защищает.
- Сброс: `vault_reset`/`vault::remove` необратимы; удаление профиля (`app/chrome.rs::deleteProfile`) стирает весь каталог, включая `passwords.db`; гость удаляется при выходе. Перед сбросом/удалением профиля — предупреждение и экспорт. Удаление файлов не равно безопасному стиранию SSD/теневых копий.

## 5. Модель угроз и что нельзя логировать

Активы: пароли, логины, заметки, основной пароль, ключ данных, KEK, CSV-экспорт, содержимое `vault_prompt`/`vault_revealed`/`vault_undo`, значения полей страницы.

| Угроза | Что даёт | Вывод |
|---|---|---|
| Другой пользователь Windows / копия профиля | DPAPI не расшифрует без того же пользователя; master — только перебором | DPAPI-режим слабее; master обязателен для переносимого профиля |
| Вредоносный процесс того же пользователя | читает память, DPAPI, буфер обмена, нажимает UI | master/Hello не спасают от malware; не обещать этого |
| Кража ноутбука / профиля | metadata открыта; `.bak` и `vault.json.migrated` — копии | master + предупреждение; чистить legacy при reset |
| XSS/фишинг | подстановка и чтение пароля страницей | жест, точный origin, предупреждения, не autofill single |
| Сетевой атакующий на HTTP | пароль уходит по открытому каналу | не заполнять HTTP по умолчанию или явное предупреждение |
| CSV/скриншот/буфер обмена | полная компрометация | предупреждать, не хранить CSV, не логировать |

Никогда не писать в лог, `store.json`, `session.json`, crash-report или `status`:
пароли, логины, заметки, основной пароль, KEK, ключ данных, DPAPI-расшифровку, содержимое CSV, полный SHA-1/хеш утечки, значения форм, `vault_prompt`, `vault_revealed`, `vault_undo`, payload `window.__orvynPw.fill`. В `store.json` допустимы только булевы флаги и `password_autolock_min`; `Credential` и `SavePrompt` сейчас наследуют `Debug` — убрать `Debug` или сделать redacted-`Debug`, иначе случайный `{:?}` сольёт пароль.

## 6. Тесты и порядок работ

Только фейковые данные: `test-user@example.test`, `https://example.test`, временные каталоги; не трогать `%APPDATA%\Orvyn`, реальные профили и пароли. Уже есть unit-тесты в `vault.rs` (шифрование/подмена, origin, master-wrap, восстановление `.bak`, 1000 записей) и `app/passwords.rs` (CSV round-trip).

Добавить до реализации: матрицу origin (IDN/punycode, порт, trailing dot, PSL, http/https), проверку отсутствия plaintext в `passwords.db`/логах/`store.json`, импорт Chrome/Firefox на фикстурах, предупреждение и отмену экспорта, таймер блокировки для master и DPAPI, удаление legacy/`.bak`/гостя, запрет fill при origin mismatch, synthetic click/`isTrusted`, политику iframe и HTTP. Реализация — только после слова «дальше»; сейчас ни код, ни версия не меняются.

Ссылки: [DPAPI CryptProtectData](https://learn.microsoft.com/en-us/windows/win32/api/dpapi/nf-dpapi-cryptprotectdata), [WebView2 security](https://learn.microsoft.com/en-us/microsoft-edge/webview2/concepts/security), [WebView2 frames](https://learn.microsoft.com/en-us/microsoft-edge/webview2/concepts/frames), [OWASP Password Storage](https://cheatsheetseries.owasp.org/cheatsheets/Password_Storage_Cheat_Sheet.html).
