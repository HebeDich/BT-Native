//! Per-panel isolated HTTP/HTTPS + WebSocket reverse proxy listener (`127.0.0.1:<port>`).
//!
//! Giving every BT-Panel its own sticky loopback port yields:
//! 1. Stable per-panel origin `http://127.0.0.1:<port>` (origin-scoped Web Storage stays per panel).
//!    Note: HTTP cookies ignore port numbers and are scoped to `127.0.0.1`, so callers must ALSO
//!    isolate each panel's WebView browser profile / data store to keep cookies per panel.
//! 2. Zero HTML/JS/CSS path rewriting (absolute `/static/...` & AJAX routes work verbatim).
//! 3. Full bypass of remote self-signed TLS certificates, per-panel SOCKS5/HTTP proxy routing,
//!    automatic HTTP Basic Auth injection, and tracked downloads into SQLite `panel_download`.

use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::Router;
use axum::body::Body;
use axum::extract::{FromRequestParts, Request, State, WebSocketUpgrade};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::any;
use axum::serve::ListenerExt as _;
use bt_core::{
    BtDatabase, EventBus, PanelDownload, PanelInfo, ProxyInfo, WorkspaceEvent,
};
use dashmap::DashMap;
use futures_util::StreamExt;
use tokio::io::AsyncWriteExt;
use tokio::net::TcpListener;
use tokio::sync::oneshot;
use url::Url;

use crate::ws::{WsForwardHeaders, bridge_websocket};

#[derive(Clone)]
struct PanelRouteState {
    panel_id: i64,
    upstream_origin: String, // e.g. "https://10.0.0.5:8888"
    local_origin: String,    // e.g. "http://127.0.0.1:54321"
    basic_auth_header: Option<String>,
    proxy: Option<ProxyInfo>,
    client: reqwest::Client,
    db: Option<BtDatabase>,
    event_bus: EventBus,
    downloads_dir: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct GatewayConfigKey {
    upstream_origin: String,
    proxy_url: Option<String>,
    basic_auth_header: Option<String>,
}

pub struct ActivePanelGateway {
    pub panel_id: i64,
    pub local_addr: SocketAddr,
    pub upstream_origin: String,
    config_key: GatewayConfigKey,
    shutdown_tx: Option<oneshot::Sender<()>>,
}

impl ActivePanelGateway {
    pub fn local_origin(&self) -> String {
        format!("http://127.0.0.1:{}", self.local_addr.port())
    }

    /// Maps a remote full URL (e.g. `https://host:8888/login?tmp_token=xxx`)
    /// onto this panel's local loopback origin (`http://127.0.0.1:<port>/login?tmp_token=xxx`).
    pub fn map_url(&self, remote_url: &str) -> String {
        map_remote_url_to_local(self.local_addr, remote_url)
    }

