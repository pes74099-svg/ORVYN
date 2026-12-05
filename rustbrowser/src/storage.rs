use serde::{Deserialize, Serialize};
use std::cell::RefCell;
use std::path::PathBuf;
use std::sync::atomic::AtomicU64;
use std::time::{SystemTime, UNIX_EPOCH};

/// Версия схемы `store.json`. Старые файлы мигрируют при загрузке.
pub const STORE_VERSION: u32 = 3;

thread_local! {
    /// Текущий профиль для save()/begin_run()/end_run() — устанавливается в App::new.
    static CURRENT_PROFILE: RefCell<String> = RefCell::new(DEFAULT_PROFILE_ID.to_string());
}

/// Временная папка гостевого режима. Глобальная, а не thread_local:
/// data_dir() читают и фоновые потоки (правила блокировки, логи), а данные
/// гостя не должны попадать в основной профиль.
static GUEST_DIR: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

/// Включает гостевой режим: все профильные файлы уходят во временную папку.
pub fn set_guest_dir(dir: PathBuf) {
    let _ = GUEST_DIR.set(dir);
}

pub fn guest_dir() -> Option<PathBuf> {
    GUEST_DIR.get().cloned()
}

/// Устанавливает текущий профиль (вызывается в App::new).
pub fn set_current_profile(profile_id: &str) {
    CURRENT_PROFILE.with(|p| *p.borrow_mut() = profile_id.to_string());
}

/// Возвращает текущий профиль.
pub fn current_profile() -> String {
    CURRENT_PROFILE.with(|p| p.borrow().clone())
}

/// Счётчик уникальных ID загрузок (общий для всех профилей в процессе).
static NEXT: AtomicU64 = AtomicU64::new(1);

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct HistoryEntry {
    pub url: String,
    pub title: String,
    pub ts: u64,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Bookmark {
    pub url: String,
    pub title: String,
    /// Папка источника при импорте. Пустая строка — закладка без папки.
    /// Поле добавлено с serde-default, старые store.json читаются как есть.
    #[serde(default)]
    pub folder: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct AiMessage {
    pub role: String,
    pub content: String,
}

/// Вкладка, которую надо вернуть при следующем запуске.
#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct SessionTab {
    pub url: String,
    pub title: String,
    pub pinned: bool,
    /// Название группы вкладок (пусто — без группы).
    pub group: String,
    /// Позиция прокрутки страницы на момент выгрузки/сохранения.
    pub scroll_x: f64,
    pub scroll_y: f64,
    /// Своя история навигации вкладки (URL) и текущая позиция в ней.
    pub nav_history: Vec<String>,
    pub nav_pos: usize,
    /// Фавикон вкладки (URL) для заглушки и карточки.
    pub favicon: String,
    /// Правая панель split view (пусто — split не было).
    pub split_url: String,
    pub split_title: String,
    pub split_flipped: bool,
    /// Доля ширины левой панели split view (0..1). По умолчанию 50/50.
    #[serde(default = "default_split_ratio")]
    pub split_ratio: f64,
}

fn default_split_ratio() -> f64 {
    0.5
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct Settings {
    /// "ddg" — DuckDuckGo (по умолчанию), "google" — Google, "own" — своя выдача ORVYN.
    pub search_engine: String,
    /// Стартовая страница (Alt+Home).
    pub homepage: String,
    /// "dark" или "light".
    pub theme: String,
    /// Снежинки на новой вкладке.
    pub snow: bool,
    /// Частицы на новой вкладке.
    pub particles: bool,
    /// Тип частиц: stars|snow|leaves|sakura|rain|firefly|sparks|bubbles|confetti|dust.
    pub particles_type: String,
    /// Количество частиц (интенсивность).
    pub particles_count: u32,
    /// Цвет частиц: auto (у каждого типа свой) или #rrggbb.
    pub particles_color: String,
    /// Режим цвета: auto|single|rainbow|theme.
    pub particles_color_mode: String,
    /// Масштаб частиц, % (40–200).
    pub particles_scale: u32,
    /// Смешанный размер (иначе одинаковый).
    pub particles_mixed: bool,
    /// Скорость, % (20–200).
    pub particles_speed: u32,
    /// Ветер влево/вправо (-100…100).
    pub particles_wind: i32,
    /// Направление: auto|down|up.
    pub particles_dir: String,
    /// Прозрачность частиц, % (20–100).
    pub particles_opacity: u32,
    /// Турбулентность (0–100): вихри/шум в движении.
    pub particles_turbulence: u32,
    /// Гравитация (0–100) для падающих типов.
    pub particles_gravity: u32,
    /// Слоёв глубины: 3 или 4 (дальние мельче, медленнее и размытее).
    pub particles_layers: u32,
    /// Порывы ветра (0–100) поверх постоянного ветра.
    pub particles_gusts: u32,
    /// Приглушать частицы при вводе текста (режим фокуса).
    pub particles_focus_dim: bool,
    /// Пауза частиц, пока окно свёрнуто.
    pub particles_pause_minimized: bool,
    /// Пауза частиц при работе от батареи.
    pub particles_pause_battery: bool,

    // ---- Зимний набор: снег на верхней строке, гирлянда, отсчёт, иней. ----
    /// Включать зимний набор автоматически в диапазоне дат.
    pub winter_auto: bool,
    /// Начало сезона, "MM-DD" (по умолчанию 1 декабря).
    pub winter_start: String,
    /// Конец сезона, "MM-DD" (по умолчанию 14 января).
    pub winter_end: String,
    /// Ручное включение зимнего набора в любое время (поверх автосезона).
    pub winter_on: bool,
    /// Накопление снега на верхних кромках вкладок/тулбара/адресной строки.
    pub decor_settle: bool,
    /// Двигать снег на нижней кромке хрома мышью (сугробы, лавины).
    pub snow_drag: bool,
    /// Максимальная толщина накопления, px (1–6).
    pub decor_thickness: u32,
    /// Скорость таяния (0–100): больше — быстрее исчезает.
    pub decor_melt: u32,
    /// Снегоуборочная машина.
    pub plow_on: bool,
    /// Интервал между проездами, секунды (20–600).
    pub plow_interval: u32,
    /// Скорость машины, % (50–200).
    pub plow_speed: u32,
    /// Размер машины, % (60–140).
    pub plow_size: u32,
    /// Цвет машины ("auto" — акцент темы) или #rrggbb.
    pub plow_color: String,
    /// Гирлянда на верхней кромке: off|warm|cold|multi.
    pub garland_mode: String,
    /// Форма лампочек: classic|star|candle|snowflake|ball.
    pub garland_shape: String,
    /// Режим анимации: steady|blink|chase|fade|random.
    pub garland_anim: String,
    /// Яркость гирлянды, % (20-100).
    pub garland_bright: u32,
    /// Размер лампочек гирлянды, % (60-160).
    pub garland_size: u32,
    /// Шаг между лампочками, px (24-72).
    pub garland_step: u32,
    /// Ёлка в углу новой вкладки.
    pub tree_on: bool,
    /// Стиль ёлки: real|simple.
    pub tree_style: String,
    /// Сторона: left|right.
    pub tree_pos: String,
    /// Размер ёлки, % (60-160).
    pub tree_size: u32,
    /// Количество игрушек (0-24).
    pub tree_toys: u32,
    /// Снег на ветвях.
    pub tree_snow: bool,
    /// Звезда на макушке.
    pub tree_star: bool,
    /// Подарки под ёлкой.
    pub tree_gifts: bool,
    /// Ветер для покачивания, 0-100.
    pub tree_wind: u32,
    /// Гирлянда на ёлке.
    pub tree_garland: bool,
    /// Палитра игрушек: warm|cold|multi.
    pub tree_colors: String,
    /// Строка «До Нового года» на новой вкладке.
    pub countdown_on: bool,
    /// Лёгкий иней по углам и на поле поиска (по умолчанию выключен).
    pub frost_on: bool,
    /// Праздничный салют 31 декабря (один раз, можно отключить).
    pub fireworks_on: bool,
    /// Снег ложится на поисковую строку и плитки новой вкладки.
    pub ntp_settle: bool,
    /// Синяя рамка поиска на новой вкладке (по умолчанию как в Chrome — без неё).
    pub ntp_search_ring: bool,
    /// Мягкое свечение.
    pub glow: bool,
    /// Плавные анимации интерфейса.
    pub anim: bool,
    /// Восстанавливать вкладки при запуске.
    pub restore_session: bool,
    /// Memory Saver: выгружать неактивные вкладки.
    pub memory_saver: bool,
    /// Режим Memory Saver: off|moderate|balanced|max|auto|custom.
    pub memory_saver_mode: String,
    /// Через сколько минут бездействия замораживать вкладку (TrySuspend).
    pub freeze_minutes: u32,
    /// Через сколько минут бездействия выгружать вкладку (закрыть контроллер).
    pub discard_minutes: u32,
    /// Порог свободной памяти системы, % — ниже него Авто начинает выгрузку.
    pub memory_pressure_pct: u32,
    /// Максимум одновременно активных (не выгруженных) вкладок, 0 — без ограничения.
    pub max_active_tabs: u32,
    /// Не замораживать и не выгружать закреплённые вкладки.
    pub keep_pinned: bool,
    /// Экономия энергии при работе от батареи / низком заряде.
    pub energy_saver: bool,
    /// Порог заряда батареи для экономии энергии, %.
    pub energy_threshold_pct: u32,
    /// Сайты, которые всегда активны (их вкладки не трогаем).
    pub ms_exceptions: Vec<String>,
    /// Сайты, которые выгружаются быстрее обычных.
    pub ms_fast: Vec<String>,
    /// Подсказка про Memory Saver больше не показывается.
    pub ms_tip_dismissed: bool,
    /// Показывать карточку вкладки при наведении.
    pub ms_hover_cards: bool,
    /// Поведение при сворачивании окна: instant | save | max.
    pub minimize_mode: String,
    /// Через сколько минут после сворачивания замораживать/выгружать вкладки.
    pub minimize_minutes: u32,
    /// Не замораживать вкладки со звуком, звонком или активной загрузкой.
    pub minimize_keep_media: bool,
    /// Показывать фон темы, пока возвращённая вкладка догружается.
    pub minimize_placeholder: bool,
    /// Останавливать частицы новой вкладки, пока открыты настройки.
    pub particles_pause_settings: bool,
    /// Снижать количество частиц автоматически при просадке FPS.
    pub particles_auto_optimize: bool,
    /// Отдельный цвет для новогодних частиц (не зависит от общего цвета).
    pub particles_newyear_color: String,
    /// Новогодние частицы на страницах (новая вкладка). По умолчанию выключено.
    pub particles_newyear_pages: bool,
    /// Новогодний снег в верхней строке интерфейса. По умолчанию выключено.
    pub particles_newyear_chrome: bool,
    /// Всего вкладок выгружено (накопительно, в профиле).
    pub ms_evicted_total: u64,
    /// Примерно освобождено памяти, МБ (накопительно, в профиле).
    pub ms_freed_total_mb: u64,
    /// Старое поле «простой до выгрузки», минут. Оставлено для совместимости;
    /// новые режимы используют freeze_minutes/discard_minutes.
    pub idle_minutes: u32,
    /// Левый лимит памяти браузера в МБ (0 — не ограничивать).
    pub ram_limit_mb: u32,
    /// Аппаратное ускорение (применяется после перезапуска).
    pub hw_accel: bool,
    /// Ограничивать фоновые процессы движка (после перезапуска).
    pub bg_limit: bool,
    /// Разрешения сайтов. По умолчанию всё запрещено.
    pub perm_notifications: bool,
    pub perm_geolocation: bool,
    pub perm_camera: bool,
    pub perm_microphone: bool,
    /// Музыка: открывать музыкальные сайты через прокси.
    pub proxy_on: bool,
    /// "socks5" или "http".
    pub proxy_kind: String,
    pub proxy_host: String,
    pub proxy_port: String,
    /// ORVYN SECURITY: главный выключатель защиты от рекламы и трекеров.
    pub protection_on: bool,
    /// ORVYN: блокировать рекламу на YouTube (отдельный выключатель).
    pub youtube_block_ads: bool,
    /// Автообновление правил блокировки раз в сутки.
    pub adblock_rules_auto_update: bool,
    /// Источник JSON-правил блокировки (пусто — только встроенные правила).
    pub adblock_rules_url: String,
    /// Предупреждать о подозрительных переходах (punycode, IP вместо домена).
    pub redirect_guard: bool,
    /// Придерживать опасные загрузки до подтверждения.
    pub download_guard: bool,
    /// Стиль загрузок: "panel" — боковая панель Firefox (как раньше),
    /// "bubble" - узкая всплывающая панель Chrome внизу окна.
    pub download_style: String,
    /// Разрешать сайту несколько скачиваний подряд. По умолчанию выключено:
    /// Chromium иначе отклоняет второй page-initiated download без запроса.
    pub allow_multi_downloads: bool,
    /// Показывать оценку JS-памяти по вкладкам в мониторе.
    pub tab_metrics: bool,
    /// Не создавать webview для фоновых вкладок, пока их не откроют.
    pub lazy_tabs: bool,
    /// ORVYN CLEAN: что чистить по кнопке и по расписанию.
    pub clean_history: bool,
    pub clean_cache: bool,
    pub clean_cookies: bool,
    /// Автоматическая очистка при запуске.
    pub auto_clean: bool,
    /// Интервал автоочистки в днях.
    pub auto_clean_days: u32,
    /// Предупреждать, если закрываешь окно с несколькими вкладками.
    pub close_warn: bool,
    /// ORVYN BACKUP: что включать в копию и как восстанавливать.
    pub backup_bookmarks: bool,
    pub backup_settings: bool,
    pub backup_history: bool,
    pub backup_session: bool,
    pub backup_spaces: bool,
    /// Включать в копию сохранённые наборы вкладок.
    pub backup_sets: bool,
    pub backup_replace: bool,
    /// ORVYN CUSTOMIZATION: внешний вид.
    pub accent: String,
    pub accent2: String,
    /// "rounded", "pill", "square".
    pub tab_shape: String,
    /// Радиус кнопок и карточек, 0–18.
    pub ui_radius: u32,
    /// "segoe", "system", "arial", "georgia", "consolas".
    pub ui_font: String,
    /// Прозрачность панелей и полос, 60–100.
    pub ui_opacity: u32,
    /// Размытие фона, 0–24.
    pub ui_blur: u32,
    /// "none", "aurora", "grid", "dots", "paper".
    pub wallpaper: String,
    /// Прятать панель инструментов (Ctrl+Shift+B).
    pub toolbar_hidden: bool,
    /// Боковая панель слева, а не справа.
    pub panel_left: bool,
    /// Отдельная строка адресной строки под кнопками.
    pub address_row: bool,
    /// Режим окна при запуске: "normal", "maximized", "fullscreen".
    pub window_mode: String,
    /// Показывать строку поиска на панели инструментов.
    pub toolbar_show_search: bool,
    /// Показывать кнопки управления на панели инструментов.
    pub toolbar_show_buttons: bool,
    /// Показывать иконку загрузок на панели инструментов.
    pub toolbar_show_downloads: bool,
    /// Статус профиля (отображается в меню профиля).
    pub profile_status: String,
    /// Статус синхронизации (отображается в меню профиля).
    pub sync_status: String,
    /// ORVYN WARP: подключать WARP при запуске ORVYN (только с согласия).
    pub warp_auto: bool,
    /// VPN-маршрут ORVYN: "off", "warp" или "tor". По умолчанию выключен.
    pub vpn_route: String,
    /// Страна выхода Tor (двухбуквенный код) или пусто — любая.
    pub vpn_country: String,
    /// Путь к tor.exe. Пусто — искать в стандартных местах.
    pub vpn_tor_path: String,
    /// Свой SOCKS5-прокси для VPN-маршрута.
    pub vpn_proxy_host: String,
    pub vpn_proxy_port: String,
    /// Язык, на который переводить страницы (код Google Translate).
    pub translate_lang: String,
    /// ORVYN AI включён.
    pub ai_on: bool,
    /// Сохранять историю диалога в store.json.
    pub ai_save: bool,
    /// Свой OpenAI-совместимый endpoint. Пусто — бесплатный Pollinations.
    pub ai_endpoint: String,
    /// Ключ внешнего провайдера. Хранится локально, в открытом виде.
    pub ai_key: String,
    /// Модель внешнего провайдера.
    pub ai_model_custom: String,
    /// Жесты правой кнопкой мыши: назад/вперёд и прокрутка.
    pub mouse_gestures: bool,
    /// Пресет интерфейса: "orvyn" (по умолчанию, Chrome-подобный свой),
    /// "chrome" (точный Chrome), "firefox" (Proton) или "apple" (стекло и мягкие скругления).
    pub ui_style: String,
    /// Стиль поисковой строки на новой вкладке: chrome | orvyn | firefox.
    /// Независим от общего пресета интерфейса, чтобы строку можно было менять отдельно.
    pub newtab_search_style: String,
    /// Один раз переносим старый движок по умолчанию (DuckDuckGo) на Google.
    /// Пользовательский выбор после этого не перетирается.
    pub search_engine_migrated: bool,
    /// Показывать полосу закладок под панелью (по умолчанию выключено, как в Chrome).
    pub bookmarks_bar: bool,
    /// Папка общей синхронизации (пусто — синхронизация выключена).
    pub sync_folder: String,
    /// Предлагать сохранить пароль после входа.
    pub password_save_offer: bool,
    /// Показывать подсказки автозаполнения на формах входа.
    pub password_autofill: bool,
    /// Предлагать сгенерировать пароль при регистрации.
    pub password_generator: bool,
    /// Подставлять пароли в приватном окне (сами данные не сохраняются).
    pub password_private_fill: bool,
    /// Автоблокировка хранилища, минут (0 — не блокировать).
    pub password_autolock_min: u32,
    /// Проверка утечек по k-анонимности (по умолчанию выключена).
    pub password_breach_check: bool,
    /// Одноразовая подсказка «у сайта есть пароли».
    pub password_tip_shown: bool,
    /// Подставлять единственную запись при загрузке страницы (по умолчанию выкл).
    pub password_autofill_single: bool,
    /// Разрешать подстановку на поддомены сохранённого сайта (по умолчанию строго).
    pub password_subdomains: bool,
    /// Движок пользовательских скриптов включён глобально.
    pub userscripts_enabled: bool,
    /// Запускать скрипты в приватном окне (по умолчанию выключено).
    pub userscripts_private: bool,
    /// Передавать cookies браузера в GM_xmlhttpRequest (по умолчанию выкл).
    pub userscripts_cookies: bool,
    /// Одноразовая подсказка «у этого сайта N скриптов».
    pub userscripts_tip_shown: bool,
    /// Автообновление скриптов: ask | auto | off.
    pub userscripts_update_mode: String,
    /// Показывать скрипты Sleazy Fork в каталоге.
    pub userscripts_catalog_sleazy: bool,
    /// Лимит хранилища одного скрипта, МБ.
    pub userscripts_max_storage_mb: u32,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            search_engine: "google".to_string(),
            homepage: "orvyn://newtab".to_string(),
            theme: "dark".to_string(),
            snow: false,
            particles: true,
            particles_type: "stars".to_string(),
            particles_count: 60,
            particles_color: "auto".to_string(),
            particles_color_mode: "auto".to_string(),
            particles_scale: 100,
            particles_mixed: true,
            particles_speed: 100,
            particles_wind: 0,
            particles_dir: "auto".to_string(),
            particles_opacity: 100,
            particles_turbulence: 35,
            particles_gravity: 55,
            particles_layers: 4,
            particles_gusts: 35,
            particles_focus_dim: true,
            particles_pause_minimized: true,
            particles_pause_battery: true,
            // Зимний набор выключен вне сезона; даты — 1 декабря–14 января.
            winter_auto: true,
            winter_start: "12-01".to_string(),
            winter_end: "01-14".to_string(),
            winter_on: false,
            decor_settle: true,
            snow_drag: true,
            decor_thickness: 3,
            decor_melt: 20,
            plow_on: false,
            plow_interval: 300,
            plow_speed: 55,
            plow_size: 100,
            plow_color: "auto".to_string(),
            garland_mode: "warm".to_string(),
            garland_shape: "classic".to_string(),
            garland_anim: "steady".to_string(),
            garland_bright: 55,
            garland_size: 100,
            garland_step: 48,
            tree_on: true,
            tree_style: "real".to_string(),
            tree_pos: "right".to_string(),
            tree_size: 100,
            tree_toys: 12,
            tree_snow: true,
            tree_star: true,
            tree_gifts: true,
            tree_wind: 35,
            tree_garland: true,
            tree_colors: "multi".to_string(),
            countdown_on: true,
            frost_on: false,
            fireworks_on: true,
            ntp_settle: true,
            ntp_search_ring: false,
            glow: true,
            anim: true,
            restore_session: true,
            memory_saver: true,
            memory_saver_mode: "balanced".to_string(),
            freeze_minutes: 5,
            discard_minutes: 30,
            memory_pressure_pct: 12,
            max_active_tabs: 0,
            keep_pinned: true,
            energy_saver: true,
            energy_threshold_pct: 20,
            ms_exceptions: Vec::new(),
            ms_fast: Vec::new(),
            ms_tip_dismissed: false,
            ms_hover_cards: true,
            minimize_mode: "instant".to_string(),
            minimize_minutes: 5,
            minimize_keep_media: true,
            minimize_placeholder: true,
            particles_pause_settings: false,
            particles_auto_optimize: false,
            particles_newyear_color: "#ff5f6d".to_string(),
            particles_newyear_pages: false,
            particles_newyear_chrome: false,
            ms_evicted_total: 0,
            ms_freed_total_mb: 0,
            idle_minutes: 30,
            ram_limit_mb: 2048,
            hw_accel: true,
            bg_limit: false,
            perm_notifications: false,
            perm_geolocation: false,
            perm_camera: false,
            perm_microphone: false,
            proxy_on: false,
            proxy_kind: "socks5".to_string(),
            proxy_host: String::new(),
            proxy_port: String::new(),
            protection_on: true,
            youtube_block_ads: true,
            adblock_rules_auto_update: true,
            adblock_rules_url:
                "https://raw.githubusercontent.com/pes74099-svg/ORVYN/main/rustbrowser/assets/adblock-rules.json"
                    .to_string(),
            redirect_guard: true,
            download_guard: true,
            download_style: "panel".to_string(),
            allow_multi_downloads: false,
            tab_metrics: true,
            lazy_tabs: true,
            clean_history: false,
            clean_cache: true,
            clean_cookies: false,
            auto_clean: false,
            auto_clean_days: 7,
            close_warn: true,
            backup_bookmarks: true,
            backup_settings: true,
            backup_history: true,
            backup_session: true,
            backup_spaces: true,
            backup_sets: true,
            backup_replace: false,
            accent: "#4fd1ff".to_string(),
            accent2: "#8b7cff".to_string(),
            tab_shape: "rounded".to_string(),
            ui_radius: 10,
            ui_font: "segoe".to_string(),
            ui_opacity: 100,
            ui_blur: 0,
            wallpaper: "none".to_string(),
            toolbar_hidden: false,
            panel_left: false,
            address_row: false,
            window_mode: "normal".to_string(),
            toolbar_show_search: true,
            toolbar_show_buttons: true,
            toolbar_show_downloads: true,
            profile_status: "Активен".to_string(),
            sync_status: "Отключена".to_string(),
            warp_auto: false,
            vpn_route: "off".to_string(),
            vpn_country: String::new(),
            vpn_tor_path: String::new(),
            vpn_proxy_host: String::new(),
            vpn_proxy_port: String::new(),
            translate_lang: "ru".to_string(),
            ai_on: true,
            ai_save: true,
            ai_endpoint: String::new(),
            ai_key: String::new(),
            ai_model_custom: String::new(),
            mouse_gestures: true,
            ui_style: "chrome".to_string(),
            newtab_search_style: "chrome".to_string(),
            search_engine_migrated: true,
            bookmarks_bar: true,
            sync_folder: String::new(),
            password_save_offer: true,
            password_autofill: true,
            password_generator: true,
            password_private_fill: false,
            password_autolock_min: 10,
            password_breach_check: false,
            password_tip_shown: false,
            password_autofill_single: false,
            password_subdomains: false,
            userscripts_enabled: true,
            userscripts_private: false,
            userscripts_cookies: false,
            userscripts_tip_shown: false,
            userscripts_update_mode: "ask".to_string(),
            userscripts_catalog_sleazy: false,
            userscripts_max_storage_mb: 10,
        }
    }
}

