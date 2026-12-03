# KNOWN_ISSUES — ORVYN

## ctfmon.exe: fail fast 0xC0000409 при наборе текста

**Симптом со слов пользователя:** во время печати падает `ctfmon.exe` с кодом `0xC0000409`, задевая браузер и систему.

**Проверено 03.12.2026 на этой машине** (Windows 11 25H2, build 26200.7840, WebView2 Runtime 158.0.4370.45):

- Журнал `Application` за 17.06.2026–03.12.2026: 33 817 записей, 75 событий `Application Error` (ID 1000). Среди них нет `ctfmon.exe`, `orvyn.exe`, WebView2 и `msctf.dll`.
- WER `ReportArchive`/`ReportQueue`: отчётов с `ctfmon` нет.
- Изолированная копия ORVYN 1.3.2 (PID 18416, профиль `stage1c`, данные `D:\build\qa\stage1c-data`):
  - реальный ввод через `SendInput` в `textarea` локальной страницы после настоящего клика мышью;
  - одиночный ввод и 20 циклов с переключением RU/EN (`Win+Space`);
  - отдельный прогон омнибокса `#url`: 10 циклов RU/EN;
  - chaos-прогон 6 циклов: `Ctrl+T`, печать, смена темы light/dark, resize 1600×900, 1280×800, 1920×1080;
  - `ctfmon.exe` PID 17920 (запущен 12:16:21) не менялся, ORVYN не падал, новых событий в журнале нет.
- Штатный smoke-test: 15/15 PASS (вкладки, навигация, настройки, пресеты).

**Вывод:** на данной машине и сборке не воспроизводится. Свидетельств того, что ORVYN вызывает fail fast `ctfmon.exe`, нет. Проблема может относиться к другой машине, сборке Windows или профилю ввода. 30-минутный простой не выполнялся.

**Если повторится, собрать:**

1. Точное время, build Windows, версию WebView2 Runtime, активную раскладку и приложение в фокусе.
2. Дампы `ctfmon.exe` и `orvyn.exe` через WER LocalDumps.
3. `Report.wer` из WER, события `Application Error` 1000/1001 и `Microsoft-Windows-TextServicesFramework`.
4. Список процессов ORVYN и лог `%APPDATA%\Orvyn\logs\orvyn.log` за момент падения.