    pub fn shutdown(&mut self) {
        if let Some(tx) = self.shutdown_tx.take() {
            let _ = tx.send(());
        }
    }
}

/// Extracts the canonical `scheme://host[:port]` origin from a remote panel URL.
pub fn extract_upstream_origin(raw_url: &str) -> Option<String> {
    let parsed = Url::parse(raw_url.trim()).ok()?;
    let host = parsed.host_str()?;
    Some(format!(
        "{}://{}{}",
        parsed.scheme(),
        host,
        parsed.port().map(|p| format!(":{p}")).unwrap_or_default()
    ))
}

/// Preferred loopback port base (`20000..48000`, below Windows' default ephemeral range `49152..`).
const PREFERRED_PORT_BASE: u16 = 20_000;
const PREFERRED_PORT_SPAN: u16 = 28_000;

/// Deterministically maps `panel_id` to a preferred loopback port so a given panel keeps the
/// same origin (`http://127.0.0.1:<port>`) across tab close/reopen and app restarts instead of
/// inheriting whichever origin the OS ephemeral port allocator hands out next.
pub fn preferred_panel_port(panel_id: i64) -> u16 {
    let mut z = panel_id as u64;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^= z >> 31;
    PREFERRED_PORT_BASE + ((z % u64::from(PREFERRED_PORT_SPAN)) as u16)
}

/// Binds a loopback TCP listener preferring `panel`'s deterministic port, probing a small
/// deterministic window on collision (e.g. external app occupying the port) and finally
/// falling back to an OS-assigned ephemeral port so opening a panel never fails on busy ports.
async fn bind_panel_listener(panel_id: i64) -> std::io::Result<TcpListener> {
    let preferred = preferred_panel_port(panel_id);
    if let Ok(listener) = TcpListener::bind(("127.0.0.1", preferred)).await {
        return Ok(listener);
    }
    for offset in 1..64u16 {
        let candidate =
            PREFERRED_PORT_BASE + (preferred - PREFERRED_PORT_BASE + offset) % PREFERRED_PORT_SPAN;
        if let Ok(listener) = TcpListener::bind(("127.0.0.1", candidate)).await {
            return Ok(listener);
        }
    }
    TcpListener::bind("127.0.0.1:0").await
}

/// Maps a remote panel URL onto a local loopback gateway address while preserving path & query.
pub fn map_remote_url_to_local(local_addr: SocketAddr, remote_url: &str) -> String {
    let origin = format!("http://127.0.0.1:{}", local_addr.port());
    if let Ok(parsed) = Url::parse(remote_url) {
        let mut path_and_q = parsed.path().to_string();
        if let Some(q) = parsed.query() {
            path_and_q.push('?');
            path_and_q.push_str(q);
        }
        format!("{origin}{path_and_q}")
    } else {
        format!("{origin}/")
    }
}

impl Drop for ActivePanelGateway {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// Manages dedicated loopback reverse proxy servers for all currently open BT-Panel tabs.
#[derive(Clone)]
pub struct PanelGatewayManager {
    gateways: Arc<DashMap<i64, Arc<tokio::sync::Mutex<ActivePanelGateway>>>>,
    db: Option<BtDatabase>,
    event_bus: EventBus,
    downloads_dir: PathBuf,
}

impl PanelGatewayManager {
    pub fn new(db: Option<BtDatabase>, event_bus: EventBus, downloads_dir: PathBuf) -> Self {
        Self {
            gateways: Arc::new(DashMap::new()),
            db,
            event_bus,
            downloads_dir,
        }
    }

    /// Ensures a dedicated loopback proxy exists for `panel` and returns its local origin + mapped entry URL.
    ///
    /// If the panel's URL, upstream proxy, or Basic Auth credentials changed since the gateway was
    /// started, the stale gateway is recycled automatically so new settings take effect immediately.
    pub async fn ensure_panel(
        &self,
        panel: &PanelInfo,
        proxy: Option<ProxyInfo>,
        entry_remote_url: &str,
    ) -> anyhow::Result<(SocketAddr, String)> {
        let upstream_origin = extract_upstream_origin(&panel.url)
            .or_else(|| extract_upstream_origin(entry_remote_url))
            .ok_or_else(|| anyhow::anyhow!("invalid panel url: {}", panel.url))?;

        let basic_auth_header = if !panel.username.is_empty() && !panel.password.is_empty() {
            use base64::Engine as _;
            let enc = base64::engine::general_purpose::STANDARD
                .encode(format!("{}:{}", panel.username, panel.password));
            Some(format!("Basic {enc}"))
        } else {
            None
        };

        let proxy_url = proxy.as_ref().map(ProxyInfo::to_url_string);
        let desired_key = GatewayConfigKey {
            upstream_origin: upstream_origin.clone(),
            proxy_url: proxy_url.clone(),
            basic_auth_header: basic_auth_header.clone(),
        };

        if let Some(existing) = self.gateways.get(&panel.panel_id) {
            let gw = existing.lock().await;
            if gw.config_key == desired_key {
                return Ok((gw.local_addr, gw.map_url(entry_remote_url)));
            }
            drop(gw);
            drop(existing);
            self.close_panel(panel.panel_id).await;
        }

        let mut client_builder = reqwest::Client::builder()
            .danger_accept_invalid_certs(true)
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(10))
            .read_timeout(Duration::from_secs(60))
            .pool_max_idle_per_host(32)
            .pool_idle_timeout(Duration::from_secs(90))
            .tcp_nodelay(true)
            .tcp_keepalive(Duration::from_secs(30));

        if let Some(ref url_str) = proxy_url {
            client_builder = client_builder.proxy(reqwest::Proxy::all(url_str)?);
        } else {
            // Direct panels must never silently inherit system/environment HTTP_PROXY settings.
            client_builder = client_builder.no_proxy();
        }
        let client = client_builder.build()?;

        let listener = bind_panel_listener(panel.panel_id).await?;
        let local_addr = listener.local_addr()?;
        let local_origin = format!("http://127.0.0.1:{}", local_addr.port());

