# VPN, Tor и приватное окно — этап 0: разведка и план

Статус: **только разведка и план**, код VPN ещё не менялся. Версия ORVYN не поднимается.
Дата: 2026-11-29.

## 1. Как сейчас создаётся WebView2

- Обёртка — `wry 0.57` над `webview2-com 0.39`; своего цикла WebView2 нет.
- `main.rs` разбирает `--profile` и `--guest`, берёт именованный мьютекс профиля (`instance.rs`) и вызывает `app::run`.
- `app::run` формирует строку `browser_args(&store.settings)` и кладёт её в `WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS` **до** создания event loop. Там же добавляется `--remote-debugging-port` при `ORVYN_CDP_PORT`.
- `App::new` создаёт `WebContext::new(Some(profile_dir/webview))` и первый chrome-WebView (`ui.html`) через `with_additional_browser_args(args)`. Все контентные вкладки создаются в `spawn_webview` с `chrome.environment()`, то есть **тем же окружением и тем же каталогом данных**, что и chrome.
- `spawn_webview` задаёт `with_bounds`, `with_visible(false)`, `with_initialization_script`, `with_background_color`, `with_devtools`, IPC, download/network handlers. `with_incognito(true)` используется для обычной инкогнито-вкладки.
- Отдельные окружения сейчас есть только у музыки (`webview-music-<tag>`) и старого WARP (`webview-vpn-<port>`). Это как раз обход ограничения «одни аргументы на один каталог данных», а не полноценный VPN.
- Async-рантайма нет: только `std::thread`, `EventLoopProxy<UserEvent>` и `mpsc`. HTTP — блокирующий `ureq 2.12`; Win32 — `windows 0.62`; БД — `rusqlite`; секреты — `aes-gcm`/`argon2` (сейф паролей).
- IPC: chrome `window.ipc.postMessage` → `with_ipc_handler` → `UserEvent::Chrome` → `app/chrome.rs`; страницы → `UserEvent::Page` → `app/pages.rs`. Ответы UI — `chrome.evaluate_script("window.render(...)")`.
- Настройки: `storage::Settings` (serde, `#[serde(default)]`), `store.json` профиля, панель `ui.html`, разделы `storage::SETTINGS_SECTIONS`, поиск по тексту `.item`/`.sform` в `applySettingsView`.

## 2. Ограничение WebView2, из-за которого нужен форвардер

Аргументы браузера задаются при создании **среды** WebView2 и должны совпадать у всех WebView одного каталога данных в процессе. Иначе создание падает с `0x8007139F` (`ERROR_INVALID_STATE`). Прокси нельзя поменять у уже созданной среды.

Следствия:

- Нельзя держать «обычные» и «VPN» вкладки в одном каталоге с разными `--proxy-server`; текущий `vpn_context` с отдельным каталогом это лишь обходит, но ломает общий профиль/куки.
- Если функция VPN включена, **все** WebView (включая chrome) создаются с одним и тем же `--proxy-server=socks5://127.0.0.1:<порт форвардера>` и одним каталогом `profile_dir/webview`.
- Переключение «VPN вкл/выкл» внутри форвардера не требует пересоздания WebView. Включение/выключение **самой функции** в настройках требует быстрого перезапуска ORVYN с восстановлением вкладок (кнопка «Перезапустить сейчас»).
- Если функция выключена, `--proxy-server` не задаётся, форвардер, tor.exe и WARP-клиент не запускаются — нулевая нагрузка.

## 3. Целевая архитектура

1. При старте читается `Settings`. Если `vpn_feature_on`, сначала поднимается локальный SOCKS5-форвардер на `127.0.0.1:<случайный свободный порт>`, затем формируются аргументы среды:
   - `--proxy-server=socks5://127.0.0.1:<port>`
   - `--disable-quic`
   - `--force-webrtc-ip-handling-policy=disable_non_proxied_udp`
   - при необходимости `--host-resolver-rules="MAP * ~NOTFOUND , EXCLUDE 127.0.0.1"` (только в режиме, где DNS обязан идти через прокси; влияние на direct-режим проверяется отдельно).
