use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Semaphore;

pub const ALLOWED_HOSTS: &[&str] = &[
    "pypi.org",
    "files.pythonhosted.org",
    "registry.npmjs.org",
    "index.crates.io",
    "static.crates.io",
    "proxy.golang.org",
    "sum.golang.org",
    "rubygems.org",
];

#[derive(Clone, Debug)]
pub struct ProxyConfig {
    pub idle_timeout: Duration,
    pub max_tunnels: usize,
}

impl Default for ProxyConfig {
    fn default() -> Self {
        Self {
            idle_timeout: Duration::from_secs(30),
            max_tunnels: 64,
        }
    }
}

pub fn is_forbidden_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_forbidden_v4(v4),
        IpAddr::V6(v6) => {
            if let Some(v4) = v6.to_ipv4_mapped() {
                return is_forbidden_v4(v4);
            }
            let s = v6.segments();
            v6.is_loopback()
                || v6.is_unspecified()
                || v6.is_multicast()
                || (s[0] & 0xffc0) == 0xfe80
                || (s[0] & 0xfe00) == 0xfc00
        }
    }
}

fn is_forbidden_v4(v4: Ipv4Addr) -> bool {
    let o = v4.octets();
    v4.is_loopback()
        || v4.is_private()
        || v4.is_link_local()
        || v4.is_unspecified()
        || v4.is_broadcast()
        || v4.is_multicast()
        || o[0] == 0
        || (o[0] == 100 && (o[1] & 0xc0) == 64)
        || (o[0] & 0xf0) == 0xf0
        || (o[0] == 192 && o[1] == 0 && o[2] == 0)
        || (o[0] == 198 && (o[1] & 0xfe) == 18)
}

pub async fn serve_proxy(
    listener: TcpListener,
    config: ProxyConfig,
) -> std::io::Result<()> {
    let sem = Arc::new(Semaphore::new(config.max_tunnels.max(1)));
    loop {
        let (stream, _) = listener.accept().await?;
        let Ok(permit) = sem.clone().try_acquire_owned() else {
            tokio::spawn(async move {
                let mut stream = stream;
                let _ = stream
                    .write_all(b"HTTP/1.1 503 Service Unavailable\r\n\r\n")
                    .await;
            });
            continue;
        };
        let config = config.clone();
        tokio::spawn(async move {
            let _permit = permit;
            let _ = handle_connect(stream, config).await;
        });
    }
}

async fn handle_connect(mut stream: TcpStream, config: ProxyConfig) -> std::io::Result<()> {
    let mut head = Vec::with_capacity(512);
    let mut tmp = [0u8; 1024];
    loop {
        let n = stream.read(&mut tmp).await?;
        if n == 0 {
            return Ok(());
        }
        head.extend_from_slice(&tmp[..n]);
        if head.windows(4).any(|w| w == b"\r\n\r\n") {
            break;
        }
        if head.len() > 16384 {
            refuse(&mut stream, "400 Bad Request", "Request headers too large.").await?;
            return Ok(());
        }
    }
    let text = String::from_utf8_lossy(&head);
    let first = text.lines().next().unwrap_or("");
    let mut parts = first.split_whitespace();
    let method = parts.next().unwrap_or("");
    let target = parts.next().unwrap_or("");
    if method != "CONNECT" {
        refuse(&mut stream, "405 Method Not Allowed", "Only CONNECT tunnels are allowed.").await?;
        return Ok(());
    }
    let Some((host, port)) = target.rsplit_once(':') else {
        refuse(&mut stream, "400 Bad Request", "Target must be host:443.").await?;
        return Ok(());
    };
    let host = host.to_ascii_lowercase();
    if port != "443" {
        refuse(&mut stream, "403 Forbidden", "Only port 443 is allowed.").await?;
        return Ok(());
    }
    if !ALLOWED_HOSTS.iter().any(|h| *h == host) {
        refuse(&mut stream, "403 Forbidden", "Host is not allowed.").await?;
        return Ok(());
    }
    let addrs: Vec<SocketAddr> = match tokio::net::lookup_host((host.as_str(), 443)).await {
        Ok(it) => it.collect(),
        Err(_) => {
            refuse(&mut stream, "502 Bad Gateway", "Host could not be resolved.").await?;
            return Ok(());
        }
    };
    if addrs.is_empty() || addrs.iter().any(|a| is_forbidden_ip(a.ip())) {
        refuse(&mut stream, "403 Forbidden", "Resolved address is not allowed.").await?;
        return Ok(());
    }
    let upstream = match TcpStream::connect(addrs[0]).await {
        Ok(s) => s,
        Err(_) => {
            refuse(&mut stream, "502 Bad Gateway", "Upstream connection failed.").await?;
            return Ok(());
        }
    };
    stream
        .write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n")
        .await?;
    tunnel(stream, upstream, config.idle_timeout).await
}

async fn refuse(stream: &mut TcpStream, status: &str, msg: &str) -> std::io::Result<()> {
    let body = format!("{status}\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{msg}\n", msg.len() + 1);
    stream.write_all(body.as_bytes()).await
}

async fn tunnel(
    client: TcpStream,
    upstream: TcpStream,
    idle: Duration,
) -> std::io::Result<()> {
    let (mut cr, mut cw) = client.into_split();
    let (mut ur, mut uw) = upstream.into_split();
    let mut cbuf = [0u8; 8192];
    let mut ubuf = [0u8; 8192];
    loop {
        tokio::select! {
            r = cr.read(&mut cbuf) => {
                match r {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        if uw.write_all(&cbuf[..n]).await.is_err() { break; }
                    }
                }
            }
            r = ur.read(&mut ubuf) => {
                match r {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        if cw.write_all(&ubuf[..n]).await.is_err() { break; }
                    }
                }
            }
            _ = tokio::time::sleep(idle) => break,
        }
    }
    Ok(())
}

#[allow(dead_code)]
fn _ipv6_guard(_: Ipv6Addr) {}
