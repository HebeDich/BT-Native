//! SFTP Transfer Queue (pause/resume/cancel/retry, speed, recursive folders, timestamp preservation),
//! External Local Editor Auto-Upload Watcher (content SHA-256 fingerprint + settle debounce),
//! and Multi-Format Remote File Preview (Text, JSON, Markdown, CSV/TSV tables, Images).

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime};

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::sync::Semaphore;
use uuid::Uuid;

use crate::error::{BtError, Result};
use crate::ssh::SftpClient;

// -----------------------------------------------------------------------------
// SFTP Transfer Queue
// -----------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TransferDirection {
    Upload,
    Download,
}

impl TransferDirection {
    pub fn label(self) -> &'static str {
        match self {
            Self::Upload => "上传",
            Self::Download => "下载",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TransferStatus {
    Queued,
    Running,
    Paused,
    Completed,
    Failed,
    Cancelled,
}

impl TransferStatus {
    pub fn label(self) -> &'static str {
        match self {
            Self::Queued => "排队中",
            Self::Running => "传输中",
            Self::Paused => "已暂停",
            Self::Completed => "已完成",
            Self::Failed => "失败",
            Self::Cancelled => "已取消",
        }
    }
}

#[derive(Debug, Clone)]
pub struct TransferItem {
    pub id: Uuid,
    pub direction: TransferDirection,
    pub label: String,
    pub local_path: PathBuf,
    pub remote_path: String,
    pub is_dir: bool,
    pub status: TransferStatus,
    pub bytes_done: u64,
    pub bytes_total: u64,
    pub speed_bps: u64,
    pub items_done: u64,
    pub items_total: u64,
    pub error: Option<String>,
    pub preserve_timestamps: bool,
}

impl TransferItem {
    pub fn progress_ratio(&self) -> f32 {
        if self.bytes_total == 0 {
            if self.status == TransferStatus::Completed {
                1.0
            } else {
                0.0
            }
        } else {
            (self.bytes_done as f64 / self.bytes_total as f64).clamp(0.0, 1.0) as f32
        }
    }
}

struct TaskControl {
    paused: Arc<AtomicBool>,
    cancelled: Arc<AtomicBool>,
    sftp: SftpClient,
}

/// Shared async SFTP transfer queue supporting concurrent transfers, recursive folders,
/// pause/resume/cancel/retry, speed telemetry, and timestamp preservation.
pub struct TransferQueue {
    items: Arc<Mutex<Vec<TransferItem>>>,
    controls: Arc<Mutex<HashMap<Uuid, TaskControl>>>,
    semaphore: Arc<Mutex<Arc<Semaphore>>>,
}

impl TransferQueue {
    pub fn new(concurrency: usize) -> Self {
        Self {
            items: Arc::new(Mutex::new(Vec::new())),
            controls: Arc::new(Mutex::new(HashMap::new())),
            semaphore: Arc::new(Mutex::new(Arc::new(Semaphore::new(concurrency.clamp(1, 8))))),
        }
    }

    pub fn set_concurrency(&self, concurrency: usize) {
        *self.semaphore.lock() = Arc::new(Semaphore::new(concurrency.clamp(1, 8)));
    }

    pub fn snapshot(&self) -> Vec<TransferItem> {
        self.items.lock().clone()
    }

    pub fn active_count(&self) -> usize {
        self.items
            .lock()
            .iter()
            .filter(|i| matches!(i.status, TransferStatus::Queued | TransferStatus::Running | TransferStatus::Paused))
            .count()
    }

    pub fn clear_finished(&self) {
        let mut items = self.items.lock();
        let mut ctrls = self.controls.lock();
        items.retain(|i| {
            let keep = !matches!(
                i.status,
                TransferStatus::Completed | TransferStatus::Cancelled | TransferStatus::Failed
            );
            if !keep {
                ctrls.remove(&i.id);
            }
            keep
        });
    }

    pub fn pause(&self, id: Uuid) {
        if let Some(ctrl) = self.controls.lock().get(&id) {
            ctrl.paused.store(true, Ordering::Relaxed);
        }
        if let Some(item) = self.items.lock().iter_mut().find(|i| i.id == id) {
            if item.status == TransferStatus::Running {
                item.status = TransferStatus::Paused;
                item.speed_bps = 0;
            }
        }
    }

