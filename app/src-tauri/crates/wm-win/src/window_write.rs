//! 按可见边框写入一个窗口：写前复核身份，写后回读验证。
//!
//! 这是第一个会动真实窗口的模块，因此任何一步都不静默继续：
//! 身份对不上、窗口已关闭、还原不生效、平台拒绝或回读不可信，
//! 都以结构化结果返回并记一条日志，绝不 panic、绝不吞错误。
//!
//! 调用约定：`SetWindowPos` 对无响应窗口可能阻塞调用线程，必须在工作线程
//! 调用（规则 5）。不用 `SWP_ASYNCWINDOWPOS` 异步化，因为本路径要求同一
//! 次调用内立即回读验证，异步会让回读读到旧矩形。还原用的 `SW_RESTORE`
//! 可能激活窗口，与 `SetWindowPos` 的不激活不同，任务书已声明此差异。

mod engine;
mod native;
#[cfg(test)]
pub(crate) mod test_support;
#[cfg(test)]
mod tests;

use engine::{prepare, Prepared};
use native::Win32Write;
use windows::Win32::Foundation::HWND;
use wm_core::frame_geometry::{outer_for_visible, FrameMargins, GeometryError, Rect};
use wm_core::window_write::{classify_readback, ReadbackVerdict, SkipReason};

use crate::elevation::ElevationCheck;
use crate::window_snapshot::{SnapshotError, WindowIdentity, WindowSnapshot};

/// 调用方注入的逐窗日志接口；本模块不写文件、不选具体日志实现。
pub trait WindowWriteLogger {
    fn record_window_write(&self, entry: &WindowWriteLogEntry);

    /// 验收日志器可在原生位置调用前拒绝本次请求。返回 true 才算一次实际发出的调用。
    fn before_position_attempt(&self, _identity: &WindowIdentity) -> bool {
        true
    }

    /// 首显放置的最后一次检查，在平台调用前、验收闸门后执行。
    fn before_auto_fit_position(
        &self,
        _identity: &WindowIdentity,
    ) -> Result<(), WriteRejectReason> {
        Ok(())
    }

    /// 平台入口只做轻量时间复核及一次性领取，不重复可能阻塞的完整探针。
    fn claim_auto_fit_position(&self, _now_ms: u64) -> Result<(), WriteRejectReason> {
        Ok(())
    }
}

/// 一次写入尝试的日志条目：只含混淆标识与矩形，没有标题字段。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WindowWriteLogEntry {
    pub window_log_id: u64,
    pub target: Rect,
    /// 回读可见边框；被拒绝或无可信回读时为 `None`。
    pub actual: Option<Rect>,
    pub outcome: WriteOutcome,
}

/// 已改动窗口后失败的阶段。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FailedStage {
    /// 还原已发起（可能已把最小化窗口弹成最大化普通态），但设矩形未成功。
    AfterRestore,
    /// 已发起 `SetWindowPos` 后失败或状态变化。新窗适配也保留影响未知的请求。
    AfterWrite,
}

/// 写入结果：成功/部分/已改动后失败/被拒绝/跳过。
///
/// 与「完全没动」的 `Rejected` 分开的 `FailedAfterChange` 是为了让调用方
/// 不漏回滚：窗口已被还原或移动过时必须计入受影响（见 `counts_as_affected`）。
/// `Succeeded.changed` 区分真改动与无操作成功（IC-1）：普通态写前已在
/// 容差内是无操作；经 `SW_RESTORE` 还原后即使恰在容差内也算已改动。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WriteOutcome {
    /// 回读与目标在容差内；`changed` 为是否真的动过窗口（见类型注释）。
    Succeeded { actual: Rect, changed: bool },
    /// 已写入但回读仍超差，如被最小尺寸夹住；附实际矩形供调用方处理。
    Partial { actual: Rect },
    /// 还原或写入后失败，窗口已变或影响未知。`actual` 是当前能确认的实际
    /// 可见边框，读不到时为 `None`。调用方须计入受影响并用写前 placement 回滚。
    FailedAfterChange {
        stage: FailedStage,
        reason: WriteRejectReason,
        actual: Option<Rect>,
    },
    /// 完全没动就被拒绝：身份、权限、平台调用或状态原因见变体。
    Rejected { reason: WriteRejectReason },
    /// 主动作出不写：隐藏/cloaked 窗口不显示也不移动。
    Skipped {
        reason: SkipReason,
        actual: Option<Rect>,
    },
}

