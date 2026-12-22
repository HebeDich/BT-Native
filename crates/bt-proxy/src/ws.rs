//! Bidirectional WebSocket proxy forwarding between the local WebView (`ws://127.0.0.1:<port>/...`)
//! and the remote BT-Panel (`ws://` or self-signed `wss://`), with optional HTTP/SOCKS5 proxy tunneling.

use std::sync::Arc;

use axum::extract::ws::{Message as AxumMsg, WebSocket};
use bt_core::models::ProxyInfo;
use bt_core::proxy::connect_via_proxy;
use futures_util::{SinkExt, StreamExt};
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{DigitallySignedStruct, SignatureScheme};
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::Message as TungMsg;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::{Connector, client_async_tls_with_config};
use url::Url;

#[derive(Debug)]
struct AcceptAnyCertVerifier;

impl ServerCertVerifier for AcceptAnyCertVerifier {
    fn verify_server_cert(
        &self,
        _end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> std::result::Result<ServerCertVerified, rustls::Error> {
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        _message: &[u8],
        _cert: &CertificateDer<'_>,
        _dss: &DigitallySignedStruct,
    ) -> std::result::Result<HandshakeSignatureValid, rustls::Error> {
        Ok(HandshakeSignatureValid::assertion())
    }

    fn verify_tls13_signature(
        &self,
        _message: &[u8],
        _cert: &CertificateDer<'_>,
        _dss: &DigitallySignedStruct,
    ) -> std::result::Result<HandshakeSignatureValid, rustls::Error> {
        Ok(HandshakeSignatureValid::assertion())
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        vec![
            SignatureScheme::RSA_PKCS1_SHA256,
            SignatureScheme::RSA_PKCS1_SHA384,
            SignatureScheme::RSA_PKCS1_SHA512,
            SignatureScheme::ECDSA_NISTP256_SHA256,
            SignatureScheme::ECDSA_NISTP384_SHA384,
            SignatureScheme::ECDSA_NISTP521_SHA512,
            SignatureScheme::RSA_PSS_SHA256,
            SignatureScheme::RSA_PSS_SHA384,
            SignatureScheme::RSA_PSS_SHA512,
            SignatureScheme::ED25519,
        ]
    }
}

#[allow(deprecated)]
fn insecure_rustls_connector() -> Connector {
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let cfg = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .expect("valid default TLS versions")
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(AcceptAnyCertVerifier))
        .with_no_client_auth();
    Connector::Rustls(Arc::new(cfg))
}

pub async fn bridge_websocket(
    client_ws: WebSocket,
    upstream_http_url: &str,
    cookie_header: Option<String>,
    basic_auth_header: Option<String>,
    proxy: Option<ProxyInfo>,
) {
    if let Err(err) = bridge_websocket_inner(
        client_ws,
        upstream_http_url,
        cookie_header,
        basic_auth_header,
        proxy,
    )
    .await
    {
        tracing::debug!("panel websocket proxy closed: {err}");
    }
}

async fn bridge_websocket_inner(
    client_ws: WebSocket,
    upstream_http_url: &str,
    cookie_header: Option<String>,
    basic_auth_header: Option<String>,
    proxy: Option<ProxyInfo>,
) -> anyhow::Result<()> {
    let mut url = Url::parse(upstream_http_url)?;
    let ws_scheme = match url.scheme() {
        "https" | "wss" => "wss",
        _ => "ws",
    };
    let _ = url.set_scheme(ws_scheme);

    let host = url
        .host_str()
        .ok_or_else(|| anyhow::anyhow!("missing upstream host"))?
        .to_string();
    let port = url.port_or_known_default().unwrap_or(80);

    let tcp = match proxy {
        Some(ref p) => connect_via_proxy(&host, port, p).await?,
        None => TcpStream::connect((host.as_str(), port)).await?,
    };

    let mut req = url.as_str().into_client_request()?;
    if let Some(cookie) = cookie_header {
        if let Ok(hv) = cookie.parse() {
            req.headers_mut().insert(http::header::COOKIE, hv);
        }
    }
    if let Some(auth) = basic_auth_header {
        if let Ok(hv) = auth.parse() {
            req.headers_mut().insert(http::header::AUTHORIZATION, hv);
        }
    }

    let connector = if ws_scheme == "wss" {
        Some(insecure_rustls_connector())
    } else {
        None
    };

    let (upstream_ws, _) = client_async_tls_with_config(req, tcp, None, connector).await?;

    let (mut client_tx, mut client_rx) = client_ws.split();
    let (mut up_tx, mut up_rx) = upstream_ws.split();

    let c2u = async {
        while let Some(Ok(msg)) = client_rx.next().await {
            let mapped = match msg {
                AxumMsg::Text(t) => TungMsg::Text(t.to_string().into()),
                AxumMsg::Binary(b) => TungMsg::Binary(b),
                AxumMsg::Ping(p) => TungMsg::Ping(p),
                AxumMsg::Pong(p) => TungMsg::Pong(p),
                AxumMsg::Close(_) => {
                    let _ = up_tx.send(TungMsg::Close(None)).await;
                    break;
                }
            };
            if up_tx.send(mapped).await.is_err() {
                break;
            }
        }
    };

    let u2c = async {
        while let Some(Ok(msg)) = up_rx.next().await {
            let mapped = match msg {
                TungMsg::Text(t) => AxumMsg::Text(t.to_string().into()),
                TungMsg::Binary(b) => AxumMsg::Binary(b),
                TungMsg::Ping(p) => AxumMsg::Ping(p),
                TungMsg::Pong(p) => AxumMsg::Pong(p),
                TungMsg::Close(_) => {
                    let _ = client_tx.send(AxumMsg::Close(None)).await;
                    break;
                }
                TungMsg::Frame(_) => continue,
            };
            if client_tx.send(mapped).await.is_err() {
                break;
            }
        }
    };

    tokio::select! {
        _ = c2u => {}
        _ = u2c => {}
    }

    Ok(())
}
