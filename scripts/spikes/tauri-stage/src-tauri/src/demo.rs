//! 演示入口：只有这里加载四窗夹具、注入故障、写计数器。换成真实叠放组提供者即可整体移除。
use crate::config::epoch_ms;
use std::path::PathBuf;

pub const DEFAULT_FIXTURES: &str = r"D:\02_工作与项目\窗口管理器-data\spike-fixtures\v1";

#[derive(Clone, Debug, Default)]
pub struct Faults {
    /// 对这些成员标签（如 "C"）的激活直接拒绝
    pub deny_activation: Vec<String>,
    /// 所有预览的 DWM 缩略图都失败，走图标降级
    pub preview_fail: bool,
    /// UIA 读取卡住这么多毫秒（超过预算即超时）
    pub uia_hang_ms: u64,
}

#[derive(Clone, Debug)]
pub struct DemoArgs {
    pub dock: bool,
    pub fixtures: PathBuf,
    pub faults: Faults,
    /// 开发诊断：悬停预览停留后对非隐私成员做只读 UIA（默认关闭）
    pub uia_diag: bool,
    pub uia_probe: bool,
    /// 启动时就套用的外观设置（JSON 局部补丁），给自动化用例（如滚轮关闭）用；设置页同样可改
    pub initial_settings: Option<serde_json::Value>,
}

fn value<'a>(args: &'a [String], flag: &str) -> Option<&'a String> {
    args.iter().position(|a| a == flag).and_then(|i| args.get(i + 1))
}

/// `--fault deny=C,preview-fail,uia-hang=800`（逗号分隔）
fn parse_faults(spec: &str) -> Faults {
    let mut f = Faults::default();
    for item in spec.split(',').filter(|s| !s.is_empty()) {
        match item.split_once('=') {
            Some(("deny", who)) => f.deny_activation.push(who.to_uppercase()),
            Some(("uia-hang", ms)) => f.uia_hang_ms = ms.parse().unwrap_or(0),
            None if item == "preview-fail" => f.preview_fail = true,
            _ => {}
        }
    }
    f
}

pub fn parse() -> DemoArgs {
    let args: Vec<String> = std::env::args().collect();
    DemoArgs {
        dock: args.iter().any(|a| a == "--dock"),
        fixtures: value(&args, "--fixtures").map_or_else(|| PathBuf::from(DEFAULT_FIXTURES), PathBuf::from),
        faults: value(&args, "--fault").map(|s| parse_faults(s)).unwrap_or_default(),
        uia_diag: args.iter().any(|a| a == "--uia-diag"),
        uia_probe: args.iter().any(|a| a == "--uia-probe"),
        initial_settings: value(&args, "--settings").and_then(|s| serde_json::from_str(s).ok()),
    }
}

fn debug_dir() -> PathBuf {
    let base = std::env::var("LOCALAPPDATA").unwrap_or_else(|_| ".".into());
    PathBuf::from(base).join("AdaptiveWM").join("debug")
}

/// 夹具 v1.3 调试约定：每次坞摆位后把当前物理矩形原子覆盖写入 debug\dock-rects.json，
/// driver 以此为守卫与点击坐标的依据（吸附模式下坞不在屏幕边缘）。先写临时文件再 rename 覆盖。
pub fn write_dock_rects(capsule: [i32; 4], panel: [i32; 4], preview: [i32; 4]) {
    let dir = debug_dir();
    let _ = std::fs::create_dir_all(&dir);
    let doc = serde_json::json!({ "pid": std::process::id(), "capsule": capsule, "panel": panel, "preview": preview });
    let tmp = dir.join(format!("dock-rects.json.tmp{}", std::process::id()));
    if std::fs::write(&tmp, doc.to_string()).is_ok() {
        let dest = dir.join("dock-rects.json");
        if std::fs::rename(&tmp, &dest).is_err() {
            let _ = std::fs::remove_file(&dest);
            let _ = std::fs::rename(&tmp, &dest);
        }
    }
}

/// 吸附位置是本轮新增设置项：按任务书“重启后保留”，单独落在调试目录（与 dock-rects.json 同级）；
/// 其余外观项仍是既有的会话内保存不变。文件缺失/非法时返回 None，调用方用默认值。
pub fn load_anchor() -> Option<String> {
    let text = std::fs::read_to_string(debug_dir().join("dock-anchor.json")).ok()?;
    serde_json::from_str::<serde_json::Value>(&text).ok()?.get("dock_anchor")?.as_str().map(str::to_string)
}

pub fn save_anchor(anchor: &str) {
    let dir = debug_dir();
    let _ = std::fs::create_dir_all(&dir);
    let doc = serde_json::json!({ "dock_anchor": anchor });
    let _ = std::fs::write(dir.join("dock-anchor.json"), doc.to_string());
}

/// 预览与 UIA 的调用计数落盘，供外部核对“受保护成员为 0”。
pub fn write_counters(json: &serde_json::Value) {
    let base = std::env::var("LOCALAPPDATA").unwrap_or_else(|_| ".".into());
    let dir = PathBuf::from(base).join("AdaptiveWM").join("debug");
    let _ = std::fs::create_dir_all(&dir);
    let doc = serde_json::json!({ "updated_epoch_ms": epoch_ms(), "members": json });
    let _ = std::fs::write(dir.join("dock-counters.json"), doc.to_string());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fault_spec_parses_all_kinds() {
        let f = parse_faults("deny=c,preview-fail,uia-hang=800");
        assert_eq!(f.deny_activation, vec!["C"]);
        assert!(f.preview_fail);
        assert_eq!(f.uia_hang_ms, 800);
    }

    #[test]
    fn unknown_fault_items_are_ignored() {
        assert!(!parse_faults("nope,x=1").preview_fail);
    }
}
