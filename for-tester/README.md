# ORVYN — работа тестера без GitHub

Внутри лежит `orvyn.bundle` — полная копия репозитория со всей историей.
GitHub-аккаунт не нужен: работаем локально, изменения присылаем одним файлом-патчем.

## 1. Развернуть проект

```cmd
git clone orvyn.bundle orvyn
cd orvyn
git checkout main
copy ..\patch.cmd .
```

Появится папка `orvyn` с исходниками. Ветка `main` — актуальная (версия `1.0`); работай в своей ветке и не пушь в `main`.

## 2. Своя ветка на каждую задачу

```cmd
git checkout -b tester/short-name
```

Имя латиницей без пробелов: `tester/omnibox-fix`, `tester/light-theme`.

## 3. Сборка и проверки

Нужны Rust (MSVC или GNU) и Node.js (для проверки JS).

```cmd
cd rustbrowser
cargo build --release
cargo test
cd ..
node tools\check-ui-js.js
```

Запуск собранного браузера: `rustbrowser\target\release\orvyn.exe`.
Если стоит тулчейн GNU — добавь `--target x86_64-pc-windows-gnu` и `--target-dir D:\build\rustbrowser`.

## 4. Коммит и патч

```cmd
patch.cmd
```

Скрипт соберёт **changes.patch** — все твои изменения одним файлом. Его и присылай.
Перед этим убедись, что `cargo build --release` и `cargo test` проходят.

## 5. Что можно и что нельзя

Можно:
- `rustbrowser/assets/*.html` — интерфейс, новая вкладка, стили;
- `rustbrowser/src/**` — логика, команды интерфейса, настройки;
- `tools/*` — скрипты проверок.

Нельзя:
- менять версию в `Cargo.toml`, `rustbrowser-setup/src/main.rs`, `tools/package-release.ps1`;
- трогать ветку `main`, делать force-push;
- добавлять платные сервисы, телеметрию, внешние ключи/токены;
- вставлять секреты в код и коммиты.

Правило простое: одна задача — одна ветка — один патч. Чем меньше патч, тем быстрее он попадёт в релиз.

## 6. Как владелец применяет патч

```cmd
git checkout main
git checkout -b review/tester-1
git am changes.patch        :: или: git apply changes.patch
cargo test
```

Дальше — сборка, проверка в живом окне, merge и релиз.
