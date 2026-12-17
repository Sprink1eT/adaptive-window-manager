//! 门禁构建：身份/隐私/应用键/提权/权限/交互六道门的单一实现与几何小工具。
use windows::Win32::Foundation::HWND;
use wm_core::auto_fit_policy::{
    AdjustPermission, DisplayState, ElevationState, GateSnapshot, IdentityState, InteractionState,
    PrivacyState, WindowId, WindowValidity,
};
use wm_core::frame_geometry::Rect;

use super::core::ObservationCore;
use super::types::{InteractionSignals, ObservationApi, ObservationSkipReason};
use super::AppKey;
use crate::elevation::ElevationCheck;
use crate::process_privacy::PrivacyCheckVerdict;
use crate::window_snapshot::{
    FrameSource, SnapshotError, WindowFrame, WindowIdentity, WindowSnapshot, WindowState,
};

/// 一次门禁尝试的留痕：失败在中途时也带上已核实的部分，供登记跟踪用。
/// `interaction_signals` 为同一次 `classify_interaction` 已算出的信号留痕
/// （进入交互判定前失败则为 `None`），供上层诊断复用、绝不二次查询。
pub(super) struct GateAttempt {
    pub(super) hidden_normal: bool,
    pub(super) identity: Option<WindowIdentity>,
    pub(super) app_key: Option<AppKey>,
    pub(super) result: Result<GateBuild, ObservationSkipReason>,
    pub(super) interaction_signals: Option<InteractionSignals>,
}

/// 全部门禁通过的构建材料（`GateSnapshot` 在分配窗口序列号后组装）。
pub(super) struct GateBuild {
    pub(super) app_id: wm_core::auto_fit_policy::AppId,
    pub(super) rect: Option<Rect>,
    pub(super) work_area: Option<Rect>,
    pub(super) display_state: DisplayState,
    pub(super) signals: InteractionSignals,
}

impl<A: ObservationApi> ObservationCore<A> {
    pub(super) fn try_build_gate(
        &self,
        hwnd: HWND,
        expected: Option<&WindowIdentity>,
        manual_completed: bool,
    ) -> GateAttempt {
        self.build_gate(hwnd, expected, Some(manual_completed))
    }

    pub(super) fn try_build_first_show_gate(
        &self,
        hwnd: HWND,
        expected: Option<&WindowIdentity>,
    ) -> GateAttempt {
        self.build_gate(hwnd, expected, None)
    }

    fn build_gate(
        &self,
        hwnd: HWND,
        expected: Option<&WindowIdentity>,
        manual_completed: Option<bool>,
    ) -> GateAttempt {
        let (identity, app_key, snapshot) = match self.resolve_pre_interaction_gates(hwnd, expected)
        {
            Ok(parts) => parts,
            Err(attempt) => return *attempt,
        };
        let gui = self.api.gui_signals(hwnd);
        let (interaction, signals) = match manual_completed {
            Some(manual) => self.classify_interaction(gui, self.api.last_input_tick(), manual),
            None => {
                let state = match gui {
                    Some(gui) if gui.in_move_size => InteractionState::Dragging,
                    Some(_) => InteractionState::Idle,
                    None => InteractionState::Unknown,
                };
                (
                    state,
                    InteractionSignals {
                        gui,
                        last_input_age_ms: None,
                        signals_complete: false,
                    },
                )
            }
        };
        use ObservationSkipReason as Skip;
        let reason = match interaction {
            InteractionState::Idle => None,
            InteractionState::Dragging => Some(Skip::UserInteractingDrag),
            InteractionState::Typing => Some(Skip::UserInteractingTyping),
            InteractionState::Unknown => Some(Skip::InteractionUnknown),
        };
        if let Some(reason) = reason {
            return attempt_err(Some(identity), Some(app_key), reason, Some(signals));
        }
        let app_id = app_key.app_id();
        GateAttempt {
            hidden_normal: false,
            identity: Some(identity),
            app_key: Some(app_key),
            interaction_signals: Some(signals),
            result: Ok(GateBuild {
                app_id,
                rect: if manual_completed.is_none() {
                    first_show_rect(&snapshot)
                } else {
                    rect_visible(&snapshot)
                },
                work_area: self.api.work_area(hwnd, &identity),
                display_state: display_of(&snapshot.state),
                signals,
            }),
        }
    }

