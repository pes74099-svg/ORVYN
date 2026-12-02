# Этап 3. Анимации ORVYN и Chrome

Дата: 2026-12-02. Ветка: `wip/master-plan`.
Живой Chrome: 158.0.8127.91 (`C:\Program Files\Google\Chrome\Application\chrome.exe`).
Покадровая запись Chrome/ORVYN через Windows Graphics Capture в этом проходе
**не делалась** (машина занята игрой, лимит времени). Все значения ниже —
из исходников Chromium; где источника нет, так и написано.

## Значения

| Событие | Chrome | Источник | ORVYN было | ORVYN стало |
|---|---|---|---|---|
| Появление вкладки | 200 ms | `ui/views/animation/bounds_animator.h`: `animation_duration_ = base::Milliseconds(200)`; этим аниматором `TabStrip` двигает вкладки | 120 ms, только opacity | 200 ms, только opacity (`--anim-tab`), без анимации ширины |
| Закрытие вкладки | 200 ms | тот же `bounds_animator.h` | 200 ms, width/padding/opacity через WAAPI | 200 ms из `--anim-tab`, кривая из `--ease-out`; значения больше не дублируются в JS |
| Смена заголовка вкладки | 100 ms | `chrome/browser/ui/views/tabs/tab.cc:419`: `title_animation_.SetDuration(base::Milliseconds(100))` | текст менялся мгновенно | fade-in 100 ms (`--anim-tab-title`), только opacity |
| Hover кнопок/вкладок | не измерено | — | 150 ms | 100 ms (`--anim-hover`), как у быстрых Material-переходов; источник точного значения не найден |
| Открытие/закрытие панели | не измерено | — | 150 ms / 100 ms | без изменений, вынесено в `--anim-panel` / `--anim-panel-close` |
| Контекстное меню (Firefox-пресет) | Firefox Proton 90 ms | комментарий в `ui.html` | 90 ms | без изменений |
| Меню Chrome | задержка показа = системная `SPI_GETMENUSHOWDELAY` | `ui/views/controls/menu/menu_config_win.cc` | открывается сразу | без изменений: это задержка показа, а не анимация; менять поведение без замера не стали |

## Где значения

`rustbrowser/assets/ui.html`, `:root`:

- `--anim-tab: 200ms`
- `--anim-tab-title: 100ms`
- `--anim-hover: 100ms`
- `--anim-panel: 150ms`
- `--anim-panel-close: 100ms`
- `--anim-slow: 250ms`
- старые имена (`--motion`, `--motion-fast`, `--motion-slow`, `--panel-dur`,
  `--panel-close`) теперь ссылаются на `--anim-*`, чтобы не переписывать
  сотни правил.

JS (`closeTabAnimated`, обновление заголовка) читает длительность и кривую
из CSS через `cssMs()` / `cssVar()`.

## Reduced motion

Уже было и сохранено: `@media (prefers-reduced-motion: reduce)` обнуляет
анимации/переходы (`.01ms`), `body.noanim` делает то же по настройке;
`prefersReducedMotion()` отключает WAAPI-анимации закрытия вкладки и
fade заголовка.

## Мерцание (3.5)

В этом проходе не воспроизводилось и не правилось. Ранее уже сделано:
фон content-WebView до первого кадра берётся из темы (`newtab_base_for`),
вкладка показывается после сообщения `ready`, а не до него. Покадровые
серии до/после для белой вспышки, glass/amoled и смены вкладок **не сняты** —
это остаётся открытым пунктом этапа 3.

## Что не проверено

- Покадровое сравнение ORVYN vs Chrome (WGC, 60+ fps) ни для одного события.
- Точные длительности боковых панелей, hover-карточки вкладки и меню Chrome.
- Вкладка Chrome открывается анимацией bounds (ширина), ORVYN — только
  opacity: это осознанное отклонение, чтобы не анимировать layout полосы.
