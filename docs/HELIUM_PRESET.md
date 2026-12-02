# Этап 4. Пресет Helium

Дата: 2026-12-02. Ветка: `wip/master-plan`.

## Источники

- Официальный сайт: <https://helium.computer/> — «Privacy-first browser without
  distractions… clean, minimal interface», 4 варианта раскладки, Frameless mode.
- Описание интерфейса Helium (docs репозитория imputnet/helium):
  <https://www.greptile.com/grepository/imputnet/helium/docs/helium-browser-interface>
  — градиентная (grayscale) тема по умолчанию, компактные отступы, тонкие
  разделители, умеренные скругления вместо крупных «пилюль», ink ripple
  отключён, промо-поверхности удалены.
- XDA: <https://www.xda-developers.com/helium-better-chrome-alternative-than-brave>
  — новая вкладка почти пустая, минимум кнопок на тулбаре, светлая/тёмная тема
  и акцент.
- MakeUseOf: <https://www.makeuseof.com/helium-browser-open-source-chrome-alternative-to-brave>
  — пустая новая вкладка, поиск; на тулбаре по умолчанию блокировщик,
  расширения, профиль; остальное добавляется в настройках.

## Что сделано в ORVYN

- Новое значение `ui_style = "helium"`: `storage.rs` (whitelist + тест),
  обработчик `uiStyle` в `app.rs`, пункт в настройках `ui.html`.
- Раскладка: собственные высоты Helium в `chrome_rows()` —
  `TABBAR_HELIUM_H = 34`, `TOOLBAR_HELIUM_H = 34`; `ui_html_for("helium")`
  подставляет `data-ui-preset="chrome"` и сразу класс `body.helium`, затем
  `render()` поддерживает его.
- Метрики из патчей `imputnet/helium/ui` (layout-constants, tabs,
  location-bar): полоса вкладок 34 px, вкладка 31 px и ширина 190 px,
  тулбар 34 px, кнопки 28 px, омнибокс 28 px, радиусы 8 px, без «ушек»
  Chrome и без нижней акцентной полосы.
- Палитра dark: frame/toolbar `#202124`, активная вкладка и омнибокс
  `#353737`, текст `#E3E2E2`, разделители `#5D5E5F`, NTP `#2A2C2E`.
  Светлая и AMOLED имеют отдельные палитры; акцент пользователя не
  перетирается.
- Новая вкладка: `style-chrome style-helium`; скрыты логотип, поиск, часы,
  промо и «Изменить ярлыки», показаны плитки Most Visited и «Добавить
  ярлык» — как в Helium. В Helium также скрыты зимняя гирлянда, ёлка, снег
  и фоновые частицы: пресет минимальный. В остальных пресетах декор
  работает по настройке.
- `tools/layout-test.js` проверяет helium наравне с остальными пресетами
  (высоты и полоса закладок).

## Отклонения / не проверено

- Кнопок на тулбаре больше, чем в минимальном Helium: у нас всегда есть
  назад/вперёд/обновить/омнибокс/закладки/меню/расширения/загрузки/профиль.
  Скрытие лишних кнопок в Helium настраивается отдельно — в этот проход не
  входит.
- В Helium адресная строка показывает только host и центрирует текст в
  unfocused minimal mode; в ORVYN омнибокс ведёт себя как обычно.
- Закреплённые вкладки в Helium уже (52 px у Chrome-пресета); отдельного
  значения для Helium не задавали.
- Скриншот Helium-пресета снят PrintWindow после сборки; покадровых серий нет.
- Точные hex-цвета Helium не публикуются; палитра взята из отчёта по
  скриншотам и патчам (`#202124`/`#353737`/`#E3E2E2`/`#5D5E5F`/`#2A2C2E`).