    /// 快照至权限门的失败关闭序列：任一未通过以对应跳过原因留痕（含身份令牌）；失败尝试装箱返回以免错误变体过大。
    fn resolve_pre_interaction_gates(
        &self,
        hwnd: HWND,
        expected: Option<&WindowIdentity>,
    ) -> Result<(WindowIdentity, AppKey, WindowSnapshot), Box<GateAttempt>> {
        use ObservationSkipReason as Skip;
        let snapshot = match self.api.snapshot(hwnd) {
            Ok(snapshot) => snapshot,
            Err(error) => {
                return Err(attempt_err(None, None, map_snapshot_error(&error), None).into())
            }
        };
        if expected.is_some_and(|want| want != &snapshot.identity) {
            return Err(
                attempt_err(Some(snapshot.identity), None, Skip::IdentityChanged, None).into(),
            );
        }
        let identity = snapshot.identity;
        // 手调完成也走这里，避免同应用辅助窗覆盖主窗的几何记录。
        match self.api.independent_top_level(hwnd, &identity) {
            Some(true) => {}
            role => {
                let reason = if role.is_some() {
                    Skip::PermissionDenied
                } else {
                    Skip::PermissionUnknown
                };
                return Err(attempt_err(Some(identity), None, reason, None).into());
            }
        }
        if let Some(reason) = self.privacy_skip(hwnd, &identity) {
            return Err(attempt_err(Some(identity), None, reason, None).into());
        }
        let app_key = match self.api.app_key(hwnd, &identity) {
            Some(key) => key,
            None => {
                return Err(
                    attempt_err(Some(identity), None, Skip::UnverifiedProcessPath, None).into(),
                )
            }
        };
        if let Some(reason) = self.elevation_skip(hwnd, &identity) {
            return Err(attempt_err(Some(identity), Some(app_key), reason, None).into());
        }
        // 只使用本轮权限读数。隐藏仍拒绝，另记其余门禁能否全部通过。
        let denied = match self.api.is_cloaked(hwnd) {
            None => Some(Skip::PermissionUnknown),
            Some(true) => Some(Skip::PermissionDenied),
            Some(false) if snapshot.state == WindowState::Minimized => Some(Skip::PermissionDenied),
            Some(false) if !self.api.is_visible(hwnd) => {
                let mut attempt =
                    attempt_err(Some(identity), Some(app_key), Skip::PermissionDenied, None);
                attempt.hidden_normal = snapshot.state == WindowState::Normal;
                return Err(attempt.into());
            }
            Some(false) => None,
        };
        if let Some(reason) = denied {
            return Err(attempt_err(Some(identity), Some(app_key), reason, None).into());
        }
        Ok((identity, app_key, snapshot))
    }

    /// 隐私门：命中名单归 `PrivacyApp`，不可核实归 `PrivacyUnverifiable`（绝不取应用键）。
    fn privacy_skip(&self, hwnd: HWND, identity: &WindowIdentity) -> Option<ObservationSkipReason> {
        match self
            .api
            .privacy_verdict(hwnd, identity, &self.config.local_only_apps)
        {
            PrivacyCheckVerdict::Allowed => None,
            PrivacyCheckVerdict::SkippedPrivacyApp => Some(ObservationSkipReason::PrivacyApp),
            PrivacyCheckVerdict::RefusedUnverifiable { .. } => {
                Some(ObservationSkipReason::PrivacyUnverifiable)
            }
        }
    }

    /// 提权门：确认被 UIPI 拦截归 `ElevationBlocked`，进程消失归无效，其余不明失败关闭。
    fn elevation_skip(
        &self,
        hwnd: HWND,
        identity: &WindowIdentity,
    ) -> Option<ObservationSkipReason> {
        use ObservationSkipReason as Skip;
        Some(match self.api.elevation(hwnd, identity) {
            Ok(ElevationCheck::Writable) => return None,
            Ok(ElevationCheck::BlockedByUipi { .. } | ElevationCheck::AccessDenied { .. }) => {
                Skip::ElevationBlocked
            }
            Ok(ElevationCheck::ProcessGone) => Skip::InvalidWindow,
            Ok(ElevationCheck::QueryFailed { .. }) => Skip::ElevationUnverifiable,
            Err(SnapshotError::WindowGone) => Skip::InvalidWindow,
            Err(_) => Skip::ElevationUnverifiable,
        })
    }

