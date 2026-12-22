//! Cross-platform native RDP launcher (port of `electron/class/mstsc.js` & `electron/class/rdp/*`).
//! - Windows: `cmdkey.exe` credential caching + `.rdp` profile + `mstsc.exe`
//! - macOS: `.rdp` profile launched via `open` (Microsoft Remote Desktop / Windows App)
//! - Linux: auto-detects `xfreerdp3` / `xfreerdp` / `remmina` / `rdesktop` or user-configured custom command.

use std::path::PathBuf;
use std::process::Command;

use crate::error::{BtError, Result};
use crate::models::SshHostInfo;

#[derive(Debug, Clone)]
pub struct RdpOptions {
    pub width: u32,
    pub height: u32,
    pub fullscreen: bool,
    pub colors: u32,
    pub compression: bool,
    pub enable_drives: bool,
    pub enable_clipboard: bool,
    pub smart_sizing: bool,
    pub audio_play_mode: u32,
    pub custom_command: Option<String>,
}

impl Default for RdpOptions {
    fn default() -> Self {
        Self {
            width: 1280,
            height: 800,
            fullscreen: false,
            colors: 32,
            compression: true,
            enable_drives: true,
            enable_clipboard: true,
            smart_sizing: true,
            audio_play_mode: 0,
            custom_command: None,
        }
    }
}

/// Builds standard Microsoft `.rdp` file contents matching `electron/class/rdp/rdp-file.js`.
pub fn generate_rdp_file_content(host: &SshHostInfo, opts: &RdpOptions) -> String {
    let address = format!("{}:{}", host.host, host.port);
    let screen_mode = if opts.fullscreen { 2 } else { 1 };
    let redirect_drives = if opts.enable_drives { 1 } else { 0 };
    let redirect_clip = if opts.enable_clipboard { 1 } else { 0 };
    let smart = if opts.smart_sizing { 1 } else { 0 };
    let compress = if opts.compression { 1 } else { 0 };
    let drives_line = if opts.enable_drives {
        "drivestoredirect:s:*\r\n"
    } else {
        ""
    };

    format!(
        "screen mode id:i:{screen_mode}\r\n\
         use multimon:i:0\r\n\
         desktopwidth:i:{w}\r\n\
         desktopheight:i:{h}\r\n\
         session bpp:i:{bpp}\r\n\
         full address:s:{address}\r\n\
         username:s:{user}\r\n\
         compression:i:{compress}\r\n\
         keyboardhook:i:2\r\n\
         audiomode:i:{audio}\r\n\
         audiocapturemode:i:0\r\n\
         videoplaybackmode:i:1\r\n\
         connection type:i:7\r\n\
         networkautodetect:i:1\r\n\
         bandwidthautodetect:i:1\r\n\
         displayconnectionbar:i:1\r\n\
         enableworkspacereconnect:i:0\r\n\
         redirectclipboard:i:{redirect_clip}\r\n\
         redirectdrives:i:{redirect_drives}\r\n\
         {drives_line}\
         smart sizing:i:{smart}\r\n\
         dynamic resolution:i:1\r\n\
         autoreconnection enabled:i:1\r\n\
         authentication level:i:0\r\n\
         prompt for credentials:i:0\r\n",
        w = opts.width,
        h = opts.height,
        bpp = opts.colors,
        audio = opts.audio_play_mode,
        user = host.username,
    )
}

