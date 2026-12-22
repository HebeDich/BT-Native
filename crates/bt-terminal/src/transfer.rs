//! Native Rust in-terminal file transfer protocol engine:
//! - Full `trzsz` v1.1 wire protocol (`trz` upload & `tsz` download, base64 + zlib framing, MD5 verify)
//! - `ZMODEM` (`rz` / `sz`) trigger detection + clean cancellation sequence for SFTP-bridged transfers.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use base64::{Engine as _, engine::general_purpose::STANDARD as B64};
use flate2::Compression;
use flate2::read::ZlibDecoder;
use flate2::write::ZlibEncoder;
use md5::{Digest, Md5};
use tokio::sync::mpsc;

/// Cancel sequence to cleanly abort a remote ZMODEM (`rz`/`sz`) prompt without leaving garbage.
pub const ZMODEM_CANCEL_SEQ: &[u8] = b"\x18\x18\x18\x18\x18\x08\x08\x08\x08\x08\r";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TransferTrigger {
    /// Remote ran `trz` (server wants to receive files -> client uploads).
    TrzszUpload { version: String, unique_id: String },
    /// Remote ran `tsz` (server wants to send files -> client downloads).
    TrzszDownload { version: String, unique_id: String },
    /// Remote ran `rz` (ZMODEM ZRINIT -> client uploads via native file picker + SFTP).
    ZmodemUpload,
    /// Remote ran `sz` (ZMODEM ZRQINIT -> client downloads).
    ZmodemDownload,
}

/// Streaming detector for `::TRZSZ:TRANSFER:...` and ZMODEM (`**\x18B00` / `**\x18B01`) headers
/// across arbitrary chunk boundaries from an SSH PTY output stream.
#[derive(Debug, Default)]
pub struct TransferDetector {
    tail: Vec<u8>,
}

impl TransferDetector {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn feed(&mut self, chunk: &[u8]) -> Option<TransferTrigger> {
        self.tail.extend_from_slice(chunk);
        if self.tail.len() > 512 {
            let drain_len = self.tail.len() - 512;
            self.tail.drain(..drain_len);
        }

        if let Some(trig) = detect_trzsz_marker(&self.tail) {
            self.tail.clear();
            return Some(trig);
        }
        if let Some(trig) = detect_zmodem_marker(&self.tail) {
            self.tail.clear();
            return Some(trig);
        }
        None
    }
}

/// Parses `::TRZSZ:TRANSFER:[RSD]:<ver>[:<unique_id>]` from raw PTY bytes.
pub fn detect_trzsz_marker(bytes: &[u8]) -> Option<TransferTrigger> {
    let text = String::from_utf8_lossy(bytes);
    let idx = text.find("::TRZSZ:TRANSFER:")?;
    let rest = &text[idx + "::TRZSZ:TRANSFER:".len()..];
    // Wait until line/token terminator so version & unique_id are complete
    let end = rest.find(['\r', '\n', '\x07', ' ']).unwrap_or(rest.len());
    if end < 5 {
        return None;
    }
    let token = &rest[..end];
    let mut parts = token.split(':');
    let mode = parts.next()?;
    let version = parts.next()?.to_string();
    let unique_id = parts.next().unwrap_or("").to_string();
    match mode {
        "R" => Some(TransferTrigger::TrzszUpload { version, unique_id }),
        "D" | "S" => Some(TransferTrigger::TrzszDownload { version, unique_id }),
        _ => None,
    }
}

/// Detects ZMODEM `**\x18B00` (sz / ZRQINIT) and `**\x18B01` (rz / ZRINIT).
pub fn detect_zmodem_marker(bytes: &[u8]) -> Option<TransferTrigger> {
    // ZPAD ZPAD ZDLE ZHEX "00" (ZRQINIT, server sends) or "01" (ZRINIT, server receives)
    const Z_SZ: &[u8] = b"**\x18B00";
    const Z_RZ: &[u8] = b"**\x18B01";
    if bytes.windows(Z_RZ.len()).any(|w| w == Z_RZ) {
        return Some(TransferTrigger::ZmodemUpload);
    }
    if bytes.windows(Z_SZ.len()).any(|w| w == Z_SZ) {
        return Some(TransferTrigger::ZmodemDownload);
    }
    None
}