impl Settings {
    /// Приводит оформление к безопасным значениям после импорта/старой копии.
    pub fn sanitize_appearance(&mut self) {
        fn hex(s: &str, fallback: &str) -> String {
            let t = s.trim();
            if t.len() == 7 && t.starts_with('#') && t[1..].chars().all(|c| c.is_ascii_hexdigit()) {
                t.to_ascii_lowercase()
            } else {
                fallback.to_string()
            }
        }
        self.theme = match self.theme.as_str() {
            "light" => "light".into(),
            "amoled" => "amoled".into(),
            _ => "dark".into(),
        };
        self.accent = hex(&self.accent, "#4fd1ff");
        self.accent2 = hex(&self.accent2, "#8b7cff");
        if !matches!(self.tab_shape.as_str(), "rounded" | "pill" | "square") {
            self.tab_shape = "rounded".to_string();
        }
        self.ui_radius = self.ui_radius.min(18);
        if !matches!(
            self.ui_font.as_str(),
            "segoe" | "system" | "arial" | "georgia" | "consolas"
        ) {
            self.ui_font = "segoe".to_string();
        }
        if !matches!(
            self.ui_style.as_str(),
            "orvyn" | "chrome" | "firefox" | "apple" | "helium"
        ) {
            // Chrome — основной пресет по умолчанию (согласовано с Settings::default).
            self.ui_style = "chrome".to_string();
        }
        if !matches!(self.newtab_search_style.as_str(), "orvyn" | "chrome" | "firefox") {
            self.newtab_search_style = "chrome".to_string();
        }
        if !matches!(self.download_style.as_str(), "panel" | "bubble") {
            // Старый профиль и бэкап без поля сохраняют прежнее поведение — панель.
            self.download_style = "panel".to_string();
        }
        self.ui_opacity = self.ui_opacity.clamp(60, 100);
        self.ui_blur = self.ui_blur.min(24);
        if !matches!(
            self.particles_type.as_str(),
            "stars" | "snow" | "leaves" | "sakura" | "rain" | "firefly" | "sparks"
                | "bubbles" | "confetti" | "dust" | "newyear"
        ) {
            self.particles_type = "stars".to_string();
        }
        // 0 в старых файлах — это «не задано», а не «выключить»: тип уже выбран.
        if !(10..=5000).contains(&self.particles_count) {
            self.particles_count = 60;
        }
        let nycol = self.particles_newyear_color.trim().to_ascii_lowercase();
        self.particles_newyear_color = if nycol.len() == 7
            && nycol.starts_with('#')
            && nycol[1..].chars().all(|c| c.is_ascii_hexdigit())
        {
            nycol
        } else {
            "#ff5f6d".to_string()
        };
        self.particles_scale = self.particles_scale.clamp(40, 200);
        self.particles_speed = self.particles_speed.clamp(20, 200);
        self.particles_wind = self.particles_wind.clamp(-100, 100);
        self.particles_opacity = self.particles_opacity.clamp(20, 100);
        self.particles_turbulence = self.particles_turbulence.min(100);
        self.particles_gravity = self.particles_gravity.min(100);
        self.particles_layers = self.particles_layers.clamp(3, 4);
        self.particles_gusts = self.particles_gusts.min(100);
        // Зимние значения держим в безопасных пределах: даты — валидный MM-DD,
        // толщина не больше 6 px, иначе снег закрыл бы подписи вкладок.
        self.decor_thickness = self.decor_thickness.clamp(1, 6);
        self.decor_melt = self.decor_melt.min(100);
        self.plow_interval = self.plow_interval.clamp(20, 600);
        self.plow_speed = self.plow_speed.clamp(30, 200);
        self.plow_size = self.plow_size.clamp(60, 140);
        self.garland_bright = self.garland_bright.clamp(20, 100);
        self.garland_size = self.garland_size.clamp(60, 160);
        self.garland_step = self.garland_step.clamp(24, 72);
        if !matches!(self.garland_mode.as_str(), "off" | "warm" | "cold" | "multi") {
            self.garland_mode = "warm".to_string();
        }
        if !matches!(self.garland_shape.as_str(), "classic" | "star" | "candle" | "snowflake" | "ball") {
            self.garland_shape = "classic".to_string();
        }
        if !matches!(self.garland_anim.as_str(), "steady" | "blink" | "chase" | "fade" | "random") {
            self.garland_anim = "steady".to_string();
        }
        self.tree_size = self.tree_size.clamp(60, 160);
        self.tree_toys = self.tree_toys.min(24);
        self.tree_wind = self.tree_wind.min(100);
        if !matches!(self.tree_pos.as_str(), "left" | "right") {
            self.tree_pos = "right".to_string();
        }
        if !matches!(self.tree_style.as_str(), "real" | "simple") {
            self.tree_style = "real".to_string();
        }
        if !matches!(self.tree_colors.as_str(), "warm" | "cold" | "multi") {
            self.tree_colors = "multi".to_string();
        }
        if parse_md(&self.winter_start).is_none() {
            self.winter_start = "12-01".to_string();
        }
        if parse_md(&self.winter_end).is_none() {
            self.winter_end = "01-14".to_string();
        }
        let plow = self.plow_color.trim().to_ascii_lowercase();
        self.plow_color = if plow == "auto"
            || (plow.len() == 7
                && plow.starts_with('#')
                && plow[1..].chars().all(|c| c.is_ascii_hexdigit()))
        {
            plow
        } else {
            "auto".to_string()
        };
        if !matches!(self.particles_dir.as_str(), "auto" | "down" | "up") {
            self.particles_dir = "auto".to_string();
        }
        if !matches!(
            self.particles_color_mode.as_str(),
            "auto" | "single" | "rainbow" | "theme"
        ) {
            self.particles_color_mode = "auto".to_string();
        }
        let pcol = self.particles_color.trim().to_ascii_lowercase();
        self.particles_color = if pcol == "auto"
            || (pcol.len() == 7
                && pcol.starts_with('#')
                && pcol[1..].chars().all(|c| c.is_ascii_hexdigit()))
        {
            pcol
        } else {
            "auto".to_string()
        };
        if !matches!(
            self.wallpaper.as_str(),
            "none" | "aurora" | "chrome" | "firefox" | "orvyn" | "solid" | "gradient" | "grid"
                | "dots" | "paper" | "soft" | "sunset" | "mountains" | "dunes" | "waves"
                | "forest" | "space" | "shapes"
        ) {
            self.wallpaper = "none".to_string();
        }
        if !matches!(
            self.userscripts_update_mode.as_str(),
            "ask" | "auto" | "off"
        ) {
            self.userscripts_update_mode = "ask".to_string();
        }
        self.userscripts_max_storage_mb = self.userscripts_max_storage_mb.clamp(1, 50);
    }

