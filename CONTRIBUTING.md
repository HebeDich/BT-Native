# Contributing to BT-Native

Thank you for contributing to **BT-Native**!

## Development Setup

### Windows (without Visual Studio / `fxc.exe`)

```powershell
cargo fetch
powershell -ExecutionPolicy Bypass -File .\scripts\compile-gpui-shaders.ps1
cargo +stable-x86_64-pc-windows-gnullvm test --workspace
cargo +stable-x86_64-pc-windows-gnullvm run -p bt-app
```

Precompiled DirectX 11 `.cso` shaders live in `assets/shaders/d3d11/` and are wired automatically via `.cargo/config.toml`. Re-run `scripts/compile-gpui-shaders.ps1` only when upgrading `gpui-kit` / `gpui_renderer_d3d11`.

### Windows (MSVC) / macOS / Linux

```bash
cargo test --workspace
cargo run -p bt-app
```

Build without the embedded WebView (panels open in the system browser via the local reverse proxy):

```bash
cargo build -p bt-app --no-default-features
```

### Packaging (Windows)

```powershell
powershell -ExecutionPolicy Bypass -File .\scripts\build-installer.ps1
```

Outputs are placed in `dist/` (gitignored; upload release binaries to GitHub Releases rather than committing them).

## Workspace Layout

- `crates/bt-core` — Domain models, SQLite storage, AES crypto, Panel API, SSH/SFTP, SOCKS5 relay, batch engine, cloud sync, i18n, update checker, and extension traits.
- `crates/bt-proxy` — Per-panel loopback HTTP/HTTPS & WebSocket transparent reverse proxy gateway.
- `crates/bt-terminal` — `alacritty_terminal` emulator, `trzsz`/`ZMODEM` transfer bridge, Asciicast recorder/player, palettes, and GPUI `TerminalView`.
- `crates/bt-app` — GPUI + GPUI Kit desktop shell, views, native dialogs, and Windows system tray.

## Pull Request Checklist

1. Run `cargo test --workspace` (and `cargo build -p bt-app --no-default-features` when changing feature-gated WebView code).
2. Keep changes focused and well-scoped; match existing Rust module and naming conventions.
3. **Do not commit secrets or personal data**: no real server IPs, API tokens, SSH keys, `.db` files, `.cast` recordings, or `panel_import*.json` / `ssh_import*.json` backups. Use RFC 5737 documentation IPs (`192.0.2.x`, `198.51.100.x`, `203.0.113.x`) in tests and examples.
4. Update `README.md` / `README.zh-CN.md` and `CHANGELOG.md` for user-visible changes.
