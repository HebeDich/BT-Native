# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.1.7] - 2026-12-30

### Fixed
- Embedded panel WebViews no longer share a single browser profile across panels: each panel now gets its own isolated browser profile directory (`webview2/panel_<id>`) and a dedicated macOS `WKWebsiteDataStore` identifier, so per-panel file manager history, cookies, and localStorage stay separated instead of all panels inheriting the last closed panel's open files/folders.
- Embedded panel WebViews now keep their `wry::WebContext` alive alongside the WebView (per `wry`'s lifetime contract, preventing storage/cookie context loss on Linux/WebKitGTK while a panel tab remains open).
- Per-panel reverse-proxy gateways now prefer a deterministic loopback port (`20000..48000`, with collision fallback) so each panel's local origin stays stable across tab close/reopen and app restarts.

## [0.1.0] - 2026-12-22

### Added
- Native Rust workspace (`bt-core`, `bt-proxy`, `bt-terminal`, `bt-app`) built on GPUI and GPUI Kit.
- Multi-server SSH/SFTP engine (`russh` + `russh-sftp`), Linux `/proc` telemetry collector, and cross-platform RDP launcher.
- Dedicated per-panel loopback HTTP/HTTPS & WebSocket reverse proxy (`bt-proxy`) with embedded `gpui-webview` (`wry`), self-signed TLS bypass, Basic Auth injection, same-origin Cookie isolation, and download tracking.
- GPU-accelerated `TerminalView` powered by `alacritty_terminal`, OSC 133 semantic prompt detection, native `trzsz`/`ZMODEM` transfer bridge, and Asciicast v1/v2 session recording & playback.
- Built-in async RFC 1928 SOCKS5 relay and per-host/per-panel proxy pool routing.
- Concurrent multi-host Batch Operations (Scripts, Crontab, Software Store).
- `aaPanel/bt-client`-compatible SQLite schema, `BTx:` AES-128-ECB lock re-encryption, encrypted backup import/export, and external MD5 language pack loading.
- Optional BT Cloud encrypted sync (`dj.bt.cn`), release update checker, and Windows system tray.
- Windows D3D11 shader compiler script (`scripts/compile-gpui-shaders.ps1`) and standalone Setup/Portable packaging script (`scripts/build-installer.ps1`).
- Extension trait boundaries (`SessionTransport`, `OutputFilter`, `EventBus`, `ExtensionRegistry`) for future transports, triggers, port forwarding, and AI/MCP bridges.
