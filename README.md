# BT-Native

**English** | [简体中文](README.zh-CN.md)

[![CI](https://github.com/HebeDich/bt-native/actions/workflows/ci.yml/badge.svg)](https://github.com/HebeDich/bt-native/actions/workflows/ci.yml)
[![License](https://img.shields.io/badge/license-Apache--2.0-blue.svg)](LICENSE)
[![Rust](https://img.shields.io/badge/rust-edition%202024-orange.svg)](Cargo.toml)

A native Rust desktop workbench for multi-server **SSH**, **SFTP**, **RDP**, and **BT-Panel (aaPanel)** management — built with GPU-accelerated [GPUI](https://github.com/zed-industries/gpui) and [GPUI Kit](https://github.com/longbridge/gpui-component).

## Highlights

- **Native GPU UI**: [GPUI](https://github.com/zed-industries/gpui) (`0.3`) + [GPUI Kit](https://github.com/longbridge/gpui-component) (`1.1`), single-horizon tab bar (`Ctrl+1..9` / `Ctrl+Tab` / `Ctrl+W` / `Ctrl+F` / `F5`), dark/light themes, and Windows system tray integration.
- **Terminal & Transfers**: `alacritty_terminal` (`0.25`) + GPU-accelerated `TerminalView`, OSC 133 semantic prompt detection, native `trzsz` (`trz`/`tsz`) v1.1 wire protocol & `ZMODEM` (`rz`/`sz`) trigger bridge, and Asciicast v1/v2 session recording & playback.
- **SSH / SFTP / Proxy Engine**: `russh` (`0.50`) + `russh-sftp` (`2.1`), built-in async RFC 1928 SOCKS5 relay, Linux `/proc` telemetry collector, full SFTP browser with remote code editor, and cross-platform native RDP launcher.
- **Embedded BT-Panel WebView**: Dedicated per-panel loopback HTTP/HTTPS + WebSocket reverse proxy (`bt-proxy`) paired with `gpui-webview` (`wry`), supporting self-signed TLS bypass, per-panel HTTP/SOCKS5 proxy routing, Basic Auth injection, same-origin Cookie isolation, and tracked downloads.
- **Multi-Host Operations & Interop**: Concurrent Batch Ops (Scripts / Crontab / Software Store), `aaPanel/bt-client`-compatible SQLite schema & encrypted backup import/export (`panel_import.json` / `ssh_import.json`), optional BT Cloud sync (`dj.bt.cn`), multi-language i18n (`zh` / `en` / `cht` / `jp` / `kor` + external MD5 language packs), and release update checker.
- **Extensible Architecture**: Clean `SessionTransport`, `OutputFilter`, `EventBus`, OSC 133 semantic hooks, and `ExtensionRegistry` boundaries ready for additional transports (Local PTY, Docker, Mosh), terminal triggers, port forwarding, and AI/MCP bridges.

## Workspace Crates

| Crate | Purpose |
| :--- | :--- |
| [`crates/bt-core`](crates/bt-core) | Domain models (`aaPanel/bt-client`-compatible backup JSON & AES-CBC codec), SQLite storage with `BTx:` AES-128-ECB lock re-encryption, Panel API/App clients, async `russh` SSH/SFTP & `/proc` monitor, local SOCKS5 relay, native RDP launcher, concurrent batch engine, cloud sync, i18n, update checker, and extension traits |
| [`crates/bt-proxy`](crates/bt-proxy) | Per-panel ephemeral loopback (`127.0.0.1:<port>`) HTTP/HTTPS & WebSocket reverse proxy gateway with self-signed TLS bypass, proxy tunneling, Basic Auth, Cookie/Redirect rewriting, and download tracking |
| [`crates/bt-terminal`](crates/bt-terminal) | `alacritty_terminal` headless emulator, OSC 133 semantic prompt detector, VT keystroke encoder, `trzsz`/`ZMODEM` bridge, Asciicast v1/v2 recorder & player, Oxide Dark / Paper Light palettes, and batched GPU GPUI `TerminalView` |
| [`crates/bt-app`](crates/bt-app) | GPUI + GPUI Kit desktop application with native OS file dialogs, Panels Dashboard, SSH/RDP Workbench, SFTP + Remote Editor, Live `/proc` Monitor, Quick Snippets + Broadcast, Batch Ops, Proxy Pool, Recording Replay, Lock Screen, Cloud Sync, System Tray, i18n, and Update Checker |

## Build & Test

### Windows without Visual Studio / `fxc.exe` (`llvm-mingw` / `gnullvm`)

`gpui_renderer_d3d11` requires compiled DirectX 11 `.cso` shaders on Windows. Precompiled shaders are included under `assets/shaders/d3d11/` (wired automatically via [`.cargo/config.toml`](.cargo/config.toml)) and can be regenerated using Windows' built-in `D3DCompiler_47.dll`:

```powershell
cargo fetch
powershell -ExecutionPolicy Bypass -File .\scripts\compile-gpui-shaders.ps1
cargo +stable-x86_64-pc-windows-gnullvm test --workspace
cargo +stable-x86_64-pc-windows-gnullvm run -p bt-app
```

### Windows (MSVC + Windows SDK) / macOS / Linux

```bash
cargo test --workspace
cargo run -p bt-app
```

Build without the embedded `gpui-webview` (opens panels in the system browser through the local reverse proxy):

```bash
cargo build -p bt-app --no-default-features
```

### Windows Packaging (Setup Installer & Portable ZIP)

```powershell
powershell -ExecutionPolicy Bypass -File .\scripts\build-installer.ps1
```

Outputs `dist/BT-Native-Setup-v<Version>-x64.exe` and `dist/BT-Native-Portable-v<Version>-x64.zip` (both gitignored).

## Local Data & Security

- On Windows, local encrypted SQLite data, recordings, and language packs are stored under `%APPDATA%\bt-native\bt-client\data\` (via `directories::ProjectDirs::from("com", "bt-native", "bt-client")`).
- Set a lock password in **Settings** to encrypt sensitive credentials at rest with `BTx:` AES-128-ECB.
- See [SECURITY.md](SECURITY.md) for details on the upstream `aaPanel/bt-client` backup compatibility key, self-signed TLS handling, and vulnerability reporting.

## Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md) for development conventions and PR guidelines, and [CHANGELOG.md](CHANGELOG.md) for release notes.

## License

Licensed under the [Apache License, Version 2.0](LICENSE).
