# KNOWN_ISSUES — ORVYN

## ctfmon.exe: Fail Fast 0xC0000409 (системный TSF)

**Симптом со слов пользователя:** во время печати падает `ctfmon.exe` с кодом `0xC0000409`, задевая браузер и систему.

**Проверено 03.12.2026 на этой машине** (Windows 11 25H2, build 26200.7840, WebView2 Runtime 158.0.4370.45; раскладки ru-BY/ru/en-US, сторонних IME нет):

- Fail Fast виден в журнале `System`, провайдер `Application Popup`, Event ID 26, а не в `Application Error` 1000. За 7 дней — **55 событий** с `ctfmon.exe`; сегодня: 09:44:37, 10:15:47, 10:34:37, 12:16:17, 12:48:56, 20:13:11. После каждого `ctfmon` перезапускается за 4–7 с: например, падение в 20:13:11, новый PID 5368 в 20:13:18.
- В `Application` за 5,5 месяцев 33 817 записей и 75 `Application Error` ID 1000; `ctfmon.exe`, `orvyn.exe`, WebView2 и `msctf.dll` среди них нет. WER-дампов `ctfmon` нет. Поэтому поиск только по ID 1000 пропускает эти падения.
- В период события (ORVYN 1.3.2, PID 4216, запуск 20:08:33) шли QA-прогоны: контекстное меню, навигация и CDP-ввод. ORVYN не упал, записей `Application Error`/WER по нему нет. Chaos 2 минуты (148 действий), принудительное завершение ORVYN и два аварийных перезапуска прошли при неизменном PID `ctfmon` 5368.
- Класс проблемы известен: TSF/TextInputFramework/msctf, ср. WebView2Feedback #2575 (Fail Fast при разрушении TSF-контекста). В ORVYN нет флагов, отключающих TSF/IME; `--disable-features` относится к Edge/WebView2 и `ctfmon` не настраивает.
- **Вывод:** это системный Fail Fast Windows 11 25H2/TSF, а не паника ORVYN. Прямого триггера в ORVYN не найдено; отключать TSF/IME нельзя — это сломает ввод. Нужны дамп `ctfmon.exe` и обновление Windows либо сообщение в Microsoft.
- **Не установлено:** один промежуточный запуск ORVYN (PID 11604) завершился без строки о штатном выходе, без WER и `Application Error`. Повторные запуски 11832 и 3864 стабильны, восстановление сессии сработало. Воспроизвести исчезновение не удалось.

**Если повторится, собрать:**

1. Точное время, build Windows, версию WebView2 Runtime, активную раскладку и приложение в фокусе.
2. `System` → `Application Popup` ID 26, `Application Error` 1000/1001, `Report.wer` из WER, журнал `Microsoft-Windows-TextServicesFramework` (включить `Operational`, если отключён).
3. PID `ctfmon` до/после (`Get-Process ctfmon`) и дампы `ctfmon.exe`/`orvyn.exe` через WER LocalDumps (нужны права администратора).
4. Список процессов ORVYN и лог `%APPDATA%\Orvyn\logs\orvyn.log` за момент падения.
5. Не отключать TSF/IME и не удалять `ctfmon`: это системный ввод, а не компонент ORVYN.
