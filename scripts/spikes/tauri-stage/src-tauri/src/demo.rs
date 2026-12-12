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
