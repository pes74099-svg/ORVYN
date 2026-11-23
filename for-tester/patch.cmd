@echo off
rem Собирает все изменения текущей ветки в changes.patch (для отправки владельцу).
setlocal
cd /d "%~dp0"

git rev-parse --git-dir >nul 2>&1
if errorlevel 1 (
  echo Это не git-репозиторий. Запусти скрипт из папки проекта.
  pause
  exit /b 1
)

git add -A
git diff --cached --binary > changes.patch
if errorlevel 1 (
  echo Не удалось собрать патч.
  pause
  exit /b 1
)

for %%A in (changes.patch) do echo Готово: %%~fA  (%%~zA байт)
echo Отправь этот файл владельцу проекта.
pause
