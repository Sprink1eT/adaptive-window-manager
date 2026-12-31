//! 自动调整和快捷键只操作已核实的前台窗。托盘撤销只允许恢复选定回执对应的同代原窗。
use super::{
    menu::undo::Selection,
    minimum,
    rules::{self, coords, Layout},
    trials::ApprovedTrial,
};
use crate::{
    window_actions::{
        monotonic_ms, probe_identity_gate, snapshot_has_trusted_dwm_frame, snapshot_monitor_info,
        write_snapshot_rect_no_restore,
    },
    window_observation::{memory_app_key_and_name, ObservedWindow, WindowObservationRuntime},
    window_snapshot::{read_window_snapshot, WindowFrame, WindowIdentity, WindowSnapshot},
    window_write::{WindowWriteLogEntry, WindowWriteLogger, WriteOutcome},
};
use std::{
    cell::Cell,
    path::Path,
    sync::atomic::{AtomicU64, Ordering},
    thread,
    time::Duration,
};
use windows::Win32::{
    Foundation::HWND,
    UI::{
        Input::KeyboardAndMouse::{GetLastInputInfo, IsWindowEnabled, LASTINPUTINFO},
        WindowsAndMessaging::*,
    },
};
use wm_core::{auto_fit_policy::WaitInteractionState, frame_geometry::Rect};

const INVALID: &str = "请切到未最大化、可调大小的普通主窗口。隐私或提权应用会跳过。";
const STALE: &str = "窗口或显示器状态有变化，本次跳过。";

pub fn exclusions(root: &Path) -> Result<Vec<String>, &'static str> {
    wm_store::read_preview_exclusions(root).map_err(|_| "无法核实适窗的隐私名单，已停止操作。")
}

#[derive(Clone, PartialEq, Eq)]
pub struct Target {
    pub raw: usize,
    pub snap: WindowSnapshot,
    pub layout: Layout,
}

pub fn foreground() -> usize {
    unsafe { GetForegroundWindow() }.0 as usize
}

pub fn current(raw: usize, root: &Path, auto: bool) -> Result<Target, &'static str> {
    let private = exclusions(root)?;
    current_with_exclusions(raw, &private, auto)
}

fn current_with_exclusions(
    raw: usize,
    private: &[String],
    auto: bool,
) -> Result<Target, &'static str> {
    let hwnd = HWND(raw as _);
    if raw != 0 && unsafe { IsZoomed(hwnd) }.as_bool() {
        return Err("窗口已最大化，先还原为普通窗口再试。");
    }
    let mut buf = [0_u16; 257];
    let mut gui = GUITHREADINFO {
        cbSize: size_of::<GUITHREADINFO>() as u32,
        ..Default::default()
    };
    let class = unsafe {
        let tid = GetWindowThreadProcessId(hwnd, None);
        let n = GetClassNameW(hwnd, &mut buf);
        if raw == 0
            || tid == 0
            || n <= 0
            || n >= 256
            || !IsWindowEnabled(hwnd).as_bool()
            || IsHungAppWindow(hwnd).as_bool()
            || GetWindowLongPtrW(hwnd, GWL_STYLE) as u32 & WS_THICKFRAME.0 == 0
            || GetWindowLongPtrW(hwnd, GWL_STYLE) as u32 & WS_CAPTION.0 != WS_CAPTION.0
        {
            return Err(INVALID);
        }
        GetGUIThreadInfo(tid, &mut gui).map_err(|_| INVALID)?;
        String::from_utf16(&buf[..n as usize]).map_err(|_| INVALID)?
    };
    if class == "#32770"
        || !gui.hwndCapture.0.is_null()
        || !gui.hwndMoveSize.0.is_null()
        || gui.flags.0
            & (GUI_INMOVESIZE | GUI_INMENUMODE | GUI_POPUPMENUMODE | GUI_SYSTEMMENUMODE).0
            != 0
    {
        return Err(INVALID);
    }
    let snap = read_window_snapshot(hwnd).map_err(|_| INVALID)?;
    let WindowFrame::Current(bounds) = snap.frame else {
        return Err(INVALID);
    };
    if !snapshot_has_trusted_dwm_frame(&snap) {
        return Err(INVALID);
    }
    let (key, name) = memory_app_key_and_name(&snap, private).ok_or(INVALID)?;
    let screen = snapshot_monitor_info(&snap).map_err(|_| INVALID)?;
    let layout = Layout {
        key: key.as_str().to_owned(),
        name,
        class,
        monitor: screen.monitor_key,
        dpi: screen.dpi.ok_or(INVALID)?,
        area: coords(screen.work_area),
        frame: coords(bounds.visible),
    };
    if !layout.valid() {
        return Err("请让窗口完整位于同一块屏幕的工作区内。");
    }
    if auto {
        let probe = probe_identity_gate(&snap.identity, private).map_err(|_| STALE)?;
        if probe.app_key.as_ref().map(|k| k.as_str()) != Some(key.as_str())
            || probe.rect != Some(bounds.visible)
            || probe.work_area != Some(screen.work_area)
        {
            return Err(STALE);
        }
    }
    if read_window_snapshot(hwnd) != Ok(snap) {
        return Err(STALE);
    }
    Ok(Target { raw, snap, layout })
}