    pub fn resume(&self, id: Uuid) {
        if let Some(ctrl) = self.controls.lock().get(&id) {
            ctrl.paused.store(false, Ordering::Relaxed);
        }
        if let Some(item) = self.items.lock().iter_mut().find(|i| i.id == id) {
            if item.status == TransferStatus::Paused {
                item.status = TransferStatus::Running;
            }
        }
    }

    pub fn cancel(&self, id: Uuid) {
        if let Some(ctrl) = self.controls.lock().get(&id) {
            ctrl.cancelled.store(true, Ordering::Relaxed);
            ctrl.paused.store(false, Ordering::Relaxed);
        }
        if let Some(item) = self.items.lock().iter_mut().find(|i| i.id == id) {
            if !matches!(item.status, TransferStatus::Completed) {
                item.status = TransferStatus::Cancelled;
                item.speed_bps = 0;
            }
        }
    }

    pub fn enqueue(
        &self,
        rt: &tokio::runtime::Handle,
        sftp: SftpClient,
        direction: TransferDirection,
        local_path: PathBuf,
        remote_path: String,
        is_dir: bool,
        preserve_timestamps: bool,
    ) -> Uuid {
        let id = Uuid::new_v4();
        let label = match direction {
            TransferDirection::Upload => local_path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("upload")
                .to_string(),
            TransferDirection::Download => remote_path
                .rsplit('/')
                .next()
                .unwrap_or("download")
                .to_string(),
        };
        let item = TransferItem {
            id,
            direction,
            label,
            local_path: local_path.clone(),
            remote_path: remote_path.clone(),
            is_dir,
            status: TransferStatus::Queued,
            bytes_done: 0,
            bytes_total: 0,
            speed_bps: 0,
            items_done: 0,
            items_total: 1,
            error: None,
            preserve_timestamps,
        };
        let paused = Arc::new(AtomicBool::new(false));
        let cancelled = Arc::new(AtomicBool::new(false));

        self.items.lock().insert(0, item);
        self.controls.lock().insert(
            id,
            TaskControl {
                paused: paused.clone(),
                cancelled: cancelled.clone(),
                sftp: sftp.clone(),
            },
        );

        self.spawn_worker(
            rt,
            id,
            sftp,
            direction,
            local_path,
            remote_path,
            is_dir,
            preserve_timestamps,
            paused,
            cancelled,
        );
        id
    }

