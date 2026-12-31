//! 只读窗口观察（#167 / ADR 0008 M3a）：识别刚出现的新窗与手动调整结束，
//! 区分拖动/打字、等待期交互与程序性写入，产出可直接对接
//! `wm_core::auto_fit_policy` 的结构化门禁快照。
//!
//! 安全边界（硬约束）：
//! - 全程只读探测窗口几何与交互信号，绝不移动/缩放任何窗口；
//! - 不读标题、网址与窗口内容，不做 UIA 探测，不截图；
//! - 打字判定只读 `GetLastInputInfo` 的最后输入时间戳与焦点/插入符信号，
//!   绝不记录按键码、扫描码、字符或任何输入内容；
//! - 完整可执行路径与包应用身份只在 `native` 子模块的局部变量里短暂存在，
//!   立即规范化并单向哈希为不透明 `AppKey` 后丢弃，原文永不外传、持久化或写日志；
//! - 无法核实身份/隐私/提权/交互/来源的情形一律 Fail-Closed 跳过（`Unknown`），
//!   已有窗、重显、重复通知与销毁重建同槽均有明确防线，见状态机注释。
//!
//! 计数口径：本模块的 `WindowId` 是观察会话内单调分配的不透明序列号，
//! 与 `wm_core::auto_fit_policy::WindowInstance` 的代次组合区分句柄回收。

mod app_identity;
mod core;
mod cycle;
mod fit_write_mark;
mod gate;
mod launch;
mod manual_sample;
mod native;
mod preference_session;
mod runtime;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_cases;
#[cfg(test)]
mod tests_cycle;
#[cfg(test)]
mod tests_manual_sample;
#[cfg(test)]
mod tests_preference;
#[cfg(test)]
mod tests_probe;
#[cfg(test)]
mod tests_roles;
mod tracked;
mod types;
mod worker;

pub use core::ObservationCore;
pub use fit_write_mark::PendingFitWriteMark;
pub use manual_sample::ManualSample;
pub use preference_session::{ManualPreferenceSession, PendingManualSample};
pub use runtime::{ObservationRuntimeError, ObservationSink, WindowObservationRuntime};
pub use types::{
    GuiSignals, InteractionSignals, ObservationApi, ObservationEvent, ObservationSkipReason,
    WinEventKind,
};

use windows::Win32::Foundation::HWND;
use wm_core::auto_fit_policy::{AppId, DisplayState, WindowId};
use wm_core::frame_geometry::Rect;

use crate::window_snapshot::WindowIdentity;

/// 稳定不透明应用标识：128 位单向哈希（`app_<32 hex>`）。
///
/// 带包应用身份的进程（商店应用等）按「包族名!应用 ID」成键，跨版本稳定，
/// 且区分发布者与同包内不同应用（#232）；其余进程按完整规范化可执行路径成键：
/// 不同目录下的同名程序哈希不同，同一程序的路径大小写、斜杠方向与 `\\?\`
/// 前缀差异归一后哈希相同。非密码学摘要，仅作稳定不透明键；除了 hex 文本外
/// 不携带任何路径或身份信息，可安全写日志。
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct AppKey {
    text: String,
    /// 商店包应用的旧路径键（#232）：仅由同一进程当下的完整路径算出，
    /// 供上层把旧版记录迁到新键；未打包应用恒为 `None`。
    legacy: Option<String>,
}

impl AppKey {
    /// 不透明文本（`app_` 前缀加 32 位小写十六进制）。
    pub fn as_str(&self) -> &str {
        &self.text
    }

    /// 同一进程按旧规则（完整路径）得到的键；仅打包应用有，用于一次性迁移旧记录。
    pub fn legacy_path_key(&self) -> Option<&str> {
        self.legacy.as_deref()
    }

    /// 转 `wm_core` 的 `AppId`（取哈希前 64 位；零值确定性映射为 1，避免无效占位）。
    pub fn app_id(&self) -> AppId {
        let raw = u64::from_str_radix(self.text.get(4..20).unwrap_or(""), 16).unwrap_or(0);
        AppId::new(raw).unwrap_or_else(|| AppId::new(1).expect("1 必为有效 AppId"))
    }
}

/// 观察配置。生产默认 `watched_process_id = 0` 接收全部进程事件后逐窗过滤；
/// 隔离自建窗示例传本进程 PID，操作系统钩子层（`idProcess`）直接屏蔽外部窗口。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ObservationConfig {
    /// 只观察该进程的窗口；`0` 表示全部进程。
    pub watched_process_id: u32,
    /// 最近输入视为「可能在打字」的静默阈值（毫秒），仅与焦点/插入符信号联用。
    pub typing_idle_ms: u32,
    /// 自写保护窗口（毫秒）：`mark_programmatic_write` 后此间内的几何变化归程序性。
    pub programmatic_suppress_ms: u64,
    /// 调用方追加的本地-only 应用名单（basename 或完整路径写法均可，判定层剥 basename）。
    pub local_only_apps: Vec<String>,
}

