//! 入口只选择适配数据。隐私名单、编组和窗口写入核验始终使用原 LOCALAPPDATA。
use std::{
    fs,
    path::{Path, PathBuf},
};
use wm_store::{default_db_path, read_tray_protection, SettingsStore, TrayMemory};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum TrayProfile {
    Regular,
    Trial,
}

const UNAVAILABLE: &str = "无法核实独立试用目录，请检查本机设置。";

impl TrayProfile {
    pub fn title(self, ordinary: &'static str) -> &'static str {
        match self {
            Self::Regular => ordinary,
            Self::Trial => "适窗 · 独立试用",
        }
    }

    fn file(self, root: &Path, name: &str) -> Result<PathBuf, &'static str> {
        let dir = root.join("AdaptiveWM");
        if self == Self::Regular {
            return Ok(dir.join(name));
        }
        let trial = dir.join("Trial");
        let path = trial.join(name);
        if !root.is_absolute() || !safe_entry(&trial, true) || !safe_entry(&path, false) {
            return Err(UNAVAILABLE);
        }
        Ok(path)
    }

    pub(super) fn rules(self, root: &Path) -> Result<PathBuf, &'static str> {
        self.file(root, "smart-apps-v1.json")
    }

    pub(super) fn hotkeys(self, root: &Path) -> Result<PathBuf, &'static str> {
        self.file(root, "tray-hotkeys-v1.json")
    }

    /// 普通版和试用版共用单实例锁。试用启动时只读取普通版的保护项，
    /// 不把它们放进试用可修改的快照，也不允许异常时转开普通库。
    pub(super) fn open(self, root: &Path) -> Result<(SettingsStore, TrayMemory), &'static str> {
        let ordinary = default_db_path(root);
        let (path, protected) = match self {
            Self::Regular => (ordinary, TrayMemory::default()),
            Self::Trial => {
                let db = self.file(root, "adaptive-wm.db")?;
                for suffix in ["-wal", "-shm", "-journal"] {
                    self.file(root, &format!("adaptive-wm.db{suffix}"))?;
                }
                if !safe_entry(&ordinary, false) {
                    return Err(UNAVAILABLE);
                }
                (db, read_tray_protection(root).map_err(|_| UNAVAILABLE)?)
            }
        };
        let store = SettingsStore::open(&path).map_err(|_| UNAVAILABLE)?;
        Ok((store, protected))
    }
}

// SQLite 可原地写入，不能让目录联接、符号链接或文件硬链接把试用引回普通配置。
fn safe_entry(path: &Path, directory: bool) -> bool {
    let info = match fs::symlink_metadata(path) {
        Ok(info) => info,
        Err(error) => return error.kind() == std::io::ErrorKind::NotFound,
    };
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        use windows::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
        if info.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT.0 != 0 {
            return false;
        }
    }
    if directory {
        return info.is_dir();
    }
    if !info.is_file() {
        return false;
    }
    #[cfg(windows)]
    {
        use std::os::windows::io::AsRawHandle;
        use windows::Win32::{Foundation::HANDLE, Storage::FileSystem::GetFileInformationByHandle};
        let Ok(file) = fs::File::open(path) else {
            return false;
        };
        let mut data = Default::default();
        // SAFETY: file 在调用结束前保持打开，data 是独占的完整输出结构。
        unsafe { GetFileInformationByHandle(HANDLE(file.as_raw_handle()), &mut data) }.is_ok()
            && data.nNumberOfLinks == 1
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        info.nlink() == 1
    }
    #[cfg(not(any(unix, windows)))]
    false
}

#[cfg(test)]
mod tests {
    use super::{fs, TrayMemory, TrayProfile::*};
    use crate::smart_tray::{keys::PRESETS, rules};
    use wm_store::{default_db_path, TrayChange, TrayGrant};