// -----------------------------------------------------------------------------
// Trzsz v1.1 Wire Codec (`base64(zlib(data))` & `#TYPE:VALUE\n` lines)
// -----------------------------------------------------------------------------

pub fn trzsz_encode_bytes(raw: &[u8]) -> anyhow::Result<String> {
    let mut enc = ZlibEncoder::new(Vec::new(), Compression::default());
    enc.write_all(raw)?;
    let compressed = enc.finish()?;
    Ok(B64.encode(compressed))
}

pub fn trzsz_decode_bytes(b64: &str) -> anyhow::Result<Vec<u8>> {
    let compressed = B64.decode(b64.trim())?;
    let mut dec = ZlibDecoder::new(&compressed[..]);
    let mut out = Vec::new();
    dec.read_to_end(&mut out)?;
    Ok(out)
}

pub fn trzsz_encode_json(v: &serde_json::Value) -> anyhow::Result<String> {
    trzsz_encode_bytes(v.to_string().as_bytes())
}

pub fn trzsz_decode_json(b64: &str) -> anyhow::Result<serde_json::Value> {
    let raw = trzsz_decode_bytes(b64)?;
    Ok(serde_json::from_slice(&raw)?)
}

pub fn trzsz_frame(kind: &str, value: &str) -> Vec<u8> {
    format!("#{kind}:{value}\n").into_bytes()
}

/// Builds a `#ACT` cancel frame so remote `trz`/`tsz` exits cleanly when the user cancels file selection.
pub fn trzsz_cancel_action_frame() -> Vec<u8> {
    let payload = serde_json::json!({
        "lang": "py",
        "version": "1.1.0",
        "confirm": false,
        "binary": false,
        "newline": "\n",
    });
    let enc = trzsz_encode_json(&payload).unwrap_or_default();
    trzsz_frame("ACT", &enc)
}

/// Line reader extracting `#KIND:VALUE` protocol lines from raw PTY chunks.
struct TrzszLineReader {
    rx: mpsc::UnboundedReceiver<Vec<u8>>,
    buf: Vec<u8>,
}

impl TrzszLineReader {
    fn new(rx: mpsc::UnboundedReceiver<Vec<u8>>) -> Self {
        Self { rx, buf: Vec::new() }
    }

    async fn recv_frame(&mut self) -> anyhow::Result<(String, String)> {
        loop {
            while let Some(pos) = self.buf.iter().position(|&b| b == b'\n' || b == b'\r') {
                let line_bytes: Vec<u8> = self.buf.drain(..=pos).collect();
                let line = String::from_utf8_lossy(&line_bytes);
                let trimmed = line.trim();
                if let Some(rest) = trimmed.strip_prefix('#') {
                    if let Some((kind, val)) = rest.split_once(':') {
                        return Ok((kind.to_string(), val.to_string()));
                    }
                }
            }
            match tokio::time::timeout(std::time::Duration::from_secs(30), self.rx.recv()).await {
                Ok(Some(chunk)) => self.buf.extend_from_slice(&chunk),
                Ok(None) => anyhow::bail!("trzsz 传输通道已关闭"),
                Err(_) => anyhow::bail!("trzsz 等待远端响应超时"),
            }
        }
    }

    async fn expect_kind(&mut self, expected: &str) -> anyhow::Result<String> {
        let (kind, val) = self.recv_frame().await?;
        if kind == "FAIL" || kind == "fail" || kind == "EXIT" {
            let msg = trzsz_decode_bytes(&val)
                .ok()
                .and_then(|b| String::from_utf8(b).ok())
                .unwrap_or(val);
            anyhow::bail!("远端中止传输 ({kind}): {msg}");
        }
        if kind != expected {
            anyhow::bail!("trzsz 协议帧不匹配: 期望 #{expected}, 实际 #{kind}");
        }
        Ok(val)
    }
}