2. Chrome и все контентные WebView создаются в одном окружении с этими аргументами. Форвардер решает маршрут для каждого CONNECT: direct / WARP / Tor / свой прокси. При выключенном VPN direct-маршрут работает без прокси-аргумента.
3. Состояние — один владелец в `vpn::VpnManager`; UI общается командами и событиями, без глобальных блокировок на главном потоке.
4. Kill switch включён по умолчанию: при недоступном upstream новые соединения получают `0x05`, существующие закрываются, UI показывает «VPN отключился. Продолжить без VPN?» с кнопками «Переподключить» / «Продолжить без VPN». Молчаливого direct-перехода нет.
5. Приватное окно Tor — отдельный процесс `orvyn.exe --private-tor`: свой временный каталог `%TEMP%\orvyn-tor-<random>`, InPrivate, свой tor.exe в Job Object с `KILL_ON_JOB_CLOSE`, строгий форвардер без direct-маршрута, `--proxy-server` на него, welcome-страница `orvyn://tor-welcome`. Остальные Tor-окна этого процесса используют ту же среду. Ничего не пишется в профиль; после закрытия последнего окна процесс, tor и каталог удаляются.
6. WARP: только официальный `warp-cli.exe`, режим proxy (SOCKS5 127.0.0.1:40000), учёт пользователей через именованный мьютекс/файл-замок, чтобы не отключить WARP, которым пользуется другой ORVYN. Если WARP включён на всю систему — предупреждение и no silent changes. Страну WARP не выбирает.
7. Tor: официальный Tor Expert Bundle, проверка SHA-256 и подписи, хранение в каталоге профиля (не в репозитории), `DataDirectory` в профиле, `SocksPort` + `IsolateSOCKSAuth`, `ControlPort` + `CookieAuthentication 1`, `ClientOnly 1`, `ExitNodes {xx}`, `StrictNodes 1`, `SafeLogging 1`; смена страны через `SETCONF ExitNodes`, `SIGNAL NEWNYM`. Для изоляции потоков форвардер выдаёт каждому браузерному соединению свой SOCKS-логин к Tor.
8. Свои прокси: SOCKS5/HTTP, логин/пароль, название, страна; пароли шифруются DPAPI (`CryptProtectData`) и не логируются. Проверка страны — запрос `https://www.cloudflare.com/cdn-cgi/trace` через сам прокси. Для Rust-запроса достаточно `ureq` с feature `socks-proxy` (уже зависимость; добавляется небольшая крейта `socks`), размер exe замерим после сборки. Запасной вариант — временный WebView через тот же прокси, если SOCKS-клиент не подойдёт.
9. Выбор источника: «Авто» = WARP; конкретная страна = свой прокси этой страны, иначе Tor с выходом из страны. В «Дополнительно» — ручной выбор WARP/Tor/прокси. В основном UI слова WARP/Tor/SOCKS не показываются; формулировка только «снижает отслеживание», без обещания анонимности Tor Browser.

## 4. Файлы и модули