impl Default for ObservationConfig {
    fn default() -> Self {
        Self {
            watched_process_id: 0,
            typing_idle_ms: 1_000,
            programmatic_suppress_ms: 1_200,
            local_only_apps: Vec::new(),
        }
    }
}

impl ObservationConfig {
    /// 只观察单个进程（隔离示例用）：钩子与种子枚举双层按 PID 收窄。
    pub fn for_process(process_id: u32) -> Self {
        Self {
            watched_process_id: process_id,
            ..Self::default()
        }
    }
}

/// 一次观察到的窗口实例公开引用：不透明窗口序列号 + 句柄槽代次 + 不透明应用键。
/// 绝不携带原始 HWND/PID/路径/标题，日志与上层只能用它对齐同一次观察。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ObservedWindow {
    // 观察器重开会复用序号和代次，旧引用不能选择新观察器的同号窗口。
    token: u64,
    pub window_id: WindowId,
    /// 同一 HWND 数值槽位被销毁重建后的代次（从 1 起单调递增，跨销毁稳定）。
    pub generation: u64,
    /// 已核实应用的不透明数值键；身份或路径未核实时为 `None`。
    pub app_id: Option<AppId>,
}

impl ObservedWindow {
    /// 与 `wm_core::auto_fit_policy` 对接的实例键（窗口序列号 + 代次）。
    pub const fn instance_key(&self) -> wm_core::auto_fit_policy::WindowInstance {
        wm_core::auto_fit_policy::WindowInstance {
            window_id: self.window_id,
            generation: self.generation,
        }
    }
}

/// 写前门禁探针结果（全部门通过）：不含窗口序列号，由上层组装完整门禁快照。
pub struct GateProbe {
    pub app_id: AppId,
    pub app_key: Option<AppKey>,
    pub rect: Option<Rect>,
    pub work_area: Option<Rect>,
    pub display_state: DisplayState,
}

/// 写前门禁探针失败（#168）：跳过原因 + 同次交互信号留痕 + 静默阈值。
/// `interaction_signals` 为本次构建内 `compute_interaction` 的同一次结果
/// （进入交互判定前失败为 `None`），上层诊断复用它、绝不二次查询。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GateProbeFailure {
    pub reason: ObservationSkipReason,
    pub interaction_signals: Option<InteractionSignals>,
    pub typing_idle_ms: u32,
}

impl GateProbeFailure {
    /// 同次交互信号的脱敏诊断码：与判定分支同序，绝不重查任何信号。
    /// 无同次信号（更早门禁失败）返回 `None`（上层不写交互诊断行）。
    pub fn interaction_diag_code(&self) -> Option<&'static str> {
        let signals = self.interaction_signals?;
        Some(match (signals.gui, signals.last_input_age_ms) {
            (None, None) => "gui_and_last_input_unavailable",
            (None, Some(_)) => "gui_query_failed",
            (Some(gui), _) if gui.in_move_size => "in_move_size",
            (Some(_), None) => "last_input_unavailable",
            (Some(gui), Some(age))
                if gui.focused && gui.caret_visible && age < self.typing_idle_ms =>
            {
                "focused_caret_recent"
            }
            (Some(gui), Some(age)) if gui.focused && age < self.typing_idle_ms => {
                "focused_recent_without_caret"
            }
            _ => "unknown",
        })
    }
}

/// 对已核实身份的窗口现查一次全套门禁（身份/隐私/提权/权限/交互），
/// 供写前复核独立于发现期结论（#168）；任一未通过以跳过原因返回。
pub fn probe_window_gate(
    hwnd: HWND,
    identity: &WindowIdentity,
    local_only_apps: &[String],
) -> Result<GateProbe, GateProbeFailure> {
    let config = ObservationConfig {
        local_only_apps: local_only_apps.to_vec(),
        ..ObservationConfig::default()
    };
    let typing_idle_ms = config.typing_idle_ms;
    let core = ObservationCore::new(config, native::NativeObservationApi);
    let attempt = core.try_build_gate(hwnd, Some(identity), false);
    let interaction_signals = attempt.interaction_signals;
    match attempt.result {
        Ok(build) => Ok(GateProbe {
            app_id: build.app_id,
            app_key: attempt.app_key,
            rect: build.rect,
            work_area: build.work_area,
            display_state: build.display_state,
        }),
        Err(reason) => Err(GateProbeFailure {
            reason,
            interaction_signals,
            typing_idle_ms,
        }),
    }
}

