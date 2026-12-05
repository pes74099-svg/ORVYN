//! Запуск Tor и управление его жизненным циклом.
//!
//! ORVYN не скачивает Tor сам: бинарник должен быть установлен пользователем
//! (Tor Expert Bundle, Tor Browser или отдельный tor.exe). Это сознательно:
//! автоматическая загрузка исполняемого файла без проверки подписи опаснее,
//! чем понятная ошибка «Tor не найден».
//!
//! Tor слушает только loopback. Данные и логи лежат в каталоге профиля, для
//! приватного окна — во временном каталоге, который удаляется при выходе.

use std::fs;
use std::io;
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

const BOOTSTRAP_TIMEOUT: Duration = Duration::from_secs(90);

#[derive(Debug)]
pub struct TorProcess {
    port: u16,
    control_port: u16,
    child: Child,
    data_dir: PathBuf,
    temp: bool,
    country: String,
    log_path: PathBuf,
}

impl TorProcess {
    pub fn port(&self) -> u16 {
        self.port
    }

    pub fn control_port(&self) -> u16 {
        self.control_port
    }

    pub fn country(&self) -> &str {
        &self.country
    }

    pub fn data_dir(&self) -> &Path {
        &self.data_dir
    }

    pub fn is_running(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }

    pub fn shutdown(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Drop for TorProcess {
    fn drop(&mut self) {
        self.shutdown();
        if self.temp {
            let _ = fs::remove_dir_all(&self.data_dir);
        }
    }
}

/// Найти tor.exe: явный путь из настроек, переменная окружения, каталог
/// профиля, Tor Browser, Program Files и PATH. Возвращает первый рабочий путь.
pub fn find_tor(configured: &str) -> Option<PathBuf> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    let configured = configured.trim();
    if !configured.is_empty() {
        candidates.push(PathBuf::from(configured));
    }
    if let Ok(path) = std::env::var("ORVYN_TOR") {
        if !path.trim().is_empty() {
            candidates.push(PathBuf::from(path));
        }
    }
    candidates.push(crate::storage::data_dir().join("tor").join("tor.exe"));
    if let Ok(pf) = std::env::var("ProgramFiles") {
        candidates.push(PathBuf::from(&pf).join("Tor").join("tor.exe"));
        candidates.push(
            PathBuf::from(&pf)
                .join("Tor Browser")
                .join("Browser")
                .join("TorBrowser")
                .join("Tor")
                .join("tor.exe"),
        );
    }
    if let Ok(pf86) = std::env::var("ProgramFiles(x86)") {
        candidates.push(PathBuf::from(&pf86).join("Tor").join("tor.exe"));
    }
    if let Ok(local) = std::env::var("LOCALAPPDATA") {
        candidates.push(
            PathBuf::from(&local)
                .join("Programs")
                .join("Tor")
                .join("tor.exe"),
        );
        candidates.push(
            PathBuf::from(&local)
                .join("Tor Browser")
                .join("Browser")
                .join("TorBrowser")
                .join("Tor")
                .join("tor.exe"),
        );
    }
    for path in candidates {
        if path.is_file() {
            return Some(path);
        }
    }
    // PATH: `where tor.exe` не запускает сам tor и не меняет систему.
    let output = Command::new("where").arg("tor.exe").output().ok()?;
    if output.status.success() {
        let text = String::from_utf8_lossy(&output.stdout);
        if let Some(line) = text.lines().map(str::trim).find(|l| !l.is_empty()) {
            let path = PathBuf::from(line);
            if path.is_file() {
                return Some(path);
            }
        }
    }
    None
}

/// Двухбуквенный код страны для `ExitNodes`. Пустая строка — любая страна.
pub fn normalize_country(raw: &str) -> Option<String> {
    let code = raw.trim().to_ascii_uppercase();
    if code.is_empty() {
        return Some(String::new());
    }
    if code.len() == 2 && code.chars().all(|c| c.is_ascii_alphabetic()) {
        Some(code)
    } else {
        None
    }
}

/// Собрать torrc. Отдельная функция, чтобы проверять её без запуска Tor.
pub fn torrc(
    port: u16,
    control_port: u16,
    data_dir: &Path,
    log_path: &Path,
    country: &str,
    geoip: Option<&Path>,
    geoip6: Option<&Path>,
    avoid_disk_writes: bool,
) -> String {
    let mut out = String::new();
    out.push_str("SocksPort 127.0.0.1:");
    out.push_str(&port.to_string());
    out.push('\n');
    out.push_str("ControlPort 127.0.0.1:");
    out.push_str(&control_port.to_string());
    out.push_str("\nCookieAuthentication 1\n");
    out.push_str("ClientOnly 1\nSafeLogging 1\n");
    if avoid_disk_writes {
        out.push_str("AvoidDiskWrites 1\n");
    }
    out.push_str(&format!("DataDirectory \"{}\"\n", tor_path(data_dir)));
    // `Log` и `GeoIPFile` берут остаток строки как путь: кавычки здесь
    // становятся частью имени файла и Tor не может его открыть.
    out.push_str(&format!("Log notice file {}\n", tor_path(log_path)));
    if let Some(p) = geoip {
        out.push_str(&format!("GeoIPFile {}\n", tor_path(p)));
    }
    if let Some(p) = geoip6 {
        out.push_str(&format!("GeoIPv6File {}\n", tor_path(p)));
    }
    let country = country.trim().to_ascii_uppercase();
    if country.len() == 2 && country.chars().all(|c| c.is_ascii_alphabetic()) {
        out.push_str(&format!("ExitNodes {{{country}}}\nStrictNodes 1\n"));
    }
    out
}

fn tor_path(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

/// Необязательный HTTP-прокси для самого Tor, задаётся переменной
/// `ORVYN_TOR_HTTPS_PROXY` в формате `host:port`. Нужен для QA в сетях,
/// где прямой доступ к релеям закрыт. В UI не выставляется.
fn qa_https_proxy() -> Option<String> {
    let raw = std::env::var("ORVYN_TOR_HTTPS_PROXY").ok()?;
    let value = raw.trim();
    if value.is_empty() || value.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return None;
    }
    let (host, port) = value.rsplit_once(':')?;
    if host.is_empty() || port.parse::<u16>().is_err() {
        return None;
    }
    Some(format!("HTTPSProxy {value}\n"))
}

fn free_port() -> io::Result<u16> {
    let listener = TcpListener::bind(("127.0.0.1", 0))?;
    Ok(listener.local_addr()?.port())
}

fn find_geoip(exe: &Path) -> (Option<PathBuf>, Option<PathBuf>) {
    let dir = exe.parent().unwrap_or_else(|| Path::new("."));
    let mut dirs = vec![dir.to_path_buf(), dir.join("data")];
    // Tor Browser: tor.exe лежит в ...\TorBrowser\Tor, файлы — рядом.
    // Expert Bundle: tor\tor.exe и data\geoip. Проверяем оба варианта.
    if let Some(parent) = dir.parent() {
        dirs.push(parent.to_path_buf());
        dirs.push(parent.join("data"));
    }
    for d in dirs {
        let geoip = d.join("geoip");
        let geoip6 = d.join("geoip6");
        if geoip.is_file() {
            return (
                Some(geoip),
                geoip6.is_file().then_some(geoip6),
            );
        }
    }
    (None, None)
}

fn read_log(path: &Path) -> String {
    fs::read_to_string(path).unwrap_or_default()
}

fn log_tail(path: &Path, max: usize) -> String {
    let text = read_log(path);
    let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
    let start = lines.len().saturating_sub(max);
    lines[start..].join("\n")
}

/// Запустить Tor и дождаться bootstrap. `temp` — удалить DataDirectory при
/// остановке (приватное окно). Для обычного режима каталог переиспользуется.
pub fn start(
    exe: &Path,
    data_dir: &Path,
    country: &str,
    temp: bool,
) -> Result<TorProcess, String> {
    let country = normalize_country(country).ok_or_else(|| {
        "Страна Tor должна быть двухбуквенным кодом, например DE или US.".to_string()
    })?;
    fs::create_dir_all(data_dir).map_err(|e| format!("Не удалось создать каталог Tor: {e}"))?;
    let port = free_port().map_err(|e| format!("Не удалось выбрать порт Tor: {e}"))?;
    let control_port =
        free_port().map_err(|e| format!("Не удалось выбрать порт управления Tor: {e}"))?;
    let log_path = data_dir.join("tor.log");
    let _ = fs::remove_file(&log_path);
    let (geoip, geoip6) = find_geoip(exe);
    let mut conf = torrc(
        port,
        control_port,
        data_dir,
        &log_path,
        &country,
        geoip.as_deref(),
        geoip6.as_deref(),
        temp,
    );
    // QA-хук: в сетях, где Tor не может подключиться к релеям напрямую,
    // можно провести его через локальный HTTP-прокси. Браузерный трафик
    // это не затрагивает — только соединения самого Tor.
    if let Some(proxy) = qa_https_proxy() {
        conf.push_str(&proxy);
    }
    let torrc_path = data_dir.join("torrc");
    fs::write(&torrc_path, conf).map_err(|e| format!("Не удалось записать torrc: {e}"))?;

    let mut command = Command::new(exe);
    command
        .arg("-f")
        .arg(&torrc_path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(windows)]
    command.creation_flags(CREATE_NO_WINDOW);
    let mut child = command
        .spawn()
        .map_err(|e| format!("Не удалось запустить tor.exe: {e}"))?;

    // Для QA можно сократить ожидание, не меняя поведение по умолчанию.
    let timeout = std::env::var("ORVYN_TOR_BOOTSTRAP_SECS")
        .ok()
        .and_then(|s| s.parse::<u64>().ok())
        .map(Duration::from_secs)
        .unwrap_or(BOOTSTRAP_TIMEOUT);
    let started = Instant::now();
    loop {
        if let Ok(Some(status)) = child.try_wait() {
            let tail = log_tail(&log_path, 8);
            return Err(format!(
                "tor.exe завершился с кодом {status}. {}",
                if tail.is_empty() {
                    "Лог пуст.".to_string()
                } else {
                    tail
                }
            ));
        }
        let log = read_log(&log_path);
        if log.contains("Bootstrapped 100%") {
            return Ok(TorProcess {
                port,
                control_port,
                child,
                data_dir: data_dir.to_path_buf(),
                temp,
                country,
                log_path,
            });
        }
        if started.elapsed() >= timeout {
            let _ = child.kill();
            let _ = child.wait();
            let tail = log_tail(&log_path, 8);
            return Err(format!(
                "Tor не подключился за {} секунд. {}",
                timeout.as_secs(),
                if tail.is_empty() {
                    "Лог пуст.".to_string()
                } else {
                    tail
                }
            ));
        }
        thread::sleep(Duration::from_millis(250));
    }
}

impl TorProcess {
    pub fn log_tail(&self, max: usize) -> String {
        log_tail(&self.log_path, max)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn country_must_be_two_letters_or_empty() {
        assert_eq!(normalize_country("de").as_deref(), Some("DE"));
        assert_eq!(normalize_country(" us ").as_deref(), Some("US"));
        assert_eq!(normalize_country("").as_deref(), Some(""));
        assert_eq!(normalize_country("D"), None);
        assert_eq!(normalize_country("12"), None);
        assert_eq!(normalize_country("DEU"), None);
    }

    #[test]
    fn torrc_has_loopback_ports_and_country() {
        let dir = std::env::temp_dir().join("orvyn-torrc-test");
        let conf = torrc(
            19050,
            19051,
            &dir,
            &dir.join("tor.log"),
            "de",
            Some(Path::new("C:/tor/geoip")),
            None,
            true,
        );
        assert!(conf.contains("SocksPort 127.0.0.1:19050"));
        assert!(conf.contains("ControlPort 127.0.0.1:19051"));
        assert!(conf.contains("CookieAuthentication 1"));
        assert!(conf.contains("ExitNodes {DE}"));
        assert!(conf.contains("StrictNodes 1"));
        assert!(conf.contains("GeoIPFile C:/tor/geoip"));
        assert!(conf.contains("AvoidDiskWrites 1"));
        assert!(!conf.contains("SocksPort 0.0.0.0"));
    }

    #[test]
    fn torrc_without_country_does_not_pin_exit() {
        let dir = std::env::temp_dir().join("orvyn-torrc-test");
        let conf = torrc(19050, 19051, &dir, &dir.join("tor.log"), "", None, None, false);
        assert!(!conf.contains("ExitNodes"));
        assert!(!conf.contains("AvoidDiskWrites"));
    }
}
