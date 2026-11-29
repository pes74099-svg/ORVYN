# MASTER_REPORT — ORVYN 1.1

Подробный журнал выполнения мастер-плана. Краткий статус — `docs/MASTER_PROGRESS.md`.

## Среда

- Репозиторий: `C:\orbit`, ветка работы `wip/master-plan` (от `4.0-dev`), `main` не тронут.
- Версия: 1.1 (не менялась).
- Сборка: `x86_64-pc-windows-gnu`, release `D:\build\rustbrowser\x86_64-pc-windows-gnu\release\orvyn.exe`.
- Реальная установка: `C:\Users\pes74\AppData\Local\Programs\ORVYN` — не трогалась в этой сессии.
- Профиль пользователя `%APPDATA%\Orvyn` — не трогался.

## Phase 0 — инструменты

Создано:

| Файл | Назначение |
|---|---|
| `tools/capture-window.ps1` | снимок всего окна ORVYN через CopyFromScreen (WebView2 включён), защита от захвата чужого/полноэкранного окна |
| `tools/quality-capture.js` | 40 сценариев: 3 темы × 8 состояний + 2 пресета × 8 состояний |
| `tools/quality-diff.ps1` | baseline/capture/diff, изолированный профиль `qa-master`, CDP 9333, допуск 0.5% |
| `tools/flash-test.ps1` (v2) | всё окно, детект чёрных/белых вспышек и вспышек верхней полосы, effective FPS |
| `tools/perf-suite.ps1` | запуск, память по дереву процессов, ЦП в покое, дескрипторы, FPS, 10 вкладок; Chrome и Firefox на временных профилях |
| `tools/chaos.ps1` + `tools/chaos.js` | случайные клики/клавиши/IPC, проверка отклика, лог JSONL |
| `tools/leak-check.ps1` + `tools/leak-check.js` | 100 циклов new/navigate/close, рост памяти и дескрипторов |
| `tools/lib/cdp.js`, `tools/lib/orvyn-test.ps1` | общие CDP/процессные помощники |
| `docs/FEATURE_CHECKLIST.md` | полный чеклист функций |
| `perf-budgets.json` | пороги приёмки |

Проверки:

- `node tools/check-ui-js.js` — OK.
- Release-сборка браузера — успешно, 6m14s, 9 838 592 байт (29.11 15:19).
- `capture-window.ps1` проверен на живом окне: снимок 1272×796, WebView2-контент присутствует.
- Первый прогон 40 снимков выявил критичную проблему: при активной игре RDR2 `SetForegroundWindow` не сработал, и часть кадров была снята с чужого полноэкранного окна. Baseline удалён как недостоверный. Добавлена защита: при активной игре GUI-тесты не запускаются, capture отказывается сохранять не-ORVYN окно.

Заблокировано:

- 40 эталонных снимков, flash-test, chaos, leak-check, perf-замеры ORVYN/Chrome/Firefox — на паузе, пока запущена RDR2 (правило «полноэкранные игры не трогать»). Продолжить, когда игра закрыта.
- Release-установщик ещё не пересобран; для GitHub подготовлена портативная сборка.

## GitHub

- Ветка `wip/master-plan` запушена.
- Существующий релиз `v1.1.0` содержит старые бинарники (ORVYN.exe 9 830 400, 13:27).
- Новая сборка публикуется отдельным build-релизом, чтобы не перезаписывать старый; версия продукта остаётся 1.1.

## Следующие шаги

1. Закрыть Phase 0: снять 40 эталонов при свободном рабочем столе, прогнать perf-suite, chaos (2 ч), leak-check.
2. Phase 1: журнал событий Windows по 0xC0000409, panic hook, watchdog, ProcessFailed, панели, аудит IPC/CSP/обновлений.
3. Пересобрать установщик и обновить GitHub-релиз после проверок.