    /// Разбирает настройки прокси в (`socks5`|`http`, хост, порт).
    pub fn proxy_parts(&self) -> Option<(String, String, String)> {
        let host = self.proxy_host.trim();
        let port: u16 = self.proxy_port.trim().parse().ok()?;
        if host.is_empty()
            || port == 0
            || host.len() > 255
            || host.chars().any(char::is_whitespace)
            || host.contains('/')
        {
            return None;
        }
        let kind = if self.proxy_kind.eq_ignore_ascii_case("http") {
            "http"
        } else {
            "socks5"
        };
        Some((kind.to_string(), host.to_string(), port.to_string()))
    }

    /// Готов ли прокси к работе (включён и адрес корректный).
    pub fn proxy_ready(&self) -> bool {
        self.proxy_on && self.proxy_parts().is_some()
    }

    pub fn light(&self) -> bool {
        self.theme == "light"
    }

    /// Приводит движок поиска к одному из трёх допустимых значений.
    pub fn engine(&self) -> &str {
        match self.search_engine.as_str() {
            "google" => "google",
            "own" => "own",
            _ => "ddg",
        }
    }
}

/// Приводит введённый стартовый адрес к виду, который понимает браузер.
pub fn normalize_home(raw: &str) -> String {
    let t = raw.trim();
    if t.is_empty() {
        return "orvyn://newtab".to_string();
    }
    if t.starts_with("orvyn://") || t.starts_with("http://") || t.starts_with("https://")
        || t.starts_with("file://")
    {
        return t.to_string();
    }
    if t.contains(char::is_whitespace) || !t.contains('.') {
        return "orvyn://newtab".to_string();
    }
    format!("https://{t}")
}

/// Отдельное правило защиты для сайта. Храним только исключения из общего правила.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct SiteRule {
    pub host: String,
    pub protection: bool,
    /// Блокировать рекламу YouTube на этом сайте (для youtube.com и его хостов).
    #[serde(default = "default_true")]
    pub youtube: bool,
    /// Биты разрешений для сайта (1 уведомления, 2 гео, 4 камера, 8 микрофон).
    /// `None` — использовать общие настройки.
    pub perms: Option<u8>,
}

fn default_true() -> bool {
    true
}

impl Default for SiteRule {
    fn default() -> Self {
        Self {
            host: String::new(),
            protection: true,
            youtube: true,
            perms: None,
        }
    }
}

/// Отдельное рабочее пространство: свой набор вкладок.
#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct Workspace {
    pub id: u64,
    pub name: String,
    /// "star", "work", "study", "game", "home", "globe".
    pub icon: String,
    pub tabs: Vec<SessionTab>,
    pub active: usize,
}

/// Сохранённый набор вкладок: открывается поверх текущих, без смены пространства.
#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct SavedSet {
    pub name: String,
    pub tabs: Vec<SessionTab>,
    pub created: u64,
}

/// Сохранённый образец оформления.
#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct ThemeProfile {
    /// Версия формата профиля. 2 — с режимом AMOLED, старые файлы читаются.
    #[serde(default)]
    pub version: u32,
    pub name: String,
    pub theme: String,
    pub accent: String,
    pub accent2: String,
    pub tab_shape: String,
    pub ui_radius: u32,
    pub ui_font: String,
    pub ui_opacity: u32,
    pub ui_blur: u32,
    pub wallpaper: String,
}

impl Default for ThemeProfile {
    fn default() -> Self {
        Self {
            version: 2,
            name: String::new(),
            theme: "light".to_string(),
            accent: "#4fd1ff".to_string(),
            accent2: "#8b7cff".to_string(),
            tab_shape: "rounded".to_string(),
            ui_radius: 10,
            ui_font: "segoe".to_string(),
            ui_opacity: 100,
            ui_blur: 0,
            wallpaper: "none".to_string(),
        }
    }
}

/// Готовые пресеты оформления: ID для интерфейса, имя для подписи.
pub const THEME_PRESETS: &[(&str, &str)] = &[
    ("dark-minimal", "Dark Minimal"),
    ("light-minimal", "Light Minimal"),
    ("cyberpunk", "Cyberpunk"),
    ("gaming", "Gaming"),
    ("glass", "Glass"),
    ("amoled", "AMOLED"),
    ("colorful", "Colorful"),
    ("maximal", "Maximal"),
    ("classic", "Classic"),
    ("custom", "Custom"),
];

/// Проверяет цвет вида `#rrggbb`, иначе возвращает запасной.
fn hex_color(s: &str, fallback: &str) -> String {
    let t = s.trim();
    if t.len() == 7 && t.starts_with('#') && t[1..].chars().all(|c| c.is_ascii_hexdigit()) {
        t.to_ascii_lowercase()
    } else {
        fallback.to_string()
    }
}

/// Приводит импортированный профиль к допустимым значениям.
///
/// Старые файлы без `version` читаются как v1 и получают актуальную версию.
pub fn normalize_theme(p: &mut ThemeProfile) {
    p.version = 2;
    p.theme = match p.theme.as_str() {
        "light" => "light".to_string(),
        "amoled" => "amoled".to_string(),
        _ => "dark".to_string(),
    };
    p.accent = hex_color(&p.accent, "#4fd1ff");
    p.accent2 = hex_color(&p.accent2, "#8b7cff");
    if !matches!(p.tab_shape.as_str(), "rounded" | "pill" | "square") {
        p.tab_shape = "rounded".to_string();
    }
    p.ui_radius = p.ui_radius.min(18);
    if !matches!(
        p.ui_font.as_str(),
        "segoe" | "system" | "arial" | "georgia" | "consolas"
    ) {
        p.ui_font = "segoe".to_string();
    }
    p.ui_opacity = p.ui_opacity.clamp(60, 100);
    p.ui_blur = p.ui_blur.min(24);
    if !matches!(
        p.wallpaper.as_str(),
        "none" | "aurora" | "chrome" | "firefox" | "orvyn" | "solid" | "gradient" | "grid"
            | "dots" | "paper" | "soft" | "sunset" | "mountains" | "dunes" | "waves"
            | "forest" | "space" | "shapes"
    ) {
        p.wallpaper = "none".to_string();
    }
    p.name = p.name.trim().chars().take(40).collect();
}

/// Готовый профиль оформления. Значения проходят ту же проверку, что и импорт тем.
pub fn theme_preset(id: &str) -> Option<ThemeProfile> {
    #[allow(clippy::too_many_arguments)]
    fn make(
        name: &str,
        theme: &str,
        accent: &str,
        accent2: &str,
        shape: &str,
        radius: u32,
        font: &str,
        opacity: u32,
        blur: u32,
        wallpaper: &str,
    ) -> ThemeProfile {
        ThemeProfile {
            version: 2,
            name: name.to_string(),
            theme: theme.to_string(),
            accent: accent.to_string(),
            accent2: accent2.to_string(),
            tab_shape: shape.to_string(),
            ui_radius: radius,
            ui_font: font.to_string(),
            ui_opacity: opacity,
            ui_blur: blur,
            wallpaper: wallpaper.to_string(),
        }
    }
    Some(match id {
        "dark-minimal" => make(
            "Dark Minimal", "dark", "#8ab4f8", "#5f6368", "square", 4, "segoe", 100, 0, "none",
        ),
        "light-minimal" => make(
            "Light Minimal", "light", "#0b57d0", "#5f6368", "square", 4, "segoe", 100, 0, "none",
        ),
        "cyberpunk" => make(
            "Cyberpunk", "dark", "#00f0ff", "#ff00a8", "rounded", 8, "consolas", 100, 0, "grid",
        ),
        "gaming" => make(
            "Gaming", "dark", "#ff4655", "#7c4dff", "rounded", 10, "segoe", 100, 6, "aurora",
        ),
        "glass" => make(
            "Glass", "dark", "#9ad8ff", "#b39dff", "pill", 14, "segoe", 86, 20, "aurora",
        ),
        "amoled" => make(
            "AMOLED", "amoled", "#00e5a0", "#00b0ff", "square", 2, "segoe", 100, 0, "none",
        ),
        "colorful" => make(
            "Colorful", "light", "#ff5c8a", "#7c4dff", "pill", 16, "georgia", 100, 0, "dots",
        ),
        "maximal" => make(
            "Maximal", "dark", "#ffd166", "#ff6b81", "rounded", 18, "georgia", 95, 12, "paper",
        ),
        "classic" => make(
            "Classic", "light", "#0e8fce", "#6a5cff", "rounded", 10, "segoe", 100, 0, "none",
        ),
        "custom" => make(
            "Custom", "dark", "#4fd1ff", "#8b7cff", "rounded", 10, "segoe", 100, 0, "none",
        ),
        _ => return None,
    })
}

/// Локальная дата через Win32: без внешних крейтов и без UTC-сдвига.
#[repr(C)]
struct WinSystemTime {
    year: u16,
    month: u16,
    day_of_week: u16,
    day: u16,
    hour: u16,
    minute: u16,
    second: u16,
    millis: u16,
}

#[link(name = "kernel32")]
extern "system" {
    fn GetLocalTime(st: *mut WinSystemTime);
}

/// Месяц и день по локальным часам Windows. Нужны автосезону и салюту.
pub fn local_month_day() -> (u32, u32) {
    let mut st = WinSystemTime {
        year: 0,
        month: 1,
        day_of_week: 0,
        day: 1,
        hour: 0,
        minute: 0,
        second: 0,
        millis: 0,
    };
    unsafe { GetLocalTime(&mut st) };
    (st.month as u32, st.day as u32)
}

/// Разбирает "MM-DD" в (месяц, день); невалидные даты отвергаются.
pub fn parse_md(s: &str) -> Option<(u32, u32)> {
    let t = s.trim();
    let (m, d) = t.split_once('-')?;
    let m: u32 = m.parse().ok()?;
    let d: u32 = d.parse().ok()?;
    let dim = match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => 29,
        _ => return None,
    };
    if d >= 1 && d <= dim {
        Some((m, d))
    } else {
        None
    }
}

/// Активен ли зимний набор: ручное включение или попадание в диапазон дат.
/// Диапазон может пересекать Новый год (по умолчанию 12-01…01-14).
pub fn winter_active(s: &Settings) -> bool {
    if s.winter_on {
        return true;
    }
    if !s.winter_auto {
        return false;
    }
    let (Some(a), Some(b)) = (parse_md(&s.winter_start), parse_md(&s.winter_end)) else {
        return false;
    };
    let today = local_month_day();
    if a <= b {
        today >= a && today <= b
    } else {
        today >= a || today <= b
    }
}