    pub fn retry(&self, rt: &tokio::runtime::Handle, id: Uuid) {
        let meta = {
            let mut items = self.items.lock();
            let Some(item) = items.iter_mut().find(|i| i.id == id) else {
                return;
            };
            if !matches!(item.status, TransferStatus::Failed | TransferStatus::Cancelled) {
                return;
            }
            item.status = TransferStatus::Queued;
            item.bytes_done = 0;
            item.speed_bps = 0;
            item.error = None;
            (
                item.direction,
                item.local_path.clone(),
                item.remote_path.clone(),
                item.is_dir,
                item.preserve_timestamps,
            )
        };
        let ctrl_info = {
            let ctrls = self.controls.lock();
            ctrls.get(&id).map(|c| {
                c.paused.store(false, Ordering::Relaxed);
                c.cancelled.store(false, Ordering::Relaxed);
                (c.sftp.clone(), c.paused.clone(), c.cancelled.clone())
            })
        };
        if let Some((sftp, paused, cancelled)) = ctrl_info {
            self.spawn_worker(
                rt, id, sftp, meta.0, meta.1, meta.2, meta.3, meta.4, paused, cancelled,
            );
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn spawn_worker(
        &self,
        rt: &tokio::runtime::Handle,
        id: Uuid,
        sftp: SftpClient,
        direction: TransferDirection,
        local_path: PathBuf,
        remote_path: String,
        is_dir: bool,
        preserve_timestamps: bool,
        paused: Arc<AtomicBool>,
        cancelled: Arc<AtomicBool>,
    ) {
        let items = self.items.clone();
        let sem = self.semaphore.lock().clone();

        rt.spawn(async move {
            let Ok(_permit) = sem.acquire_owned().await else {
                return;
            };
            if cancelled.load(Ordering::Relaxed) {
                return;
            }
            update_item(&items, id, |it| it.status = TransferStatus::Running);
            let started = Instant::now();

            let res = match (direction, is_dir) {
                (TransferDirection::Upload, false) => {
                    upload_single_with_progress(
                        &sftp,
                        &local_path,
                        &remote_path,
                        preserve_timestamps,
                        id,
                        &items,
                        &paused,
                        &cancelled,
                        started,
                    )
                    .await
                }
                (TransferDirection::Download, false) => {
                    download_single_with_progress(
                        &sftp,
                        &remote_path,
                        &local_path,
                        preserve_timestamps,
                        id,
                        &items,
                        &paused,
                        &cancelled,
                        started,
                    )
                    .await
                }
                (TransferDirection::Upload, true) => {
                    upload_dir_recursive(
                        &sftp,
                        &local_path,
                        &remote_path,
                        preserve_timestamps,
                        id,
                        &items,
                        &paused,
                        &cancelled,
                        started,
                    )
                    .await
                }
                (TransferDirection::Download, true) => {
                    download_dir_recursive(
                        &sftp,
                        &remote_path,
                        &local_path,
                        preserve_timestamps,
                        id,
                        &items,
                        &paused,
                        &cancelled,
                        started,
                    )
                    .await
                }
            };

            update_item(&items, id, |it| {
                it.speed_bps = 0;
                if cancelled.load(Ordering::Relaxed) {
                    it.status = TransferStatus::Cancelled;
                } else {
                    match res {
                        Ok(()) => {
                            it.status = TransferStatus::Completed;
                            if it.bytes_total > 0 {
                                it.bytes_done = it.bytes_total;
                            }
                            it.error = None;
                        }
                        Err(e) => {
                            it.status = TransferStatus::Failed;
                            it.error = Some(e.to_string());
                        }
                    }
                }
            });
        });
    }
}

fn update_item(items: &Arc<Mutex<Vec<TransferItem>>>, id: Uuid, f: impl FnOnce(&mut TransferItem)) {
    if let Some(it) = items.lock().iter_mut().find(|i| i.id == id) {
        f(it);
    }
}

async fn wait_if_paused(paused: &AtomicBool, cancelled: &AtomicBool) -> Result<()> {
    while paused.load(Ordering::Relaxed) {
        if cancelled.load(Ordering::Relaxed) {
            return Err(BtError::Sftp("传输已取消".into()));
        }
        tokio::time::sleep(Duration::from_millis(120)).await;
    }
    if cancelled.load(Ordering::Relaxed) {
        return Err(BtError::Sftp("传输已取消".into()));
    }
    Ok(())
}

fn apply_local_mtime(path: &Path, unix_secs: i64) {
    if unix_secs <= 0 {
        return;
    }
    let ts = SystemTime::UNIX_EPOCH + Duration::from_secs(unix_secs as u64);
    if let Ok(file) = std::fs::OpenOptions::new().write(true).open(path) {
        let _ = file.set_modified(ts);
    }
}

fn local_mtime_unix_u32(meta: &std::fs::Metadata) -> Option<u32> {
    let mtime = meta.modified().ok()?;
    let secs = mtime.duration_since(SystemTime::UNIX_EPOCH).ok()?.as_secs();
    u32::try_from(secs).ok()
}

#[allow(clippy::too_many_arguments)]
async fn upload_single_with_progress(
    sftp: &SftpClient,
    local: &Path,
    remote: &str,
    preserve_timestamps: bool,
    id: Uuid,
    items: &Arc<Mutex<Vec<TransferItem>>>,
    paused: &AtomicBool,
    cancelled: &AtomicBool,
    started: Instant,
) -> Result<()> {
    wait_if_paused(paused, cancelled).await?;
    let meta = tokio::fs::metadata(local).await?;
    let total = meta.len();
    let local_mtime = local_mtime_unix_u32(&meta);
    update_item(items, id, |it| it.bytes_total = it.bytes_total.max(total));
    let n = sftp.upload_file(local, remote).await? as u64;
    if preserve_timestamps {
        if let Some(secs) = local_mtime {
            let _ = sftp.set_mtime(remote, secs).await;
        }
    }
    let elapsed = started.elapsed().as_secs_f64().max(0.05);
    update_item(items, id, |it| {
        it.bytes_done = it.bytes_done.saturating_add(n);
        it.items_done = it.items_done.saturating_add(1);
        it.speed_bps = (it.bytes_done as f64 / elapsed) as u64;
    });
    Ok(())
}

#[allow(clippy::too_many_arguments)]
async fn download_single_with_progress(
    sftp: &SftpClient,
    remote: &str,
    local: &Path,
    preserve_timestamps: bool,
    id: Uuid,
    items: &Arc<Mutex<Vec<TransferItem>>>,
    paused: &AtomicBool,
    cancelled: &AtomicBool,
    started: Instant,
) -> Result<()> {
    wait_if_paused(paused, cancelled).await?;
    let remote_stat = sftp.stat(remote).await.ok();
    if let Some(ref st) = remote_stat {
        update_item(items, id, |it| it.bytes_total = it.bytes_total.max(st.size));
    }
    let n = sftp.download_file(remote, local).await? as u64;
    if preserve_timestamps {
        if let Some(st) = remote_stat {
            apply_local_mtime(local, st.modified_at);
        }
    }
    let elapsed = started.elapsed().as_secs_f64().max(0.05);
    update_item(items, id, |it| {
        it.bytes_done = it.bytes_done.saturating_add(n);
        it.items_done = it.items_done.saturating_add(1);
        it.speed_bps = (it.bytes_done as f64 / elapsed) as u64;
    });
    Ok(())
}

#[allow(clippy::too_many_arguments)]
async fn upload_dir_recursive(
    sftp: &SftpClient,
    local_root: &Path,
    remote_root: &str,
    preserve_timestamps: bool,
    id: Uuid,
    items: &Arc<Mutex<Vec<TransferItem>>>,
    paused: &AtomicBool,
    cancelled: &AtomicBool,
    started: Instant,
) -> Result<()> {
    let mut files: Vec<(PathBuf, String, u64, Option<u32>)> = Vec::new();
    let mut dirs: Vec<String> = vec![remote_root.to_string()];
    let mut stack = vec![(local_root.to_path_buf(), remote_root.to_string())];

    while let Some((l_dir, r_dir)) = stack.pop() {
        let mut rd = tokio::fs::read_dir(&l_dir).await?;
        while let Some(ent) = rd.next_entry().await? {
            let path = ent.path();
            let name = ent.file_name().to_string_lossy().to_string();
            let r_child = format!("{}/{}", r_dir.trim_end_matches('/'), name);
            let meta = ent.metadata().await?;
            if meta.is_dir() {
                dirs.push(r_child.clone());
                stack.push((path, r_child));
            } else if meta.is_file() {
                files.push((path, r_child, meta.len(), local_mtime_unix_u32(&meta)));
            }
        }
    }

    let total_bytes: u64 = files.iter().map(|(_, _, sz, _)| *sz).sum();
    let total_files = files.len() as u64;
    update_item(items, id, |it| {
        it.bytes_total = total_bytes;
        it.items_total = total_files.max(1);
    });

    for d in dirs {
        let _ = sftp.create_dir(&d).await;
    }
    for (l_file, r_file, _, mtime) in files {
        wait_if_paused(paused, cancelled).await?;
        let n = sftp.upload_file(&l_file, &r_file).await? as u64;
        if preserve_timestamps {
            if let Some(secs) = mtime {
                let _ = sftp.set_mtime(&r_file, secs).await;
            }
        }
        let elapsed = started.elapsed().as_secs_f64().max(0.05);
        update_item(items, id, |it| {
            it.bytes_done = it.bytes_done.saturating_add(n);
            it.items_done = it.items_done.saturating_add(1);
            it.speed_bps = (it.bytes_done as f64 / elapsed) as u64;
        });
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
async fn download_dir_recursive(
    sftp: &SftpClient,
    remote_root: &str,
    local_root: &Path,
    preserve_timestamps: bool,
    id: Uuid,
    items: &Arc<Mutex<Vec<TransferItem>>>,
    paused: &AtomicBool,
    cancelled: &AtomicBool,
    started: Instant,
) -> Result<()> {
    let mut files: Vec<(String, PathBuf, u64, i64)> = Vec::new();
    let mut stack = vec![(remote_root.to_string(), local_root.to_path_buf())];

    while let Some((r_dir, l_dir)) = stack.pop() {
        tokio::fs::create_dir_all(&l_dir).await?;
        let entries = sftp.list_dir(&r_dir).await?;
        for e in entries {
            let l_child = l_dir.join(&e.name);
            if e.is_dir {
                stack.push((e.full_path, l_child));
            } else {
                files.push((e.full_path, l_child, e.size, e.modified_at));
            }
        }
    }

    let total_bytes: u64 = files.iter().map(|(_, _, sz, _)| *sz).sum();
    let total_files = files.len() as u64;
    update_item(items, id, |it| {
        it.bytes_total = total_bytes;
        it.items_total = total_files.max(1);
    });

    for (r_file, l_file, _, mtime) in files {
        wait_if_paused(paused, cancelled).await?;
        let n = sftp.download_file(&r_file, &l_file).await? as u64;
        if preserve_timestamps {
            apply_local_mtime(&l_file, mtime);
        }
        let elapsed = started.elapsed().as_secs_f64().max(0.05);
        update_item(items, id, |it| {
            it.bytes_done = it.bytes_done.saturating_add(n);
            it.items_done = it.items_done.saturating_add(1);
            it.speed_bps = (it.bytes_done as f64 / elapsed) as u64;
        });
    }
    Ok(())
}

// -----------------------------------------------------------------------------
// External Local Editor Watcher (content SHA-256 fingerprint + settle debounce)
// -----------------------------------------------------------------------------

/// Computes SHA-256 hex digest of a local file for zero-false-positive change detection.
pub fn file_sha256_hex(path: &Path) -> Result<String> {
    let bytes = std::fs::read(path)?;
    let mut h = Sha256::new();
    h.update(&bytes);
    Ok(hex::encode(h.finalize()))
}

/// Spawns an async watcher task that monitors a locally-edited copy of a remote file.
/// Whenever the file's content SHA-256 actually changes (after a 450ms settle window to
/// tolerate atomic editor saves), it automatically uploads back via SFTP.
pub fn spawn_external_edit_watcher(
    rt: &tokio::runtime::Handle,
    sftp: SftpClient,
    local_path: PathBuf,
    remote_path: String,
    initial_hash: String,
    stop_flag: Arc<AtomicBool>,
    on_uploaded: impl Fn(std::result::Result<usize, String>) + Send + Sync + 'static,
) {
    rt.spawn(async move {
        let mut last_hash = initial_hash;
        let mut last_meta: Option<(u64, Option<SystemTime>)> = std::fs::metadata(&local_path)
            .ok()
            .map(|m| (m.len(), m.modified().ok()));

        while !stop_flag.load(Ordering::Relaxed) {
            tokio::time::sleep(Duration::from_millis(1000)).await;
            if stop_flag.load(Ordering::Relaxed) {
                break;
            }
            let cur_meta = match std::fs::metadata(&local_path) {
                Ok(m) => (m.len(), m.modified().ok()),
                Err(_) => continue, // Atomic rename in progress
            };
            if last_meta.as_ref() == Some(&cur_meta) {
                continue;
            }
            // Wait 450ms settle window so editor finishes flushing
            tokio::time::sleep(Duration::from_millis(450)).await;
            let Ok(new_hash) = file_sha256_hex(&local_path) else {
                continue;
            };
            last_meta = std::fs::metadata(&local_path)
                .ok()
                .map(|m| (m.len(), m.modified().ok()));
            if new_hash == last_hash {
                continue;
            }
            match sftp.upload_file(&local_path, &remote_path).await {
                Ok(n) => {
                    last_hash = new_hash;
                    on_uploaded(Ok(n));
                }
                Err(e) => on_uploaded(Err(e.to_string())),
            }
        }
    });
}

// -----------------------------------------------------------------------------
// Multi-Format Read-Only Remote File Preview (Text / JSON / Markdown / CSV / Image)
// -----------------------------------------------------------------------------

pub const MAX_PREVIEW_BYTES: usize = 8 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PreviewContent {
    Text {
        text: String,
        language: &'static str,
    },
    Markdown(String),
    JsonPretty(String),
    CsvTable {
        headers: Vec<String>,
        rows: Vec<Vec<String>>,
        truncated: bool,
    },
    Image {
        width: u32,
        height: u32,
        format: String,
        bytes: Vec<u8>,
    },
    Unsupported {
        reason: String,
    },
}

pub fn build_remote_preview(remote_path: &str, bytes: &[u8]) -> PreviewContent {
    if bytes.len() > MAX_PREVIEW_BYTES {
        return PreviewContent::Unsupported {
            reason: format!(
                "文件大小 ({:.1} MB) 超过 8 MB 快速预览限制，请下载到本地查看。",
                bytes.len() as f64 / (1024.0 * 1024.0)
            ),
        };
    }

    let ext = remote_path
        .rsplit('.')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase();

    if matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "ico") {
        if let Ok(fmt) = image::guess_format(bytes) {
            if let Ok(img) = image::load_from_memory(bytes) {
                return PreviewContent::Image {
                    width: img.width(),
                    height: img.height(),
                    format: format!("{fmt:?}"),
                    bytes: bytes.to_vec(),
                };
            }
        }
    }

    let text = String::from_utf8_lossy(bytes).into_owned();

    if matches!(ext.as_str(), "md" | "markdown") {
        return PreviewContent::Markdown(text);
    }

    if ext == "json" {
        if let Ok(val) = serde_json::from_str::<serde_json::Value>(&text) {
            if let Ok(pretty) = serde_json::to_string_pretty(&val) {
                return PreviewContent::JsonPretty(pretty);
            }
        }
    }

    if matches!(ext.as_str(), "csv" | "tsv") {
        let delim = if ext == "tsv" { '\t' } else { ',' };
        let (headers, rows, truncated) = parse_delimited_table(&text, delim, 300);
        if !headers.is_empty() {
            return PreviewContent::CsvTable {
                headers,
                rows,
                truncated,
            };
        }
    }

    // Binary check
    if bytes.iter().take(4096).any(|&b| b == 0) {
        return PreviewContent::Unsupported {
            reason: format!("二进制文件 ({} 字节)，不支持纯文本预览。", bytes.len()),
        };
    }

    PreviewContent::Text {
        text,
        language: match ext.as_str() {
            "rs" => "rust",
            "py" => "python",
            "js" | "ts" => "javascript",
            "sh" | "bash" => "bash",
            "yml" | "yaml" => "yaml",
            "toml" => "toml",
            "sql" => "sql",
            "html" | "xml" => "html",
            "css" => "css",
            _ => "text",
        },
    }
}

fn parse_delimited_table(text: &str, delim: char, max_rows: usize) -> (Vec<String>, Vec<Vec<String>>, bool) {
    let mut lines = text.lines().filter(|l| !l.trim().is_empty());
    let Some(first) = lines.next() else {
        return (Vec::new(), Vec::new(), false);
    };
    let headers = split_csv_line(first, delim);
    let mut rows = Vec::new();
    let mut truncated = false;
    for line in lines {
        if rows.len() >= max_rows {
            truncated = true;
            break;
        }
        rows.push(split_csv_line(line, delim));
    }
    (headers, rows, truncated)
}

fn split_csv_line(line: &str, delim: char) -> Vec<String> {
    let mut cols = Vec::new();
    let mut cur = String::new();
    let mut in_quotes = false;
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '"' {
            if in_quotes && chars.peek() == Some(&'"') {
                cur.push('"');
                chars.next();
            } else {
                in_quotes = !in_quotes;
            }
        } else if c == delim && !in_quotes {
            cols.push(cur.trim().to_string());
            cur.clear();
        } else {
            cur.push(c);
        }
    }
    cols.push(cur.trim().to_string());
    cols
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn previews_json_csv_markdown_and_binary() {
        let j = build_remote_preview("/a/cfg.json", br#"{"ok":true,"n":1}"#);
        assert!(matches!(j, PreviewContent::JsonPretty(s) if s.contains("\"ok\": true")));

        let c = build_remote_preview("/a/data.csv", b"name,port\nnginx,80\n\"my,db\",3306\n");
        match c {
            PreviewContent::CsvTable { headers, rows, .. } => {
                assert_eq!(headers, vec!["name", "port"]);
                assert_eq!(rows[1], vec!["my,db", "3306"]);
            }
            _ => panic!("expected csv table"),
        }

        let b = build_remote_preview("/a/app.bin", &[0x7f, b'E', b'L', b'F', 0, 1]);
        assert!(matches!(b, PreviewContent::Unsupported { .. }));
    }
}