/// Writes a temporary `.rdp` file and launches the platform's native RDP client
/// (or a user-configured custom command template containing `{host}`, `{port}`, `{user}`, `{pass}`, `{rdp_file}`).
pub fn launch_rdp(host: &SshHostInfo, opts: Option<RdpOptions>) -> Result<PathBuf> {
    let opts = opts.unwrap_or_else(|| parse_mstsc_options(&host.mstsc_options));
    let content = generate_rdp_file_content(host, &opts);
    let rdp_path = std::env::temp_dir().join(format!(
        "bt_native_rdp_{}_{}.rdp",
        host.ssh_id,
        chrono::Utc::now().timestamp()
    ));
    std::fs::write(&rdp_path, content)?;

    if let Some(custom) = opts
        .custom_command
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let rendered = custom
            .replace("{host}", &host.host)
            .replace("{port}", &host.port.to_string())
            .replace("{user}", &host.username)
            .replace("{pass}", &host.password)
            .replace("{rdp_file}", &rdp_path.to_string_lossy());
        #[cfg(target_os = "windows")]
        Command::new("cmd")
            .args(["/C", &rendered])
            .spawn()
            .map_err(BtError::Io)?;
        #[cfg(not(target_os = "windows"))]
        Command::new("sh")
            .args(["-c", &rendered])
            .spawn()
            .map_err(BtError::Io)?;
        return Ok(rdp_path);
    }

    #[cfg(target_os = "windows")]
    {
        let ip_only = host.host.split(':').next().unwrap_or(&host.host);
        let target = format!("TERMSRV/{ip_only}");
        let _ = Command::new("cmdkey.exe")
            .arg(format!("/delete:{target}"))
            .output();
        if !host.username.is_empty() {
            let _ = Command::new("cmdkey.exe")
                .args([
                    format!("/generic:{target}"),
                    format!("/user:{}", host.username),
                    format!("/pass:{}", host.password),
                ])
                .output();
        }
        let addr = format!("{}:{}", host.host, host.port);
        Command::new("mstsc.exe")
            .arg(&rdp_path)
            .args(["/admin", "/v", &addr])
            .spawn()
            .map_err(BtError::Io)?;
    }

    #[cfg(target_os = "macos")]
    {
        Command::new("open")
            .arg(&rdp_path)
            .spawn()
            .map_err(BtError::Io)?;
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let addr = format!("/v:{}:{}", host.host, host.port);
        let user = format!("/u:{}", host.username);
        let pass = format!("/p:{}", host.password);
        let mut launched = false;
        for bin in ["xfreerdp3", "xfreerdp"] {
            let mut cmd = Command::new(bin);
            cmd.args([&addr, &user, &pass, "/cert:ignore", "/dynamic-resolution"]);
            if opts.fullscreen {
                cmd.arg("/f");
            } else {
                cmd.arg(format!("/size:{}x{}", opts.width, opts.height));
            }
            if opts.enable_clipboard {
                cmd.arg("+clipboard");
            }
            if opts.enable_drives {
                cmd.arg("+home-drive");
            }
            if cmd.spawn().is_ok() {
                launched = true;
                break;
            }
        }
        if !launched && Command::new("remmina").args(["-c", &rdp_path.to_string_lossy()]).spawn().is_ok() {
            launched = true;
        }
        if !launched
            && Command::new("rdesktop")
                .args([
                    "-u",
                    &host.username,
                    "-p",
                    &host.password,
                    &format!("{}:{}", host.host, host.port),
                ])
                .spawn()
                .is_ok()
        {
            launched = true;
        }
        if !launched {
            return Err(BtError::Proxy(
                "未检测到 xfreerdp3 / xfreerdp / remmina / rdesktop，请在设置中配置自定义 RDP 启动命令".into(),
            ));
        }
    }

    Ok(rdp_path)
}

pub fn parse_mstsc_options(json_str: &str) -> RdpOptions {
    let mut opts = RdpOptions::default();
    if let Ok(v) = serde_json::from_str::<serde_json::Value>(json_str) {
        if let Some(w) = v.get("width").and_then(|x| x.as_u64()).filter(|&w| w >= 640) {
            opts.width = w as u32;
        }
        if let Some(h) = v.get("height").and_then(|x| x.as_u64()).filter(|&h| h >= 480) {
            opts.height = h as u32;
        }
        if let Some(f) = v.get("fullscreen").and_then(|x| x.as_bool()) {
            opts.fullscreen = f;
        }
        if let Some(c) = v.get("colors").and_then(|x| x.as_u64()) {
            opts.colors = c as u32;
        }
        if let Some(comp) = v.get("compression").and_then(|x| x.as_bool()) {
            opts.compression = comp;
        }
        if let Some(d) = v.get("enableDrives") {
            opts.enable_drives = d.as_bool().unwrap_or_else(|| d.as_str().is_some_and(|s| !s.is_empty()));
        }
        if let Some(c) = v.get("enableClipboard").and_then(|x| x.as_bool()) {
            opts.enable_clipboard = c;
        }
        if let Some(s) = v.get("smartSizing").and_then(|x| x.as_bool()) {
            opts.smart_sizing = s;
        }
    }
    opts
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generates_valid_rdp_file() {
        let host = SshHostInfo {
            host: "10.0.0.25".into(),
            port: 3389,
            username: "Administrator".into(),
            os_type: "Windows".into(),
            mstsc_options: r#"{"fullscreen":true,"enableDrives":"*","width":1920,"height":1080}"#.into(),
            ..Default::default()
        };
        let opts = parse_mstsc_options(&host.mstsc_options);
        assert!(opts.fullscreen);
        assert!(opts.enable_drives);
        assert_eq!(opts.width, 1920);
        let content = generate_rdp_file_content(&host, &opts);
        assert!(content.contains("screen mode id:i:2"));
        assert!(content.contains("full address:s:10.0.0.25:3389"));
        assert!(content.contains("username:s:Administrator"));
        assert!(content.contains("drivestoredirect:s:*"));
    }
}