/// Готовые наборы «Частицы и украшения» (E).
///
/// Меняем только внешний вид: тема, обои, шрифт и остальные настройки
/// остаются. Пресет «custom» ничего не делает — это ручной режим.
pub fn apply_decor_preset(s: &mut Settings, id: &str) -> bool {
    // Общая база для всех пресетов с частицами: включаем частицы, снимаем
    // устаревший флаг snow и держим безопасные значения.
    fn base_particles(s: &mut Settings) {
        s.particles = true;
        s.snow = false;
        s.particles_color_mode = "auto".to_string();
        s.particles_color = "auto".to_string();
        s.particles_mixed = true;
        s.particles_focus_dim = true;
        s.particles_pause_minimized = true;
        s.particles_pause_battery = true;
        s.particles_auto_optimize = false;
    }
    // Зимние пресеты включают сезон вручную и возвращают авто-даты.
    fn winter_on(s: &mut Settings) {
        s.winter_auto = true;
        s.winter_on = true;
        s.winter_start = "12-01".to_string();
        s.winter_end = "01-14".to_string();
    }
    // Летние/осенние пресеты полностью убирают зимний слой.
    fn winter_off(s: &mut Settings) {
        s.winter_on = false;
        s.winter_auto = false;
        s.decor_settle = false;
        s.plow_on = false;
        s.garland_mode = "off".to_string();
        s.countdown_on = false;
        s.frost_on = false;
        s.fireworks_on = false;
        s.ntp_settle = false;
    }
    match id {
        "quiet-snow" => {
            base_particles(s);
            s.particles_type = "snow".to_string();
            s.particles_count = 120;
            s.particles_scale = 85;
            s.particles_speed = 60;
            s.particles_wind = 0;
            s.particles_dir = "down".to_string();
            s.particles_opacity = 90;
            s.particles_turbulence = 15;
            s.particles_gravity = 40;
            s.particles_layers = 3;
            s.particles_gusts = 10;
            winter_on(s);
            s.decor_settle = true;
            s.decor_thickness = 2;
            s.decor_melt = 12;
            s.plow_on = true;
            s.plow_interval = 120;
            s.plow_speed = 45;
            s.plow_size = 85;
            s.garland_mode = "off".to_string();
            s.countdown_on = true;
            s.frost_on = false;
            s.fireworks_on = true;
            s.ntp_settle = true;
            true
        }
        "blizzard" => {
            base_particles(s);
            s.particles_type = "snow".to_string();
            s.particles_count = 900;
            s.particles_scale = 95;
            s.particles_speed = 180;
            s.particles_wind = 55;
            s.particles_dir = "auto".to_string();
            s.particles_opacity = 85;
            s.particles_turbulence = 85;
            s.particles_gravity = 85;
            s.particles_layers = 4;
            s.particles_gusts = 80;
            winter_on(s);
            s.decor_settle = true;
            s.decor_thickness = 4;
            s.decor_melt = 6;
            s.plow_on = true;
            s.plow_interval = 45;
            s.plow_speed = 120;
            s.plow_size = 115;
            s.garland_mode = "off".to_string();
            s.countdown_on = true;
            s.frost_on = false;
            s.fireworks_on = true;
            s.ntp_settle = true;
            true
        }
        "newyear" => {
            base_particles(s);
            s.particles_type = "newyear".to_string();
            s.particles_newyear_pages = true;
            s.particles_newyear_chrome = false;
            s.particles_count = 180;
            s.particles_scale = 100;
            s.particles_speed = 90;
            s.particles_wind = 0;
            s.particles_dir = "auto".to_string();
            s.particles_opacity = 100;
            s.particles_turbulence = 35;
            s.particles_gravity = 45;
            s.particles_layers = 4;
            s.particles_gusts = 20;
            winter_on(s);
            s.decor_settle = true;
            s.decor_thickness = 3;
            s.decor_melt = 15;
            s.plow_on = true;
            s.plow_interval = 90;
            s.plow_speed = 55;
            s.plow_size = 100;
            s.garland_mode = "warm".to_string();
            s.garland_bright = 70;
            s.countdown_on = true;
            s.frost_on = false;
            s.fireworks_on = true;
            s.ntp_settle = true;
            true
        }
        "autumn" => {
            base_particles(s);
            s.particles_type = "leaves".to_string();
            s.particles_newyear_pages = false;
            s.particles_count = 80;
            s.particles_scale = 95;
            s.particles_speed = 65;
            s.particles_wind = -15;
            s.particles_dir = "auto".to_string();
            s.particles_opacity = 90;
            s.particles_turbulence = 55;
            s.particles_gravity = 30;
            s.particles_layers = 4;
            s.particles_gusts = 45;
            winter_off(s);
            true
        }
        "sakura" => {
            base_particles(s);
            s.particles_type = "petals".to_string();
            s.particles_newyear_pages = false;
            s.particles_count = 90;
            s.particles_scale = 85;
            s.particles_speed = 50;
            s.particles_wind = 10;
            s.particles_dir = "auto".to_string();
            s.particles_opacity = 85;
            s.particles_turbulence = 60;
            s.particles_gravity = 15;
            s.particles_layers = 4;
            s.particles_gusts = 30;
            winter_off(s);
            true
        }
        "fireflies" => {
            base_particles(s);
            s.particles_type = "firefly".to_string();
            s.particles_newyear_pages = false;
            s.particles_count = 60;
            s.particles_scale = 100;
            s.particles_speed = 45;
            s.particles_wind = 0;
            s.particles_dir = "auto".to_string();
            s.particles_opacity = 100;
            s.particles_turbulence = 30;
            s.particles_gravity = 0;
            s.particles_layers = 4;
            s.particles_gusts = 10;
            winter_off(s);
            true
        }
        _ => false,
    }
}

/// Разделы настроек для интерфейса: ID и подпись.
pub const SETTINGS_SECTIONS: &[(&str, &str)] = &[
    ("search", "Поиск и старт"),
    ("look", "Внешний вид"),
    ("memory", "Память и вкладки"),
    ("security", "Безопасность"),
    ("ads", "Реклама"),
    ("userscripts", "Скрипты и расширения"),
    ("privacy", "Приватность"),
    ("passwords", "Пароли"),
    ("ai", "ORVYN AI"),
    ("sites", "Сайты и система"),
    ("sync", "Синхронизация"),
    ("downloads", "Загрузки"),
    ("extra", "Прочее"),
];

/// Сбрасывает только один раздел настроек, остальные не трогает.
///
/// Нужен, когда человек поэкспериментировал с оформлением и хочет вернуть
/// только его, не теряя поиск, сейф и остальные настройки.
pub fn reset_section(s: &mut Settings, section: &str) -> bool {
    let d = Settings::default();
    match section {
        "search" => {
            s.search_engine = d.search_engine;
            s.search_engine_migrated = true;
            s.newtab_search_style = d.newtab_search_style;
            s.homepage = d.homepage;
        }
        "look" => {
            s.theme = d.theme;
            s.snow = d.snow;
            s.particles = d.particles;
            s.particles_type = d.particles_type;
            s.particles_count = d.particles_count;
            s.particles_color = d.particles_color;
            s.particles_color_mode = d.particles_color_mode;
            s.particles_scale = d.particles_scale;
            s.particles_mixed = d.particles_mixed;
            s.particles_speed = d.particles_speed;
            s.particles_wind = d.particles_wind;
            s.particles_dir = d.particles_dir;
            s.particles_opacity = d.particles_opacity;
            s.particles_turbulence = d.particles_turbulence;
            s.particles_gravity = d.particles_gravity;
            s.particles_layers = d.particles_layers;
            s.particles_gusts = d.particles_gusts;
            s.particles_focus_dim = d.particles_focus_dim;
            s.particles_pause_minimized = d.particles_pause_minimized;
            s.particles_pause_battery = d.particles_pause_battery;
            s.winter_auto = d.winter_auto;
            s.winter_start = d.winter_start.clone();
            s.winter_end = d.winter_end.clone();
            s.winter_on = d.winter_on;
            s.decor_settle = d.decor_settle;
            s.decor_thickness = d.decor_thickness;
            s.decor_melt = d.decor_melt;
            s.plow_on = d.plow_on;
            s.plow_interval = d.plow_interval;
            s.plow_speed = d.plow_speed;
            s.plow_size = d.plow_size;
            s.plow_color = d.plow_color.clone();
            s.garland_mode = d.garland_mode.clone();
            s.garland_shape = d.garland_shape.clone();
            s.garland_anim = d.garland_anim.clone();
            s.tree_on = d.tree_on;
            s.tree_style = d.tree_style.clone();
            s.tree_pos = d.tree_pos.clone();
            s.tree_size = d.tree_size;
            s.tree_toys = d.tree_toys;
            s.tree_snow = d.tree_snow;
            s.tree_star = d.tree_star;
            s.tree_gifts = d.tree_gifts;
            s.tree_wind = d.tree_wind;
            s.tree_garland = d.tree_garland;
            s.tree_colors = d.tree_colors.clone();
            s.garland_bright = d.garland_bright;
            s.garland_size = d.garland_size;
            s.garland_step = d.garland_step;
            s.countdown_on = d.countdown_on;
            s.frost_on = d.frost_on;
            s.fireworks_on = d.fireworks_on;
            s.ntp_settle = d.ntp_settle;
            s.ntp_search_ring = d.ntp_search_ring;
            s.particles_pause_settings = d.particles_pause_settings;
            s.particles_auto_optimize = d.particles_auto_optimize;
            s.particles_newyear_color = d.particles_newyear_color.clone();
            s.particles_newyear_pages = d.particles_newyear_pages;
            s.particles_newyear_chrome = d.particles_newyear_chrome;
            s.glow = d.glow;
            s.anim = d.anim;
            s.accent = d.accent;
            s.accent2 = d.accent2;
            s.tab_shape = d.tab_shape;
            s.ui_radius = d.ui_radius;
            s.ui_font = d.ui_font;
            s.ui_opacity = d.ui_opacity;
            s.ui_blur = d.ui_blur;
            s.wallpaper = d.wallpaper;
            s.toolbar_hidden = d.toolbar_hidden;
            s.panel_left = d.panel_left;
            s.address_row = d.address_row;
            s.window_mode = d.window_mode.clone();
            s.toolbar_show_search = d.toolbar_show_search;
            s.toolbar_show_buttons = d.toolbar_show_buttons;
            s.toolbar_show_downloads = d.toolbar_show_downloads;
            s.profile_status = d.profile_status.clone();
            s.sync_status = d.sync_status.clone();
            s.ui_style = d.ui_style;
            s.bookmarks_bar = d.bookmarks_bar;
            s.sync_folder = d.sync_folder;
        }
        "memory" => {
            s.restore_session = d.restore_session;
            s.memory_saver = d.memory_saver;
            s.memory_saver_mode = d.memory_saver_mode.clone();
            s.freeze_minutes = d.freeze_minutes;
            s.discard_minutes = d.discard_minutes;
            s.memory_pressure_pct = d.memory_pressure_pct;
            s.max_active_tabs = d.max_active_tabs;
            s.keep_pinned = d.keep_pinned;
            s.energy_saver = d.energy_saver;
            s.energy_threshold_pct = d.energy_threshold_pct;
            s.ms_exceptions = d.ms_exceptions.clone();
            s.ms_fast = d.ms_fast.clone();
            s.ms_tip_dismissed = d.ms_tip_dismissed;
            s.ms_hover_cards = d.ms_hover_cards;
            s.idle_minutes = d.idle_minutes;
            s.ram_limit_mb = d.ram_limit_mb;
            s.hw_accel = d.hw_accel;
            s.bg_limit = d.bg_limit;
            s.close_warn = d.close_warn;
            s.mouse_gestures = d.mouse_gestures;
        }
        "security" => {
            s.protection_on = d.protection_on;
            s.redirect_guard = d.redirect_guard;
            s.download_guard = d.download_guard;
            s.tab_metrics = d.tab_metrics;
            s.lazy_tabs = d.lazy_tabs;
        }
        "ads" => {
            s.youtube_block_ads = d.youtube_block_ads;
            s.adblock_rules_auto_update = d.adblock_rules_auto_update;
            s.adblock_rules_url = d.adblock_rules_url.clone();
        }
        "privacy" => {
            s.perm_notifications = d.perm_notifications;
            s.perm_geolocation = d.perm_geolocation;
            s.perm_camera = d.perm_camera;
            s.perm_microphone = d.perm_microphone;
            s.clean_history = d.clean_history;
            s.clean_cache = d.clean_cache;
            s.clean_cookies = d.clean_cookies;
            s.auto_clean = d.auto_clean;
            s.auto_clean_days = d.auto_clean_days;
            s.backup_bookmarks = d.backup_bookmarks;
            s.backup_settings = d.backup_settings;
            s.backup_history = d.backup_history;
            s.backup_session = d.backup_session;
            s.backup_spaces = d.backup_spaces;
            s.backup_sets = d.backup_sets;
            s.backup_replace = d.backup_replace;
        }
        "passwords" => {
            s.password_save_offer = d.password_save_offer;
            s.password_autofill = d.password_autofill;
            s.password_generator = d.password_generator;
            s.password_private_fill = d.password_private_fill;
            s.password_autolock_min = d.password_autolock_min;
            s.password_breach_check = d.password_breach_check;
            s.password_tip_shown = d.password_tip_shown;
            s.password_autofill_single = d.password_autofill_single;
            s.password_subdomains = d.password_subdomains;
        }
        "ai" => {
            s.ai_on = d.ai_on;
            s.ai_save = d.ai_save;
            s.ai_endpoint = d.ai_endpoint;
            s.ai_key = d.ai_key;
            s.ai_model_custom = d.ai_model_custom;
        }
        "sites" => {
            s.proxy_on = d.proxy_on;
            s.proxy_kind = d.proxy_kind;
            s.proxy_host = d.proxy_host;
            s.proxy_port = d.proxy_port;
            s.warp_auto = d.warp_auto;
            s.translate_lang = d.translate_lang;
        }
        // В «Прочем» только карточка разработчиков и общий сброс — сбрасывать нечего.
        "sync" => {
            s.sync_folder = d.sync_folder;
        }
        "userscripts" => {
            s.userscripts_enabled = d.userscripts_enabled;
            s.userscripts_private = d.userscripts_private;
            s.userscripts_cookies = d.userscripts_cookies;
            s.userscripts_tip_shown = d.userscripts_tip_shown;
            s.userscripts_update_mode = d.userscripts_update_mode;
            s.userscripts_catalog_sleazy = d.userscripts_catalog_sleazy;
            s.userscripts_max_storage_mb = d.userscripts_max_storage_mb;
        }
        "downloads" => {
            s.download_style = d.download_style.clone();
            s.allow_multi_downloads = false;
        }
        "extra" => {}
        _ => return false,
    }
    true
}