| Файл | Ответственность |
|---|---|
| `rustbrowser/src/vpn/mod.rs` | публичный интерфейс, `VpnManager`, жизненный цикл, состояние |
| `vpn/socks_server.rs` | локальный SOCKS5 RFC 1928, loopback, лимит соединений, таймауты, CONNECT, коды ошибок, учёт байт |
| `vpn/router.rs` | direct / WARP / Tor / свой прокси, исключения по домену, правила «сайт → страна», localhost всегда direct |
| `vpn/upstream.rs` | SOCKS5-клиент (RFC 1929) и HTTP CONNECT, двустороннее копирование |
| `vpn/warp.rs` | поиск и вызов `warp-cli`, proxy mode, connect/disconnect/status, счётчик пользователей |
| `vpn/tor.rs` | tor.exe в Job Object, torrc, ControlPort, bootstrap, SETCONF/NEWNYM, cleanup |
| `vpn/proxies.rs` | список прокси, DPAPI, проверка, страна |
| `vpn/geo.rs` | страны, коды/флаги, проверка IP через `cdn-cgi/trace` и `check.torproject.org/api/ip` |
| `vpn/state.rs` | `Off / Starting / Connecting(N%) / Protected / Failed(reason)` |
| `vpn/ipc.rs` | команды/события для `app/chrome.rs` и `app/events.rs` |
| `main.rs` | разбор `--private-tor`, пропуск обычного single-instance, временный каталог, cleanup |
| `app.rs` | старт форвардера до chrome, аргументы среды, отказ от `vpn_context`/`vpn_proxy_port`, перезапуск |
| `storage.rs` | новые `vpn_*` поля, `vpn_proxies`, правила, миграция `warp_auto`, DPAPI-обёртки |
| `app/chrome.rs`, `app/events.rs`, `app/pages.rs` | команды панели/настроек, события статуса, страницы Tor |
| `assets/ui.html` | раздел VPN, компактная панель, настройки, поиск, флаги |
| `assets/tor-welcome.html` | приветствие/прогресс/ошибка Tor, поиск DuckDuckGo |

Сейчас в `SETTINGS_SECTIONS` нет раздела «Вы и ORVYN»; верхний — «Поиск». На этапе 5 VPN ставится первым (перед «Поиск»), чтобы быть одним из первых; если раздел «Вы и ORVYN» появится, VPN будет сразу после него. Старый WARP-раздел и `warp_auto` сохраняются для совместимости, но операции переезжают в `vpn::warp`, а отдельный `vpn_context` удаляется. Существующий одиночный `proxy_*` (прокси для музыки) не ломаем: он остаётся legacy-настройкой и не используется, когда функция VPN включена.

## 5. Риски и что проверить на этапах 1–9

- `0x8007139F`: аргументы и каталог должны быть одинаковыми; проверить chrome + 20 вкладок + перезапуск.
- `--proxy-server` с SOCKS5 и удалённым DNS: проверить отсутствие DNS/WebRTC/QUIC-утечек и работу localhost.
- `--host-resolver-rules` глобальный: не сломать direct-режим и локальные адреса; аргументы зависят от режима, поэтому включаются только при включённой функции.
- WARP CLI: версии и форматы вывода, `--accept-tos`, system-wide WARP, счётчик пользователей, отсутствие установки.
- Tor: подпись/хеш бандла, размер, лицензия, bootstrap 90 с, доступность выходов страны, ControlPort только loopback, Job Object и очистка.
- Приватное окно: не писать в профиль/историю/сессию, не предлагать пароли, отключить обновления/каталог скриптов/DoH/фоновые запросы; два окна одновременно; падение без остатков.
- DPAPI: пароли только в зашифрованном виде, без логов; миграция старых настроек.
- Флаги: эмодзи в Windows не рисуются — векторный набор с проверенной лицензией (MIT) или кружок с кодом страны.
- Производительность: direct-режим ≤ 2 мс на соединение; 100 переключений и 50 смен страны без утечек сокетов/памяти; 100 циклов Tor-окна.
- UI: панель по реальному размеру, повторный клик/Escape/клик вне закрывают, flash-test во всех темах и пресетах, не более двух касаний до включённого VPN.

## 6. Порядок работ

1. Модуль `vpn/`, состояние и каналы.
2. SOCKS5-сервер, upstream, router, замер direct-режима.
3. WARP, Tor, свои прокси, geo.
4. Состояния, kill switch, защитные аргументы, журнал.
5. Настройки, панель, флаги, «Дополнительно».
6. Приватное окно `--private-tor`.
7. Безопасность и проверки loopback/ControlPort/DPAPI.
8. `tools/leak-check.ps1`, `tools/vpn-test.ps1`, живые сценарии.
9. Итоговый отчёт, замер exe и скорости.
