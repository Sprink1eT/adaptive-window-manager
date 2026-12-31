//! 库根（#168 返修 P1-3）：仅转发既有模块树，使隔离验收示例能
//! 直接驱动真实生产运行时（`AppRuntime`/`UndoService`/观察生命周期），
//! 不另建镜像状态机；`main.rs` 入口改走此库根导入。

use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

pub mod ipc;
pub mod runtime;
pub mod tray;

/// 日志文件名（只追加，不存窗口标题、内容或截图）。
const LOG_FILE_NAME: &str = "adaptive-wm.log";
/// 单日志文件上限（2 MiB），超过时按 `.1`..`.3` 滚动轮转。
const MAX_LOG_BYTES: u64 = 2 * 1024 * 1024;
/// 最多保留的历史日志文件数。
const MAX_LOG_BACKUPS: u32 = 3;

/// 本机日志路径：`%LOCALAPPDATA%\AdaptiveWM\logs\adaptive-wm.log`。
/// 找不到 LOCALAPPDATA 时不写别处，直接跳过记录（规则：日志限本机该目录）。
fn log_file_path() -> Option<PathBuf> {
    let local_app_data = std::env::var_os("LOCALAPPDATA")?;
    let mut path = wm_core::log_dir(&PathBuf::from(local_app_data));
    path.push(LOG_FILE_NAME);
    Some(path)
}

/// 清洗换行与其他控制字符，防止错误文本污染日志行边界。
pub(crate) fn sanitize_log_message(message: &str) -> String {
    message
        .chars()
        .map(|ch| if ch.is_control() { ' ' } else { ch })
        .collect()
}

/// 复用句柄、按大小轮转并以单次 `write_all` 落盘的日志写入器。
pub(crate) struct LogSink {
    path: PathBuf,
    file: Option<File>,
    bytes_written: u64,
    max_bytes: u64,
}

impl LogSink {
    pub(crate) fn new(path: PathBuf) -> Self {
        Self {
            path,
            file: None,
            bytes_written: 0,
            max_bytes: MAX_LOG_BYTES,
        }
    }

    #[cfg(test)]
    fn with_max_bytes(path: PathBuf, max_bytes: u64) -> Self {
        Self {
            path,
            file: None,
            bytes_written: 0,
            max_bytes,
        }
    }

    pub(crate) fn write_line(&mut self, message: &str) {
        let seconds = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_secs())
            .unwrap_or(0);
        let sanitized = sanitize_log_message(message);
        let line = format!("[{seconds}] {sanitized}\n");
        let bytes = line.as_bytes();
        self.write_raw_bytes(bytes);
    }

    fn write_raw_bytes(&mut self, bytes: &[u8]) {
        // 日志文件或目录若被外部删改，必须丢弃旧句柄并重建目录/文件。
        if self.file.is_some() && !self.path.exists() {
            self.file = None;
            self.bytes_written = 0;
        }
        if self.file.is_none() && !self.open_file() {
            return;
        }
        if self.bytes_written > 0
            && self.bytes_written.saturating_add(bytes.len() as u64) > self.max_bytes
        {
            self.rotate();
            if !self.open_file() {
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
        // 句柄失效时重开一次并重试写入，避免丢掉当前行。
        self.file = None;
        self.bytes_written = 0;
        if !self.open_file() {
            return;
        }
        if let Some(file) = self.file.as_mut() {
            if file.write_all(bytes).is_ok() {
                self.bytes_written = self.bytes_written.saturating_add(bytes.len() as u64);
            }
        }
    }

    fn open_file(&mut self) -> bool {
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
        self.bytes_written = file.metadata().map(|meta| meta.len()).unwrap_or(0);
        self.file = Some(file);
        true
    }

    fn backup_path(&self, index: u32) -> PathBuf {
        let name = self
            .path
            .file_name()
            .map(|n| n.to_string_lossy())
            .unwrap_or_else(|| LOG_FILE_NAME.into());
        self.path.with_file_name(format!("{name}.{index}"))
    }

    fn rotate(&mut self) {
        self.file = None;
        self.bytes_written = 0;
        let oldest = self.backup_path(MAX_LOG_BACKUPS);
        let _ = fs::remove_file(oldest);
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
}

static GLOBAL_LOG: Mutex<Option<LogSink>> = Mutex::new(None);

/// 追加一行带 Unix 秒时间戳的日志；目录不存在时创建。
/// 写日志失败不影响程序运行（日志只是排查线索，不是安全网）。
pub fn append_log(message: &str) {
    let Some(path) = log_file_path() else {
        return;
    };
    let mut guard = GLOBAL_LOG.lock().unwrap_or_else(|e| e.into_inner());
    let sink = match guard.as_mut() {
        Some(existing) if existing.path == path => existing,
        _ => guard.insert(LogSink::new(path)),
    };
    sink.write_line(message);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_log_path(tag: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        std::env::temp_dir()
            .join(format!("awm-log-{tag}-{}-{nanos}", std::process::id()))
            .join(LOG_FILE_NAME)
    }

    #[test]
    fn sanitize_replaces_newlines_and_controls() {
        assert_eq!(
            sanitize_log_message("ok\r\nforged\tline\0"),
            "ok  forged line "
        );
    }

    #[test]
    fn sink_rotates_and_caps_backup_count() {
        let path = temp_log_path("rotate");
        let dir = path.parent().unwrap().to_path_buf();
        let mut sink = LogSink::with_max_bytes(path.clone(), 40);
        for i in 0..8 {
            sink.write_line(&format!("entry-{i}-abcdefghij"));
        }
        let content = fs::read_to_string(&path).unwrap();
        assert!(content.contains("entry-7-"));
        assert!(!content.contains('\r'));
        assert!(sink.backup_path(1).exists());
        assert!(sink.backup_path(MAX_LOG_BACKUPS).exists());
        assert!(!sink.backup_path(MAX_LOG_BACKUPS + 1).exists());
        let _ = fs::remove_dir_all(dir);
    }
}