/// Быстрый сайт на новой вкладке.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Shortcut {
    pub title: String,
    pub url: String,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct Store {
    /// Версия схемы. 0 — старый файл без поля.
    pub version: u32,
    pub history: Vec<HistoryEntry>,
    pub bookmarks: Vec<Bookmark>,
    pub settings: Settings,
    pub session: Vec<SessionTab>,
    pub session_active: usize,
    /// Правила защиты по сайтам (только отличия от общего поведения).
    pub site_rules: Vec<SiteRule>,
    /// Когда последний раз работала автоочистка (секунды Unix, 0 — никогда).
    pub last_clean: u64,
    /// Рабочие пространства со своими наборами вкладок.
    pub workspaces: Vec<Workspace>,
    /// Какое пространство открыто сейчас (None — обычная сессия).
    pub workspace_active: Option<u64>,
    /// Сохранённые профили оформления.
    pub themes: Vec<ThemeProfile>,
    /// Сохранённые наборы вкладок (открываются поверх текущей сессии).
    pub saved_sets: Vec<SavedSet>,
    /// История ORVYN AI (если включено сохранение).
    pub ai_history: Vec<AiMessage>,
    /// Свои быстрые сайты на новой вкладке. Пусто — стандартный набор.
    pub shortcuts: Vec<Shortcut>,
    /// Цвета профилей, выбранные пользователем (id → #rrggbb).
    pub profile_colors: std::collections::HashMap<String, String>,
}

impl Default for Store {
    fn default() -> Self {
        Self {
            version: STORE_VERSION,
            history: Vec::new(),
            bookmarks: Vec::new(),
            settings: Settings::default(),
            session: Vec::new(),
            session_active: 0,
            site_rules: Vec::new(),
            last_clean: 0,
            workspaces: Vec::new(),
            workspace_active: None,
            themes: Vec::new(),
            saved_sets: Vec::new(),
            ai_history: Vec::new(),
            shortcuts: Vec::new(),
            profile_colors: std::collections::HashMap::new(),
        }
    }
}

impl Store {
    /// Включена ли защита для конкретного хоста с учётом мастер-выключателя.
    pub fn protection_for(&self, host: &str) -> bool {
        if !self.settings.protection_on {
            return false;
        }
        if host.is_empty() {
            return false;
        }
        self.site_rules
            .iter()
            .find(|r| r.host.eq_ignore_ascii_case(host))
            .map(|r| r.protection)
            .unwrap_or(true)
    }

    /// Запоминает исключение для сайта. `true` убирает исключение,
    /// если у правила нет других данных (разрешений).
    pub fn set_protection(&mut self, host: &str, on: bool) {
        let host = host.trim().trim_end_matches('.').to_ascii_lowercase();
        if host.is_empty() {
            return;
        }
        if let Some(rule) = self.site_rules.iter_mut().find(|r| r.host == host) {
            rule.protection = on;
            if on && rule.youtube && rule.perms.is_none() {
                self.site_rules.retain(|r| r.host != host);
            }
            return;
        }
        if !on {
            self.site_rules.push(SiteRule {
                host,
                protection: false,
                youtube: true,
                perms: None,
            });
        }
    }

    /// Включена ли блокировка рекламы YouTube для хоста.
    pub fn youtube_for(&self, host: &str) -> bool {
        if !self.settings.youtube_block_ads {
            return false;
        }
        if host.is_empty() {
            return false;
        }
        self.site_rules
            .iter()
            .find(|r| r.host.eq_ignore_ascii_case(host))
            .map(|r| r.youtube)
            .unwrap_or(true)
    }

    /// Запоминает исключение YouTube для сайта. `true` убирает исключение,
    /// если у правила нет других данных (защиты и разрешений).
    pub fn set_youtube(&mut self, host: &str, on: bool) {
        let host = host.trim().trim_end_matches('.').to_ascii_lowercase();
        if host.is_empty() {
            return;
        }
        if let Some(rule) = self.site_rules.iter_mut().find(|r| r.host == host) {
            rule.youtube = on;
            if on && rule.protection && rule.perms.is_none() {
                self.site_rules.retain(|r| r.host != host);
            }
            return;
        }
        if !on {
            self.site_rules.push(SiteRule {
                host,
                protection: true,
                youtube: false,
                perms: None,
            });
        }
    }

    /// Биты разрешений сайта: своё правило или общие настройки.
    pub fn perm_bits_for(&self, host: &str, global: u8) -> u8 {
        self.site_rules
            .iter()
            .find(|r| r.host.eq_ignore_ascii_case(host))
            .and_then(|r| r.perms)
            .unwrap_or(global)
    }

    /// Включает/выключает одно разрешение для сайта. `base` — общие биты,
    /// с которых начинается своё правило.
    pub fn set_site_perm(&mut self, host: &str, bit: u8, on: bool, base: u8) {
        let host = host.trim().trim_end_matches('.').to_ascii_lowercase();
        if host.is_empty() || bit == 0 {
            return;
        }
        let idx = self.site_rules.iter().position(|r| r.host == host);
        let current = idx
            .and_then(|i| self.site_rules[i].perms)
            .unwrap_or(base);
        let next = if on { current | bit } else { current & !bit };
        if let Some(i) = idx {
            self.site_rules[i].perms = Some(next);
        } else {
            self.site_rules.push(SiteRule {
                host,
                protection: true,
                youtube: true,
                perms: Some(next),
            });
        }
    }
}

pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Название группы вкладок: без лишних пробелов и не длиннее 24 символов.
pub fn clean_group(name: &str) -> String {
    name.trim().chars().take(24).collect()
}

/// Проверяет код языка Google Translate, чтобы он не сломал адрес.
pub fn clean_lang(code: &str) -> String {
    let t = code.trim();
    if (2..=12).contains(&t.len())
        && t.chars().all(|c| c.is_ascii_alphabetic() || c == '-')
    {
        t.to_string()
    } else {
        "ru".to_string()
    }
}

fn data_root() -> PathBuf {
    // ORVYN_DATA_DIR — альтернативный корень данных (аналог %APPDATA%) для
    // переносимых сборок и изолированных прогонов. Пустое значение игнорируем.
    if let Some(dir) = std::env::var_os("ORVYN_DATA_DIR") {
        let p = PathBuf::from(dir);
        if !p.as_os_str().is_empty() {
            return p;
        }
    }
    dirs::data_dir().unwrap_or_else(|| PathBuf::from("."))
}

fn copy_profile(src: &PathBuf, dst: &PathBuf) {
    if !src.exists() {
        return;
    }
    let _ = std::fs::create_dir_all(dst);
    for name in ["store.json", "vault.json", "userscripts"] {
        let from = src.join(name);
        let to = dst.join(name);
        if from.is_dir() {
            let _ = std::fs::create_dir_all(&to);
            if let Ok(rd) = std::fs::read_dir(&from) {
                for f in rd.flatten() {
                    let _ = std::fs::copy(f.path(), to.join(f.file_name()));
                }
            }
        } else if from.exists() && !to.exists() {
            let _ = std::fs::copy(&from, &to);
        }
    }
}

/// Запасной путь, если переименовать папку профиля не удалось.
fn copy_dir_all(src: &PathBuf, dst: &PathBuf) {
    let _ = std::fs::create_dir_all(dst);
    let Ok(rd) = std::fs::read_dir(src) else { return };
    for entry in rd.flatten() {
        let from = entry.path();
        let to = dst.join(entry.file_name());
        if from.is_dir() {
            copy_dir_all(&from, &to);
        } else {
            let _ = std::fs::copy(&from, &to);
        }
    }
}

/// Переносит старые внутренние адреса ORVYN на схему ORVYN.
fn migrate_url(url: &str) -> String {
    if let Some(rest) = url.strip_prefix("orbit://") {
        format!("orvyn://{rest}")
    } else if let Some(rest) = url.strip_prefix("orbit:") {
        format!("orvyn:{rest}")
    } else if let Some(rest) = url.strip_prefix("rustbrowser://") {
        format!("orvyn://{rest}")
    } else {
        url.to_string()
    }
}

fn migrate_tabs(tabs: &mut [SessionTab]) {
    for t in tabs {
        t.url = migrate_url(&t.url);
    }
}

fn base_dir() -> PathBuf {
    let root = data_root();
    let p = root.join("Orvyn");

    // Переносим весь профиль из ORVYN целиком: настройки, сейф, куки и сессии.
    if !p.exists() {
        let old = root.join("Orbit");
        if old.exists() {
            if std::fs::rename(&old, &p).is_err() {
                copy_dir_all(&old, &p);
            }
        } else {
            for legacy in ["Endervasya", "RustBrowser"] {
                let src = root.join(legacy);
                if src.exists() {
                    copy_profile(&src, &p);
                    break;
                }
            }
        }
    }

    let _ = std::fs::create_dir_all(&p);
    p
}

pub fn data_dir() -> PathBuf {
    // Гость: БД, сейф, загрузки, userscripts и логи — во временной папке.
    guest_dir().unwrap_or_else(base_dir)
}

/// Временная папка для копий чужих SQLite-баз при импорте.
/// Лежит в данных ORVYN, а не в системном %TEMP% на C:, и очищается импортёром.
pub fn import_temp_dir() -> PathBuf {
    let p = data_dir().join("tmp");
    let _ = std::fs::create_dir_all(&p);
    p
}

/// ID профиля по умолчанию: существующие данные в корне %APPDATA%\Orvyn
/// ничего не переносятся и не удаляются.
pub const DEFAULT_PROFILE_ID: &str = "default";
pub const DEFAULT_PROFILE_NAME: &str = "Профиль 1";

/// Гостевой профиль: данные живут во временной папке и удаляются при выходе.
/// ID зарезервирован и никогда не попадает в profiles/.
pub const GUEST_PROFILE_ID: &str = "guest";

/// Создаёт уникальную временную папку гостя.
pub fn create_guest_dir() -> PathBuf {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "orvyn-guest-{}-{stamp}",
        std::process::id()
    ));
    let _ = std::fs::create_dir_all(&dir);
    dir
}

/// Удаляет временную папку текущего гостя при штатном выходе.
/// WebView2 может ещё держать файлы, поэтому при неудаче запускается
/// одноразовый helper текущего exe: он дочистит папку после выхода процесса.
pub fn cleanup_guest() {
    static SPAWNED: std::sync::atomic::AtomicBool =
        std::sync::atomic::AtomicBool::new(false);
    let Some(dir) = guest_dir() else { return };
    let _ = std::fs::remove_dir_all(&dir);
    if !dir.exists() || SPAWNED.swap(true, std::sync::atomic::Ordering::Relaxed) {
        return;
    }
    if let Ok(exe) = std::env::current_exe() {
        let _ = std::process::Command::new(exe)
            .arg("--cleanup-guest")
            .arg(&dir)
            .spawn();
    }
}

/// Одноразовый режим очистки: ждёт, пока WebView2 отпустит файлы, и удаляет
/// только временную папку гостя. Произвольные пути не принимаются.
pub fn cleanup_guest_dir_when_free(raw: &str) {
    let path = PathBuf::from(raw);
    let (Ok(path), Ok(temp)) = (path.canonicalize(), std::env::temp_dir().canonicalize())
    else {
        return;
    };
    let is_guest_dir = path.parent() == Some(temp.as_path())
        && path
            .file_name()
            .and_then(|s| s.to_str())
            .map(|n| n.starts_with("orvyn-guest-"))
            .unwrap_or(false);
    if !is_guest_dir {
        return;
    }
    for _ in 0..50 {
        let _ = std::fs::remove_dir_all(&path);
        if !path.exists() {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
}

/// Подчищает папки гостя, оставшиеся после падения процесса.
/// Вызывать только после захвата мьютекса гостя: второй гость одновременно
/// не запускается, поэтому все чужие `orvyn-guest-*` — мусор.
pub fn cleanup_stale_guest_dirs() {
    let current = guest_dir();
    let Ok(entries) = std::fs::read_dir(std::env::temp_dir()) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        if !name.starts_with("orvyn-guest-") {
            continue;
        }
        if current.as_deref() == Some(path.as_path()) {
            continue;
        }
        if path.is_dir() {
            let _ = std::fs::remove_dir_all(&path);
        }
    }
}

/// Директория данных профиля.
/// Для профиля по умолчанию — корень %APPDATA%\Orvyn (существующие данные).
/// Для остальных — %APPDATA%\Orvyn\profiles\<id>.
/// Для гостя — временная папка, созданная при старте.
pub fn profile_dir(profile_id: &str) -> PathBuf {
    if profile_id == GUEST_PROFILE_ID {
        if let Some(dir) = guest_dir() {
            return dir;
        }
        // Гость без временной папки не должен писать в основной профиль.
        return std::env::temp_dir().join("orvyn-guest-unknown");
    }
    if profile_id == DEFAULT_PROFILE_ID {
        return base_dir();
    }
    // Последняя линия защиты от `..` и разделителей: main отбрасывает такие
    // id, но profile_dir вызывается и из внутренних путей (сессия, БД, сейф).
    // Без проверки `--profile ..\..\чужой_путь` уводил данные за пределы
    // %APPDATA%\Orvyn\profiles.
    if !valid_profile_slug(profile_id) {
        crate::logging::warn(&format!(
            "недопустимый id профиля {profile_id:?}: данные остаются в profiles/_invalid"
        ));
        return base_dir().join("profiles").join("_invalid");
    }
    base_dir().join("profiles").join(profile_id)
}

/// Путь к store.json профиля.
pub fn profile_store_path(profile_id: &str) -> PathBuf {
    profile_dir(profile_id).join("store.json")
}

/// Информация о профиле для меню профилей.
#[derive(Clone, Debug)]
pub struct ProfileInfo {
    pub id: String,
    pub name: String,
    pub color: String,
    pub is_default: bool,
}

/// Глобальные метаданные профилей: отображаемое имя и цвет аватара.
/// Лежат в `%APPDATA%\Orvyn\profiles.json`, а не в store.json, потому что
/// store.json у каждого профиля свой — иначе имя/цвет были бы видны только
/// из того профиля, где их задали.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ProfilesMeta {
    pub names: std::collections::HashMap<String, String>,
    pub colors: std::collections::HashMap<String, String>,
}

