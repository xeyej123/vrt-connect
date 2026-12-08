use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

/// Outcome of a TCP connect attempt, kept separate from a plain timeout so the
/// UI can tell "server refused" apart from "server silent".
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TcpProbe {
    Connected(Duration),
    Refused,
    TimedOut,
}

/// Elapsed time to establish a TCP socket to a configured server.
pub async fn probe_tcp(host: &str, port: u16, timeout: Duration) -> Option<Duration> {
    match probe_tcp_state(host, port, timeout).await {
        TcpProbe::Connected(elapsed) => Some(elapsed),
        _ => None,
    }
}

pub async fn probe_tcp_state(host: &str, port: u16, timeout: Duration) -> TcpProbe {
    let start = Instant::now();
    match tokio::time::timeout(timeout, TcpStream::connect((host, port))).await {
        Ok(Ok(_)) => TcpProbe::Connected(start.elapsed()),
        Ok(Err(error))
            if matches!(
                error.kind(),
                std::io::ErrorKind::ConnectionRefused
                    | std::io::ErrorKind::ConnectionReset
                    | std::io::ErrorKind::HostUnreachable
                    | std::io::ErrorKind::NetworkUnreachable
                    | std::io::ErrorKind::PermissionDenied
            ) =>
        {
            TcpProbe::Refused
        }
        Ok(Err(_)) => TcpProbe::TimedOut,
        Err(_) => TcpProbe::TimedOut,
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LatencyResult {
    /// TCP connect time to the local proxy inbound, ms. None = failed.
    pub tcp_ms: Option<u64>,
    /// Full HTTP probe through the proxy, ms. None = failed.
    pub http_ms: Option<u64>,
    pub http_status: Option<u16>,
    pub error: Option<String>,
}

/// Probe end-to-end latency through a local SOCKS5 inbound by issuing an
/// HTTP GET to `probe_url`'s host. Real measurement only — no synthetic values.
pub async fn probe_socks5(
    socks_port: u16,
    probe_host: &str,
    probe_port: u16,
    timeout: Duration,
) -> LatencyResult {
    let t0 = Instant::now();
    let mut stream = match TcpStream::connect(("127.0.0.1", socks_port)).await {
        Ok(s) => s,
        Err(e) => {
            return LatencyResult {
                tcp_ms: None,
                http_ms: None,
                http_status: None,
                error: Some(e.to_string()),
            };
        }
    };
    let tcp_ms = t0.elapsed().as_millis() as u64;
    let fut = async {
        // SOCKS5 greeting: no auth
        stream.write_all(&[0x05, 0x01, 0x00]).await?;
        let mut resp = [0u8; 2];
        stream.read_exact(&mut resp).await?;
        if resp != [0x05, 0x00] {
            return Err(std::io::Error::other("socks5 auth negotiation failed"));
        }
        let mut req = vec![0x05, 0x01, 0x00];
        match probe_host.parse::<std::net::IpAddr>() {
            Ok(std::net::IpAddr::V4(ip)) => {
                req.push(0x01);
                req.extend_from_slice(&ip.octets());
            }
            Ok(std::net::IpAddr::V6(ip)) => {
                req.push(0x04);
                req.extend_from_slice(&ip.octets());
            }
            Err(_) => {
                let len = u8::try_from(probe_host.len())
                    .map_err(|_| std::io::Error::other("host too long"))?;
                req.extend_from_slice(&[0x03, len]);
                req.extend_from_slice(probe_host.as_bytes());
            }
        }
        req.extend_from_slice(&probe_port.to_be_bytes());
        stream.write_all(&req).await?;
        let mut head = [0u8; 4];
        stream.read_exact(&mut head).await?;
        if head[1] != 0x00 {
            return Err(std::io::Error::other(format!(
                "socks5 connect refused: {}",
                head[1]
            )));
        }
        // skip bound address
        match head[3] {
            0x01 => {
                let mut b = [0u8; 6];
                stream.read_exact(&mut b).await?;
            }
            0x03 => {
                let mut l = [0u8; 1];
                stream.read_exact(&mut l).await?;
                let mut b = vec![0u8; l[0] as usize + 2];
                stream.read_exact(&mut b).await?;
            }
            0x04 => {
                let mut b = [0u8; 18];
                stream.read_exact(&mut b).await?;
            }
            _ => return Err(std::io::Error::other("bad socks5 atyp")),
        }
        let t1 = Instant::now();
        let get = format!(
            "GET / HTTP/1.1\r\nHost: {probe_host}\r\nConnection: close\r\nUser-Agent: vrt-connect-probe\r\n\r\n"
        );
        stream.write_all(get.as_bytes()).await?;
        let mut buf = [0u8; 64];
        let n = stream.read(&mut buf).await?;
        if n == 0 {
            return Err(std::io::Error::other("empty response"));
        }
        let http_ms = t1.elapsed().as_millis() as u64;
        let status = parse_http_status(&buf[..n]);
        Ok::<_, std::io::Error>((tcp_ms, http_ms, status))
    };
    match tokio::time::timeout(timeout, fut).await {
        Ok(Ok((tcp_ms, http_ms, status))) => LatencyResult {
            tcp_ms: Some(tcp_ms),
            http_ms: Some(http_ms),
            http_status: status,
            error: None,
        },
        Ok(Err(e)) => LatencyResult {
            tcp_ms: Some(tcp_ms),
            http_ms: None,
            http_status: None,
            error: Some(e.to_string()),
        },
        Err(_) => LatencyResult {
            tcp_ms: Some(tcp_ms),
            http_ms: None,
            http_status: None,
            error: Some("timeout".into()),
        },
    }
}

fn parse_http_status(head: &[u8]) -> Option<u16> {
    let text = std::str::from_utf8(head).ok()?;
    let first = text.lines().next()?;
    let mut parts = first.split_whitespace();
    if !parts.next()?.starts_with("HTTP/") {
        return None;
    }
    parts.next()?.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn http_status_parsed() {
        assert_eq!(parse_http_status(b"HTTP/1.1 204 No Content\r\n"), Some(204));
        assert_eq!(parse_http_status(b"garbage"), None);
    }

    #[tokio::test]
    async fn closed_port_reports_error_not_fake_success() {
        // Port 1 is reserved and never listens.
        let r = probe_socks5(1, "example.com", 80, Duration::from_secs(2)).await;
        assert!(r.http_ms.is_none());
        assert!(r.error.is_some());
    }
}