/// Runs a full `trzsz` upload session (`trz` on remote server) using base64+zlib framing.
/// `send_fn` writes bytes to the active SSH PTY stdin; `progress_fn` reports human-readable status.
pub async fn run_trzsz_upload<F, P>(
    files: Vec<PathBuf>,
    rx: mpsc::UnboundedReceiver<Vec<u8>>,
    send_fn: F,
    mut progress_fn: P,
) -> anyhow::Result<String>
where
    F: Fn(Vec<u8>) -> anyhow::Result<()>,
    P: FnMut(String),
{
    let mut reader = TrzszLineReader::new(rx);
    if files.is_empty() {
        send_fn(trzsz_cancel_action_frame())?;
        return Ok("已取消 trz 上传".into());
    }

    // 1. Send #ACT (non-binary base64 mode for reliable PTY transport)
    let act = serde_json::json!({
        "lang": "py",
        "version": "1.1.0",
        "confirm": true,
        "binary": false,
        "newline": "\n",
        "support_dir": false,
    });
    send_fn(trzsz_frame("ACT", &trzsz_encode_json(&act)?))?;

    // 2. Receive #CFG from server
    let cfg_val = reader.expect_kind("CFG").await?;
    let cfg = trzsz_decode_json(&cfg_val).unwrap_or_else(|_| serde_json::json!({}));
    let chunk_size = cfg
        .get("bufsize")
        .and_then(|v| v.as_u64())
        .map(|n| (n as usize).clamp(4096, 65536))
        .unwrap_or(32768);

    // 3. Send file count
    send_fn(trzsz_frame("NUM", &files.len().to_string()))?;
    let _ = reader.expect_kind("SUCC").await?;

    let mut uploaded = 0usize;
    let mut total_bytes = 0u64;

    for path in &files {
        let fname = path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("file.bin");
        let meta = tokio::fs::metadata(path).await?;
        let file_len = meta.len();

        progress_fn(format!("trzsz 上传中: {fname} ({file_len} B)..."));

        // #NAME
        send_fn(trzsz_frame("NAME", &trzsz_encode_bytes(fname.as_bytes())?))?;
        let _ = reader.expect_kind("SUCC").await?;

        // #SIZE
        send_fn(trzsz_frame("SIZE", &file_len.to_string()))?;
        let _ = reader.expect_kind("SUCC").await?;

        // #DATA chunks
        let data = tokio::fs::read(path).await?;
        let mut hasher = Md5::new();
        let mut sent = 0usize;
        for chunk in data.chunks(chunk_size) {
            hasher.update(chunk);
            send_fn(trzsz_frame("DATA", &trzsz_encode_bytes(chunk)?))?;
            let _ = reader.expect_kind("SUCC").await?;
            sent += chunk.len();
            if file_len > 0 {
                let pct = (sent as u64 * 100 / file_len).min(100);
                progress_fn(format!("trzsz 上传 {fname}: {pct}% ({sent}/{file_len} B)"));
            }
        }

        // #MD5
        let digest = hasher.finalize();
        send_fn(trzsz_frame("MD5", &trzsz_encode_bytes(&digest)?))?;
        let _ = reader.expect_kind("SUCC").await?;

        uploaded += 1;
        total_bytes += file_len;
    }

    // Receive or send #EXIT
    send_fn(trzsz_frame("EXIT", &trzsz_encode_bytes(b"Saved")?))?;
    Ok(format!("trzsz 上传完成: {uploaded} 个文件, 共 {total_bytes} 字节"))
}