pub fn profiles_meta_path() -> PathBuf {
    base_dir().join("profiles.json")
}

pub fn valid_profile_color(c: &str) -> bool {
    c.len() == 7 && c.starts_with('#') && c[1..].chars().all(|x| x.is_ascii_hexdigit())
}

/// Допустимый ID профиля: только буквы/цифры/`_`/`-`. Защищает пути
/// `profiles/<id>` от `..` и разделителей, если команда пришла с ошибкой.
pub fn valid_profile_slug(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 60
        && id.chars().all(|x| x.is_ascii_alphanumeric() || x == '_' || x == '-')
}

fn normalize_profiles_meta(meta: &mut ProfilesMeta) {
    meta.names.retain(|id, name| {
        !id.is_empty()
            && id.len() <= 60
            && id.chars().all(|x| x.is_alphanumeric() || x == '_' || x == '-')
            && !name.trim().is_empty()
    });
    for name in meta.names.values_mut() {
        *name = name.trim().chars().take(40).collect();
    }
    meta.colors.retain(|id, c| {
        !id.is_empty()
            && id.len() <= 60
            && id.chars().all(|x| x.is_alphanumeric() || x == '_' || x == '-')
            && valid_profile_color(c)
    });
}

pub fn load_profiles_meta() -> ProfilesMeta {
    let mut meta = std::fs::read_to_string(profiles_meta_path())
        .ok()
        .and_then(|s| serde_json::from_str::<ProfilesMeta>(&s).ok())
        .unwrap_or_default();
    normalize_profiles_meta(&mut meta);
    meta
}

pub fn save_profiles_meta(meta: &ProfilesMeta) {
    let mut out = meta.clone();
    normalize_profiles_meta(&mut out);
    let Ok(json) = serde_json::to_string_pretty(&out) else { return };
    if let Some(parent) = profiles_meta_path().parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Err(e) = write_atomic(&profiles_meta_path(), json.as_bytes()) {
        crate::logging::warn(&format!("не удалось сохранить profiles.json: {e}"));
    }
}

/// Переносит старые цвета из store.json в глобальные метаданные.
/// Вызывается при старте; уже существующие записи не перезаписывает.
pub fn merge_profile_colors(seed: &std::collections::HashMap<String, String>) {
    if seed.is_empty() {
        return;
    }
    let mut meta = load_profiles_meta();
    let mut changed = false;
    for (id, color) in seed {
        if valid_profile_color(color) && !meta.colors.contains_key(id) {
            meta.colors.insert(id.clone(), color.clone());
            changed = true;
        }
    }
    if changed {
        save_profiles_meta(&meta);
    }
}

/// Имя профиля для интерфейса. Для профиля по умолчанию — «Профиль 1»,
/// для остальных — сохранённое имя либо id с пробелами вместо подчёркиваний.
pub fn profile_display_name(profile_id: &str) -> String {
    if profile_id == GUEST_PROFILE_ID {
        return "Гость".to_string();
    }
    let meta = load_profiles_meta();
    if let Some(name) = meta.names.get(profile_id) {
        return name.clone();
    }
    if profile_id == DEFAULT_PROFILE_ID {
        DEFAULT_PROFILE_NAME.to_string()
    } else {
        profile_id.replace('_', " ")
    }
}

/// Стабильный id из введённого имени: латиница/цифры, остальное — `_`.
/// Кириллица не попадает в имя папки, поэтому для неё используется `profile`.
pub fn profile_id_from_name(name: &str) -> String {
    let mut s = String::new();
    let mut last_us = false;
    for c in name.trim().chars() {
        if c.is_ascii_alphanumeric() {
            s.push(c.to_ascii_lowercase());
            last_us = false;
        } else if (c.is_whitespace() || c == '-' || c == '_') && !last_us {
            s.push('_');
            last_us = true;
        }
    }
    let s = s.trim_matches('_').to_string();
    if s.is_empty() {
        "profile".to_string()
    } else {
        s.chars().take(32).collect()
    }
}

/// Подбирает свободный id профиля, не трогая уже существующие папки.
pub fn unique_profile_id(base: &str) -> String {
    let base = if base.is_empty() { "profile" } else { base };
    let mut id = base.to_string();
    let mut n = 2;
    while id == DEFAULT_PROFILE_ID || id == GUEST_PROFILE_ID || profile_dir(&id).exists() {
        id = format!("{base}_{n}");
        n += 1;
        if n > 999 {
            break;
        }
    }
    id
}

/// Список всех профилей: профиль по умолчанию + профили из profiles/.
pub fn list_profiles() -> Vec<ProfileInfo> {
    let meta = load_profiles_meta();
    let mut out: Vec<ProfileInfo> = Vec::new();
    out.push(ProfileInfo {
        id: DEFAULT_PROFILE_ID.to_string(),
        name: meta
            .names
            .get(DEFAULT_PROFILE_ID)
            .cloned()
            .unwrap_or_else(|| DEFAULT_PROFILE_NAME.to_string()),
        color: meta
            .colors
            .get(DEFAULT_PROFILE_ID)
            .cloned()
            .unwrap_or_else(|| profile_color(DEFAULT_PROFILE_ID)),
        is_default: true,
    });
    let profiles_dir = base_dir().join("profiles");
    if let Ok(entries) = std::fs::read_dir(&profiles_dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                if let Some(id) = path.file_name().and_then(|s| s.to_str()) {
                    if id != DEFAULT_PROFILE_ID && id != GUEST_PROFILE_ID {
                        out.push(ProfileInfo {
                            id: id.to_string(),
                            name: meta
                                .names
                                .get(id)
                                .cloned()
                                .unwrap_or_else(|| id.replace('_', " ")),
                            color: meta
                                .colors
                                .get(id)
                                .cloned()
                                .unwrap_or_else(|| profile_color(id)),
                            is_default: false,
                        });
                    }
                }
            }
        }
    }
    // Профиль по умолчанию всегда первый, остальные — по имени.
    if out.len() > 2 {
        out[1..].sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    }
    out
}

/// Стабильный цвет профиля по его ID (хром-стиль: круг с буквой на цветном фоне).
pub fn profile_color(profile_id: &str) -> String {
    // Гость в Chrome — нейтральный серый, а не случайный цвет.
    if profile_id == GUEST_PROFILE_ID {
        return "#5f6368".to_string();
    }
    const COLORS: [&str; 8] = [
        "#4285f4", "#ea4335", "#fbbc05", "#34a853",
        "#46c06f", "#ab47bc", "#ff7043", "#29b6f6",
    ];
    let mut h: u32 = 0;
    for c in profile_id.chars() {
        h = h.wrapping_mul(31).wrapping_add(c as u32);
    }
    COLORS[(h % COLORS.len() as u32) as usize].to_string()
}

/// Первая буква профиля для аватара.
pub fn profile_initial(profile_id: &str) -> String {
    profile_display_name(profile_id)
        .chars()
        .next()
        .map(|c| c.to_uppercase().to_string())
        .unwrap_or_else(|| "?".to_string())
}

fn backup_path() -> PathBuf {
    let mut p = base_dir();
    p.push("store.backup.json");
    p
}