pub struct Permit<'a> {
    pub runtime: &'a WindowObservationRuntime,
    pub instance: ObservedWindow,
    pub root: &'a Path,
    pub generation: u64,
    pub strict_display: bool,
    pub control: &'a AtomicU64,
    // 手动撤销按当前前台和写后快照判定，不要求开窗以来没有过键鼠输入。
    pub timing: Option<(u64, u64, u64)>,
}

pub(super) fn input_tick() -> Option<u32> {
    let mut info = LASTINPUTINFO {
        cbSize: size_of::<LASTINPUTINFO>() as u32,
        ..Default::default()
    };
    unsafe { GetLastInputInfo(&mut info) }
        .as_bool()
        .then_some(info.dwTime)
}

struct Gate<'a> {
    permit: &'a Permit<'a>,
    before: &'a Target,
    sent: Cell<bool>,
    input: u32,
    checking: bool,
    selection: Option<Selection>,
}

impl Gate<'_> {
    fn same_foreground(&self) -> bool {
        match &self.selection {
            None => foreground() == self.before.raw,
            Some(selection) => selection.valid(foreground(), input_tick()),
        }
    }

    fn still_active(&self) -> bool {
        let p = self.permit;
        p.timing.is_none_or(|(enabled, appeared, observed)| {
            rules::fresh(enabled, appeared, observed, monotonic_ms())
        }) && input_tick() == Some(self.input)
            && self.same_foreground()
            && p.control.load(Ordering::Acquire) == p.generation
    }

    fn same_target(&self) -> bool {
        let p = self.permit;
        self.same_foreground()
            && current(self.before.raw, p.root, p.timing.is_some()).as_ref() == Ok(self.before)
    }

    fn verify_instance(&self, target: impl FnOnce() -> bool, active: impl Fn() -> bool) -> bool {
        let p = self.permit;
        super::write_check::verified(
            p.instance,
            || {
                p.runtime
                    .tracked_instance(self.before.snap.identity)
                    .ok()
                    .flatten()
            },
            target,
            active,
        )
    }

    // 询问本身也会执行目标应用的消息处理。先核同一代和输入，不提早标记为写入。
    fn can_query(&self) -> bool {
        let p = self.permit;
        self.still_active()
            && p.runtime.tracked_instance(self.before.snap.identity) == Ok(Some(p.instance))
            && (p.timing.is_none()
                || p.runtime.wait_interaction_state(&p.instance)
                    == Ok(WaitInteractionState::NoInteraction))
            && self.same_target()
            && self.still_active()
    }
}