    /// 交互判定：拖动中优先；打字需「焦点+插入符+近期输入」三证齐全；
    /// 可信手动周期结束仅记录几何，近期输入不阻止记录；等待期
    /// 的安全防线改由 `wait_interaction_state` 的 tick 推进检查承担。
    fn classify_interaction(
        &self,
        gui: Option<super::types::GuiSignals>,
        tick: Option<u32>,
        manual_completed: bool,
    ) -> (InteractionState, InteractionSignals) {
        let age = tick.map(|tick| (self.api.tick_ms() as u32).wrapping_sub(tick));
        let signals = InteractionSignals {
            gui,
            last_input_age_ms: age,
            signals_complete: gui.is_some() && age.is_some(),
        };
        let Some(gui) = gui else {
            return (InteractionState::Unknown, signals);
        };
        if gui.in_move_size {
            return (InteractionState::Dragging, signals);
        }
        let Some(age_ms) = age else {
            return (InteractionState::Unknown, signals);
        };
        if manual_completed {
            return (InteractionState::Idle, signals);
        }
        let recent = age_ms < self.config.typing_idle_ms;
        if gui.focused && gui.caret_visible && recent {
            return (InteractionState::Typing, signals);
        }
        if gui.focused && recent {
            return (InteractionState::Unknown, signals);
        }
        (InteractionState::Idle, signals)
    }
}

pub(super) fn attempt_err(
    identity: Option<WindowIdentity>,
    app_key: Option<AppKey>,
    reason: ObservationSkipReason,
    interaction_signals: Option<InteractionSignals>,
) -> GateAttempt {
    GateAttempt {
        hidden_normal: false,
        identity,
        app_key,
        result: Err(reason),
        interaction_signals,
    }
}

pub(super) fn make_gate(
    window_id: WindowId,
    generation: u64,
    app_id: wm_core::auto_fit_policy::AppId,
) -> GateSnapshot {
    GateSnapshot {
        app_id,
        window_id,
        window_generation: generation,
        identity: IdentityState::Verified,
        validity: WindowValidity::Valid,
        privacy: PrivacyState::NotPrivate,
        elevation: ElevationState::NotElevated,
        permission: AdjustPermission::Allowed,
        interaction: InteractionState::Idle,
    }
}

pub(super) fn map_snapshot_error(error: &SnapshotError) -> ObservationSkipReason {
    match error {
        SnapshotError::WindowGone => ObservationSkipReason::InvalidWindow,
        SnapshotError::IdentityMismatch => ObservationSkipReason::IdentityChanged,
        _ => ObservationSkipReason::IdentityUnverifiable,
    }
}

pub(super) fn display_of(state: &WindowState) -> DisplayState {
    match state {
        WindowState::Normal => DisplayState::Normal,
        WindowState::Maximized => DisplayState::Maximized,
        WindowState::Minimized => DisplayState::Minimized,
    }
}

/// 当前可见边框；最小化时取正常位置矩形（占位坐标不可用作布局，仅留上下文）。
pub(super) fn rect_visible(snapshot: &WindowSnapshot) -> Option<Rect> {
    match snapshot.frame {
        WindowFrame::Current(frame) => Some(frame.visible),
        WindowFrame::Minimized { .. } => rect_from_edges(snapshot.placement.normal_rect),
    }
}

pub(super) fn rect_from_edges([left, top, right, bottom]: [i32; 4]) -> Option<Rect> {
    let width = i32::try_from(i64::from(right) - i64::from(left)).ok()?;
    let height = i32::try_from(i64::from(bottom) - i64::from(top)).ok()?;
    if width <= 0 || height <= 0 {
        return None;
    }
    Some(Rect {
        x: left,
        y: top,
        width,
        height,
    })
}

/// 首显仅接受同一次原生快照中的 DWM 可见框。
pub(super) fn first_show_rect(snapshot: &WindowSnapshot) -> Option<Rect> {
    match snapshot.frame {
        WindowFrame::Current(frame) if frame.source == FrameSource::Dwm => Some(frame.visible),
        _ => None,
    }
}