        // Pre-warm a single upstream TCP+TLS(+proxy) connection in the background so the
        // first WebView navigation hits an already-pooled connection instead of waiting on
        // cold proxy + TLS handshakes.
        let warm_client = client.clone();
        let warm_url = format!("{upstream_origin}/");
        tokio::spawn(async move {
            let _ = tokio::time::timeout(
                Duration::from_secs(4),
                warm_client.head(&warm_url).send(),
            )
            .await;
        });

        let route_state = PanelRouteState {
            panel_id: panel.panel_id,
            upstream_origin: upstream_origin.clone(),
            local_origin,
            basic_auth_header,
            proxy,
            client,
            db: self.db.clone(),
            event_bus: self.event_bus.clone(),
            downloads_dir: self.downloads_dir.clone(),
        };

        let app = Router::new()
            .route("/", any(handle_request))
            .route("/{*path}", any(handle_request))
            .with_state(route_state);

        let (shutdown_tx, shutdown_rx) = oneshot::channel::<()>();
        let listener = listener.tap_io(|tcp_stream| {
            let _ = tcp_stream.set_nodelay(true);
        });
        tokio::spawn(async move {
            let server = axum::serve(listener, app).with_graceful_shutdown(async move {
                let _ = shutdown_rx.await;
            });
            if let Err(err) = server.await {
                tracing::warn!("panel reverse proxy exited with error: {err}");
            }
        });

        let gw = ActivePanelGateway {
            panel_id: panel.panel_id,
            local_addr,
            upstream_origin,
            config_key: desired_key,
            shutdown_tx: Some(shutdown_tx),
        };
        let mapped_url = gw.map_url(entry_remote_url);
        self.gateways
            .insert(panel.panel_id, Arc::new(tokio::sync::Mutex::new(gw)));
        Ok((local_addr, mapped_url))
    }

    pub async fn close_panel(&self, panel_id: i64) {
        if let Some((_, entry)) = self.gateways.remove(&panel_id) {
            entry.lock().await.shutdown();
        }
    }

    pub async fn close_all(&self) {
        let ids: Vec<i64> = self.gateways.iter().map(|e| *e.key()).collect();
        for id in ids {
            self.close_panel(id).await;
        }
    }

