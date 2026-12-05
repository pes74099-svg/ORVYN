//! Состояние VPN и владелец локального форвардера.
//!
//! Менеджер живёт в главном потоке, но старт/остановка сервера не блокируют
//! UI: сервер поднимается в отдельном потоке, а операции с ним короткие.

use std::io;

use super::router::Route;
use super::socks::SocksServer;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VpnState {
    Off,
    Starting,
    Protected,
    Failed(String),
}

#[derive(Clone, Debug)]
pub struct VpnStatus {
    pub state: VpnState,
    pub port: Option<u16>,
    pub route: Route,
    pub active: usize,
    pub bytes_up: u64,
    pub bytes_down: u64,
}

pub struct VpnManager {
    server: Option<SocksServer>,
    state: VpnState,
    route: Route,
}

impl VpnManager {
    pub fn new() -> Self {
        Self {
            server: None,
            state: VpnState::Off,
            route: Route::Direct,
        }
    }

    /// Запустить форвардер или сменить маршрут у уже запущенного.
    /// Порт при смене маршрута не меняется — открытые вкладки продолжают
    /// работать, новые соединения идут по новому маршруту.
    pub fn start(&mut self, route: Route) -> io::Result<u16> {
        self.state = VpnState::Starting;
        if let Some(server) = &self.server {
            server.set_route(route.clone());
            self.route = route;
            self.state = VpnState::Protected;
            return Ok(server.port());
        }
        match SocksServer::start(route.clone()) {
            Ok(server) => {
                let port = server.port();
                self.server = Some(server);
                self.route = route;
                self.state = VpnState::Protected;
                Ok(port)
            }
            Err(e) => {
                self.state = VpnState::Failed(e.to_string());
                Err(e)
            }
        }
    }

    /// Сменить маршрут, не трогая порт. Если сервер ещё не запущен — запустить.
    pub fn set_route(&mut self, route: Route) -> io::Result<u16> {
        self.start(route)
    }

    pub fn stop(&mut self) {
        if let Some(mut server) = self.server.take() {
            server.shutdown();
        }
        self.state = VpnState::Off;
    }

    pub fn port(&self) -> Option<u16> {
        self.server.as_ref().map(SocksServer::port)
    }

    pub fn status(&self) -> VpnStatus {
        let (active, bytes_up, bytes_down) = self
            .server
            .as_ref()
            .map(SocksServer::stats)
            .unwrap_or((0, 0, 0));
        VpnStatus {
            state: self.state.clone(),
            port: self.port(),
            route: self.route.clone(),
            active,
            bytes_up,
            bytes_down,
        }
    }
}

impl Default for VpnManager {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for VpnManager {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manager_starts_and_stops_the_forwarder() {
        let mut manager = VpnManager::new();
        assert_eq!(manager.status().state, VpnState::Off);
        let port = manager.start(Route::Direct).unwrap();
        assert!(port > 0);
        let status = manager.status();
        assert_eq!(status.state, VpnState::Protected);
        assert_eq!(status.port, Some(port));
        assert_eq!(status.route, Route::Direct);
        manager.stop();
        assert_eq!(manager.status().state, VpnState::Off);
        assert_eq!(manager.port(), None);
    }

    #[test]
    fn route_switch_keeps_the_forwarder_port() {
        let mut manager = VpnManager::new();
        let port = manager.start(Route::Warp { port: 40000 }).unwrap();
        let port2 = manager.start(Route::Tor { port: 9050 }).unwrap();
        assert_eq!(port, port2);
        assert_eq!(manager.status().route, Route::Tor { port: 9050 });
        manager.stop();
    }
}
