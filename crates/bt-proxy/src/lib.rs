//! `bt-proxy`: Per-panel loopback HTTP/HTTPS & WebSocket transparent reverse proxy gateway.

pub mod gateway;
pub mod ws;

pub use gateway::{ActivePanelGateway, PanelGatewayManager, map_remote_url_to_local};