    pub fn active_count(&self) -> usize {
        self.gateways.len()
    }
}

fn is_hop_by_hop_header(name: &header::HeaderName) -> bool {
    let s = name.as_str();
    s.eq_ignore_ascii_case("connection")
        || s.eq_ignore_ascii_case("keep-alive")
        || s.eq_ignore_ascii_case("proxy-authenticate")
        || s.eq_ignore_ascii_case("proxy-authorization")
        || s.eq_ignore_ascii_case("te")
        || s.eq_ignore_ascii_case("trailers")
        || s.eq_ignore_ascii_case("transfer-encoding")
        || s.eq_ignore_ascii_case("upgrade")
}

async fn handle_request(State(state): State<PanelRouteState>, req: Request) -> Response {
    let started = Instant::now();
    let path_and_query = req
        .uri()
        .path_and_query()
        .map(|pq| pq.as_str())
        .unwrap_or("/")
        .to_string();
    let upstream_url = format!("{}{}", state.upstream_origin, path_and_query);

    // 1. WebSocket Upgrade (BT-Panel web terminal, realtime log tail, file task updates)
    let is_ws = req
        .headers()
        .get(header::UPGRADE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.eq_ignore_ascii_case("websocket"));
    if is_ws {
        let (mut parts, _body) = req.into_parts();
        if let Ok(ws_upgrade) = WebSocketUpgrade::from_request_parts(&mut parts, &state).await {
            let cookie = parts
                .headers
                .get(header::COOKIE)
                .and_then(|v| v.to_str().ok())
                .map(ToOwned::to_owned);
            let authorization = parts
                .headers
                .get(header::AUTHORIZATION)
                .and_then(|v| v.to_str().ok())
                .map(ToOwned::to_owned)
                .or_else(|| state.basic_auth_header.clone());
            let origin = parts
                .headers
                .get(header::ORIGIN)
                .and_then(|v| v.to_str().ok())
                .map(|s| s.replace(&state.local_origin, &state.upstream_origin))
                .or_else(|| Some(state.upstream_origin.clone()));
            let user_agent = parts
                .headers
                .get(header::USER_AGENT)
                .and_then(|v| v.to_str().ok())
                .map(ToOwned::to_owned);
            let protocol = parts
                .headers
                .get(header::SEC_WEBSOCKET_PROTOCOL)
                .and_then(|v| v.to_str().ok())
                .map(ToOwned::to_owned);
            let proxy = state.proxy.clone();
            let ws_headers = WsForwardHeaders {
                cookie,
                authorization,
                origin,
                user_agent,
                protocol,
            };
            return ws_upgrade.on_upgrade(move |socket| async move {
                bridge_websocket(socket, &upstream_url, ws_headers, proxy).await;
            });
        }
        return (StatusCode::BAD_REQUEST, "invalid websocket upgrade request").into_response();
    }

    // 2. HTTP / HTTPS request forwarding
    let method = req.method().clone();
    let has_content_length = req.headers().contains_key(header::CONTENT_LENGTH);
    let has_transfer_encoding = req.headers().contains_key(header::TRANSFER_ENCODING);
    let content_length_hint = req
        .headers()
        .get(header::CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.parse::<u64>().ok());

    let mut fwd_headers = HeaderMap::new();
    let mut has_auth = false;
    for (name, val) in req.headers() {
        if name == header::HOST || name == header::CONTENT_LENGTH || is_hop_by_hop_header(name) {
            continue;
        }
        if name == header::AUTHORIZATION {
            has_auth = true;
        }
        // Rewrite Origin / Referer back to upstream origin so panel CSRF checks pass!
        if name == header::ORIGIN || name == header::REFERER {
            if let Ok(s) = val.to_str() {
                let replaced = s.replace(&state.local_origin, &state.upstream_origin);
                if let Ok(hv) = HeaderValue::from_str(&replaced) {
                    fwd_headers.append(name, hv);
                    continue;
                }
            }
        }
        fwd_headers.append(name, val.clone());
    }

    if !has_auth {
        if let Some(ref auth) = state.basic_auth_header {
            if let Ok(hv) = HeaderValue::from_str(auth) {
                fwd_headers.insert(header::AUTHORIZATION, hv);
            }
        }
    }

    let mut req_builder = state
        .client
        .request(method.clone(), &upstream_url)
        .headers(fwd_headers);

    // Avoid buffering GET/HEAD/DELETE/OPTIONS or streaming large uploads through RAM.
    // For small requests with a known Content-Length (<= 256 KB, e.g. login / AJAX form POSTs),
    // buffer into reusable `Bytes` so reqwest sends exact `Content-Length` rather than
    // `Transfer-Encoding: chunked` (some legacy Python/gevent/Flask BT-Panel endpoints reject
    // or stall on chunked POST bodies). Larger bodies stream directly without full buffering.
    const SMALL_BODY_INLINE_LIMIT: usize = 256 * 1024;
    let may_have_body = !matches!(method, Method::GET | Method::HEAD | Method::OPTIONS)
        && (has_transfer_encoding
            || content_length_hint.unwrap_or(0) > 0
            || (!has_content_length && matches!(method, Method::POST | Method::PUT | Method::PATCH)));
    if may_have_body {
        if !has_transfer_encoding
            && content_length_hint.is_some_and(|len| len <= SMALL_BODY_INLINE_LIMIT as u64)
        {
            let body_bytes = match axum::body::to_bytes(req.into_body(), SMALL_BODY_INLINE_LIMIT).await
            {
                Ok(b) => b,
                Err(e) => {
                    return (StatusCode::BAD_REQUEST, format!("body read failed: {e}"))
                        .into_response();
                }
            };
            req_builder = req_builder.body(body_bytes);
        } else {
            if let Some(len) = content_length_hint {
                if let Ok(hv) = HeaderValue::from_str(&len.to_string()) {
                    req_builder = req_builder.header(header::CONTENT_LENGTH, hv);
                }
            }
            let stream = req.into_body().into_data_stream();
            req_builder = req_builder.body(reqwest::Body::wrap_stream(stream));
        }
    }

    let upstream_resp = match req_builder.send().await {
        Ok(r) => r,
        Err(e) => {
            tracing::warn!(
                panel_id = state.panel_id,
                method = %method,
                path = %path_and_query,
                elapsed_ms = started.elapsed().as_millis(),
                "BT-Panel gateway upstream error: {e}"
            );
            return (
                StatusCode::BAD_GATEWAY,
                format!("BT-Panel gateway error (panel {}): {e}", state.panel_id),
            )
                .into_response();
        }
    };

    let elapsed_ms = started.elapsed().as_millis();
    if elapsed_ms >= 2000 {
        tracing::debug!(
            panel_id = state.panel_id,
            method = %method,
            path = %path_and_query,
            status = %upstream_resp.status(),
            elapsed_ms,
            "slow panel proxy response"
        );
    }

    let status = upstream_resp.status();
    let mut out_headers = HeaderMap::new();
    let mut attachment_filename: Option<String> = None;
    let content_length = upstream_resp.content_length().unwrap_or(0) as i64;

    for (name, val) in upstream_resp.headers() {
        if is_hop_by_hop_header(name)
            || name == header::CONTENT_SECURITY_POLICY
            || name == header::STRICT_TRANSPORT_SECURITY
            || name == header::ALT_SVC
        {
            continue;
        }
        if name == header::CONTENT_DISPOSITION {
            if let Ok(s) = val.to_str() {
                if s.to_ascii_lowercase().contains("attachment") {
                    attachment_filename = extract_filename_from_disposition(s);
                }
            }
        }
        if name == header::LOCATION {
            if let Ok(loc) = val.to_str() {
                let rewritten = rewrite_location(loc, &state.upstream_origin, &state.local_origin);
                if let Ok(hv) = HeaderValue::from_str(&rewritten) {
                    out_headers.append(name, hv);
                    continue;
                }
            }
        }
        if name == header::SET_COOKIE {
            if let Ok(raw) = val.to_str() {
                let rewritten = rewrite_set_cookie_for_loopback(raw);
                if let Ok(hv) = HeaderValue::from_str(&rewritten) {
                    out_headers.append(name, hv);
                    continue;
                }
            }
        }
        out_headers.append(name, val.clone());
    }

    // Tracked attachment download: tee bytes to local downloads_dir & SQLite `panel_download`
    if let Some(filename) = attachment_filename {
        let save_path = state.downloads_dir.join(&filename);
        let start_time = chrono::Utc::now().timestamp();
        let mut record = PanelDownload {
            download_id: 0,
            url: upstream_url.clone(),
            filename: filename.clone(),
            file_size: content_length,
            save_path: save_path.to_string_lossy().into_owned(),
            start_time,
            end_time: 0,
            update_time: start_time,
            time_consuming: 0,
            progress: 0,
            received_size: 0,
            speed: "0 B/s".into(),
            status: 1,
            error_msg: String::new(),
        };
        if let Some(ref db) = state.db {
            if let Ok(id) = db.insert_panel_download(&record) {
                record.download_id = id;
            }
        }
        state
            .event_bus
            .publish(WorkspaceEvent::PanelDownloadUpdated(record.clone()));

        let db_clone = state.db.clone();
        let bus_clone = state.event_bus.clone();
        let mut upstream_stream = upstream_resp.bytes_stream();

        let (tx, rx) =
            tokio::sync::mpsc::channel::<std::result::Result<bytes::Bytes, std::io::Error>>(32);
        tokio::spawn(async move {
            let mut file = match tokio::fs::create_dir_all(save_path.parent().unwrap_or(&save_path))
                .await
            {
                Ok(_) => tokio::fs::File::create(&save_path).await.ok(),
                Err(_) => None,
            };
            let mut received: i64 = 0;
            let mut last_report = Instant::now();
            while let Some(chunk) = upstream_stream.next().await {
                match chunk {
                    Ok(bytes) => {
                        received += bytes.len() as i64;
                        if let Some(ref mut f) = file {
                            let _ = f.write_all(&bytes).await;
                        }
                        if last_report.elapsed() >= Duration::from_millis(250) {
                            last_report = Instant::now();
                            let now = chrono::Utc::now().timestamp();
                            let elapsed = (now - start_time).max(1);
                            record.received_size = received;
                            record.update_time = now;
                            record.speed =
                                format!("{}/s", format_bytes((received / elapsed) as u64));
                            if record.file_size > 0 {
                                record.progress = ((received as f64 / record.file_size as f64)
                                    * 100.0)
                                    .clamp(0.0, 100.0)
                                    as i32;
                            }
                            if let Some(ref db) = db_clone {
                                let _ = db.update_panel_download(&record);
                            }
                            bus_clone.publish(WorkspaceEvent::PanelDownloadUpdated(record.clone()));
                        }
                        if tx.send(Ok(bytes)).await.is_err() {
                            break;
                        }
                    }
                    Err(e) => {
                        record.status = -1;
                        record.error_msg = e.to_string();
                        if let Some(ref db) = db_clone {
                            let _ = db.update_panel_download(&record);
                        }
                        bus_clone.publish(WorkspaceEvent::PanelDownloadUpdated(record.clone()));
                        let _ = tx.send(Err(std::io::Error::other(e.to_string()))).await;
                        return;
                    }
                }
            }
            let end = chrono::Utc::now().timestamp();
            let elapsed = (end - start_time).max(1);
            record.received_size = received;
            record.speed = format!("{}/s", format_bytes((received / elapsed) as u64));
            record.status = 2;
            record.progress = 100;
            record.end_time = end;
            record.update_time = end;
            record.time_consuming = end - start_time;
            if let Some(ref db) = db_clone {
                let _ = db.update_panel_download(&record);
            }
            bus_clone.publish(WorkspaceEvent::PanelDownloadUpdated(record));
        });

        let body_stream = futures_util::stream::unfold(rx, |mut rx| async move {
            rx.recv().await.map(|item| (item, rx))
        });
        let mut resp = Response::new(Body::from_stream(body_stream));
        *resp.status_mut() = status;
        *resp.headers_mut() = out_headers;
        return resp;
    }

    let mut resp = Response::new(Body::from_stream(upstream_resp.bytes_stream()));
    *resp.status_mut() = status;
    *resp.headers_mut() = out_headers;
    resp
}

pub fn rewrite_location(loc: &str, upstream_origin: &str, local_origin: &str) -> String {
    if let Some(rest) = loc.strip_prefix(upstream_origin) {
        format!("{local_origin}{rest}")
    } else {
        loc.to_string()
    }
}

pub fn rewrite_set_cookie_for_loopback(raw: &str) -> String {
    raw.split(';')
        .map(str::trim)
        .filter(|part| {
            let lower = part.to_ascii_lowercase();
            !lower.starts_with("domain=")
                && lower != "secure"
                && !lower.starts_with("samesite=none")
        })
        .collect::<Vec<_>>()
        .join("; ")
}

fn extract_filename_from_disposition(header_val: &str) -> Option<String> {
    for part in header_val.split(';') {
        let trimmed = part.trim();
        if let Some(rest) = trimmed
            .strip_prefix("filename=")
            .or_else(|| trimmed.strip_prefix("FILENAME="))
        {
            let clean = rest.trim().trim_matches('"').trim_matches('\'');
            if !clean.is_empty() {
                return Some(clean.to_string());
            }
        }
    }
    Some(format!("bt-download-{}.bin", chrono::Utc::now().timestamp()))
}

fn format_bytes(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    let b = bytes as f64;
    if b >= MB {
        format!("{:.1} MB", b / MB)
    } else if b >= KB {
        format!("{:.1} KB", b / KB)
    } else {
        format!("{bytes} B")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::extract::ws::Message;
    use axum::routing::{get, post};
    use futures_util::SinkExt;

    #[test]
    fn preferred_panel_ports_are_deterministic_and_in_range() {
        for id in [0i64, 1, 2, 42, 99, 1000, i64::MAX] {
            let p1 = preferred_panel_port(id);
            let p2 = preferred_panel_port(id);
            assert_eq!(p1, p2, "preferred port must be deterministic");
            assert!(p1 >= PREFERRED_PORT_BASE && p1 < PREFERRED_PORT_BASE + PREFERRED_PORT_SPAN);
        }
        let mut ports: std::collections::HashSet<u16> =
            (1..=64).map(preferred_panel_port).collect();
        assert!(ports.len() > 32, "panel ids should spread across loopback ports: {ports:?}");
        ports.clear();
    }

    #[tokio::test]
    async fn bind_panel_listener_reuses_preferred_port_after_release() {
        let panel_id = 987_654_321;
        let l1 = bind_panel_listener(panel_id).await.unwrap();
        assert_eq!(l1.local_addr().unwrap().port(), preferred_panel_port(panel_id));
        drop(l1);
        let l2 = bind_panel_listener(panel_id).await.unwrap();
        assert_eq!(l2.local_addr().unwrap().port(), preferred_panel_port(panel_id));
        drop(l2);
    }

    #[test]
    fn rewrites_cookie_and_redirect_headers() {
        let cookie = "session_id=abc123; Path=/; Domain=panel.example.com; Secure; HttpOnly; SameSite=None";
        let rewritten = rewrite_set_cookie_for_loopback(cookie);
        assert_eq!(rewritten, "session_id=abc123; Path=/; HttpOnly");

        let loc = rewrite_location(
            "https://10.0.0.8:8888/home",
            "https://10.0.0.8:8888",
            "http://127.0.0.1:45555",
        );
        assert_eq!(loc, "http://127.0.0.1:45555/home");
    }

    #[tokio::test]
    async fn gateway_proxies_http_auth_cookies_redirects_and_ws() {
        // Spin up a mock upstream BT-Panel server
        let mock_app = Router::new()
            .route(
                "/hello",
                get(|headers: HeaderMap| async move {
                    let auth = headers
                        .get(header::AUTHORIZATION)
                        .and_then(|v| v.to_str().ok())
                        .unwrap_or("")
                        .to_string();
                    (
                        [
                            (
                                header::SET_COOKIE,
                                HeaderValue::from_static("bt_sess=ok; Path=/; Domain=remote; Secure"),
                            ),
                        ],
                        format!("auth={auth}"),
                    )
                }),
            )
            .route(
                "/echo",
                post(|body: String| async move { body }),
            )
            .route(
                "/ws",
                get(|ws: WebSocketUpgrade| async move {
                    ws.on_upgrade(|mut sock| async move {
                        if let Some(Ok(Message::Text(t))) = sock.recv().await {
                            let _ = sock.send(Message::Text(format!("echo:{t}").into())).await;
                        }
                    })
                }),
            );

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let mock_addr = listener.local_addr().unwrap();
        tokio::spawn(async move {
            let _ = axum::serve(listener, mock_app).await;
        });

        let panel = PanelInfo {
            panel_id: 42,
            title: "Mock Panel".into(),
            url: format!("http://127.0.0.1:{}", mock_addr.port()),
            username: "admin".into(),
            password: "secret".into(),
            ..Default::default()
        };

        let mgr = PanelGatewayManager::new(
            Some(BtDatabase::open_in_memory().unwrap()),
            EventBus::default(),
            std::env::temp_dir(),
        );
        let (gw_addr, mapped) = mgr
            .ensure_panel(&panel, None, &format!("http://127.0.0.1:{}/hello", mock_addr.port()))
            .await
            .unwrap();

        let resp = reqwest::Client::builder()
            .no_proxy()
            .build()
            .unwrap()
            .get(&mapped)
            .send()
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let set_cookie = resp
            .headers()
            .get(header::SET_COOKIE)
            .unwrap()
            .to_str()
            .unwrap()
            .to_string();
        assert_eq!(set_cookie, "bt_sess=ok; Path=/");
        let text = resp.text().await.unwrap();
        assert!(text.starts_with("auth=Basic "));

        // Verify POST body streaming works through the gateway
        let echo_resp = reqwest::Client::builder()
            .no_proxy()
            .build()
            .unwrap()
            .post(format!("http://127.0.0.1:{}/echo", gw_addr.port()))
            .body("hello-stream-body")
            .send()
            .await
            .unwrap();
        assert_eq!(echo_resp.status(), StatusCode::OK);
        assert_eq!(echo_resp.text().await.unwrap(), "hello-stream-body");

        // Verify WebSocket proxy through the gateway
        let ws_url = format!("ws://127.0.0.1:{}/ws", gw_addr.port());
        let (mut ws_stream, _) = tokio_tungstenite::connect_async(&ws_url).await.unwrap();
        ws_stream
            .send(tokio_tungstenite::tungstenite::Message::Text("bt-panel-ws".into()))
            .await
            .unwrap();
        let reply = ws_stream.next().await.unwrap().unwrap();
        assert_eq!(reply.into_text().unwrap(), "echo:bt-panel-ws");

        // Verify config change automatically recycles the gateway onto a fresh listener
        let mut updated_panel = panel.clone();
        updated_panel.password = "new-secret".into();
        let (new_addr, _) = mgr
            .ensure_panel(
                &updated_panel,
                None,
                &format!("http://127.0.0.1:{}/hello", mock_addr.port()),
            )
            .await
            .unwrap();
        assert_ne!(new_addr, gw_addr);

        mgr.close_panel(42).await;
        assert_eq!(mgr.active_count(), 0);
    }
}