/// 被拒绝的原因；平台失败带 API 名与 `GetLastError` 码。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WriteRejectReason {
    FirstShowDeadline,
    FirstShowInteraction,
    StaleObservationSource,
    /// 新窗适配无法确认目标仍是独立顶层。
    UnverifiedTopLevel,
    /// 自动适配无法确认外框和 DWM 可见框属于同一次布局。
    UnverifiedFramePair,
    InvalidTarget(GeometryError),
    WindowGone,
    IdentityMismatch,
    Snapshot(SnapshotError),
    /// 目标受 UIPI 拦截：完整性级别更高、同级带 UIAccess，或进程打开被拒。
    ElevatedWindow,
    AccessDenied {
        api: &'static str,
        last_error: u32,
    },
    ApiFailure {
        api: &'static str,
        last_error: u32,
    },
    /// `SW_RESTORE` 后重读快照仍非普通态（或不可见），绝不对原状态窗口设矩形。
    RestoreNotEffective,
    /// 写后窗口被外部改成最大化/最小化/隐藏，不再对其补写。
    StateChangedDuringWrite,
    /// 已经写入但最终回读失败，没有可信的实际矩形。
    ReadbackFailed(SnapshotError),
    /// 不还原变体遇最大化/最小化窗口：直接拒绝，绝不走 `SW_RESTORE`（#168）。
    NonNormalState,
}

impl WriteOutcome {
    /// 本次结果能确认的实际可见边框（被拒绝时没有可信回读）。
    pub fn actual(&self) -> Option<Rect> {
        match self {
            WriteOutcome::Succeeded { actual, .. } | WriteOutcome::Partial { actual } => {
                Some(*actual)
            }
            WriteOutcome::Skipped { actual, .. } => *actual,
            WriteOutcome::FailedAfterChange { actual, .. } => *actual,
            WriteOutcome::Rejected { .. } => None,
        }
    }

    /// 调用方（76 提交受影响子集）是否必须把本窗计入受影响。
    ///
    /// 真改动成功、部分生效与已改动后失败必须计入（漏报会丢撤销）；无操作
    /// 成功（`changed == false`）不计入，避免空改动进撤销栈。
    /// `Rejected`/`Skipped` 保证完全没动，不计入。
    pub fn counts_as_affected(&self) -> bool {
        match self {
            WriteOutcome::Succeeded { changed, .. } => *changed,
            WriteOutcome::Partial { .. } | WriteOutcome::FailedAfterChange { .. } => true,
            WriteOutcome::Rejected { .. } | WriteOutcome::Skipped { .. } => false,
        }
    }

    /// 粗粒度种类码，与具体拒绝原因分开供日志区分「是否已改动」。
    pub fn outcome_kind(&self) -> &'static str {
        match self {
            WriteOutcome::Succeeded { changed: true, .. } => "succeeded",
            WriteOutcome::Succeeded { .. } => "unchanged",
            WriteOutcome::Partial { .. } => "partial",
            WriteOutcome::FailedAfterChange {
                stage: FailedStage::AfterRestore,
                ..
            } => "failed_after_restore",
            WriteOutcome::FailedAfterChange {
                stage: FailedStage::AfterWrite,
                ..
            } => "failed_after_write",
            WriteOutcome::Rejected { .. } => "rejected",
            WriteOutcome::Skipped { .. } => "skipped",
        }
    }

    /// 稳定码字符串，供日志与上层透传（不是自由文案）。
    pub fn reason_code(&self) -> &'static str {
        match self {
            WriteOutcome::Succeeded { changed: true, .. } => "succeeded",
            WriteOutcome::Succeeded { .. } => "unchanged",
            WriteOutcome::Partial { .. } => "partial",
            WriteOutcome::Skipped {
                reason: SkipReason::Hidden,
                ..
            } => "hidden",
            WriteOutcome::Skipped {
                reason: SkipReason::Cloaked,
                ..
            } => "cloaked",
            WriteOutcome::FailedAfterChange { reason, .. } => reason.code(),
            WriteOutcome::Rejected { reason } => reason.code(),
        }
    }
}

