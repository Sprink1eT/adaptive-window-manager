//! 智能托盘匿名诊断日志：只落 `%LOCALAPPDATA%\AdaptiveWM\logs\adaptive-wm.log`，
//! 清洗换行与控制字符，按大小滚动并单次 `write_all` 写入，绝不记录标题、路径或应用名。
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

const LOG_FILE_NAME: &str = "adaptive-wm.log";
const MAX_LOG_BYTES: u64 = 2 * 1024 * 1024;
const MAX_LOG_BACKUPS: u32 = 3;

struct Sink {
    path: PathBuf,
    file: Option<File>,
    bytes_written: u64,
}

impl Sink {
    fn new(path: PathBuf) -> Self {
        Self {
            path,
            file: None,
            bytes_written: 0,
        }
    }

    fn open(&mut self) -> bool {
        if let Some(parent) = self.path.parent() {
            if fs::create_dir_all(parent).is_err() {
                return false;
            }
        }
        let Ok(file) = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.path)
        else {
            return false;
        };
        self.bytes_written = file.metadata().map(|m| m.len()).unwrap_or(0);
        self.file = Some(file);
        true
    }

    fn backup_path(&self, index: u32) -> PathBuf {
        self.path.with_file_name(format!("{LOG_FILE_NAME}.{index}"))
    }

    fn rotate(&mut self) {
        self.file = None;
        self.bytes_written = 0;
        let _ = fs::remove_file(self.backup_path(MAX_LOG_BACKUPS));
        for index in (1..MAX_LOG_BACKUPS).rev() {
            let from = self.backup_path(index);
            let to = self.backup_path(index + 1);
            if from.exists() {
                let _ = fs::rename(from, to);
            }
        }
        if self.path.exists() {
            let _ = fs::rename(&self.path, self.backup_path(1));
        }
    }

    fn write_line(&mut self, message: &str) {
        let seconds = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let sanitized: String = message
            .chars()
            .map(|ch| if ch.is_control() { ' ' } else { ch })
            .collect();
        let line = format!("[{seconds}] {sanitized}\n");
        let bytes = line.as_bytes();
        // 日志文件或目录若被外部删改，丢弃旧句柄并重建目录/文件。
        if self.file.is_some() && !self.path.exists() {
            self.file = None;
            self.bytes_written = 0;
        }
        if self.file.is_none() && !self.open() {
            return;
        }
        if self.bytes_written > 0
            && self.bytes_written.saturating_add(bytes.len() as u64) > MAX_LOG_BYTES
        {
            self.rotate();
            if !self.open() {
                return;
            }
        }
        let Some(file) = self.file.as_mut() else {
            return;
        };
        if file.write_all(bytes).is_ok() {
            self.bytes_written = self.bytes_written.saturating_add(bytes.len() as u64);
            return;
        }
        self.file = None;
        self.bytes_written = 0;
        if !self.open() {
            return;
        }
        if let Some(file) = self.file.as_mut() {
            if file.write_all(bytes).is_ok() {
                self.bytes_written = self.bytes_written.saturating_add(bytes.len() as u64);
            }
        }
    }
}

static LOG: Mutex<Option<Sink>> = Mutex::new(None);

pub(super) fn log(root: &Path, message: &str) {
    if !root.is_absolute() {
        return;
    }
    let path = wm_core::log_dir(root).join(LOG_FILE_NAME);
    let mut guard = LOG.lock().unwrap_or_else(|e| e.into_inner());
    let sink = match guard.as_mut() {
        Some(existing) if existing.path == path => existing,
        _ => guard.insert(Sink::new(path)),
    };
    sink.write_line(message);
}
