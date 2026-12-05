//! Локальный VPN-форвардер.
//!
//! Модуль пока не подключён к UI: это фундамент этапа 10 — SOCKS5-сервер на
//! loopback, выбор маршрута и upstream-клиент. Когда появится раздел VPN,
//! Chrome и все вкладки будут получать один `--proxy-server` на этот порт.

#![allow(dead_code)]

pub mod router;
pub mod socks;
pub mod state;
pub mod tor;
pub mod upstream;

#[allow(unused_imports)]
pub use router::Route;
#[allow(unused_imports)]
pub use state::{VpnManager, VpnState, VpnStatus};
