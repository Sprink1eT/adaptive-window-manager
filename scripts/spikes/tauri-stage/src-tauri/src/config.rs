//! 启动参数与日志/指标输出。参数只有三个：--particles N、--stage-mode <warm|warm-low|ondemand>、--metrics <文件>。

use std::fs::OpenOptions;
use std::io::Write;
use std::path::PathBuf;
use std::sync::OnceLock;
use std::time::{SystemTime, UNIX_EPOCH};

/// 舞台层策略：预热常驻 / 预热且隐藏时压低 WebView2 内存 / 按需创建。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum StageMode {
    Warm,
    WarmLow,
    OnDemand,
}

pub struct Config {
    pub particles: u32,
    pub mode: StageMode,
    pub metrics: Option<PathBuf>,
    /// 设置窗口初始材质：mica（默认）/ acrylic / none，仅为测量时无需点按钮
    pub material: String,
    /// 舞台层渲染器：canvas（Canvas2D，默认）/ gl（WebGL2 实例化绘制）
    pub renderer: String,
}

static CONFIG: OnceLock<Config> = OnceLock::new();

pub fn init() {
    let args: Vec<String> = std::env::args().collect();
    let value = |flag: &str| args.iter().position(|a| a == flag).and_then(|i| args.get(i + 1));
    let mode = match value("--stage-mode").map(String::as_str) {
        Some("warm-low") => StageMode::WarmLow,
        Some("ondemand") => StageMode::OnDemand,
        _ => StageMode::Warm,
    };
    let _ = CONFIG.set(Config {
        particles: value("--particles").and_then(|v| v.parse().ok()).unwrap_or(0),
        mode,
        metrics: value("--metrics").map(PathBuf::from),
        renderer: value("--renderer").cloned().unwrap_or_else(|| "canvas".into()),
        material: value("--material").cloned().unwrap_or_else(|| "mica".into()),
    });
}

pub fn config() -> &'static Config {
    CONFIG.get().expect("config::init 必须先调用")
}

/// 墙钟毫秒（带小数）。跨进程比较（Rust ↔ 页面的 performance.timeOrigin）只能用墙钟。
pub fn epoch_ms() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64() * 1000.0)
}

fn append(path: &PathBuf, line: &str) {
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(f, "{line}");
    }
}

/// 逐窗口操作日志：%LOCALAPPDATA%\AdaptiveWM\debug\tauri-spike.log（不进仓库目录）。
pub fn log(line: &str) {
    let base = std::env::var("LOCALAPPDATA").unwrap_or_else(|_| ".".into());
    let path = PathBuf::from(base).join("AdaptiveWM").join("debug").join("tauri-spike.log");
    append(&path, &format!("{:.3} {line}", epoch_ms()));
}

/// 测量指标：每行一个 JSON，由测量脚本汇总。
pub fn metric(value: serde_json::Value) {
    if let Some(path) = &config().metrics {
        append(path, &value.to_string());
    }
}
