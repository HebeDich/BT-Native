//! `bt-proxy`: Per-panel loopback HTTP/HTTPS & WebSocket transparent reverse proxy gateway.

pub mod gateway;
pub mod ws;

pub use gateway::{
    ActivePanelGateway, PanelGatewayManager, extract_upstream_origin, map_remote_url_to_local,
    preferred_panel_port,
};
