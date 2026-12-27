//! Built-in local SOCKS5 proxy pool relay (RFC 1928) and proxy health tester,
//! replacing `electron/class/socks5.js` with non-blocking async Tokio I/O.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::Arc;
use std::time::{Duration, Instant};

use dashmap::DashMap;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::oneshot;

use crate::error::{BtError, Result};
use crate::models::{ProxyInfo, ProxyType};

#[derive(Clone, Default)]
pub struct Socks5RoutingTable {
    /// Target host/IP -> upstream ProxyInfo.
    routes: Arc<DashMap<String, ProxyInfo>>,
}

impl Socks5RoutingTable {
    pub fn set_route(&self, target_host: impl Into<String>, proxy: ProxyInfo) {
        self.routes.insert(target_host.into(), proxy);
    }

    pub fn remove_route(&self, target_host: &str) {
        self.routes.remove(target_host);
    }

    pub fn resolve(&self, target_host: &str) -> Option<ProxyInfo> {
        self.routes.get(target_host).map(|r| r.clone())
    }
}

pub struct Socks5RelayServer {
    pub addr: SocketAddr,
    pub routes: Socks5RoutingTable,
    shutdown_tx: Option<oneshot::Sender<()>>,
}

impl Socks5RelayServer {
    pub async fn start(bind_addr: SocketAddr) -> Result<Self> {
        let listener = TcpListener::bind(bind_addr).await?;
        let addr = listener.local_addr()?;
        let routes = Socks5RoutingTable::default();
        let routes_clone = routes.clone();
        let (shutdown_tx, mut shutdown_rx) = oneshot::channel();

        tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = &mut shutdown_rx => break,
                    accepted = listener.accept() => {
                        match accepted {
                            Ok((stream, _peer)) => {
                                let rt = routes_clone.clone();
                                tokio::spawn(async move {
                                    if let Err(err) = handle_socks5_client(stream, rt).await {
                                        tracing::debug!("socks5 relay session ended: {err}");
                                    }
                                });
                            }
                            Err(e) => {
                                tracing::warn!("socks5 accept error: {e}");
                                break;
                            }
                        }
                    }
                }
            }
        });

        Ok(Self {
            addr,
            routes,
            shutdown_tx: Some(shutdown_tx),
        })
    }

    pub fn stop(&mut self) {
        if let Some(tx) = self.shutdown_tx.take() {
            let _ = tx.send(());
        }
    }
}

impl Drop for Socks5RelayServer {
    fn drop(&mut self) {
        self.stop();
    }
}

async fn handle_socks5_client(mut client: TcpStream, routes: Socks5RoutingTable) -> Result<()> {
    let _ = client.set_nodelay(true);
    // 1. Greeting: VER(1) NMETHODS(1) METHODS(N)
    let mut head = [0u8; 2];
    client.read_exact(&mut head).await?;
    if head[0] != 0x05 {
        return Err(BtError::Proxy("unsupported socks version".into()));
    }
    let nmethods = head[1] as usize;
    let mut methods = vec![0u8; nmethods];
    client.read_exact(&mut methods).await?;
    // Respond NO AUTH REQUIRED (0x00)
    client.write_all(&[0x05, 0x00]).await?;

    // 2. Request: VER(1) CMD(1) RSV(1) ATYP(1) DST.ADDR DST.PORT(2)
    let mut req_head = [0u8; 4];
    client.read_exact(&mut req_head).await?;
    if req_head[0] != 0x05 || req_head[1] != 0x01 {
        let _ = client.write_all(&[0x05, 0x07, 0x00, 0x01, 0, 0, 0, 0, 0, 0]).await;
        return Err(BtError::Proxy("only CONNECT command is supported".into()));
    }
    let target_host = match req_head[3] {
        0x01 => {
            let mut ip = [0u8; 4];
            client.read_exact(&mut ip).await?;
            IpAddr::V4(Ipv4Addr::from(ip)).to_string()
        }
        0x03 => {
            let mut len = [0u8; 1];
            client.read_exact(&mut len).await?;
            let mut dom = vec![0u8; len[0] as usize];
            client.read_exact(&mut dom).await?;
            String::from_utf8(dom).map_err(|_| BtError::Proxy("invalid domain utf-8".into()))?
        }
        0x04 => {
            let mut ip = [0u8; 16];
            client.read_exact(&mut ip).await?;
            IpAddr::V6(Ipv6Addr::from(ip)).to_string()
        }
        _ => {
            let _ = client.write_all(&[0x05, 0x08, 0x00, 0x01, 0, 0, 0, 0, 0, 0]).await;
            return Err(BtError::Proxy("unsupported ATYP".into()));
        }
    };
    let mut port_buf = [0u8; 2];
    client.read_exact(&mut port_buf).await?;
    let target_port = u16::from_be_bytes(port_buf);

    let upstream = match routes.resolve(&target_host) {
        Some(proxy) => connect_via_proxy(&target_host, target_port, &proxy).await,
        None => tokio::time::timeout(
            Duration::from_secs(10),
            TcpStream::connect((target_host.as_str(), target_port)),
        )
        .await
        .map_err(|_| BtError::Proxy("direct connect timed out".into()))
        .and_then(|r| r.map_err(BtError::from)),
    };

    let mut upstream = match upstream {
        Ok(s) => {
            let _ = s.set_nodelay(true);
            s
        }
        Err(err) => {
            let _ = client.write_all(&[0x05, 0x05, 0x00, 0x01, 0, 0, 0, 0, 0, 0]).await;
            return Err(err);
        }
    };

    client
        .write_all(&[0x05, 0x00, 0x00, 0x01, 0, 0, 0, 0, 0, 0])
        .await?;
    let _ = tokio::io::copy_bidirectional(&mut client, &mut upstream).await;
    Ok(())
}

