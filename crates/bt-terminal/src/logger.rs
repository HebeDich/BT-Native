//! OxideTerm Plaintext Session Logger.
//!
//! Appends live terminal session output into timestamped `.log` files with optional
//! ANSI control sequence stripping.

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

use parking_lot::Mutex;

use crate::triggers::strip_ansi_escapes;

pub struct SessionLogger {
    path: PathBuf,
    strip_ansi: bool,
    file: Mutex<File>,
}

impl SessionLogger {
    pub fn start(dir: &Path, session_label: &str, strip_ansi: bool) -> anyhow::Result<Self> {
        std::fs::create_dir_all(dir)?;
        let safe_label: String = session_label
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                    c
                } else {
                    '_'
                }
            })
            .take(40)
            .collect();
        let ts = chrono::Local::now().format("%Y%m%d_%H%M%S");
        let fname = format!("{ts}_{safe_label}.log");
        let path = dir.join(fname);
        let mut file = OpenOptions::new().create(true).append(true).open(&path)?;
        let header = format!(
            "=== BT-Native Session Log Started: {} ({}) ===\n",
            chrono::Local::now().format("%Y-%m-%d %H:%M:%S"),
            session_label
        );
        let _ = file.write_all(header.as_bytes());
        Ok(Self {
            path,
            strip_ansi,
            file: Mutex::new(file),
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn write_output(&self, bytes: &[u8]) {
        if bytes.is_empty() {
            return;
        }
        let mut f = self.file.lock();
        if self.strip_ansi {
            let text = strip_ansi_escapes(&String::from_utf8_lossy(bytes));
            let _ = f.write_all(text.as_bytes());
        } else {
            let _ = f.write_all(bytes);
        }
        let _ = f.flush();
    }
}