    #[test]
    fn trial_starts_clean_keeps_ordinary_protection_and_only_remembers_its_own_choices() {
        let dir = std::env::temp_dir().join(format!("awm-trial-{}", std::process::id()));
        let root = dir.as_path();
        fs::create_dir(root).unwrap();
        let ordinary = default_db_path(root);
        let a = format!("app_{}", "a".repeat(32));
        let b = format!("app_{}", "b".repeat(32));
        let initial = TrayMemory::default();
        assert_eq!(Regular.title("普通"), "普通");
        assert_eq!(Trial.title("普通"), "适窗 · 独立试用");
        assert!(wm_store::read_tray_protection(root).unwrap() == initial);
        assert!(!ordinary.exists());

        let (mut normal, _) = Regular.open(root).unwrap();
        let saved = normal
            .change_tray_memory(&initial, TrayChange::Remember)
            .unwrap();
        let saved = normal
            .change_tray_memory(&saved, TrayChange::AlwaysSkip(a.clone()))
            .unwrap();
        drop(normal);
        let shortcuts = serde_json::to_vec(&PRESETS[1]).unwrap();
        rules::save_file(&Regular.hotkeys(root).unwrap(), &shortcuts).unwrap();
        let layout = rules::Layout {
            key: a.clone(),
            name: "test.exe".into(),
            class: "Example".into(),
            monitor: format!("mon_{}", "0".repeat(16)),
            dpi: 96,
            area: [0, 0, 1600, 900],
            frame: [10, 10, 800, 500],
        };
        let rule = rules::Rule::approved(&layout, layout.rect());
        rules::save(&Regular.rules(root).unwrap(), &[rule]).unwrap();

        let (mut trial, protected) = Trial.open(root).unwrap();
        assert!(trial.get_tray_memory().unwrap() == initial);
        assert_eq!(protected.grant(), TrayGrant::Off);
        assert!(protected.skips(&a) && !protected.skips(&b));
        assert!(trial
            .change_tray_memory(&initial, TrayChange::Restore(a.clone()))
            .is_err());
        assert!(rules::load(&Trial.rules(root).unwrap()).unwrap().is_empty());
        assert!(!Trial.hotkeys(root).unwrap().exists());
        rules::save(&Trial.rules(root).unwrap(), &[]).unwrap();
        rules::save_file(
            &Trial.hotkeys(root).unwrap(),
            &serde_json::to_vec(&PRESETS[0]).unwrap(),
        )
        .unwrap();
        let opted = trial
            .change_tray_memory(&initial, TrayChange::Remember)
            .unwrap();
        let opted = trial
            .change_tray_memory(&opted, TrayChange::AlwaysSkip(b.clone()))
            .unwrap();
        drop(trial);

        let (trial, protected) = Trial.open(root).unwrap();
        assert!(trial.get_tray_memory().unwrap() == opted);
        assert!(protected.skips(&a) && opted.skips(&b));
        drop(trial);
        let (normal, _) = Regular.open(root).unwrap();
        assert!(normal.get_tray_memory().unwrap() == saved);
        assert_eq!(rules::load(&Regular.rules(root).unwrap()).unwrap().len(), 1);
        assert_eq!(fs::read(Regular.hotkeys(root).unwrap()).unwrap(), shortcuts);
        drop(normal);

        // 普通名单损坏时，即使试用库还有长期授权也不启用。
        fs::write(ordinary, b"invalid").unwrap();
        assert!(Trial.open(root).is_err());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn invalid_or_aliased_trial_path_cannot_open_the_ordinary_store() {
        let root = std::env::temp_dir().join(format!("awm-bad-trial-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        drop(Regular.open(&root).unwrap());
        let ordinary = default_db_path(&root);
        let trial = root.join("AdaptiveWM/Trial");
        fs::write(&trial, b"file").unwrap();
        assert!(Trial.open(&root).is_err());
        assert!(Trial.hotkeys(&root).is_err());
        assert!(Trial.rules(&root).is_err());
        fs::remove_file(&trial).unwrap();
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(ordinary.parent().unwrap(), &trial).unwrap();
            assert!(Trial.open(&root).is_err());
            fs::remove_file(&trial).unwrap();
        }
        fs::create_dir(&trial).unwrap();
        fs::hard_link(&ordinary, trial.join("adaptive-wm.db")).unwrap();
        assert!(Trial.open(&root).is_err());
        fs::remove_dir_all(root).unwrap();
    }
}
