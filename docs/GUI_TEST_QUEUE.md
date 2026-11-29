# Очередь GUI-проверок после 20:00

Выполнять по порядку, по одной команде за раз; между шагами закрывать тестовые ORVYN. Не трогать чужие полноэкранные окна и активные приложения пользователя. Все скрипты проверяют список игр (включая `HalfSwordUE5-Win64-Shipping`) и сами откажутся стартовать, если игра запущена.

1. Чистые 40 эталонов:
   ```
   powershell -NoProfile -ExecutionPolicy Bypass -File C:\orbit\tools\quality-diff.ps1 -Mode all
   ```
   Ожидание: `Images: 40  Fail: 0  Threshold: 0.5%`. Незакрытый `ctfmon Fail Fast` или чужой фокус = прогон недействителен.
2. Мерцания:
   ```
   powershell -NoProfile -ExecutionPolicy Bypass -File C:\orbit\tools\flash-test.ps1 -Seconds 5
   ```
   Ожидание: 0 кадров постороннего цвета; повторить для dark/light/amoled и chrome/firefox/default.
3. Панели (быстрый регресс на финальном exe):
   ```
   powershell -NoProfile -ExecutionPolicy Bypass -File C:\orbit\tools\panel-test.ps1
   ```
   Ожидание: 280 открытий / 0 ошибок.
4. IPC:
   ```
   powershell -NoProfile -ExecutionPolicy Bypass -File C:\orbit\tools\ipc-pentest.ps1
   ```
   Ожидание: 10 атак / 0 прошли.
5. Производительность/память:
   ```
   powershell -NoProfile -ExecutionPolicy Bypass -File C:\orbit\tools\perf-suite.ps1
   powershell -NoProfile -ExecutionPolicy Bypass -File C:\orbit\tools\leak-check.ps1
   ```
   Пороги — `perf-budgets.json`; сравнить с Chrome/Firefox из временных профилей.
6. Хаос 2 ч:
   ```
   powershell -NoProfile -ExecutionPolicy Bypass -File C:\orbit\tools\chaos.ps1
   ```
   Ожидание: 0 падений, 0 зависаний, рост памяти/дескрипторов ≤10 %.
7. Установщик — только в изолированной среде и с резервной копией реестрового ключа; текущий `--uninstall` пишет в реальный `HKCU\...\Uninstall\ORVYN`, поэтому тест удаления без доработки безопасности не запускать.

 После каждого шага результаты записать в `docs/MASTER_PROGRESS.md` и `docs/MASTER_REPORT.md`.
