//! SOCKS5-сервер на loopback.
//!
//! Принимает только `CONNECT`, без авторизации, с ограничением числа
//! соединений и таймаутами. Каждое соединение выбирает маршрут через
//! [`Router`], затем двусторонне копирует байты и считает трафик.

use std::io::{self, Read, Write};
use std::net::{Ipv4Addr, Ipv6Addr, Shutdown, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use super::router::{Route, Router};
use super::upstream;

const MAX_CONNECTIONS: usize = 128;
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
const IDLE_TIMEOUT: Duration = Duration::from_secs(120);
const COPY_BUF: usize = 16 * 1024;

pub struct SocksServer {
    port: u16,
    stop: Arc<AtomicBool>,
    active: Arc<AtomicUsize>,
    bytes_up: Arc<AtomicU64>,
    bytes_down: Arc<AtomicU64>,
    router: Router,
    handle: Option<thread::JoinHandle<()>>,
}

impl SocksServer {
    pub fn start(route: Route) -> io::Result<Self> {
        let listener = TcpListener::bind(("127.0.0.1", 0))?;
        listener.set_nonblocking(true)?;
        let port = listener.local_addr()?.port();
        let stop = Arc::new(AtomicBool::new(false));
        let active = Arc::new(AtomicUsize::new(0));
        let bytes_up = Arc::new(AtomicU64::new(0));
        let bytes_down = Arc::new(AtomicU64::new(0));
        let router = Router::new(route);
        let stop_thread = stop.clone();
        let active_thread = active.clone();
        let up_thread = bytes_up.clone();
        let down_thread = bytes_down.clone();
        let router_thread = router.clone();
        let handle = thread::Builder::new()
            .name("orvyn-vpn-socks".to_string())
            .spawn(move || {
                accept_loop(
                    listener,
                    router_thread,
                    stop_thread,
                    active_thread,
                    up_thread,
                    down_thread,
                )
            })?;
        Ok(Self {
            port,
            stop,
            active,
            bytes_up,
            bytes_down,
            router,
            handle: Some(handle),
        })
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    /// Сменить маршрут без перезапуска сервера и без смены порта.
    pub fn set_route(&self, route: Route) {
        self.router.set_default(route);
    }

    pub fn route(&self) -> Route {
        self.router.default_route()
    }

    /// `(активные соединения, байты от браузера, байты к браузеру)`.
    pub fn stats(&self) -> (usize, u64, u64) {
        (
            self.active.load(Ordering::Relaxed),
            self.bytes_up.load(Ordering::Relaxed),
            self.bytes_down.load(Ordering::Relaxed),
        )
    }

    pub fn shutdown(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for SocksServer {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn accept_loop(
    listener: TcpListener,
    router: Router,
    stop: Arc<AtomicBool>,
    active: Arc<AtomicUsize>,
    bytes_up: Arc<AtomicU64>,
    bytes_down: Arc<AtomicU64>,
) {
    while !stop.load(Ordering::Relaxed) {
        match listener.accept() {
            Ok((stream, _)) => {
                if active.fetch_add(1, Ordering::AcqRel) >= MAX_CONNECTIONS {
                    active.fetch_sub(1, Ordering::AcqRel);
                    let _ = stream.shutdown(Shutdown::Both);
                    continue;
                }
                let router = router.clone();
                let up = bytes_up.clone();
                let down = bytes_down.clone();
                let done = active.clone();
                let spawned = thread::Builder::new()
                    .name("orvyn-vpn-conn".to_string())
                    .spawn(move || {
                        handle_client(stream, router, up, down);
                        done.fetch_sub(1, Ordering::AcqRel);
                    });
                if spawned.is_err() {
                    active.fetch_sub(1, Ordering::AcqRel);
                }
            }
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_millis(25));
            }
            Err(_) => {
                if stop.load(Ordering::Relaxed) {
                    break;
                }
                thread::sleep(Duration::from_millis(50));
            }
        }
    }
}

struct Target {
    host: String,
    port: u16,
}

fn handle_client(
    mut client: TcpStream,
    router: Router,
    bytes_up: Arc<AtomicU64>,
    bytes_down: Arc<AtomicU64>,
) {
    let _ = client.set_nodelay(true);
    let _ = client.set_read_timeout(Some(HANDSHAKE_TIMEOUT));
    let _ = client.set_write_timeout(Some(HANDSHAKE_TIMEOUT));

    // На Windows accept() наследует неблокирующий режим слушающего сокета.
    // Без сброса read_exact сразу получает WSAEWOULDBLOCK (10035).
    if client.set_nonblocking(false).is_err() {
        return;
    }
    let target = match read_request(&mut client) {
        Ok(Some(target)) => target,
        Ok(None) => return,
        Err(_) => return,
    };
    let route = router.route_for(&target.host);
    let upstream = match upstream::connect_via(&route, &target.host, target.port, CONNECT_TIMEOUT)
    {
        Ok(stream) => stream,
        Err(e) => {
            let _ = send_reply(&mut client, reply_code(&e));
            return;
        }
    };
    if send_reply(&mut client, 0).is_err() {
        return;
    }
    let _ = client.set_read_timeout(Some(IDLE_TIMEOUT));
    let _ = client.set_write_timeout(Some(IDLE_TIMEOUT));
    let _ = upstream.set_read_timeout(Some(IDLE_TIMEOUT));
    let _ = upstream.set_write_timeout(Some(IDLE_TIMEOUT));
    relay(client, upstream, bytes_up, bytes_down);
}

fn read_request(client: &mut TcpStream) -> io::Result<Option<Target>> {
    let mut head = [0u8; 2];
    client.read_exact(&mut head)?;
    if head[0] != 5 {
        return Ok(None);
    }
    let mut methods = vec![0u8; head[1] as usize];
    client.read_exact(&mut methods)?;
    if !methods.contains(&0) {
        let _ = client.write_all(&[5, 0xff]);
        return Ok(None);
    }
    client.write_all(&[5, 0])?;

    let mut req = [0u8; 4];
    client.read_exact(&mut req)?;
    if req[0] != 5 || req[2] != 0 {
        let _ = send_reply(client, 1);
        return Ok(None);
    }
    if req[1] != 1 {
        let _ = send_reply(client, 7);
        return Ok(None);
    }

    let host = match req[3] {
        1 => {
            let mut raw = [0u8; 4];
            client.read_exact(&mut raw)?;
            Ipv4Addr::from(raw).to_string()
        }
        4 => {
            let mut raw = [0u8; 16];
            client.read_exact(&mut raw)?;
            Ipv6Addr::from(raw).to_string()
        }
        3 => {
            let mut len = [0u8; 1];
            client.read_exact(&mut len)?;
            if len[0] == 0 {
                let _ = send_reply(client, 1);
                return Ok(None);
            }
            let mut raw = vec![0u8; len[0] as usize];
            client.read_exact(&mut raw)?;
            String::from_utf8_lossy(&raw).into_owned()
        }
        _ => {
            let _ = send_reply(client, 8);
            return Ok(None);
        }
    };

    let mut port = [0u8; 2];
    client.read_exact(&mut port)?;
    Ok(Some(Target {
        host,
        port: u16::from_be_bytes(port),
    }))
}

fn send_reply(client: &mut TcpStream, code: u8) -> io::Result<()> {
    client.write_all(&[5, code, 0, 1, 0, 0, 0, 0, 0, 0])
}

fn reply_code(error: &io::Error) -> u8 {
    match error.kind() {
        io::ErrorKind::ConnectionRefused => 5,
        io::ErrorKind::TimedOut => 4,
        io::ErrorKind::AddrNotAvailable => 4,
        _ => 1,
    }
}

fn relay(
    client: TcpStream,
    upstream: TcpStream,
    bytes_up: Arc<AtomicU64>,
    bytes_down: Arc<AtomicU64>,
) {
    let mut client_read = match client.try_clone() {
        Ok(stream) => stream,
        Err(_) => return,
    };
    let mut upstream_write = match upstream.try_clone() {
        Ok(stream) => stream,
        Err(_) => return,
    };

    let up_thread = thread::Builder::new()
        .name("orvyn-vpn-up".to_string())
        .spawn(move || {
            let mut buf = [0u8; COPY_BUF];
            loop {
                match client_read.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => {
                        if upstream_write.write_all(&buf[..n]).is_err() {
                            break;
                        }
                        bytes_up.fetch_add(n as u64, Ordering::Relaxed);
                    }
                    Err(_) => break,
                }
            }
            let _ = upstream_write.shutdown(Shutdown::Write);
        });

    let mut client_write = client;
    let mut upstream_read = upstream;
    let mut buf = [0u8; COPY_BUF];
    loop {
        match upstream_read.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                if client_write.write_all(&buf[..n]).is_err() {
                    break;
                }
                bytes_down.fetch_add(n as u64, Ordering::Relaxed);
            }
            Err(_) => break,
        }
    }
    let _ = client_write.shutdown(Shutdown::Write);
    if let Ok(handle) = up_thread {
        let _ = handle.join();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::SocketAddr;

    fn echo_server() -> (u16, thread::JoinHandle<()>) {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let handle = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut buf = [0u8; 4];
            stream.read_exact(&mut buf).unwrap();
            stream.write_all(&buf).unwrap();
        });
        (port, handle)
    }

    fn proxy_addr(port: u16) -> SocketAddr {
        SocketAddr::from(([127, 0, 0, 1], port))
    }

    fn raw_client(port: u16) -> TcpStream {
        let stream = TcpStream::connect(proxy_addr(port)).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(3)))
            .unwrap();
        stream
            .set_write_timeout(Some(Duration::from_secs(3)))
            .unwrap();
        stream
    }

    fn roundtrip(host: &str) {
        let (echo_port, echo) = echo_server();
        let mut server = SocksServer::start(Route::Direct).unwrap();
        let mut client = upstream::connect_socks5(
            proxy_addr(server.port()),
            host,
            echo_port,
            Duration::from_secs(3),
        )
        .unwrap();
        client.write_all(b"ping").unwrap();
        let mut got = [0u8; 4];
        client.read_exact(&mut got).unwrap();
        assert_eq!(&got, b"ping");
        server.shutdown();
        echo.join().unwrap();
    }

    #[test]
    fn direct_roundtrip_ipv4() {
        roundtrip("127.0.0.1");
    }

    #[test]
    fn direct_roundtrip_domain() {
        roundtrip("localhost");
    }

    #[test]
    fn rejects_auth_method_that_is_not_no_auth() {
        let server = SocksServer::start(Route::Direct).unwrap();
        let mut client = raw_client(server.port());
        client.write_all(&[5, 1, 2]).unwrap();
        let mut reply = [0u8; 2];
        client.read_exact(&mut reply).unwrap();
        assert_eq!(reply, [5, 0xff]);
    }

    #[test]
    fn rejects_bind_command() {
        let server = SocksServer::start(Route::Direct).unwrap();
        let mut client = raw_client(server.port());
        client.write_all(&[5, 1, 0]).unwrap();
        let mut hello = [0u8; 2];
        client.read_exact(&mut hello).unwrap();
        assert_eq!(hello, [5, 0]);
        client
            .write_all(&[5, 2, 0, 1, 127, 0, 0, 1, 0, 80])
            .unwrap();
        let mut reply = [0u8; 10];
        client.read_exact(&mut reply).unwrap();
        assert_eq!(reply[1], 7);
    }

    #[test]
    fn rejects_unknown_address_type() {
        let server = SocksServer::start(Route::Direct).unwrap();
        let mut client = raw_client(server.port());
        client.write_all(&[5, 1, 0]).unwrap();
        let mut hello = [0u8; 2];
        client.read_exact(&mut hello).unwrap();
        assert_eq!(hello, [5, 0]);
        client.write_all(&[5, 1, 0, 2, 0, 80]).unwrap();
        let mut reply = [0u8; 10];
        client.read_exact(&mut reply).unwrap();
        assert_eq!(reply[1], 8);
    }
}