/// Establishes a raw TCP tunnel to `target_host:target_port` via an upstream HTTP CONNECT or SOCKS5 proxy.
pub async fn connect_via_proxy(
    target_host: &str,
    target_port: u16,
    proxy: &ProxyInfo,
) -> Result<TcpStream> {
    tokio::time::timeout(
        Duration::from_secs(10),
        connect_via_proxy_inner(target_host, target_port, proxy),
    )
    .await
    .map_err(|_| {
        BtError::Proxy(format!(
            "proxy tunnel connect timed out ({}:{})",
            proxy.proxy_ip, proxy.proxy_port
        ))
    })?
}

async fn connect_via_proxy_inner(
    target_host: &str,
    target_port: u16,
    proxy: &ProxyInfo,
) -> Result<TcpStream> {
    let mut stream = TcpStream::connect((proxy.proxy_ip.as_str(), proxy.proxy_port)).await?;
    let _ = stream.set_nodelay(true);
    match proxy.proxy_type {
        ProxyType::Http | ProxyType::Https => {
            use base64::Engine as _;
            let mut req = format!(
                "CONNECT {target_host}:{target_port} HTTP/1.1\r\nHost: {target_host}:{target_port}\r\n"
            );
            if !proxy.proxy_username.is_empty() || !proxy.proxy_password.is_empty() {
                let cred = base64::engine::general_purpose::STANDARD
                    .encode(format!("{}:{}", proxy.proxy_username, proxy.proxy_password));
                req.push_str(&format!("Proxy-Authorization: Basic {cred}\r\n"));
            }
            req.push_str("\r\n");
            stream.write_all(req.as_bytes()).await?;

            let mut resp = Vec::with_capacity(256);
            let mut byte = [0u8; 1];
            while !resp.ends_with(b"\r\n\r\n") && resp.len() < 4096 {
                stream.read_exact(&mut byte).await?;
                resp.push(byte[0]);
            }
            let head_str = String::from_utf8_lossy(&resp);
            if !head_str.contains(" 200 ") {
                return Err(BtError::Proxy(format!(
                    "HTTP CONNECT proxy rejected: {}",
                    head_str.lines().next().unwrap_or("unknown")
                )));
            }
            Ok(stream)
        }
        ProxyType::Socks5 => {
            let has_auth = !proxy.proxy_username.is_empty() || !proxy.proxy_password.is_empty();
            if has_auth {
                stream.write_all(&[0x05, 0x02, 0x00, 0x02]).await?;
            } else {
                stream.write_all(&[0x05, 0x01, 0x00]).await?;
            }
            let mut method_resp = [0u8; 2];
            stream.read_exact(&mut method_resp).await?;
            if method_resp[0] != 0x05 {
                return Err(BtError::Proxy("upstream proxy is not SOCKS5".into()));
            }
            if method_resp[1] == 0x02 {
                let u = proxy.proxy_username.as_bytes();
                let p = proxy.proxy_password.as_bytes();
                let mut auth_req = Vec::with_capacity(3 + u.len() + p.len());
                auth_req.push(0x01);
                auth_req.push(u.len() as u8);
                auth_req.extend_from_slice(u);
                auth_req.push(p.len() as u8);
                auth_req.extend_from_slice(p);
                stream.write_all(&auth_req).await?;
                let mut auth_resp = [0u8; 2];
                stream.read_exact(&mut auth_resp).await?;
                if auth_resp[1] != 0x00 {
                    return Err(BtError::Proxy("SOCKS5 authentication failed".into()));
                }
            } else if method_resp[1] != 0x00 {
                return Err(BtError::Proxy("SOCKS5 no acceptable auth method".into()));
            }

            let mut conn_req = Vec::with_capacity(7 + target_host.len());
            if let Ok(ip) = target_host.parse::<IpAddr>() {
                match ip {
                    IpAddr::V4(v4) => {
                        conn_req.extend_from_slice(&[0x05, 0x01, 0x00, 0x01]);
                        conn_req.extend_from_slice(&v4.octets());
                    }
                    IpAddr::V6(v6) => {
                        conn_req.extend_from_slice(&[0x05, 0x01, 0x00, 0x04]);
                        conn_req.extend_from_slice(&v6.octets());
                    }
                }
            } else {
                let host_bytes = target_host.as_bytes();
                conn_req.extend_from_slice(&[0x05, 0x01, 0x00, 0x03, host_bytes.len() as u8]);
                conn_req.extend_from_slice(host_bytes);
            }
            conn_req.extend_from_slice(&target_port.to_be_bytes());
            stream.write_all(&conn_req).await?;

            let mut reply = [0u8; 4];
            stream.read_exact(&mut reply).await?;
            if reply[1] != 0x00 {
                return Err(BtError::Proxy(format!(
                    "SOCKS5 upstream connect failed, code={}",
                    reply[1]
                )));
            }
            match reply[3] {
                0x01 => {
                    let mut skip = [0u8; 6];
                    stream.read_exact(&mut skip).await?;
                }
                0x03 => {
                    let mut l = [0u8; 1];
                    stream.read_exact(&mut l).await?;
                    let mut skip = vec![0u8; l[0] as usize + 2];
                    stream.read_exact(&mut skip).await?;
                }
                0x04 => {
                    let mut skip = [0u8; 18];
                    stream.read_exact(&mut skip).await?;
                }
                _ => {}
            }
            Ok(stream)
        }
    }
}

