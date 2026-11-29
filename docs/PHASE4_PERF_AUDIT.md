# PHASE 4 — производительность и память: аудит кода (29.11)

Пороги — `perf-budgets.json`. Измерения ещё не сняты, поэтому здесь только проверяемые гипотезы.

## Уже реализовано (не трогаем без замера)

- Event loop спит до 1 с в покое; при очереди `hide_after` просыпается каждые 100 мс.
- `layout()` меняет bounds chrome только при реальном изменении размера; bounds контента — только активной вкладки.
- UI использует сигнатуры (`tabsSignature`, `panelSignature`, `lastBarSig`, `lastSkin`) и не перестраивает DOM без изменений.
- Ленивые вкладки (без WebView до выбора), `TrySuspend` и `MemoryUsageLevel::Low`, отложенное destroyed WebView (450 мс) против ctfmon.
- Ограничения: `nav_history` 50, `closed` 25, история 10 000, `blocked_domains`/`blocked_site` 4096, `usage` 8, IPC-варнинги 1 раз в 2 с.
- Диск: атомарная запись store/session/downloads через temp + rename; SQLite WAL.
- Release-профиль: `opt-level=3`, `lto=thin`, `codegen-units=1`, `strip=true`. Жёстких лимитов V8 и `panic=abort` нет.
- Watchdog цикла событий пишет в журнал при >15 с тишины, сам ничего не перезапускает.

## Что измерить до изменений

| Гипотеза | Методика | Порог |
|---|---|---|
| `state()` + `evaluate_script("window.render(...)")` слишком тяжёлые при частых refresh | CDP Performance/Tracing, длительность `render` |_idle CPU ≤1 %, worst frame ≤40 мс_ |
| Hide/pending destroy держат лишние WebView 250–450 мс | `perf-suite.ps1`, память по ролям | рост после 100 циклов ≤10 % |
| Частицы/newtab продолжают rAF в фоне | CDP Tracing при неактивной вкладке | нулевой CPU в покое |
| `collect_heap()` и `sample_stats()` опрашивают все WebView при открытых панелях | замер с панелью monitor/performance | не выше budgets |
| Запись истории/сессии на каждом действии | монитор диска во время chaos | без длительных пиков |
| 10 вкладок против Chrome | `perf-suite.ps1` с временными профилями Chrome/Firefox | ORVYN ≤ Chrome по памяти |

## Правила

- Сначала замер, потом правка; никаких `--max-old-space-size`, `renderer-process-limit`, `panic=abort`.
- Качество (частицы, анимации, шрифты) не снижать; любую правку проверять `quality-diff` и `flash-test`.
- Chrome/Firefox — только с отдельными временными профилями, которые удаляются после замеров.

## Статус

Измерения не проведены: до 20:00 GUI занят пользователем. После снятия базы ORVYN/Chrome/Firefox заполнить таблицу «база → итог».
