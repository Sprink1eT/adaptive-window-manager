//! StackGroup（有序成员 + 当前项 + 组版本）与 StackController（意图 → 效果的纯状态机）。
//! 计时器、窗口激活、预览都不在这里：控制器只产出 Effect，外层执行后把结果当作 Intent 喂回来。

pub type MemberId = u32;

/// 滚轮一格的标准增量。
pub const WHEEL_NOTCH: i32 = 120;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Member {
    pub id: MemberId,
    pub label: String,
    /// 受保护成员：不创建预览、不调用 UIA
    pub protected: bool,
}

#[derive(Clone, Debug)]
pub struct StackGroup {
    members: Vec<Member>,
    current: Option<MemberId>,
    version: u64,
}

impl StackGroup {
    pub fn new(members: Vec<Member>, current: MemberId) -> Self {
        let current = members.iter().find(|m| m.id == current).map(|m| m.id);
        Self { members, current, version: 1 }
    }
    pub fn members(&self) -> &[Member] {
        &self.members
    }
    pub fn current(&self) -> Option<MemberId> {
        self.current
    }
    pub fn version(&self) -> u64 {
        self.version
    }
    pub fn len(&self) -> usize {
        self.members.len()
    }
    pub fn get(&self, id: MemberId) -> Option<&Member> {
        self.members.iter().find(|m| m.id == id)
    }
    fn index_of(&self, id: MemberId) -> Option<usize> {
        self.members.iter().position(|m| m.id == id)
    }
    /// 从 base 起走 steps 步（正向下、负向上），首尾循环。
    pub fn step_from(&self, base: MemberId, steps: i32) -> Option<MemberId> {
        let n = self.members.len() as i32;
        let i = self.index_of(base)? as i32;
        self.members.get((i + steps).rem_euclid(n) as usize).map(|m| m.id)
    }
    fn set_current(&mut self, id: MemberId) {
        if self.index_of(id).is_some() {
            self.current = Some(id);
        }
    }
    /// 移除成员并让组版本 +1；当前项被移除时顺延到原位置的下一项。
    fn remove(&mut self, id: MemberId) -> bool {
        let Some(i) = self.index_of(id) else { return false };
        self.members.remove(i);
        self.version += 1;
        if self.current == Some(id) {
            let n = self.members.len();
            self.current = if n == 0 { None } else { Some(self.members[i % n].id) };
        }
        true
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Activation {
    Ok,
    Denied(String),
    /// 目标窗口已不存在或身份不符
    Gone(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Intent {
    HoverEnter,
    HoverLeave,
    LeaveElapsed { token: u64 },
    RowHover(Option<MemberId>),
    DwellElapsed { id: MemberId, token: u64 },
    Wheel { delta: i32 },
    Click(MemberId),
    /// 成员窗口被关闭（外层观察到）
    Remove(MemberId),
    Activated { id: MemberId, version: u64, result: Activation },
    SetWheelEnabled(bool),
    SetPreviewEnabled(bool),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Effect {
    Expand,
    Collapse,
    HideDock,
    Activate { id: MemberId, version: u64 },
    ScheduleLeave { token: u64 },
    ScheduleDwell { id: MemberId, token: u64 },
    ShowPreview { id: MemberId, version: u64 },
    HidePreview,
    /// 预览按规则不创建（如受保护），外层记日志
    PreviewSkipped { id: MemberId, reason: &'static str },
    /// 向用户说明失败，不假报成功
    Notice { id: MemberId, text: String },
}

pub struct StackController {
    group: StackGroup,
    expanded: bool,
    visible: bool,
    hover_row: Option<MemberId>,
    previewing: Option<MemberId>,
    pending: Option<MemberId>,
    wheel_rem: i32,
    leave_token: u64,
    dwell_token: u64,
    wheel_enabled: bool,
    preview_enabled: bool,
}

impl StackController {
    pub fn new(group: StackGroup) -> Self {
        let visible = group.len() >= 2;
        Self {
            group,
            expanded: false,
            visible,
            hover_row: None,
            previewing: None,
            pending: None,
            wheel_rem: 0,
            leave_token: 0,
            dwell_token: 0,
            wheel_enabled: true,
            preview_enabled: true,
        }
    }
    pub fn group(&self) -> &StackGroup {
        &self.group
    }
    pub fn expanded(&self) -> bool {
        self.expanded
    }
    pub fn visible(&self) -> bool {
        self.visible
    }
    pub fn previewing(&self) -> Option<MemberId> {
        self.previewing
    }
    /// 迟到的预览结果是否仍有效：预览项、组版本都必须没变。
    pub fn preview_is_current(&self, id: MemberId, version: u64) -> bool {
        self.previewing == Some(id) && self.group.version() == version
    }

    pub fn handle(&mut self, intent: Intent) -> Vec<Effect> {
        let mut fx = Vec::new();
        match intent {
            Intent::HoverEnter => self.on_enter(&mut fx),
            Intent::HoverLeave => self.on_leave(&mut fx),
            Intent::LeaveElapsed { token } => {
                if token == self.leave_token && self.expanded {
                    self.expanded = false;
                    fx.push(Effect::Collapse);
                }
            }
            Intent::RowHover(id) => self.on_row_hover(id, &mut fx),
            Intent::DwellElapsed { id, token } => self.on_dwell(id, token, &mut fx),
            Intent::Wheel { delta } => self.on_wheel(delta, &mut fx),
            Intent::Click(id) => self.request_activate(id, &mut fx),
            Intent::Remove(id) => self.on_remove(id, &mut fx),
            Intent::Activated { id, version, result } => self.on_activated(id, version, result, &mut fx),
            Intent::SetWheelEnabled(on) => {
                self.wheel_enabled = on;
                self.wheel_rem = 0;
            }
            Intent::SetPreviewEnabled(on) => {
                self.preview_enabled = on;
                if !on {
                    self.hide_preview(&mut fx);
                }
            }
        }
        fx
    }

    fn hide_preview(&mut self, fx: &mut Vec<Effect>) {
        self.dwell_token += 1;
        if self.previewing.take().is_some() {
            fx.push(Effect::HidePreview);
        }
    }

    fn on_enter(&mut self, fx: &mut Vec<Effect>) {
        self.leave_token += 1; // 作废尚未触发的“离开收起”
        if self.visible && !self.expanded {
            self.expanded = true;
            fx.push(Effect::Expand);
        }
    }

    fn on_leave(&mut self, fx: &mut Vec<Effect>) {
        self.hover_row = None;
        self.hide_preview(fx); // 移出立即释放预览
        self.leave_token += 1;
        if self.expanded {
            fx.push(Effect::ScheduleLeave { token: self.leave_token });
        }
    }

    fn on_row_hover(&mut self, id: Option<MemberId>, fx: &mut Vec<Effect>) {
        if self.hover_row == id {
            return;
        }
        self.hide_preview(fx); // 切项立即释放，迟到的 DwellElapsed 因 token 变化被丢弃
        self.hover_row = id;
        if let (Some(id), true, true) = (id, self.preview_enabled, self.expanded) {
            fx.push(Effect::ScheduleDwell { id, token: self.dwell_token });
        }
    }

    fn on_dwell(&mut self, id: MemberId, token: u64, fx: &mut Vec<Effect>) {
        if token != self.dwell_token || self.hover_row != Some(id) || !self.expanded {
            return;
        }
        let Some(member) = self.group.get(id) else { return };
        if member.protected {
            fx.push(Effect::PreviewSkipped { id, reason: "隐私跳过" });
            return;
        }
        self.previewing = Some(id);
        fx.push(Effect::ShowPreview { id, version: self.group.version() });
    }

    fn on_wheel(&mut self, delta: i32, fx: &mut Vec<Effect>) {
        if !self.wheel_enabled || !self.visible {
            return;
        }
        // 向下滚（delta<0）= 下一项；累积余量，凑够一格才走一步，不丢步
        self.wheel_rem += delta;
        let steps = -(self.wheel_rem / WHEEL_NOTCH);
        self.wheel_rem %= WHEEL_NOTCH;
        if steps == 0 {
            return;
        }
        let Some(base) = self.pending.or(self.group.current()) else { return };
        if let Some(target) = self.group.step_from(base, steps) {
            self.request_activate(target, fx);
        }
    }

    fn request_activate(&mut self, id: MemberId, fx: &mut Vec<Effect>) {
        if self.group.get(id).is_none() {
            return;
        }
        self.hide_preview(fx); // 主动切换时预览让位
        self.pending = Some(id);
        fx.push(Effect::Activate { id, version: self.group.version() });
    }

    fn on_activated(&mut self, id: MemberId, version: u64, result: Activation, fx: &mut Vec<Effect>) {
        if version != self.group.version() || self.group.get(id).is_none() {
            return; // 旧版本回调晚到：丢弃
        }
        if self.pending == Some(id) {
            self.pending = None;
        }
        match result {
            Activation::Ok => self.group.set_current(id), // 高亮只跟随真实结果
            Activation::Denied(why) => fx.push(Effect::Notice { id, text: format!("激活被拒：{why}") }),
            Activation::Gone(why) => {
                fx.push(Effect::Notice { id, text: format!("目标不可用：{why}") });
                self.on_remove(id, fx);
            }
        }
    }

    fn on_remove(&mut self, id: MemberId, fx: &mut Vec<Effect>) {
        if self.hover_row == Some(id) {
            self.hover_row = None;
        }
        if self.previewing == Some(id) {
            self.hide_preview(fx);
        }
        if !self.group.remove(id) {
            return;
        }
        self.pending = None; // 版本已变，在途激活的结果会被丢弃
        if self.group.len() < 2 {
            self.visible = false;
            self.expanded = false;
            self.hide_preview(fx);
            fx.push(Effect::HideDock);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn group() -> StackGroup {
        let m = |id, label: &str, protected| Member { id, label: label.into(), protected };
        StackGroup::new(vec![m(1, "A", false), m(2, "B", false), m(3, "C", false), m(4, "D", true)], 1)
    }
    fn ctl() -> StackController {
        let mut c = StackController::new(group());
        c.handle(Intent::HoverEnter);
        c
    }
    fn activate(c: &mut StackController, fx: &[Effect]) -> Option<MemberId> {
        let Some(Effect::Activate { id, version }) = fx.iter().find(|e| matches!(e, Effect::Activate { .. })) else {
            return None;
        };
        c.handle(Intent::Activated { id: *id, version: *version, result: Activation::Ok });
        Some(*id)
    }

    #[test]
    fn two_minus_60_advance_once_then_plus_120_back() {
        let mut c = ctl();
        assert!(c.handle(Intent::Wheel { delta: -60 }).is_empty());
        let fx = c.handle(Intent::Wheel { delta: -60 });
        assert_eq!(activate(&mut c, &fx), Some(2));
        let fx = c.handle(Intent::Wheel { delta: 120 });
        assert_eq!(activate(&mut c, &fx), Some(1));
        assert_eq!(c.group().current(), Some(1));
    }

    #[test]
    fn wheel_wraps_at_both_ends() {
        let mut c = ctl();
        let fx = c.handle(Intent::Wheel { delta: 120 }); // 在 A 向上 → 末项 D
        assert_eq!(activate(&mut c, &fx), Some(4));
        let fx = c.handle(Intent::Wheel { delta: -120 }); // 在 D 向下 → A
        assert_eq!(activate(&mut c, &fx), Some(1));
    }

    #[test]
    fn burst_of_100_steps_loses_nothing() {
        let mut c = ctl();
        for _ in 0..100 {
            let fx = c.handle(Intent::Wheel { delta: -120 }); // 不等结果，连续突发
            assert_eq!(fx.len(), 1);
        }
        let fx = c.handle(Intent::Wheel { delta: -120 });
        // 101 步 mod 4 = 1：从 A 出发应落在 B
        assert!(matches!(fx[0], Effect::Activate { id: 2, .. }));
    }

    #[test]
    fn click_protected_switches_but_preview_is_skipped() {
        let mut c = ctl();
        let fx = c.handle(Intent::Click(4));
        assert_eq!(activate(&mut c, &fx), Some(4));
        let fx = c.handle(Intent::RowHover(Some(4)));
        let Effect::ScheduleDwell { id, token } = fx[0].clone() else { panic!() };
        let fx = c.handle(Intent::DwellElapsed { id, token });
        assert_eq!(fx, vec![Effect::PreviewSkipped { id: 4, reason: "隐私跳过" }]);
        assert_eq!(c.previewing(), None);
    }

    #[test]
    fn preview_shows_after_dwell_and_hides_on_row_change_and_leave() {
        let mut c = ctl();
        let Effect::ScheduleDwell { id, token } = c.handle(Intent::RowHover(Some(2)))[0].clone() else { panic!() };
        let fx = c.handle(Intent::DwellElapsed { id, token });
        assert!(matches!(fx[0], Effect::ShowPreview { id: 2, .. }));
        assert_eq!(c.handle(Intent::RowHover(Some(3)))[0], Effect::HidePreview);
        // 旧的停留计时迟到，被丢弃
        assert!(c.handle(Intent::DwellElapsed { id: 2, token }).is_empty());
        let Effect::ScheduleDwell { id, token } = c.handle(Intent::RowHover(Some(2)))[0].clone() else { panic!() };
        c.handle(Intent::DwellElapsed { id, token });
        assert!(c.handle(Intent::HoverLeave).contains(&Effect::HidePreview));
    }

    #[test]
    fn activation_denied_does_not_move_highlight() {
        let mut c = ctl();
        let fx = c.handle(Intent::Click(3));
        let Effect::Activate { id, version } = fx[0].clone() else { panic!() };
        let fx = c.handle(Intent::Activated { id, version, result: Activation::Denied("前台锁".into()) });
        assert!(matches!(fx[0], Effect::Notice { id: 3, .. }));
        assert_eq!(c.group().current(), Some(1));
    }

    #[test]
    fn target_closed_before_activation_is_removed_not_reported_ok() {
        let mut c = ctl();
        let fx = c.handle(Intent::Click(2));
        let Effect::Activate { id, version } = fx[0].clone() else { panic!() };
        c.handle(Intent::Remove(2)); // 激活结果回来之前 B 已关闭
        let fx = c.handle(Intent::Activated { id, version, result: Activation::Ok });
        assert!(fx.is_empty());
        assert_eq!(c.group().current(), Some(1));
        assert!(c.group().get(2).is_none());
    }

    #[test]
    fn stale_version_callback_is_discarded() {
        let mut c = ctl();
        let fx = c.handle(Intent::Click(3));
        let Effect::Activate { id, version } = fx[0].clone() else { panic!() };
        c.handle(Intent::Remove(2)); // 版本 +1
        c.handle(Intent::Activated { id, version, result: Activation::Ok });
        assert_eq!(c.group().current(), Some(1)); // 旧版本回调不改高亮
    }

    #[test]
    fn identity_mismatch_reports_gone_and_removes_member() {
        let mut c = ctl();
        let fx = c.handle(Intent::Click(2));
        let Effect::Activate { id, version } = fx[0].clone() else { panic!() };
        let fx = c.handle(Intent::Activated { id, version, result: Activation::Gone("句柄已被其他进程复用".into()) });
        assert!(matches!(fx[0], Effect::Notice { id: 2, .. }));
        assert!(c.group().get(2).is_none());
    }

    #[test]
    fn wheel_disabled_ignores_scroll() {
        let mut c = ctl();
        c.handle(Intent::SetWheelEnabled(false));
        assert!(c.handle(Intent::Wheel { delta: -120 }).is_empty());
        c.handle(Intent::SetWheelEnabled(true));
        assert!(!c.handle(Intent::Wheel { delta: -120 }).is_empty());
    }

    #[test]
    fn quick_leave_then_reenter_cancels_collapse() {
        let mut c = ctl();
        let Effect::ScheduleLeave { token } = c.handle(Intent::HoverLeave)[0].clone() else { panic!() };
        assert!(c.handle(Intent::HoverEnter).is_empty()); // 仍是展开态，不重复 Expand
        assert!(c.handle(Intent::LeaveElapsed { token }).is_empty());
        assert!(c.expanded());
        let Effect::ScheduleLeave { token } = c.handle(Intent::HoverLeave)[0].clone() else { panic!() };
        assert_eq!(c.handle(Intent::LeaveElapsed { token }), vec![Effect::Collapse]);
    }

    #[test]
    fn closing_members_hides_dock_below_two() {
        let mut c = ctl();
        c.handle(Intent::Remove(4));
        c.handle(Intent::Remove(3));
        let fx = c.handle(Intent::Remove(2));
        assert!(fx.contains(&Effect::HideDock));
        assert!(!c.visible() && !c.expanded());
        assert!(c.handle(Intent::HoverEnter).is_empty());
    }

    #[test]
    fn removing_current_moves_current_to_neighbour() {
        let mut c = ctl();
        c.handle(Intent::Remove(1));
        assert_eq!(c.group().current(), Some(2));
    }
}