/// 由完整可执行路径生成 `AppKey`；路径不合规格（空、裸文件名、无目录）返回 `None`。
///
/// 这是纯函数，真实路径只应由 `native` 在局部喂入；本函数不触碰文件系统。
fn app_key_from_executable_path(path: &str) -> Option<AppKey> {
    let normalized = normalize_executable_path(path)?;
    let (first, second) = hash_normalized_path(&normalized);
    Some(AppKey {
        text: format!("app_{first:016x}{second:016x}"),
        legacy: None,
    })
}

/// 路径归一：统一斜杠、剥 `\\?\`/`\\.\` 前缀、词法解析 `.`/`..`、小写折叠。
///
/// 要求至少两级（盘符或目录 + 文件名）：裸文件名无法证明与同名不同目录
/// 程序可区分，按 Fail-Closed 返回 `None`。末尾是分隔符视为目录路径，同样拒绝。
fn normalize_executable_path(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let unified = trimmed.replace('/', "\\");
    if unified.ends_with('\\') {
        return None;
    }
    let stripped = strip_extended_prefix(&unified);
    let mut segments: Vec<String> = Vec::new();
    for segment in stripped.split('\\') {
        match segment {
            "" | "." => {}
            ".." => {
                let pops = segments
                    .last()
                    .is_some_and(|last| last != ".." && !last.ends_with(':'));
                if pops {
                    segments.pop();
                } else {
                    segments.push("..".to_string());
                }
            }
            other => segments.push(other.to_lowercase()),
        }
    }
    // 包应用的旧键迁移也走这里。共享宿主不能代替实际应用成键。
    if segments.len() < 2 || crate::is_shared_app_host(segments.last()?) {
        return None;
    }
    Some(segments.join("\\"))
}

fn strip_extended_prefix(path: &str) -> &str {
    for prefix in ["\\\\?\\", "\\\\.\\"] {
        if let Some(rest) = path.strip_prefix(prefix) {
            return rest;
        }
    }
    path
}

/// 128 位稳定哈希：两路 FNV-1a（正序/逆序、不同基底）各经 splitmix64 收尾。
/// 只求稳定与区分度（同路径同输出），不作密码学承诺；长度一并混入防短路径碰撞聚集。
fn hash_normalized_path(normalized: &str) -> (u64, u64) {
    let bytes = normalized.as_bytes();
    let length = bytes.len() as u64;
    let forward = splitmix64(fnv1a(bytes, 0xcbf2_9ce4_8422_2325) ^ length);
    let reversed: Vec<u8> = bytes.iter().rev().copied().collect();
    let backward = splitmix64(fnv1a(&reversed, 0x9e37_79b9_7f4a_7c15) ^ length.rotate_left(32));
    (forward, backward)
}

fn fnv1a(bytes: &[u8], basis: u64) -> u64 {
    let mut hash = basis;
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

fn splitmix64(mut value: u64) -> u64 {
    value = value.wrapping_add(0x9e37_79b9_7f4a_7c15);
    value = (value ^ (value >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    value = (value ^ (value >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    value ^ (value >> 31)
}

#[cfg(test)]
mod tests_app_identity;
#[cfg(test)]
mod tests_launch;

mod foreground;
pub use foreground::{memory_app_key, permits_window_trial, ForegroundSource, SelectionPolicy};

// #655 临时反例。规则只知道应用，进程筛选和旧凭据失效要分别证明。
#[cfg(test)]
pub(crate) fn scope655_fake() -> String {
    use tests::{first_new, skip_reason, Fake, H1, H2, R1};
    let key = app_key_from_executable_path(r"C:\Fixture655\daily.exe").unwrap();
    let fake = || {
        let api = Fake::new();
        for (handle, pid) in [(H1, 10), (H2, 11)] {
            api.defaults_for(handle, pid, 100, R1);
            api.queue_app_key(handle, Some(key.clone()));
        }
        api
    };
    let mut all = ObservationCore::new(ObservationConfig::for_process(0), fake());
    for h in [H1, H2] {
        let events = all.handle_win_event(WinEventKind::Created, h);
        assert!(matches!(&events[0], ObservationEvent::NewWindowAppeared {
            app_key: Some(k), .. } if k == &key));
    }
    let mut watch = ObservationCore::new(ObservationConfig::for_process(10), fake());
    assert!(watch.handle_win_event(WinEventKind::Created, H2).is_empty());
    let old = first_new(&watch.handle_win_event(WinEventKind::Created, H1));
    watch.api.defaults_for(H1, 10, 555, R1);
    let events = watch.handle_win_event(WinEventKind::LocationChanged, H1);
    assert_eq!(skip_reason(&events), ObservationSkipReason::IdentityChanged);
    let next = first_new(&watch.handle_win_event(WinEventKind::Created, H1));
    assert_ne!(next.generation, old.generation);
    assert!(!watch.mark_programmatic_write(&old));
    key.as_str().to_owned()
}