fn session_path() -> PathBuf {
    base_dir().join("session.json")
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
struct SessionFile {
    tabs: Vec<SessionTab>,
    active: usize,
}

/// Читает отдельный снимок сессии, если он есть.
pub fn read_session_file() -> Option<(Vec<SessionTab>, usize)> {
    let raw = std::fs::read_to_string(session_path()).ok()?;
    let mut file: SessionFile = match serde_json::from_str(&raw) {
        Ok(f) => f,
        Err(e) => {
            crate::logging::error(&format!("session.json повреждён: {e}"));
            return None;
        }
    };
    file.tabs.retain(|t| !t.url.is_empty());
    if file.tabs.is_empty() {
        return None;
    }
    let active = file.active.min(file.tabs.len().saturating_sub(1));
    Some((file.tabs, active))
}

/// Пишет снимок сессии отдельно от настроек: файл маленький и не тянет за собой историю.
pub fn write_session_file(tabs: &[SessionTab], active: usize) {
    let file = SessionFile {
        tabs: tabs.to_vec(),
        active,
    };
    let Ok(json) = serde_json::to_string(&file) else {
        return;
    };
    if let Err(e) = write_atomic(&session_path(), json.as_bytes()) {
        crate::logging::error(&format!("не удалось сохранить сессию: {e}"));
    }
}

fn write_atomic(path: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
    write_atomic_impl(path, bytes, true)
}

/// Атомарная запись без fsync: для данных, которые можно восстановить
/// (session.json). Не блокирует UI-поток на flush диска.
fn write_atomic_relaxed(path: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
    write_atomic_impl(path, bytes, false)
}

fn write_atomic_impl(path: &std::path::Path, bytes: &[u8], sync: bool) -> std::io::Result<()> {
    use std::io::Write;
    let tmp = path.with_extension("tmp");
    let result = (|| -> std::io::Result<()> {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(bytes)?;
        if sync {
            f.sync_all()?;
        } else {
            f.flush()?;
        }
        drop(f);
        std::fs::rename(&tmp, path)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

/// Путь к маркеру незавершённого запуска.
pub fn marker_path() -> PathBuf {
    base_dir().join("run.marker")
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct RunMarker {
    pub pid: u32,
    pub started: u64,
    pub version: String,
}

/// Ставит маркер запуска и возвращает маркер предыдущего запуска, если он остался.
/// Оставшийся маркер значит, что прошлый процесс не завершился штатно.
pub fn begin_run() -> Option<RunMarker> {
    begin_run_profile(&current_profile())
}

/// Убирает маркер при штатном выходе и стирает временные данные гостя.
/// При аварийном завершении папку подчистит следующий запуск гостя.
pub fn end_run() {
    end_run_profile(&current_profile());
    cleanup_guest();
}

fn read_store(path: &std::path::Path) -> Option<Store> {
    let raw = match std::fs::read_to_string(path) {
        Ok(s) => s,
        Err(e) => {
            if e.kind() != std::io::ErrorKind::NotFound {
                crate::logging::error(&format!("не прочитан {}: {e}", path.display()));
            }
            return None;
        }
    };
    match serde_json::from_str::<Store>(&raw) {
        Ok(s) => Some(s),
        Err(e) => {
            crate::logging::error(&format!("повреждён {}: {e}", path.display()));
            None
        }
    }
}

pub fn load() -> Store {
    load_profile(DEFAULT_PROFILE_ID)
}

fn load_from(p: &std::path::Path, b: &std::path::Path) -> Store {
    let store = match read_store(p) {
        Some(s) => {
            // Свежая копия на случай повреждения основного файла.
            if let Err(e) = std::fs::copy(p, b) {
                crate::logging::warn(&format!("не удалось обновить резервную копию: {e}"));
            }
            s
        }
        None => match read_store(b) {
            Some(s) => {
                crate::logging::warn("store.json не прочитан, восстановлен из store.backup.json");
                s
            }
            None => {
                if p.exists() || b.exists() {
                    crate::logging::error("хранилище не восстановлено, создан пустой профиль");
                }
                Store::default()
            }
        },
    };
    store
}

/// Приводит введённый сайт к хосту для списков Memory Saver.
pub fn clean_site(raw: &str) -> Option<String> {
    let t = raw.trim();
    if t.is_empty() {
        return None;
    }
    let h = crate::security::host_of(t)
        .or_else(|| crate::security::host_of(&format!("https://{t}")))
        .unwrap_or_default();
    let h = h.trim_end_matches('.').to_ascii_lowercase();
    if h.is_empty()
        || h.len() > 253
        || !h
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-' || c == ':' || c == '[' || c == ']')
    {
        return None;
    }
    Some(h)
}

/// Сайт в списке? Учитываем поддомены: example.com покрывает m.example.com.
pub fn site_list_matches(list: &[String], host: &str) -> bool {
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    list.iter().any(|x| {
        let x = x.trim_end_matches('.').to_ascii_lowercase();
        !x.is_empty() && (host == x || host.ends_with(&format!(".{x}")))
    })
}

fn normalize(store: &mut Store) {
    if store.version < STORE_VERSION {
        // v1 → v2: поле версии и общие миграции старых данных.
        // v2 → v3: правила защиты по сайтам.
        store.version = STORE_VERSION;
    }
    // Переименование ORVYN → ORVYN: старые внутренние адреса остаются рабочими.
    store.settings.homepage = migrate_url(&store.settings.homepage);
    for h in &mut store.history {
        h.url = migrate_url(&h.url);
    }
    for b in &mut store.bookmarks {
        b.url = migrate_url(&b.url);
    }
    migrate_tabs(&mut store.session);
    for w in &mut store.workspaces {
        migrate_tabs(&mut w.tabs);
    }
    for s in &mut store.saved_sets {
        migrate_tabs(&mut s.tabs);
    }
    store.site_rules.retain(|r| {
        !r.host.is_empty()
            && r.host.len() <= 255
            && !r.host.contains(char::is_whitespace)
            && !r.host.contains('/')
    });
    for r in &mut store.site_rules {
        r.host = r.host.trim_end_matches('.').to_ascii_lowercase();
        if let Some(b) = r.perms {
            r.perms = Some(b & 0x0f);
        }
    }
    store.site_rules.sort_by(|a, b| a.host.cmp(&b.host));
    store.site_rules.dedup_by(|a, b| a.host == b.host);
    store.workspaces.retain(|w| w.id > 0 && !w.name.trim().is_empty());
    for w in &mut store.workspaces {
        w.name = w.name.trim().chars().take(40).collect();
        if !matches!(w.icon.as_str(), "work" | "study" | "game" | "home" | "globe" | "star") {
            w.icon = "star".to_string();
        }
        w.tabs.retain(|t| !t.url.is_empty());
        for t in &mut w.tabs {
            t.group = clean_group(&t.group);
        }
    }
    if let Some(id) = store.workspace_active {
        if !store.workspaces.iter().any(|w| w.id == id) {
            store.workspace_active = None;
        }
    }
    store.settings.homepage = normalize_home(&store.settings.homepage);
    store.profile_colors.retain(|id, c| {
        let hex = c.len() == 7 && c.starts_with('#') && c[1..].chars().all(|x| x.is_ascii_hexdigit());
        let name = !id.is_empty()
            && id.len() <= 60
            && id.chars().all(|x| x.is_alphanumeric() || x == '_' || x == '-');
        hex && name
    });
    store.settings.window_mode = match store.settings.window_mode.as_str() {
        "maximized" => "maximized".to_string(),
        "fullscreen" => "fullscreen".to_string(),
        _ => "normal".to_string(),
    };
    if !matches!(store.settings.theme.as_str(), "light" | "dark" | "amoled") {
        store.settings.theme = "dark".to_string();
    }
    store.settings.idle_minutes = store.settings.idle_minutes.min(240);
    store.settings.memory_saver_mode = match store.settings.memory_saver_mode.as_str() {
        "off" | "moderate" | "balanced" | "max" | "auto" | "custom" => {
            store.settings.memory_saver_mode.clone()
        }
        _ => "balanced".to_string(),
    };
    if !store.settings.memory_saver {
        store.settings.memory_saver_mode = "off".to_string();
    } else if store.settings.memory_saver_mode == "off" {
        store.settings.memory_saver = false;
    }
    store.settings.freeze_minutes = match store.settings.freeze_minutes {
        0 => 1,
        n => n.min(1440),
    };
    store.settings.discard_minutes = match store.settings.discard_minutes {
        0 => store.settings.freeze_minutes.max(10),
        n => n.max(store.settings.freeze_minutes.max(1)).min(1440),
    };
    store.settings.memory_pressure_pct = store.settings.memory_pressure_pct.clamp(3, 50);
    store.settings.max_active_tabs = store.settings.max_active_tabs.min(200);
    store.settings.energy_threshold_pct = store.settings.energy_threshold_pct.clamp(5, 50);
    store.settings.minimize_mode = match store.settings.minimize_mode.as_str() {
        "save" => "save".to_string(),
        "max" => "max".to_string(),
        _ => "instant".to_string(),
    };
    store.settings.minimize_minutes = store.settings.minimize_minutes.clamp(1, 120);
    store.settings.password_autolock_min = store.settings.password_autolock_min.min(120);
    let clean_list = |list: &mut Vec<String>| {
        for x in list.iter_mut() {
            if let Some(h) = clean_site(&x.clone()) {
                *x = h;
            } else {
                x.clear();
            }
        }
        list.retain(|x| !x.is_empty());
        list.sort();
        list.dedup();
        list.truncate(200);
    };
    clean_list(&mut store.settings.ms_exceptions);
    clean_list(&mut store.settings.ms_fast);
    store.settings.ram_limit_mb = match store.settings.ram_limit_mb {
        0 => 0,
        n => n.clamp(256, 16384),
    };
    // Старый профиль мог хранить ddg как значение по умолчанию. Переносим его
    // на Google один раз; после этого выбор пользователя остаётся его выбором.
    if !store.settings.search_engine_migrated {
        if store.settings.search_engine == "ddg" {
            store.settings.search_engine = "google".to_string();
        }
        store.settings.search_engine_migrated = true;
    }
    store.settings.search_engine = store.settings.engine().to_string();
    store.settings.translate_lang = clean_lang(&store.settings.translate_lang);
    store.settings.adblock_rules_url = store.settings.adblock_rules_url.trim().to_string();
    if !store.settings.adblock_rules_url.is_empty()
        && !store.settings.adblock_rules_url.starts_with("https://")
        && !store.settings.adblock_rules_url.starts_with("http://")
    {
        store.settings.adblock_rules_url.clear();
    }
    store.settings.sanitize_appearance();
    store.themes.retain(|t| !t.name.trim().is_empty());
    for t in &mut store.themes {
        t.name = t.name.trim().chars().take(40).collect();
        let mut s = store.settings.clone();
        s.theme = t.theme.clone();
        s.accent = t.accent.clone();
        s.accent2 = t.accent2.clone();
        s.tab_shape = t.tab_shape.clone();
        s.ui_radius = t.ui_radius;
        s.ui_font = t.ui_font.clone();
        s.ui_opacity = t.ui_opacity;
        s.ui_blur = t.ui_blur;
        s.wallpaper = t.wallpaper.clone();
        s.sanitize_appearance();
        t.theme = s.theme;
        t.accent = s.accent;
        t.accent2 = s.accent2;
        t.tab_shape = s.tab_shape;
        t.ui_radius = s.ui_radius;
        t.ui_font = s.ui_font;
        t.ui_opacity = s.ui_opacity;
        t.ui_blur = s.ui_blur;
        t.wallpaper = s.wallpaper;
    }
    store.themes.sort_by(|a, b| a.name.cmp(&b.name));
    store.themes.dedup_by(|a, b| a.name.eq_ignore_ascii_case(&b.name));
    store.saved_sets.retain(|s| !s.name.trim().is_empty());
    for s in &mut store.saved_sets {
        s.name = s.name.trim().chars().take(40).collect();
        s.tabs.retain(|t| !t.url.is_empty());
        for t in &mut s.tabs {
            t.group = clean_group(&t.group);
        }
    }
    store
        .saved_sets
        .sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    store
        .saved_sets
        .dedup_by(|a, b| a.name.eq_ignore_ascii_case(&b.name));
    if store.saved_sets.len() > 100 {
        store.saved_sets.truncate(100);
    }
    store.session.retain(|t| !t.url.is_empty());
    for t in &mut store.session {
        t.group = clean_group(&t.group);
    }
    store.ai_history.retain(|m| {
        matches!(m.role.as_str(), "user" | "assistant") && !m.content.trim().is_empty()
    });
    for m in &mut store.ai_history {
        if m.content.chars().count() > 24_000 {
            m.content = m.content.chars().take(24_000).collect();
        }
    }
    if store.ai_history.len() > 40 {
        let cut = store.ai_history.len() - 40;
        store.ai_history.drain(0..cut);
    }
}

pub fn save(store: &Store) {
    save_profile(store, &current_profile())
}

/// Сохраняет store.json профиля (атомарная запись).
pub fn save_profile(store: &Store, profile_id: &str) {
    let p = profile_store_path(profile_id);
    // История и закладки живут в SQLite, сессия — в session.json.
    // В store.json остаются только настройки и небольшие списки.
    let mut out = store.clone();
    if crate::db::ready() {
        out.history.clear();
        out.bookmarks.clear();
    }
    out.session.clear();
    out.session_active = 0;
    let json = match serde_json::to_string_pretty(&out) {
        Ok(j) => j,
        Err(e) => {
            crate::logging::error(&format!("настройки не сериализованы: {e}"));
            return;
        }
    };
    // Содержимое не изменилось — не тратим fsync на перезапись того же файла.
    // Это экономит ~90 ms на каждом старте (write_atomic делает sync_all).
    if let Ok(old) = std::fs::read(&p) {
        if old == json.as_bytes() {
            return;
        }
    }
    if let Some(parent) = p.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Err(e) = write_atomic(&p, json.as_bytes()) {
        crate::logging::error(&format!("не удалось сохранить store.json профиля {profile_id}: {e}"));
        if let Err(e2) = std::fs::write(&p, &json) {
            crate::logging::error(&format!("прямая запись store.json профиля {profile_id} тоже не удалась: {e2}"));
        }
    }
}

/// Загружает Store профиля. Для профиля по умолчанию — существующие данные в корне.
pub fn load_profile(profile_id: &str) -> Store {
    let perf = std::env::var_os("ORVYN_PERF_TRACE").is_some();
    let t0 = std::time::Instant::now();
    let mut last = t0;
    macro_rules! perf_mark {
        ($name:expr) => {
            if perf {
                let now = std::time::Instant::now();
                crate::logging::info(&format!(
                    "perf store: {} {} ms",
                    $name,
                    now.duration_since(last).as_millis()
                ));
                last = now;
            }
        };
    }
    let p = profile_store_path(profile_id);
    let b = p.with_extension("json.bak");
    let mut store = match read_store(&p) {
        Some(s) => {
            if let Err(e) = std::fs::copy(&p, &b) {
                crate::logging::warn(&format!("не удалось обновить резервную копию профиля {profile_id}: {e}"));
            }
            s
        }
        None => match read_store(&b) {
            Some(s) => {
                crate::logging::warn(&format!("store.json профиля {profile_id} не прочитан, восстановлен из резервной копии"));
                s
            }
            None => Store::default(),
        },
    };
    normalize(&mut store);
    perf_mark!("read+normalize");
    crate::db::set_db_dir(profile_dir(profile_id));
    if let Err(e) = crate::db::init() {
        crate::logging::error(&format!("SQLite недоступна для профиля {profile_id}, работаю на JSON: {e}"));
    } else {
        perf_mark!("db init");
        match crate::db::import_from(&store) {
            Ok((h, b)) if h + b > 0 => crate::logging::info(&format!(
                "база профиля {profile_id} создана: импортировано истории {h}, закладок {b}"
            )),
            Ok(_) => {}
            Err(e) => crate::logging::error(&format!("импорт в базу профиля {profile_id}: {e}")),
        }
        perf_mark!("import");
        match crate::db::load_history(2000) {
            Ok(v) => store.history = v,
            Err(e) => crate::logging::error(&format!("история профиля {profile_id} не прочитана из базы: {e}")),
        }
        perf_mark!("history");
        match crate::db::load_bookmarks() {
            Ok(v) => store.bookmarks = v,
            Err(e) => crate::logging::error(&format!("закладки профиля {profile_id} не прочитаны из базы: {e}")),
        }
        perf_mark!("bookmarks");
        if crate::db::ready() {
            if let Ok((h, b)) = crate::db::counts() {
                crate::logging::info(&format!("база профиля {profile_id}: истории {h}, закладок {b}"));
            }
        }
        perf_mark!("counts");
    }
    match read_session_file_profile(profile_id) {
        Some((tabs, active)) => {
            store.session = tabs;
            store.session_active = active;
        }
        None => {
            if !store.session.is_empty() {
                write_session_file_profile(profile_id, &store.session, store.session_active);
            }
        }
    }
    perf_mark!("session");
    save_profile(&store, profile_id);
    perf_mark!("save");
    if perf {
        crate::logging::info(&format!(
            "perf store: total {} ms",
            t0.elapsed().as_millis()
        ));
    }
    store
}

/// Читает session.json профиля.
pub fn read_session_file_profile(profile_id: &str) -> Option<(Vec<SessionTab>, usize)> {
    let p = profile_dir(profile_id).join("session.json");
    let raw = std::fs::read_to_string(&p).ok()?;
    let mut file: SessionFile = match serde_json::from_str(&raw) {
        Ok(f) => f,
        Err(e) => {
            crate::logging::error(&format!("session.json профиля {profile_id} повреждён: {e}"));
            return None;
        }
    };
    file.tabs.retain(|t| !t.url.is_empty());
    if file.tabs.is_empty() {
        return None;
    }
    let active = file.active.min(file.tabs.len().saturating_sub(1));
    Some((tabs_to_session_tabs(file.tabs), active))
}

/// Пишет session.json профиля.
pub fn write_session_file_profile(profile_id: &str, tabs: &[SessionTab], active: usize) {
    let p = profile_dir(profile_id).join("session.json");
    let file = SessionFile {
        tabs: tabs.to_vec(),
        active,
    };
    let Ok(json) = serde_json::to_string(&file) else {
        return;
    };
    if let Some(parent) = p.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Err(e) = write_atomic_relaxed(&p, json.as_bytes()) {
        crate::logging::error(&format!("не удалось сохранить сессию профиля {profile_id}: {e}"));
    }
}

/// Маркер запуска профиля.
pub fn profile_marker_path(profile_id: &str) -> PathBuf {
    profile_dir(profile_id).join("run.marker")
}

/// Ставит маркер запуска профиля.
pub fn begin_run_profile(profile_id: &str) -> Option<crate::storage::RunMarker> {
    let p = profile_marker_path(profile_id);
    let previous = std::fs::read_to_string(&p)
        .ok()
        .and_then(|raw| serde_json::from_str::<RunMarker>(&raw).ok());
    let marker = RunMarker {
        pid: std::process::id(),
        started: now(),
        version: "1.2".to_string(),
    };
    if let Ok(json) = serde_json::to_string(&marker) {
        if let Some(parent) = p.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Err(e) = std::fs::write(&p, json) {
            crate::logging::warn(&format!("не удалось записать маркер запуска профиля {profile_id}: {e}"));
        }
    }
    previous
}

/// Убирает маркер профиля при штатном выходе.
pub fn end_run_profile(profile_id: &str) {
    let p = profile_marker_path(profile_id);
    if let Err(e) = std::fs::remove_file(&p) {
        if e.kind() != std::io::ErrorKind::NotFound {
            crate::logging::warn(&format!("не удалось удалить маркер запуска профиля {profile_id}: {e}"));
        }
    }
}

/// Превращает Vec<SessionTab> из JSON (старые поля) в текущий тип.
fn tabs_to_session_tabs(tabs: Vec<SessionTab>) -> Vec<SessionTab> {
    tabs
}

pub fn add_history(store: &mut Store, url: &str, title: &str) {
    if url.is_empty()
        || url.starts_with("about:")
        || url.starts_with("data:")
        || url.starts_with("blob:")
        || url.starts_with("orvyn://")
        || url.starts_with("orbit://")
        || url.starts_with("rustbrowser://")
        || url.starts_with("chrome-error:")
    {
        return;
    }
    if let Some(last) = store.history.last_mut() {
        if last.url == url {
            if !title.is_empty() && last.title != title {
                last.title = title.to_string();
                crate::db::add_history(url, title, last.ts);
                save(store);
            }
            return;
        }
    }
    let clean_title = if title.is_empty() || title == "Новая вкладка" {
        url.to_string()
    } else {
        title.to_string()
    };
    let ts = now();
    crate::db::add_history(url, &clean_title, ts);
    store.history.push(HistoryEntry {
        url: url.to_string(),
        title: clean_title,
        ts,
    });
    if store.history.len() > 2000 {
        let cut = store.history.len() - 2000;
        store.history.drain(0..cut);
    }
    save(store);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_v1() {
        let s = Settings::default();
        assert_eq!(s.engine(), "google");
        assert_eq!(s.newtab_search_style, "chrome");
        assert_eq!(s.theme, "dark");
        assert!(s.restore_session);
        assert!(s.memory_saver);
        assert!(!s.perm_camera);
        assert!(s.protection_on);
        assert!(s.redirect_guard);
        assert!(s.download_guard);
        assert_eq!(s.download_style, "panel");
        assert!(!s.allow_multi_downloads);
    }

    #[test]
    fn ui_style_keeps_firefox_and_drops_garbage() {
        let mut s = Settings::default();
        s.ui_style = "firefox".into();
        s.sanitize_appearance();
        assert_eq!(s.ui_style, "firefox");

        let mut s = Settings::default();
        s.ui_style = "orvyn".into();
        s.sanitize_appearance();
        assert_eq!(s.ui_style, "orvyn");

        // Apple — такой же полноценный пресет, сохранённый выбор не сбрасывается.
        let mut s = Settings::default();
        s.ui_style = "apple".into();
        s.sanitize_appearance();
        assert_eq!(s.ui_style, "apple");

        let mut s = Settings::default();
        s.ui_style = "helium".into();
        s.sanitize_appearance();
        assert_eq!(s.ui_style, "helium");

        let mut s = Settings::default();
        s.ui_style = "netscape".into();
        s.sanitize_appearance();
        assert_eq!(s.ui_style, "chrome");

        let mut s = Settings::default();
        s.ui_style = "chrome".into();
        s.sanitize_appearance();
        assert_eq!(s.ui_style, "chrome");
    }

    #[test]
    fn download_style_keeps_bubble_and_defaults_to_panel() {
        let mut s = Settings::default();
        s.download_style = "bubble".into();
        s.sanitize_appearance();
        assert_eq!(s.download_style, "bubble");

        // Старый профиль без поля и мусор из бэкапа не ломают поведение.
        let mut s = Settings::default();
        s.download_style = String::new();
        s.sanitize_appearance();
        assert_eq!(s.download_style, "panel");

        let mut s = Settings::default();
        s.download_style = "chrome".into();
        s.sanitize_appearance();
        assert_eq!(s.download_style, "panel");
    }

    #[test]
    fn wallpaper_presets_are_kept_and_garbage_dropped() {
        for valid in [
            "none", "aurora", "chrome", "firefox", "orvyn", "solid", "gradient", "grid",
            "dots", "paper", "soft", "sunset", "mountains", "dunes", "waves", "forest",
            "space", "shapes",
        ] {
            let mut s = Settings::default();
            s.wallpaper = valid.to_string();
            s.sanitize_appearance();
            assert_eq!(s.wallpaper, valid);
        }
        let mut s = Settings::default();
        s.wallpaper = "ai-generated-unicorn".to_string();
        s.sanitize_appearance();
        assert_eq!(s.wallpaper, "none");
    }

    #[test]
    fn site_rules_default_on_and_exceptions_work() {
        let mut st = Store::default();
        assert!(st.protection_for("example.com"));
        st.set_protection("Example.COM", false);
        assert!(!st.protection_for("example.com"));
        assert_eq!(st.site_rules.len(), 1);
        st.set_protection("example.com", true);
        assert!(st.protection_for("example.com"));
        assert!(st.site_rules.is_empty());
        st.settings.protection_on = false;
        assert!(!st.protection_for("example.com"));
    }

    #[test]
    fn youtube_block_toggle_is_separate_from_protection() {
        let mut st = Store::default();
        assert!(st.settings.youtube_block_ads);
        assert!(st.youtube_for("www.youtube.com"));

        st.set_youtube("www.youtube.com", false);
        assert!(!st.youtube_for("www.youtube.com"));
        // Общая защита на сайте остаётся включённой.
        assert!(st.protection_for("www.youtube.com"));
        assert_eq!(st.site_rules.len(), 1);

        st.set_youtube("www.youtube.com", true);
        assert!(st.youtube_for("www.youtube.com"));
        assert!(st.site_rules.is_empty());

        // Главный выключатель YouTube отменяет блокировку на всех сайтах,
        // не стирая само правило сайта.
        st.set_youtube("music.youtube.com", false);
        st.settings.youtube_block_ads = false;
        assert!(!st.youtube_for("www.youtube.com"));
        assert!(!st.youtube_for("music.youtube.com"));
        st.settings.youtube_block_ads = true;
        assert!(st.youtube_for("www.youtube.com"));
        assert!(!st.youtube_for("music.youtube.com"));
    }

    #[test]
    fn old_store_without_youtube_fields_still_loads() {
        // Старый store.json без полей рекламы: serde(default) даёт включённые
        // правила и не теряет существующие исключения.
        let json = r#"{
            "version": 1,
            "settings": { "theme": "dark" },
            "site_rules": [{ "host": "example.com", "protection": false }]
        }"#;
        let st: Store = serde_json::from_str(json).expect("old store must load");
        assert!(st.settings.youtube_block_ads);
        assert!(st.settings.adblock_rules_auto_update);
        assert!(st.youtube_for("example.com"));
        assert!(!st.protection_for("example.com"));
    }

    #[test]
    fn site_permissions_override_global() {
        let mut st = Store::default();
        assert_eq!(st.perm_bits_for("example.com", 1), 1);
        st.set_site_perm("Example.com", 4, true, 1);
        assert_eq!(st.perm_bits_for("example.com", 1), 5);
        st.set_site_perm("example.com", 1, false, 1);
        assert_eq!(st.perm_bits_for("example.com", 1), 4);
        // Выключение защиты не должно стирать разрешения сайта.
        st.set_protection("example.com", false);
        st.set_protection("example.com", true);
        assert_eq!(st.perm_bits_for("example.com", 0), 4);
        assert_eq!(st.site_rules.len(), 1);
    }

    #[test]
    fn homepage_is_normalized() {
        assert_eq!(normalize_home(""), "orvyn://newtab");
        assert_eq!(normalize_home("example.com"), "https://example.com");
        assert_eq!(normalize_home("orvyn://newtab"), "orvyn://newtab");
        assert_eq!(normalize_home("какой-то текст"), "orvyn://newtab");
    }

    #[test]
    fn old_orbit_urls_are_migrated() {
        assert_eq!(migrate_url("orbit://newtab"), "orvyn://newtab");
        assert_eq!(migrate_url("orbit://search?q=test"), "orvyn://search?q=test");
        assert_eq!(migrate_url("rustbrowser://newtab"), "orvyn://newtab");
        assert_eq!(migrate_url("https://example.com"), "https://example.com");
    }

    #[test]
    fn store_version_is_current() {
        let st = Store::default();
        assert_eq!(st.version, STORE_VERSION);
        let json = serde_json::to_string(&st).unwrap();
        let back: Store = serde_json::from_str(&json).unwrap();
        assert_eq!(back.version, STORE_VERSION);
    }

    #[test]
    fn section_reset_touches_only_that_section() {
        let mut s = Settings::default();
        s.theme = "light".to_string();
        s.accent = "#000000".to_string();
        s.search_engine = "google".to_string();
        s.ai_on = !Settings::default().ai_on;
        s.proxy_host = "1.2.3.4".to_string();

        assert!(reset_section(&mut s, "look"));
        assert_eq!(s.theme, "dark");
        assert_eq!(s.accent, "#4fd1ff");
        assert_eq!(s.search_engine, "google");
        assert_eq!(s.proxy_host, "1.2.3.4");
        assert_eq!(s.ai_on, !Settings::default().ai_on);

        assert!(reset_section(&mut s, "search"));
        assert_eq!(s.search_engine, Settings::default().search_engine);

        s.download_style = "bubble".to_string();
        assert!(reset_section(&mut s, "downloads"));
        assert_eq!(s.download_style, "panel");
        assert_eq!(s.proxy_host, "1.2.3.4");

        assert!(!reset_section(&mut s, "unknown"));
    }

    #[test]
    fn theme_v2_accepts_amoled_and_upgrades_old_files() {
        let mut p: ThemeProfile =
            serde_json::from_str(r##"{"name":"Old","theme":"light","accent":"#FFFFFF"}"##).unwrap();
        assert_eq!(p.version, 0);
        normalize_theme(&mut p);
        assert_eq!(p.version, 2);
        assert_eq!(p.theme, "light");
        assert_eq!(p.accent, "#ffffff");

        p.theme = "amoled".to_string();
        normalize_theme(&mut p);
        assert_eq!(p.theme, "amoled");

        p.theme = "neon".to_string();
        normalize_theme(&mut p);
        assert_eq!(p.theme, "dark");
    }

    #[test]
    fn theme_presets_are_valid() {
        assert_eq!(THEME_PRESETS.len(), 10);
        for (id, name) in THEME_PRESETS {
            let p = theme_preset(id).unwrap_or_else(|| panic!("нет пресета {id}"));
            assert_eq!(p.name.as_str(), *name);
            assert!(matches!(p.theme.as_str(), "dark" | "light" | "amoled"));
            for c in [&p.accent, &p.accent2] {
                assert!(c.len() == 7 && c.starts_with('#') && c[1..].chars().all(|x| x.is_ascii_hexdigit()));
            }
            assert!(matches!(p.tab_shape.as_str(), "rounded" | "pill" | "square"));
            assert!(p.ui_radius <= 18);
            assert!(matches!(p.ui_font.as_str(), "segoe" | "system" | "arial" | "georgia" | "consolas"));
            assert!((60..=100).contains(&p.ui_opacity));
            assert!(p.ui_blur <= 24);
            assert!(matches!(
                p.wallpaper.as_str(),
                "none" | "aurora" | "grid" | "dots" | "paper"
            ));
        }
        assert!(theme_preset("nope").is_none());
    }

    #[test]
    fn session_tab_without_split_fields_reads_as_plain() {
        let t: SessionTab =
            serde_json::from_str(r#"{"url":"https://example.com","title":"E"}"#).unwrap();
        assert!(t.split_url.is_empty());
        assert!(t.split_title.is_empty());
        assert!(!t.split_flipped);
        assert!((t.split_ratio - 0.5).abs() < f64::EPSILON);
    }

    #[test]
    fn session_roundtrip() {
        let mut st = Store::default();
        st.session.push(SessionTab {
            url: "https://example.com".into(),
            title: "E".into(),
            pinned: true,
            group: "Учёба".into(),
            scroll_x: 0.0,
            scroll_y: 0.0,
            nav_history: Vec::new(),
            nav_pos: 0,
            favicon: String::new(),
            ..Default::default()
        });
        st.session_active = 0;
        let json = serde_json::to_string(&st).unwrap();
        let back: Store = serde_json::from_str(&json).unwrap();
        assert_eq!(back.session.len(), 1);
        assert!(back.session[0].pinned);
        assert_eq!(back.session[0].group, "Учёба");
    }

    fn temp_dir(tag: &str) -> std::path::PathBuf {
        let unique = format!(
            "orvyn-test-{tag}-{}-{}",
            std::process::id(),
            now()
        );
        let p = std::env::temp_dir().join(unique);
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    #[test]
    fn corrupt_primary_recovers_from_backup() {
        let dir = temp_dir("recover");
        let primary = dir.join("store.json");
        let backup = dir.join("store.backup.json");
        let mut st = Store::default();
        st.bookmarks.push(Bookmark {
            url: "https://example.com".into(),
            title: "Example".into(),
            folder: String::new(),
        });
        std::fs::write(&backup, serde_json::to_string(&st).unwrap()).unwrap();
        std::fs::write(&primary, "{ broken json").unwrap();
        let loaded = load_from(&primary, &backup);
        assert_eq!(loaded.bookmarks.len(), 1);
        assert_eq!(loaded.bookmarks[0].url, "https://example.com");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn missing_primary_uses_backup() {
        let dir = temp_dir("missing");
        let primary = dir.join("store.json");
        let backup = dir.join("store.backup.json");
        let mut st = Store::default();
        st.history.push(HistoryEntry {
            url: "https://example.org".into(),
            title: "Org".into(),
            ts: 1,
        });
        std::fs::write(&backup, serde_json::to_string(&st).unwrap()).unwrap();
        let loaded = load_from(&primary, &backup);
        assert_eq!(loaded.history.len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn empty_profile_when_nothing_readable() {
        let dir = temp_dir("empty");
        let primary = dir.join("store.json");
        let backup = dir.join("store.backup.json");
        std::fs::write(&primary, "not json").unwrap();
        std::fs::write(&backup, "also not json").unwrap();
        let loaded = load_from(&primary, &backup);
        assert!(loaded.history.is_empty());
        assert!(loaded.bookmarks.is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn profile_slug_rejects_path_traversal() {
        assert!(valid_profile_slug("default"));
        assert!(valid_profile_slug("work_1"));
        assert!(valid_profile_slug("test-profile"));
        for bad in [
            "",
            "..",
            "../evil",
            "..\\evil",
            "a/b",
            "a\\b",
            "a b",
            "профиль",
            "a.b",
        ] {
            assert!(!valid_profile_slug(bad), "принят недопустимый id {bad:?}");
        }
        assert!(!valid_profile_slug(&"a".repeat(61)));
    }

    #[test]
    fn invalid_profile_dir_stays_inside_profiles() {
        let root = base_dir().join("profiles");
        for bad in ["..", "../evil", "..\\..\\evil", "a/b", "a\\b"] {
            let dir = profile_dir(bad);
            assert_eq!(dir, root.join("_invalid"), "id {bad:?} ушёл из profiles");
            assert!(!dir.to_string_lossy().contains(".."));
        }
    }
}