/// Tests proxy reachability and returns round-trip latency in milliseconds.
pub async fn test_proxy_connectivity(proxy: &ProxyInfo) -> Result<u64> {
    let client = reqwest::Client::builder()
        .danger_accept_invalid_certs(true)
        .connect_timeout(Duration::from_secs(5))
        .timeout(Duration::from_secs(6))
        .tcp_nodelay(true)
        .proxy(reqwest::Proxy::all(proxy.to_url_string())?)
        .build()?;
    let start = Instant::now();
    let resp = client.get("https://www.bt.cn/api/panel/get_ip_info").send().await?;
    if !resp.status().is_success() {
        return Err(BtError::Proxy(format!("probe returned HTTP {}", resp.status())));
    }
    Ok(start.elapsed().as_millis() as u64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn local_socks5_relay_tunnels_tcp() {
        // Start an echo TCP server
        let echo_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let echo_addr = echo_listener.local_addr().unwrap();
        tokio::spawn(async move {
            if let Ok((mut s, _)) = echo_listener.accept().await {
                let mut buf = [0u8; 32];
                let n = s.read(&mut buf).await.unwrap();
                s.write_all(&buf[..n]).await.unwrap();
            }
        });

        let relay = Socks5RelayServer::start("127.0.0.1:0".parse().unwrap())
            .await
            .unwrap();
        let proxy = ProxyInfo {
            proxy_id: 1,
            proxy_name: "local".into(),
            proxy_ip: relay.addr.ip().to_string(),
            proxy_port: relay.addr.port(),
            proxy_status: 0,
            proxy_type: ProxyType::Socks5,
            proxy_username: String::new(),
            proxy_password: String::new(),
            addtime: 0,
            update_time: 0,
        };

        let mut tun = connect_via_proxy("127.0.0.1", echo_addr.port(), &proxy)
            .await
            .unwrap();
        tun.write_all(b"ping-bt-core").await.unwrap();
        let mut reply = [0u8; 12];
        tun.read_exact(&mut reply).await.unwrap();
        assert_eq!(&reply, b"ping-bt-core");
    }
}