impl WriteRejectReason {
    fn code(&self) -> &'static str {
        match self {
            WriteRejectReason::FirstShowDeadline => "first_show_deadline",
            WriteRejectReason::FirstShowInteraction => "interaction_unknown",
            WriteRejectReason::StaleObservationSource => "stale_observation_source",
            WriteRejectReason::UnverifiedFramePair => "unverified_frame_pair",
            WriteRejectReason::UnverifiedTopLevel => "unverified_top_level",
            WriteRejectReason::InvalidTarget(_) => "invalid_target",
            WriteRejectReason::WindowGone => "window_gone",
            WriteRejectReason::IdentityMismatch => "identity_mismatch",
            WriteRejectReason::Snapshot(error) => snapshot_code(error),
            WriteRejectReason::ElevatedWindow => "elevated_window",
            WriteRejectReason::AccessDenied { .. } => "access_denied",
            WriteRejectReason::ApiFailure { .. } => "api_failure",
            WriteRejectReason::RestoreNotEffective => "restore_not_effective",
            WriteRejectReason::StateChangedDuringWrite => "state_changed_during_write",
            WriteRejectReason::ReadbackFailed(_) => "readback_failed",
            WriteRejectReason::NonNormalState => "non_normal_state",
        }
    }
}

pub(crate) fn snapshot_code(error: &SnapshotError) -> &'static str {
    match error {
        SnapshotError::WindowGone => "window_gone",
        SnapshotError::IdentityMismatch => "identity_mismatch",
        SnapshotError::AccessDenied { .. } => "snapshot_access_denied",
        SnapshotError::ApiFailure { .. } => "snapshot_api_failure",
        SnapshotError::PlacementChanged => "snapshot_placement_changed",
        SnapshotError::DpiContext => "dpi_context",
        SnapshotError::UnsupportedShowCommand(_) => "unsupported_show_command",
        SnapshotError::Geometry(_) => "invalid_geometry",
    }
}

/// 平台调用失败的内部信封：带上最后错误码，映射层再分拒绝类别。
/// `pub(crate)` 以便撤销恢复层复用同一信封表达 `SetWindowPlacement` 失败。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct PlatformFailure {
    pub(crate) api: &'static str,
    pub(crate) last_error: u32,
}

pub(crate) enum AutoFitPositionFailure {
    NotAttempted(WriteRejectReason),
    Attempted(PlatformFailure),
}

fn auto_fit_position_at(
    logger: &dyn WindowWriteLogger,
    now_ms: u64,
    position: impl FnOnce() -> Result<(), PlatformFailure>,
) -> Result<(), AutoFitPositionFailure> {
    logger
        .claim_auto_fit_position(now_ms)
        .map_err(AutoFitPositionFailure::NotAttempted)?;
    position().map_err(AutoFitPositionFailure::Attempted)
}

/// 写路径需要的平台操作面；真实实现见 `native`，测试用 fake 替身。
/// `pub(crate)` 以便撤销恢复回归测试用同一 fake 驱动真实写入引擎。
pub(crate) trait WriteApi {
    fn independent_top_level(&self, hwnd: HWND) -> Option<bool>;
    fn verify_identity(&self, hwnd: HWND, identity: &WindowIdentity) -> Result<(), SnapshotError>;
    fn read_snapshot(&self, hwnd: HWND) -> Result<WindowSnapshot, SnapshotError>;
    fn is_visible(&self, hwnd: HWND) -> bool;
    fn is_cloaked(&self, hwnd: HWND) -> bool;
    /// 发起 `SW_RESTORE`。`ShowWindow` 没有文档化的失败语义，成败只能靠
    /// 上层重读快照判定，因此本方法不返回错误（清理旧不可达失败分支）。
    fn show_restore(&self, hwnd: HWND);
    fn set_window_pos(&self, hwnd: HWND, outer: Rect) -> Result<(), PlatformFailure>;
    fn set_auto_fit_window_pos(
        &self,
        hwnd: HWND,
        outer: Rect,
        logger: &dyn WindowWriteLogger,
    ) -> Result<(), AutoFitPositionFailure>;
    /// 写任何东西之前按已核实身份查一次提权/UIPI（只读进程令牌，不动窗口）。
    fn check_elevation(&self, identity: &WindowIdentity) -> ElevationCheck;
}

/// 把一个已核实身份的窗口设到目标可见边框，并回读验证。
///
/// 调用方须在写前已用 75 快照把原状态压入 76 待决组；本函数不碰撤销，
/// 只返回逐窗结果供调用方决定提交子集。每次调用恰记一条日志。
pub fn write_window_rect(
    hwnd: HWND,
    identity: &WindowIdentity,
    target: Rect,
    logger: &dyn WindowWriteLogger,
) -> WriteOutcome {
    write_with_api(&Win32Write, hwnd, identity, target, logger)
}

