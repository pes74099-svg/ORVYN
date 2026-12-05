//! Upstream-соединения: прямой TCP и SOCKS5-клиент.
//!
//! SOCKS5-клиент нужен и для WARP (`127.0.0.1:40000`), и для Tor, и для
//! пользовательских прокси. HTTP CONNECT добавим отдельно, когда появится
//! выбор типа прокси.

use std::io::{self, Read, Write};
use std::net::{IpAddr, SocketAddr, TcpStream, ToSocketAddrs};
use std::time::Duration;

use super::router::Route;

/// Соединиться с сайтом напрямую, перебирая все адреса домена.
pub fn connect_direct(host: &str, port: u16, timeout: Duration) -> io::Result<TcpStream> {
    let host = normalize_host(host);
    let addrs = (host, port).to_socket_addrs()?;
    let mut last = None;
    for addr in addrs {
        match TcpStream::connect_timeout(&addr, timeout) {
            Ok(stream) => {
                stream.set_nodelay(true)?;
                return Ok(stream);
            }
            Err(e) => last = Some(e),
        }
    }
    Err(last.unwrap_or_else(|| {
        io::Error::new(io::ErrorKind::AddrNotAvailable, "no address to connect")
    }))
}

/// Соединиться через SOCKS5-прокси без авторизации. Для WARP и Tor этого
/// достаточно; логин/пароль для пользовательских прокси добавим позже.
pub fn connect_socks5(
    proxy: SocketAddr,
    host: &str,
    port: u16,
    timeout: Duration,
) -> io::Result<TcpStream> {
    let host = normalize_host(host);
    let mut stream = TcpStream::connect_timeout(&proxy, timeout)?;
    stream.set_nodelay(true)?;
    stream.set_read_timeout(Some(timeout))?;
    stream.set_write_timeout(Some(timeout))?;

    // Приветствие: версия 5, один метод — без авторизации.
    stream.write_all(&[5, 1, 0])?;
    let mut hello = [0u8; 2];
    stream.read_exact(&mut hello)?;
    if hello != [5, 0] {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "SOCKS5 proxy rejected no-auth method",
        ));
    }

    let mut request = vec![5, 1, 0];
    if let Ok(ip) = host.parse::<IpAddr>() {
        match ip {
            IpAddr::V4(v4) => {
                request.push(1);
                request.extend_from_slice(&v4.octets());
            }
            IpAddr::V6(v6) => {
                request.push(4);
                request.extend_from_slice(&v6.octets());
            }
        }
    } else {
        let bytes = host.as_bytes();
        if bytes.is_empty() || bytes.len() > 255 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "SOCKS5 domain length is invalid",
            ));
        }
        request.push(3);
        request.push(bytes.len() as u8);
        request.extend_from_slice(bytes);
    }
    request.extend_from_slice(&port.to_be_bytes());
    stream.write_all(&request)?;

    let mut head = [0u8; 4];
    stream.read_exact(&mut head)?;
    if head[0] != 5 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "SOCKS5 proxy returned an unknown version",
        ));
    }
    if head[1] != 0 {
        return Err(io::Error::new(
            io::ErrorKind::ConnectionRefused,
            format!("SOCKS5 proxy reply {}", head[1]),
        ));
    }
    match head[3] {
        1 => {
            let mut rest = [0u8; 6];
            stream.read_exact(&mut rest)?;
        }
        4 => {
            let mut rest = [0u8; 18];
            stream.read_exact(&mut rest)?;
        }
        3 => {
            let mut len = [0u8; 1];
            stream.read_exact(&mut len)?;
            let mut rest = vec![0u8; len[0] as usize + 2];
            stream.read_exact(&mut rest)?;
        }
        _ => {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "SOCKS5 proxy returned an unknown address type",
            ))
        }
    }
    stream.set_read_timeout(None)?;
    stream.set_write_timeout(None)?;
    Ok(stream)
}

pub fn connect_via(
    route: &Route,
    host: &str,
    port: u16,
    timeout: Duration,
) -> io::Result<TcpStream> {
    match route {
        Route::Direct => connect_direct(host, port, timeout),
        Route::Warp { port: proxy } | Route::Tor { port: proxy } => connect_socks5(
            SocketAddr::from(([127, 0, 0, 1], *proxy)),
            host,
            port,
            timeout,
        ),
        Route::Proxy { host: proxy, port: proxy_port } => {
            let addr = (proxy.as_str(), *proxy_port)
                .to_socket_addrs()?
                .next()
                .ok_or_else(|| {
                    io::Error::new(io::ErrorKind::AddrNotAvailable, "proxy address not found")
                })?;
            connect_socks5(addr, host, port, timeout)
        }
    }
}

fn normalize_host(host: &str) -> &str {
    host.trim()
        .trim_start_matches('[')
        .trim_end_matches(']')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_strips_ipv6_brackets() {
        assert_eq!(normalize_host("[::1]"), "::1");
        assert_eq!(normalize_host(" example.com "), "example.com");
    }
}
