# Security Policy

## Reporting a Vulnerability

If you discover a security vulnerability in **BT-Native**, please report it privately via [GitHub Security Advisories](https://github.com/HebeDich/bt-native/security/advisories/new) instead of opening a public issue.

Please include:
- A concise description of the issue and its impact.
- Reproduction steps or a minimal proof of concept.
- The affected version / commit and operating system.

## Security Architecture Notes

- **Local database encryption (`BTx:`)**: When a lock password is configured in Settings, sensitive fields in `panel_info`, `ssh_info`, and `proxy_info` inside local SQLite storage are encrypted with AES-128-ECB prefixed with `BTx:`. Always enable a lock password when storing production credentials.
- **Backup interoperability key**: `crates/bt-core/src/crypto.rs` contains a public format-compatibility constant (`DEFAULT_SRC_KEY`) defined by upstream `aaPanel/bt-client` (`public.js:get_aes_key`) so that `panel_import.json` and `ssh_import.json` remain interoperable across clients. Because this key is publicly known, **treat exported backup files as sensitive secrets** and store them securely (they are gitignored by default).
- **Self-signed TLS for panels**: `PanelClient` and `bt-proxy` intentionally accept invalid/self-signed TLS certificates when connecting to managed panels on user-configured endpoints (a common BT-Panel / aaPanel deployment pattern). The local reverse proxy binds strictly to `127.0.0.1:<ephemeral_port>` so each panel runs in an isolated loopback origin.
- **Cloud sync**: BT Cloud synchronization (`dj.bt.cn`) is optional and disabled unless explicitly configured by the user.

## Supported Versions

| Version | Supported |
| :--- | :--- |
| `0.1.x` | Yes |