/// 不还原写入：普通可见窗以不激活标志设矩形，非普通态直接拒绝（#168）。
/// 与既有路径共用同一回读分类；原样恰在容差内为无操作成功（不入撤销）。
pub fn write_window_rect_no_restore(
    hwnd: HWND,
    identity: &WindowIdentity,
    target: Rect,
    logger: &dyn WindowWriteLogger,
) -> WriteOutcome {
    write_no_restore_with_api(&Win32Write, hwnd, identity, target, logger)
}

pub(crate) fn write_no_restore_with_api(
    api: &impl WriteApi,
    hwnd: HWND,
    identity: &WindowIdentity,
    target: Rect,
    logger: &dyn WindowWriteLogger,
) -> WriteOutcome {
    write_logged(api, hwnd, identity, target, logger, WriteMode::NoRestore)
}

pub(crate) fn write_auto_fit(
    snapshot: &WindowSnapshot,
    target: Rect,
    logger: &dyn WindowWriteLogger,
) -> WriteOutcome {
    write_auto_fit_with_api(&Win32Write, snapshot, target, logger)
}

pub(crate) fn write_auto_fit_with_api(
    api: &impl WriteApi,
    snapshot: &WindowSnapshot,
    target: Rect,
    logger: &dyn WindowWriteLogger,
) -> WriteOutcome {
    write_logged(
        api,
        snapshot.identity.hwnd(),
        &snapshot.identity,
        target,
        logger,
        WriteMode::AutoFit(snapshot.frame),
    )
}

enum WriteMode {
    AllowRestore,
    NoRestore,
    AutoFit(crate::window_snapshot::WindowFrame),
}

fn write_logged(
    api: &impl WriteApi,
    hwnd: HWND,
    identity: &WindowIdentity,
    target: Rect,
    logger: &dyn WindowWriteLogger,
    mode: WriteMode,
) -> WriteOutcome {
    let outcome = run_inner(api, hwnd, identity, target, mode, logger);
    logger.record_window_write(&WindowWriteLogEntry {
        window_log_id: identity.anonymous_log_id(),
        target,
        actual: outcome.actual(),
        outcome,
    });
    outcome
}

pub(crate) fn write_with_api(
    api: &impl WriteApi,
    hwnd: HWND,
    identity: &WindowIdentity,
    target: Rect,
    logger: &dyn WindowWriteLogger,
) -> WriteOutcome {
    write_logged(api, hwnd, identity, target, logger, WriteMode::AllowRestore)
}

fn run_inner(
    api: &impl WriteApi,
    hwnd: HWND,
    identity: &WindowIdentity,
    target: Rect,
    mode: WriteMode,
    logger: &dyn WindowWriteLogger,
) -> WriteOutcome {
    // 先做零边距纯校验：无效目标不碰任何平台调用。
    let zero = FrameMargins {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    if let Err(error) = outer_for_visible(target, zero) {
        return WriteOutcome::Rejected {
            reason: WriteRejectReason::InvalidTarget(error),
        };
    }
    let prepared: Prepared = match if matches!(mode, WriteMode::AllowRestore) {
        prepare(api, hwnd, identity)
    } else {
        engine::prepare_no_restore(api, hwnd, identity)
    } {
        Ok(prepared) => prepared,
        Err(outcome) => return outcome,
    };
    let Some(frame) = engine::current_frame(&prepared.snapshot) else {
        // 还原过的窗口读到自相矛盾快照仍是已改动后失败，绝不降级为未改动（#121-2）。
        return engine::failed_after_change(
            false,
            prepared.restored,
            WriteRejectReason::Snapshot(SnapshotError::PlacementChanged),
            None,
        );
    };
    if let WriteMode::AutoFit(original) = mode {
        // 撤销基准与即时快照须相符。回退外框即使恰好命中，也没有可见框证据。
        if !engine::trusted_start(original, frame) {
            return WriteOutcome::Rejected {
                reason: WriteRejectReason::UnverifiedFramePair,
            };
        }
    }
    if classify_readback(target, frame.visible) == ReadbackVerdict::WithinTolerance {
        // 普通态无操作不算改动；还原过则 showCmd 已变，必须算改动入撤销栈（IC-1）。
        return WriteOutcome::Succeeded {
            actual: frame.visible,
            changed: prepared.restored,
        };
    }
    engine::attempt_write(
        api,
        hwnd,
        identity,
        target,
        prepared,
        matches!(mode, WriteMode::AutoFit(_)),
        logger,
    )
}
