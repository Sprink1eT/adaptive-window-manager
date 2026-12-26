//! 只保存用户明确选择的几何和匹配条件。文件不代表本次已启用，撤销记录不落盘。
use serde::{Deserialize, Serialize};
use std::path::Path;
use wm_core::{
    auto_fit_policy::{FIRST_PLACEMENT_MAX_DISCOVERY_LAG_MS, FIRST_PLACEMENT_MAX_WAIT_MS},
    frame_geometry::Rect,
    window_write::{classify_readback, ReadbackVerdict},
};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Layout {
    pub key: String,
    pub name: String,
    pub class: String,
    pub monitor: String,
    pub dpi: i32,
    pub area: [i32; 4],
    pub frame: [i32; 4],
}

pub fn coords(r: Rect) -> [i32; 4] {
    [r.x, r.y, r.width, r.height]
}

impl Layout {
    pub fn rect(&self) -> Rect {
        let [x, y, width, height] = self.frame;
        Rect {
            x,
            y,
            width,
            height,
        }
    }

    pub fn valid(&self) -> bool {
        let [x, y, w, h] = self.area;
        let r = self.rect();
        let token = |s: &str, prefix: &str, n: usize| {
            s.strip_prefix(prefix)
                .is_some_and(|v| v.len() == n && v.bytes().all(|c| c.is_ascii_hexdigit()))
        };
        let clean = |s: &str| {
            !s.is_empty()
                && s.len() <= 1024
                && !s.chars().any(|c| c.is_control() || c == '/' || c == '\\')
        };
        token(&self.key, "app_", 32)
            && token(&self.monitor, "mon_", 16)
            && clean(&self.name)
            && clean(&self.class)
            && (48..=768).contains(&self.dpi)
            && w > 0
            && h > 0
            && r.width > 0
            && r.height > 0
            && r.x >= x
            && r.y >= y
            && i64::from(r.x) + i64::from(r.width) <= i64::from(x) + i64::from(w)
            && i64::from(r.y) + i64::from(r.height) <= i64::from(y) + i64::from(h)
    }

    pub fn same_context(&self, other: &Self) -> bool {
        self.key == other.key
            && self.name == other.name
            && self.class == other.class
            && self.monitor == other.monitor
            && self.area == other.area
            && self.dpi == other.dpi
    }

    pub fn fits(&self, new: &Self) -> bool {
        self.same_context(new) && self.valid() && new.valid() && changed(self.rect(), new.rect())
    }
}

pub fn changed(before: Rect, after: Rect) -> bool {
    classify_readback(before, after) == ReadbackVerdict::BeyondTolerance
}

// 启用与恢复不追补旧事件。发现延迟和等待分开计，排队不能刷新期限。
pub fn fresh(enabled_at: u64, appeared: u64, observed: u64, now: u64) -> bool {
    appeared > enabled_at
        && observed >= appeared
        && now >= observed
        && observed - appeared <= FIRST_PLACEMENT_MAX_DISCOVERY_LAG_MS
        && now - observed <= FIRST_PLACEMENT_MAX_WAIT_MS
}

pub fn load(path: &Path) -> Result<Vec<Layout>, &'static str> {
    let error = "读取本地布局失败。本次未开启自动调整。";
    if !path.try_exists().map_err(|_| error)? {
        return Ok(Vec::new());
    }
    if path.metadata().map_err(|_| error)?.len() > 1024 * 1024 {
        return Err(error);
    }
    let layouts: Vec<Layout> =
        serde_json::from_slice(&std::fs::read(path).map_err(|_| error)?).map_err(|_| error)?;
    if layouts.len() > 128
        || layouts
            .iter()
            .enumerate()
            .any(|(i, r)| !r.valid() || layouts[..i].iter().any(|l| l.key == r.key))
    {
        return Err(error);
    }
    Ok(layouts)
}

pub fn save(path: &Path, layouts: &[Layout]) -> Result<(), &'static str> {
    use std::{fs, io::Write};
    let error = "没有写入布局文件，请检查本机存储空间及权限。";
    if layouts.len() > 128 {
        return Err("已记住 128 个应用，请先移除不用的记录。");
    }
    let bytes = serde_json::to_vec(layouts).map_err(|_| error)?;
    fs::create_dir_all(path.parent().ok_or(error)?).map_err(|_| error)?;
    let temp = path.with_extension(format!("{}.tmp", std::process::id()));
    let mut file = fs::File::create_new(&temp).map_err(|_| error)?;
    let result = file.write_all(&bytes).and_then(|_| file.sync_all());
    drop(file);
    if result.and_then(|_| fs::rename(&temp, path)).is_err() {
        let _ = fs::remove_file(&temp);
        return Err(error);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn sample() -> Layout {
        Layout {
            key: format!("app_{}", "1".repeat(32)),
            name: "daily.exe".into(),
            class: "MainWindow".into(),
            monitor: format!("mon_{}", "0".repeat(16)),
            area: [-1920, 0, 1920, 1040],
            frame: [-1650, 60, 1120, 840],
            dpi: 120,
        }
    }
    #[test]
    fn matching_is_stricter_than_a_process_name() {
        let saved = sample();
        let mut opened = sample();
        assert_eq!(coords(saved.rect()), saved.frame);
        assert!(!saved.fits(&opened));
        opened.frame[0] += 2;
        assert!(!saved.fits(&opened));
        assert!(!changed(saved.rect(), opened.rect()));
        opened.frame[0] += 40;
        assert!(saved.fits(&opened));
        for different in [
            Layout {
                key: format!("app_{}", "2".repeat(32)),
                ..opened.clone()
            },
            Layout {
                class: "Dialog".into(),
                ..opened.clone()
            },
            Layout {
                dpi: 144,
                ..opened.clone()
            },
            Layout {
                monitor: format!("mon_{}", "a".repeat(16)),
                ..opened.clone()
            },
            Layout {
                area: [-1920, 0, 1920, 1000],
                ..opened.clone()
            },
            Layout {
                frame: [-1940, 60, 1120, 840],
                ..opened.clone()
            },
        ] {
            assert!(!saved.fits(&different));
        }
    }
    #[test]
    fn delayed_or_previously_open_windows_are_skipped() {
        assert!(fresh(20, 30, 60, 100));
        assert!(!fresh(31, 30, 60, 100));
        assert!(!fresh(20, 30, 60, 400));
        assert!(!fresh(20, 30, 1100, 1150));
    }
    #[test]
    fn replacing_and_removing_rules_changes_only_the_explicit_list() {
        let dir = std::env::temp_dir().join(format!(
            "awm-memory-{}-{:?}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let path = dir.join("memory.json");
        assert!(load(&path).unwrap().is_empty());
        save(&path, &[sample()]).unwrap();
        assert_eq!(load(&path).unwrap(), [sample()]);
        save(&path, &[]).unwrap();
        assert!(load(&path).unwrap().is_empty());
        std::fs::write(&path, b"[{}]").unwrap();
        assert!(load(&path).is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
