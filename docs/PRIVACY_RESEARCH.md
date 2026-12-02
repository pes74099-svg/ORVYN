# Приватность ORVYN — исследование (этап 8)

Статус: только исследование, код не менялся. Дата: 02.12.2026.

## 1. Инкогнито сейчас

- В ORVYN «инкогнито» — это вкладка в текущем окне: `new_incognito()` → `new_tab_full(..., incognito=true)` (`rustbrowser/src/app.rs`), а не отдельное окно.
- WebView создаётся с `with_incognito(true)` (`spawn_webview`); wry 0.57.2 вызывает `ICoreWebView2ControllerOptions::SetIsInPrivateModeEnabled` (`wry-0.57.2/src/webview2/mod.rs`). WebView2 создаёт off-the-record профиль от обычного; профиль всё равно создаётся на диске, но данные InPrivate не должны переживать сессию ([Microsoft](https://learn.microsoft.com/en-us/dotnet/api/microsoft.web.webview2.core.corewebview2environment.createcorewebview2controlleroptions?view=webview2-dotnet-1.0.3912.50)).
- Изолировано: cookies/cache/localStorage/IndexedDB инкогнито-профиля не смешиваются с обычными; история ORVYN не пишется (`app/events.rs`: `if !incognito { add_history }`); сессия не сохраняет инкогнито-вкладки (`current_session_tabs`); userscripts выключены по умолчанию (`userscripts_private`), пароли не подставляются и не предлагаются (`password_private_fill`).
- Не изолировано:
  - в обычном режиме все инкогнито-вкладки используют один `WebContext` и один InPrivate-профиль; отдельного профиля на вкладку код не создаёт, изоляция между ними в документации WebView2 не найдена — общие ли куки между приватными вкладками, надо проверить тестом;
  - загрузки: `Download::Started` добавляет запись в `self.downloads` и вызывает `save_downloads` без проверки `tab.incognito`; URL, имя и путь остаются в `downloads.json`, файл — на диске (`app/events.rs`, `downloads.rs`);
  - InPrivate не гарантирует «ничего на диске»: Microsoft допускает временную запись во время сессии ([WebView2Feedback #2200](https://github.com/MicrosoftEdge/WebView2Feedback/issues/2200));
  - остаются обычный профиль, настройки, закладки, сейф паролей и site rules; IP, провайдер, TLS- и браузерный fingerprint те же;
  - фоновые запросы Rust (`update.rs`, `adblock.rs`, `userscripts_catalog.rs`, `ai.rs`) идут через `ureq` и не используют WebView2-прокси/настройки ORVYN; они уйдут напрямую либо через переменные `HTTP(S)_PROXY`, если те заданы.
- Вывод: это локальная изоляция сессии, не анонимность. Нужен честный текст в UI и исправление журнала загрузок.

## 2. Tor в WebView2

- Реалистичный путь: официальный [Tor Expert Bundle](https://www.torproject.org/download/tor/) (`tor.exe`) + локальный SOCKS5 на `127.0.0.1`, отдельная WebView2-среда/UDF с `--proxy-server=socks5://127.0.0.1:<port>`, `--host-resolver-rules`, `--force-webrtc-ip-handling-policy=disable_non_proxied_udp`, `--disable-quic`; ControlPort только loopback для NEWNYM/страны.
- Прокси в WebView2 задаётся аргументами среды (`AdditionalBrowserArguments`); отдельного per-tab proxy API не найдено. Аргументы фиксируются при создании среды, смена — новый процесс/среда ([Microsoft](https://learn.microsoft.com/en-us/microsoft-edge/webview2/reference/win32/icorewebview2environmentoptions)).
- DNS: Chromium с SOCKS5 отдаёт имя прокси, но DNS prefetch и другие компоненты могут резолвить локально; `--host-resolver-rules="MAP * ~NOTFOUND, EXCLUDE 127.0.0.1"` закрывает это fail-closed ([Chromium](https://www.chromium.org/developers/design-documents/network-stack/socks-proxy/)). В текущих `browser_args` включён `--dns-prefetch-enable`, а `--host-resolver-rules` и `--disable-quic` нет; WebRTC-политика добавляется только для VPN-порта — для Tor это надо менять.
- WebRTC: политика `disable_non_proxied_udp` заставляет WebRTC идти TCP через прокси или падать; это может ломать звонки ([Chromium policy](https://github.com/chromium/chromium/blob/main/components/policy/resources/templates/policy_definitions/WebRtc/WebRtcIPHandling.yaml)).
- Ограничения: Tor Project прямо не рекомендует Tor в не-Tor-браузере — DNS/WebRTC-утечки, fingerprint, куки/кеш ([Tor](https://support.torproject.org/tor-browser/security/using-tor-with-other-browsers/)); Tor не защищает весь трафик компьютера ([Tor](https://support.torproject.org/tor-browser/security/using-tb-safely/)); exit-узел видит байты без HTTPS ([Tor FAQ](https://2019.www.torproject.org/docs/faq.html.en)); анти-fingerprinting Tor Browser в WebView2 отсутствует ([Tor](https://support.torproject.org/tor-browser/features/fingerprinting-protections/)).
- Лицензия/дистрибуция: Tor — BSD-3-Clause, при распространении нужен LICENSE и соблюдение trademark; Expert Bundle — официальный путь, проверять подпись/хеш ([Tor](https://support.torproject.org/about-tor/using-and-sharing/distributing/), [LICENSE](https://gitlab.torproject.org/tpo/core/tor/-/raw/HEAD/LICENSE)).
- Вывод: можно сделать экспериментальный «Tor proxy mode» с отдельным процессом, временным UDF, kill switch и leak-check. Нельзя называть это Tor Browser и обещать анонимность; Microsoft не рекомендует флаги WebView2 для production, они могут быть удалены ([Microsoft](https://learn.microsoft.com/en-us/microsoft-edge/webview2/concepts/webview-features-flags)).

## 3. VPN

- Свой VPN (WireGuard/OpenVPN) вне области: ORVYN — браузер, а не сетевой стек; нужны TUN-драйвер, админ-права, DNS, kill switch, серверы, аудит и ответственность. WebView2 не маршрутизирует трафик ОС — только свои запросы.
- Реалистично только прокси: пользовательский SOCKS5/HTTP, системный прокси/PAC, локальный форвардер для авторизации. Прокси задаётся на среду WebView2; per-site прокси требует отдельной среды/UDF и теряет общие куки; переключение — перезапуск ([Microsoft](https://learn.microsoft.com/en-us/microsoft-edge/webview2/reference/win32/icorewebview2environmentoptions), [Chromium](https://www.chromium.org/developers/design-documents/network-stack/socks-proxy/)).
- В UI называть «Прокси», не «VPN»; не обещать шифрование всего трафика и анонимность. HTTPS обязателен, как и без прокси.

## 4. Блокировка рекламы и трекеров

- Сейчас `adblock.rs` — три слоя: `WebResourceRequested` (403 для доменов и YouTube-путей), внедрённый JS (fetch/XHR/JSON.parse, косметика, MutationObserver), обновляемые `adblock-rules.json` с SHA-256 и суточной загрузкой (по умолчанию GitHub raw).
- Ограничения: сетевые фильтры регистрируются при создании WebView; новые домены из обновлённых правил не попадут под `WebResourceRequested` до нового WebView/перезапуска; JS-снимок правил тоже фиксируется при создании. SHA-256 — целостность, не подпись: источник может подменить и правила, и хеш. Фоновая загрузка правил идёт напрямую и видна провайдеру/GitHub.
- Лицензии: EasyList — GPLv3 или CC BY-SA 3.0 ([EasyList](https://easylist.to/pages/licence.html)); фильтры uBO — GPLv3 ([uBO wiki](https://github.com/gorhill/uBlock/wiki/Filter-list-licenses)). Встраивать код uBO можно только если весь ORVYN распространяется на GPLv3-совместимых условиях; FSF прямо говорит, что GPL-код нельзя встраивать в проприетарную систему, только рядом через «arm's length» ([FSF](https://www.gnu.org/licenses/gpl-faq.html#GPLInProprietarySystem)).
- uBO технически: полный uBO — MV2 ([uBO](https://github.com/gorhill/uBlock/wiki/About-Google-Chrome%27s-%22This-extension-may-soon-no-longer-be-supported%22)); Microsoft завершает MV2 в Edge, потребительская поддержка прекращена в ноябре 2026 ([Microsoft](https://learn.microsoft.com/en-us/microsoft-edge/extensions/developer-guide/manifest-v3)). WebView2 API принимает только unpacked-папку и не даёт UI расширения; API установки из магазина не найдено ([Microsoft](https://learn.microsoft.com/en-us/microsoft-edge/webview2/reference/win32/icorewebview2profile7)); uBO Lite — MV3, но с урезанными возможностями ([uBOL](https://github.com/uBlockOrigin/uBOL-home/wiki/Frequently-asked-questions-%28FAQ%29)). Поэтому «встроить uBO» — не продуктовый путь.
- Производительность: Microsoft предупреждает, что `WebResourceRequested` медленнее из-за межпроцессного обмена и просит ограничивать фильтры ([Microsoft](https://learn.microsoft.com/en-us/microsoft-edge/webview2/concepts/working-with-local-content?tabs=dotnetcsharp)); сейчас на каждый домен добавляются 2 фильтра + YouTube, поэтому рост списка надо мерить. Косметика/MutationObserver и хуки JSON.parse тоже стоят CPU.
- Путь: свои правила + опциональный импорт лицензированных списков с атрибуцией/share-alike; не копировать uBO; лимиты и замеры.

## 5. YouTube

- Сейчас: чистка `ytInitialPlayerResponse`/`ytInitialData` и ответов `youtubei/v1/*`, скрытие рекламных блоков, клики «Пропустить», mute + `playbackRate=16`, удаление anti-adblock диалога, таймер 250 мс, пока реклама активна.
- Риски: YouTube меняет JSON/классы; SSAI вшивает рекламу в поток, и её нельзя убрать фильтрами запросов/JSON ([uBO](https://github.com/uBlockOrigin/uBlock-issues/discussions/3322), [AdGuard](https://adguard.com/en/blog/youtube-server-side-ad-insertion.html)); ускорение/мут могут ломать плеер и вызывать детект; 250 мс — это опрос, а не событие; YouTube прямо считает блокировщики нарушением ToS и может блокировать воспроизведение ([YouTube Help](https://support.google.com/youtube/answer/14129599?hl=en), [Terms](https://www.youtube.com/t/terms)).
- Вывод: только best effort, без гарантий; per-site выключатель; не обещать «YouTube без рекламы».

## 6. Рекомендация

- Сейчас: (1) не писать инкогнито-загрузки в `downloads.json`; (2) честный текст «инкогнито не скрывает IP и не делает анонимным»; (3) чистить InPrivate-профиль при закрытии последней приватной вкладки; (4) в приватном/Tor-режиме отключать или проксировать фоновые `ureq`-запросы; (5) не называть вкладку окном.
- Tor: не выпускать как «анонимный»; если делать — отдельный процесс `--private-tor`, временный UDF, только Tor, kill switch, leak-check; иначе рекомендовать Tor Browser.
- VPN: только «Прокси» (SOCKS5/HTTP) + системный прокси; своего VPN не делать.
- Adblock: свой движок; импорт EasyList/uBO-совместимых списков только с соблюдением лицензий; uBO не встраивать; YouTube — best effort.
- «Дальше» (отдельный проект): Tor Browser-уровень (fingerprint, stream isolation, letterboxing), VPN-инфраструктура с аудитом, MV3-расширения, компилятор фильтров, юридическая проверка.
- Не обещать: анонимность, «VPN шифрует весь трафик», «инкогнито не оставляет следов», «YouTube без рекламы всегда», «uBO внутри».
