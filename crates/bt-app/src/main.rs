#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
//! BT-Native: GPUI + GPUI Kit + alacritty_terminal + russh + per-panel reverse proxy.

mod features;
mod split_tree;
mod state;
mod theme_sync;
mod tray;
mod views;
mod workspace;

use std::sync::Arc;

use gpui_kit::prelude::*;
use gpui_kit::{Bounds, WindowBounds, WindowOptions, px, size};
use tracing_subscriber::EnvFilter;

use crate::state::AppServices;
use crate::tray::SystemTray;
use crate::workspace::MainWorkspace;

fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .init();

    let services = Arc::new(
        AppServices::initialize().expect("failed to initialize bt-core / bt-proxy services"),
    );

    let settings = services.db.load_settings().unwrap_or_default();
    let _tray = if settings.tray_enabled {
        Some(SystemTray::start())
    } else {
        None
    };

    gpui_kit::application()
        .with_assets(gpui_kit::assets::AllAssets)
        .run(move |cx| {
            gpui_kit::init(cx);

            let bounds = Bounds::centered(None, size(px(1360.0), px(860.0)), cx);
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                ..Default::default()
            };

            let svc = services.clone();
            gpui_kit::open_window(options, cx, move |window, cx| {
                window.set_window_title("BT-Native · Multi-Server SSH & Panel Workbench");
                cx.new(|cx| MainWorkspace::new(svc, window, cx))
            })
            .detach_and_log_err(cx);
        });
}