impl WindowWriteLogger for Gate<'_> {
    fn record_window_write(&self, entry: &WindowWriteLogEntry) {
        let format_rect = |rect: Option<Rect>| match rect {
            Some(r) => format!("{},{},{},{}", r.x, r.y, r.width, r.height),
            None => "none".to_owned(),
        };
        super::diag::log(
            self.permit.root,
            &format!(
                "smart_tray write window={} target={} actual={} outcome={} reason={}",
                entry.window_log_id,
                format_rect(Some(entry.target)),
                format_rect(entry.actual),
                entry.outcome.outcome_kind(),
                entry.outcome.reason_code()
            ),
        );
    }
    fn before_position_attempt(&self, id: &WindowIdentity) -> bool {
        let p = self.permit;
        if self.sent.get()
            || *id != self.before.snap.identity
            || !self.same_target()
            || self.checking && !minimum::display_matches(self.before)
        {
            return false;
        }
        let mark = if p.timing.is_some() {
            let Ok(Some(mark)) = p.runtime.mark_if_idle(&p.instance) else {
                return false;
            };
            Some(mark)
        } else {
            if p.runtime.mark_programmatic_write(&p.instance) != Ok(true) {
                return false;
            }
            None
        };
        // 所有入口均须在登记返回后重新核实，窗口自行改版也可能不改变输入时间戳。
        if !self.verify_instance(
            || self.same_target() && (!self.checking || minimum::display_matches(self.before)),
            || self.still_active(),
        ) {
            return false;
        }
        if let Some(mark) = mark {
            mark.keep();
        }
        self.sent.set(true);
        true
    }
}

pub enum Effect {
    BelowMinimum,
    OutsideTrial(String),
    Skipped(&'static str),
    Uncertain,
    Pending(Box<Target>),
    Changed(Box<Target>, Rect),
}

// 调用方在调用前保有完整快照。最多写一次，回读不可靠时不做第二次猜测性写入。
impl Permit<'_> {
    pub fn apply(
        &self,
        before: &Target,
        goal: Rect,
        check: Option<minimum::Check>,
        trial: Option<&ApprovedTrial>,
    ) -> Effect {
        self.apply_guarded(before, goal, check, trial, None)
    }

    pub(super) fn restore_from_menu(
        &self,
        before: &Target,
        goal: Rect,
        selection: Selection,
    ) -> Effect {
        if self.timing.is_some() || !self.strict_display {
            return Effect::Skipped(STALE);
        }
        self.apply_guarded(before, goal, None, None, Some(selection))
    }

