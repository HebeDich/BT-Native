//! Asciicast v2 session recorder and legacy `bt-client` `.json`+`.list` / `.cast` player.

use std::fs::{File, OpenOptions};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::time::Instant;

use parking_lot::Mutex;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CastHeader {
    pub version: u8,
    pub width: u16,
    pub height: u16,
    pub timestamp: i64,
    #[serde(default)]
    pub title: Option<String>,
}

#[derive(Debug, Clone)]
pub struct CastFrame {
    /// Elapsed seconds from start of recording.
    pub time_secs: f64,
    pub data: String,
}

#[derive(Debug, Clone)]
pub struct CastRecording {
    pub header: CastHeader,
    pub frames: Vec<CastFrame>,
}

impl CastRecording {
    pub fn duration_secs(&self) -> f64 {
        self.frames.last().map(|f| f.time_secs).unwrap_or(0.0)
    }

    /// Loads either an asciicast v2 `.cast` file OR a legacy `bt-client` `.json` (+ `.json.list`) recording.
    pub fn load_from_path(path: impl AsRef<Path>) -> anyhow::Result<Self> {
        let path = path.as_ref();
        let file = File::open(path)?;
        let mut reader = BufReader::new(file);
        let mut first_line = String::new();
        reader.read_line(&mut first_line)?;
        let header: CastHeader = serde_json::from_str(first_line.trim())?;

        let mut frames = Vec::new();
        if header.version == 2 {
            for line in reader.lines() {
                let line = line?;
                let trimmed = line.trim();
                if trimmed.is_empty() {
                    continue;
                }
                let val: serde_json::Value = serde_json::from_str(trimmed)?;
                if let Some(arr) = val.as_array() {
                    if arr.len() >= 3 && arr[1].as_str() == Some("o") {
                        let t = arr[0].as_f64().unwrap_or(0.0);
                        let data = arr[2].as_str().unwrap_or("").to_string();
                        frames.push(CastFrame { time_secs: t, data });
                    }
                }
            }
        } else {
            // Legacy bt-client v1 format: header JSON in `<path>`, delta frames `[dt, "str"]` in `<path>.list`
            let list_path = PathBuf::from(format!("{}.list", path.display()));
            if list_path.exists() {
                let list_file = File::open(list_path)?;
                let mut acc = 0.0f64;
                for line in BufReader::new(list_file).lines() {
                    let line = line?;
                    let trimmed = line.trim();
                    if trimmed.is_empty() {
                        continue;
                    }
                    if let Ok(val) = serde_json::from_str::<serde_json::Value>(trimmed) {
                        if let Some(arr) = val.as_array() {
                            if arr.len() >= 2 {
                                acc += arr[0].as_f64().unwrap_or(0.0);
                                let data = arr[1].as_str().unwrap_or("").to_string();
                                frames.push(CastFrame { time_secs: acc, data });
                            }
                        }
                    }
                }
            }
        }

        Ok(Self { header, frames })
    }
}

/// Thread-safe streaming asciicast v2 writer.
pub struct SessionRecorder {
    path: PathBuf,
    started: Instant,
    file: Mutex<File>,
}

impl SessionRecorder {
    pub fn start(
        dir: impl AsRef<Path>,
        ssh_id: i64,
        cols: u16,
        rows: u16,
        title: Option<String>,
    ) -> anyhow::Result<Self> {
        std::fs::create_dir_all(dir.as_ref())?;
        let ts = chrono::Utc::now().timestamp();
        let filename = format!("ssh_{ssh_id}_{ts}.cast");
        let path = dir.as_ref().join(filename);
        let mut file = OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .open(&path)?;

        let header = CastHeader {
            version: 2,
            width: cols,
            height: rows,
            timestamp: ts,
            title,
        };
        writeln!(file, "{}", serde_json::to_string(&header)?)?;
        file.flush()?;

        Ok(Self {
            path,
            started: Instant::now(),
            file: Mutex::new(file),
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn record_output(&self, bytes: &[u8]) {
        if bytes.is_empty() {
            return;
        }
        let elapsed = self.started.elapsed().as_secs_f64();
        let text = String::from_utf8_lossy(bytes);
        if let Ok(line) = serde_json::to_string(&(elapsed, "o", text.as_ref())) {
            let mut f = self.file.lock();
            let _ = writeln!(f, "{line}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn records_and_reloads_asciicast_v2() {
        let dir = std::env::temp_dir().join(format!("bt_cast_test_{}", uuid::Uuid::new_v4()));
        let rec = SessionRecorder::start(&dir, 7, 100, 30, Some("test-host".into())).unwrap();
        rec.record_output(b"root@server:~# ls\r\n");
        rec.record_output(b"nginx.conf  sites\r\n");

        let loaded = CastRecording::load_from_path(rec.path()).unwrap();
        assert_eq!(loaded.header.version, 2);
        assert_eq!(loaded.header.width, 100);
        assert_eq!(loaded.frames.len(), 2);
        assert!(loaded.frames[0].data.contains("ls"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
