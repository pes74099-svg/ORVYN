//! Выбор маршрута для каждого SOCKS5-соединения.
//!
//! Локальные адреса всегда идут напрямую: иначе после включения VPN ломаются
//! dev-серверы, `127.0.0.1` и служебные страницы. Остальные соединения
//! получают маршрут по умолчанию (прямой, WARP, Tor или свой прокси).
//!
//! Маршрут можно менять на лету: порт форвардера остаётся тем же, поэтому
//! открытые вкладки не нужно пересоздавать. Это важно для переключения
//! WARP ↔ Tor без потери сессии.

use std::net::IpAddr;
use std::sync::{Arc, RwLock};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Route {
    Direct,
    Warp { port: u16 },
    Tor { port: u16 },
    /// SOCKS5-прокси пользователя. Логин и пароль сюда не попадают: они
    /// хранятся в настройках и добавляются upstream-клиентом позже.
    Proxy { host: String, port: u16 },
}

impl Route {
    pub fn label(&self) -> &'static str {
        match self {
            Route::Direct => "direct",
            Route::Warp { .. } => "warp",
            Route::Tor { .. } => "tor",
            Route::Proxy { .. } => "proxy",
        }
    }

    pub fn is_direct(&self) -> bool {
        matches!(self, Route::Direct)
    }
}

#[derive(Clone, Debug)]
pub struct Router {
    default: Arc<RwLock<Route>>,
}

impl Router {
    pub fn new(default: Route) -> Self {
        Self {
            default: Arc::new(RwLock::new(default)),
        }
    }

    pub fn set_default(&self, route: Route) {
        if let Ok(mut current) = self.default.write() {
            *current = route;
        }
    }

    pub fn route_for(&self, host: &str) -> Route {
        if is_loopback_host(host) {
            Route::Direct
        } else {
            self.default_route()
        }
    }

    pub fn default_route(&self) -> Route {
        self.default
            .read()
            .map(|r| r.clone())
            .unwrap_or(Route::Direct)
    }
}

/// `localhost`, `*.localhost`, `127.0.0.0/8`, `::1` и `0.0.0.0` не должны
/// уходить в туннель. Домен проверяем без DNS: если он выглядит локальным,
/// это безопаснее, чем отправить его во внешний прокси.
pub fn is_loopback_host(host: &str) -> bool {
    let h = host
        .trim()
        .trim_start_matches('[')
        .trim_end_matches(']')
        .to_ascii_lowercase();
    if h == "localhost" || h.ends_with(".localhost") {
        return true;
    }
    if h == "0.0.0.0" {
        return true;
    }
    match h.parse::<IpAddr>() {
        Ok(ip) => ip.is_loopback() || ip.is_unspecified(),
        Err(_) => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loopback_names_and_addresses_bypass_the_tunnel() {
        for host in [
            "localhost",
            "LOCALHOST",
            "app.localhost",
            "127.0.0.1",
            "127.9.9.9",
            "::1",
            "[::1]",
            "0.0.0.0",
        ] {
            assert!(is_loopback_host(host), "{host}");
        }
        for host in ["example.com", "192.168.1.10", "10.0.0.1", "8.8.8.8"] {
            assert!(!is_loopback_host(host), "{host}");
        }
    }

    #[test]
    fn router_keeps_localhost_direct_and_sends_the_rest_to_default() {
        let r = Router::new(Route::Warp { port: 40000 });
        assert_eq!(r.route_for("localhost"), Route::Direct);
        assert_eq!(r.route_for("127.0.0.1"), Route::Direct);
        assert_eq!(
            r.route_for("example.com"),
            Route::Warp { port: 40000 }
        );
        assert_eq!(r.default_route().label(), "warp");
    }

    #[test]
    fn route_can_change_without_recreating_the_router() {
        let r = Router::new(Route::Warp { port: 40000 });
        let copy = r.clone();
        r.set_default(Route::Tor { port: 9050 });
        assert_eq!(copy.route_for("example.com"), Route::Tor { port: 9050 });
        assert_eq!(copy.default_route().label(), "tor");
    }
}