    fn apply_guarded(
        &self,
        before: &Target,
        goal: Rect,
        check: Option<minimum::Check>,
        trial: Option<&ApprovedTrial>,
        selection: Option<Selection>,
    ) -> Effect {
        const SKIP: &str = "窗口或输入状态变化，未确认调整。";
        let Some(input) = input_tick() else {
            return Effect::Skipped(SKIP);
        };
        let gate = Gate {
            permit: self,
            before,
            sent: Cell::new(false),
            input,
            checking: self.strict_display || check.is_some(),
            selection,
        };
        // 询问与正式写入共用同一输入时间戳，不能把查询期间的接管当成新的起点。
        let goal = if let Some(check) = check {
            match minimum::checked_goal(before, goal, check, || gate.can_query()) {
                Ok(Some(checked)) => checked,
                Ok(None) => return Effect::BelowMinimum,
                Err(reason) => return Effect::Skipped(reason),
            }
        } else {
            goal
        };
        // 许可只过滤最终建议。下限核对可能改变两轴，不能拿已认可的宽高反向构造目标。
        if let Some(trial) = trial {
            if let Err(reason) = trial.check(&before.layout, goal) {
                return Effect::OutsideTrial(reason);
            }
        }
        let outcome = write_snapshot_rect_no_restore(&before.snap, goal, &gate);
        if !gate.sent.get() {
            return Effect::Skipped(SKIP);
        }
        // 优先留存与写入引擎即时回读完全一致的快照。用户立刻切换或最小化时，
        // 仍可在显式撤销时按同代、同状态复核。不能只按目标值猜测写入成功。
        let early = outcome.actual().and_then(|actual| {
            if !rules::changed(before.layout.rect(), actual) {
                return None;
            }
            let snap = read_window_snapshot(HWND(before.raw as _)).ok()?;
            let WindowFrame::Current(frame) = snap.frame else {
                return None;
            };
            if snap.identity != before.snap.identity
                || !snapshot_has_trusted_dwm_frame(&snap)
                || frame.visible != actual
            {
                return None;
            }
            let mut matched = before.clone();
            matched.snap = snap;
            matched.layout.frame = coords(actual);
            Some(Box::new(matched))
        });
        let uncertain = || early.map_or(Effect::Uncertain, Effect::Pending);
        thread::sleep(Duration::from_millis(100));
        let Ok(private) = exclusions(self.root) else {
            return uncertain();
        };
        let Ok(after) = current_with_exclusions(before.raw, &private, false) else {
            return uncertain();
        };
        thread::sleep(Duration::from_millis(65));
        if after.snap.identity != before.snap.identity
            || !after.layout.same_context(&before.layout)
            || current_with_exclusions(before.raw, &private, false).as_ref() != Ok(&after)
        {
            return uncertain();
        }
        let menu = gate.selection.is_some();
        if menu
            && !matches!(outcome, WriteOutcome::Succeeded { actual, changed: true } if actual == goal)
        {
            return uncertain();
        }
        // 菜单撤销沿用选定时的前台、输入和期限。其他入口只核实前台，
        // 不把用户在写后开始输入当成失败。
        let confirmed = gate.verify_instance(
            || {
                current_with_exclusions(before.raw, &private, false).as_ref() == Ok(&after)
                    && (!menu || minimum::display_matches(&after))
            },
            || {
                if menu {
                    gate.still_active()
                } else {
                    gate.same_foreground()
                }
            },
        );
        if menu && !confirmed {
            return uncertain();
        }
        if !rules::changed(before.layout.rect(), after.layout.rect()) {
            return Effect::Skipped(SKIP);
        }
        if after.layout.rect() != goal && outcome.actual() != Some(after.layout.rect()) {
            return uncertain();
        }
        // 失去前台或无法核实原实例时，保留已经稳定回读的撤销凭据。
        // 显式撤销仍要通过同代同窗检查，不追焦，不补写。
        if !confirmed {
            return Effect::Pending(Box::new(after));
        }
        Effect::Changed(Box::new(after), goal)
    }
}

pub fn choices(root: &Path) -> Vec<Target> {
    let mut seen = std::collections::HashSet::new();
    verified_choices(root)
        .unwrap_or_default()
        .into_iter()
        .filter(|t| seen.insert((t.layout.key.clone(), t.layout.class.clone())))
        .collect()
}

/// 只在主动添加应用或管理长期例外时枚举。回调不读标题，不进行文件访问。
pub(super) fn verified_choices(root: &Path) -> Result<Vec<Target>, &'static str> {
    use windows::Win32::Foundation::{BOOL, LPARAM};
    unsafe extern "system" fn collect(hwnd: HWND, l: LPARAM) -> BOOL {
        if IsWindowVisible(hwnd).as_bool()
            && GetWindowLongPtrW(hwnd, GWL_STYLE) as u32 & WS_THICKFRAME.0 != 0
        {
            (*(l.0 as *mut Vec<usize>)).push(hwnd.0 as usize);
        }
        BOOL(1)
    }
    let mut handles = Vec::<usize>::new();
    if unsafe {
        EnumWindows(
            Some(collect),
            LPARAM(std::ptr::addr_of_mut!(handles) as isize),
        )
    }
    .is_err()
    {
        return Err("unavailable");
    }
    let private = exclusions(root)?;
    Ok(handles
        .into_iter()
        .filter_map(|raw| current_with_exclusions(raw, &private, false).ok())
        .collect())
}