/// Runs a full `trzsz` download session (`tsz` on remote server) saving into `save_dir`.
pub async fn run_trzsz_download<F, P>(
    save_dir: &Path,
    rx: mpsc::UnboundedReceiver<Vec<u8>>,
    send_fn: F,
    mut progress_fn: P,
) -> anyhow::Result<String>
where
    F: Fn(Vec<u8>) -> anyhow::Result<()>,
    P: FnMut(String),
{
    let mut reader = TrzszLineReader::new(rx);
    tokio::fs::create_dir_all(save_dir).await?;

    // 1. Send #ACT
    let act = serde_json::json!({
        "lang": "py",
        "version": "1.1.0",
        "confirm": true,
        "binary": false,
        "newline": "\n",
        "support_dir": false,
    });
    send_fn(trzsz_frame("ACT", &trzsz_encode_json(&act)?))?;

    // 2. Receive #CFG
    let _cfg = reader.expect_kind("CFG").await?;

    // 3. Receive #NUM
    let num_str = reader.expect_kind("NUM").await?;
    let count: usize = num_str.trim().parse().unwrap_or(0);
    send_fn(trzsz_frame("SUCC", &count.to_string()))?;

    let mut downloaded = 0usize;
    let mut total_bytes = 0u64;

    for _ in 0..count {
        // #NAME
        let name_b64 = reader.expect_kind("NAME").await?;
        let raw_name = String::from_utf8(trzsz_decode_bytes(&name_b64)?)?;
        let safe_name = Path::new(&raw_name)
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("downloaded.bin")
            .to_string();
        let target_path = save_dir.join(&safe_name);
        send_fn(trzsz_frame("SUCC", &trzsz_encode_bytes(safe_name.as_bytes())?))?;

        // #SIZE
        let size_str = reader.expect_kind("SIZE").await?;
        let file_size: u64 = size_str.trim().parse().unwrap_or(0);
        send_fn(trzsz_frame("SUCC", &file_size.to_string()))?;

        progress_fn(format!("trzsz 下载中: {safe_name} ({file_size} B)..."));

        // #DATA chunks
        let mut out_buf = Vec::with_capacity(file_size.min(8 * 1024 * 1024) as usize);
        let mut hasher = Md5::new();
        while (out_buf.len() as u64) < file_size {
            let chunk_b64 = reader.expect_kind("DATA").await?;
            let chunk = trzsz_decode_bytes(&chunk_b64)?;
            hasher.update(&chunk);
            out_buf.extend_from_slice(&chunk);
            send_fn(trzsz_frame("SUCC", &chunk.len().to_string()))?;
            if file_size > 0 {
                let pct = (out_buf.len() as u64 * 100 / file_size).min(100);
                progress_fn(format!("trzsz 下载 {safe_name}: {pct}%"));
            }
        }
        tokio::fs::write(&target_path, &out_buf).await?;

        // #MD5
        let remote_md5_b64 = reader.expect_kind("MD5").await?;
        let remote_md5 = trzsz_decode_bytes(&remote_md5_b64)?;
        let local_md5 = hasher.finalize().to_vec();
        send_fn(trzsz_frame("SUCC", &trzsz_encode_bytes(&local_md5)?))?;
        if remote_md5 != local_md5 {
            anyhow::bail!("trzsz 下载文件 {safe_name} MD5 校验失败");
        }

        downloaded += 1;
        total_bytes += out_buf.len() as u64;
    }

    let _ = reader.recv_frame().await;
    Ok(format!(
        "trzsz 下载完成: {downloaded} 个文件 ({total_bytes} 字节) -> {}",
        save_dir.display()
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_trzsz_and_zmodem_across_split_chunks() {
        let mut det = TransferDetector::new();
        assert_eq!(det.feed(b"hello ::TRZSZ:TRAN"), None);
        assert_eq!(
            det.feed(b"SFER:R:1.1.7:12345\r\n"),
            Some(TransferTrigger::TrzszUpload {
                version: "1.1.7".into(),
                unique_id: "12345".into(),
            })
        );

        assert_eq!(
            det.feed(b"\x1b[0m::TRZSZ:TRANSFER:D:1.1.7:999\n"),
            Some(TransferTrigger::TrzszDownload {
                version: "1.1.7".into(),
                unique_id: "999".into(),
            })
        );

        assert_eq!(
            det.feed(b"rz waiting to receive.**\x18B0100000023be50\r\n"),
            Some(TransferTrigger::ZmodemUpload)
        );
        assert_eq!(
            det.feed(b"rz\r**\x18B00000000000000\r\n"),
            Some(TransferTrigger::ZmodemDownload)
        );
    }

    #[test]
    fn trzsz_zlib_base64_roundtrip() {
        let sample = serde_json::json!({"confirm": true, "bufsize": 32768});
        let encoded = trzsz_encode_json(&sample).unwrap();
        let decoded = trzsz_decode_json(&encoded).unwrap();
        assert_eq!(decoded, sample);
    }
}
