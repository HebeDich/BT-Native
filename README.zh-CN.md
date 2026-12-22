# BT-Native

[English](README.md) | **简体中文**

[![CI](https://github.com/HebeDich/bt-native/actions/workflows/ci.yml/badge.svg)](https://github.com/HebeDich/bt-native/actions/workflows/ci.yml)
[![License](https://img.shields.io/badge/license-Apache--2.0-blue.svg)](LICENSE)
[![Rust](https://img.shields.io/badge/rust-edition%202024-orange.svg)](Cargo.toml)

基于原生 Rust、GPU 加速 [GPUI](https://github.com/zed-industries/gpui) 与 [GPUI Kit](https://github.com/longbridge/gpui-component) 构建的多服务器 **SSH**、**SFTP**、**RDP** 与 **宝塔面板（BT-Panel / aaPanel）** 桌面工作台。

## 核心特性

- **原生 GPU 界面**：[GPUI](https://github.com/zed-industries/gpui) (`0.3`) + [GPUI Kit](https://github.com/longbridge/gpui-component) (`1.1`)，单行标签栏（`Ctrl+1..9` / `Ctrl+Tab` / `Ctrl+W` / `Ctrl+F` / `F5`），深浅主题切换及 Windows 系统托盘。
- **终端与文件传输**：`alacritty_terminal` (`0.25`) + GPU 加速 `TerminalView`，支持 OSC 133 语义提示符检测、原生 `trzsz` (`trz`/`tsz`) v1.1 与 `ZMODEM` (`rz`/`sz`) 传输桥接、以及 Asciicast v1/v2 会话录制与回放。
- **SSH / SFTP / 代理引擎**：`russh` (`0.50`) + `russh-sftp` (`2.1`)，内置异步 RFC 1928 SOCKS5 中继、Linux `/proc` 实时监控、完整 SFTP 浏览与远程代码编辑、跨平台原生 RDP 启动器。
- **内嵌宝塔面板 WebView**：每个面板独立分配本地回环 HTTP/HTTPS + WebSocket 反向代理（`bt-proxy`）配合 `gpui-webview` (`wry`)，解决自签名 TLS 证书、每面板 HTTP/SOCKS5 代理、Basic Auth 自动注入、同源 Cookie 隔离及下载追踪。
- **批量运维与生态兼容**：并发批量任务（脚本 / 计划任务 / 软件商店），兼容 `aaPanel/bt-client` SQLite 结构与加密备份导入导出（`panel_import.json` / `ssh_import.json`），可选宝塔官网云同步（`dj.bt.cn`），多语言 i18n（`zh` / `en` / `cht` / `jp` / `kor` 及外部 MD5 语言包）与版本更新检测。
- **可扩展架构**：提供 `SessionTransport`、`OutputFilter`、`EventBus`、OSC 133 语义钩子与 `ExtensionRegistry` 边界，便于接入 Local PTY、Docker、Mosh、端口转发与 AI/MCP 桥接。

## Workspace 模块结构

| Crate | 说明 |
| :--- | :--- |
| [`crates/bt-core`](crates/bt-core) | 领域模型（兼容 `aaPanel/bt-client` 备份 JSON 与 AES-CBC 编解码）、SQLite 存储与 `BTx:` AES-128-ECB 锁屏重加密、Panel API/App 客户端、异步 `russh` SSH/SFTP 与 `/proc` 监控、本地 SOCKS5 中继、RDP 启动器、批量引擎、云同步、i18n、更新检测与扩展接口 |
| [`crates/bt-proxy`](crates/bt-proxy) | 每面板独立回环端口（`127.0.0.1:<port>`）HTTP/HTTPS 与 WebSocket 透明反代网关，支持自签名 TLS、代理隧道、Basic Auth、Cookie/重定向改写与下载追踪 |
| [`crates/bt-terminal`](crates/bt-terminal) | `alacritty_terminal` 无头仿真器、OSC 133 语义检测、VT 按键编码、`trzsz`/`ZMODEM` 协议桥接、Asciicast v1/v2 录制回放、深浅配色及 GPUI GPU `TerminalView` |
| [`crates/bt-app`](crates/bt-app) | GPUI + GPUI Kit 桌面应用，集成原生系统文件对话框、面板仪表盘、SSH/RDP 工作台、SFTP + 远程编辑器、实时监控、快捷命令与广播、批量运维、代理池、录像回放、安全锁屏、云同步、系统托盘、i18n 与更新检查 |

## 构建与测试

### Windows（无 Visual Studio / `fxc.exe`，使用 `llvm-mingw` / `gnullvm`）

`gpui_renderer_d3d11` 在 Windows 上需要预编译的 DirectX 11 `.cso` 着色器。仓库已在 `assets/shaders/d3d11/` 内置并通过 [`.cargo/config.toml`](.cargo/config.toml) 自动引用；升级 `gpui-kit` 后可通过系统自带 `D3DCompiler_47.dll` 重新编译：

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

禁用内嵌 `gpui-webview` 构建（面板将通过本地反代在系统浏览器打开）：

```bash
cargo build -p bt-app --no-default-features
```

### Windows 安装包与便携版打包

```powershell
powershell -ExecutionPolicy Bypass -File .\scripts\build-installer.ps1
```

产物输出到 `dist/`（已被 `.gitignore` 忽略，请通过 GitHub Releases 发布，勿提交至代码仓库）。

## 本地数据与安全说明

- Windows 默认数据目录：`%APPDATA%\bt-native\bt-client\data\`（由 `directories::ProjectDirs::from("com", "bt-native", "bt-client")` 解析），用于保存 `data.db`、会话录像与语言包。
- 建议在**设置**中启用锁屏密码，以使用 `BTx:` AES-128-ECB 对本地数据库中的敏感凭据进行加密存储。
- 关于 `aaPanel/bt-client` 备份兼容密钥、自签名 TLS 处理及漏洞报告方式，请参阅 [SECURITY.md](SECURITY.md)。

## 参与贡献

请参阅 [CONTRIBUTING.md](CONTRIBUTING.md) 与 [CHANGELOG.md](CHANGELOG.md)。

## 开源协议

基于 [Apache License, Version 2.0](LICENSE) 发布。
