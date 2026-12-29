//! 候选只来自最近一次成功的自动调整。菜单选定的是回执，前台和应用名都不是查找条件。
use super::{
    current, foreground, public_apps, target, Controller, Message, ObservedWindow, Offer, Ordering,
    Selection, State, Target, UndoTicket,
};
use crate::smart_tray::minimum;

impl Controller {
    pub fn undo_last(&self, ticket: UndoTicket, selection: Option<Selection>) {
        self.send(Message::UndoLast(ticket, selection));
    }
}

impl State {
    // 生成菜单和收到菜单动作时均复核。快照包括窗口身份、外框、显示器、工作区和 DPI。
    fn verified_undo(&self, ticket: &UndoTicket) -> Option<(ObservedWindow, Target)> {
        if self.paused
            || self.pending.is_some()
            || self.memory.status(self.paused).is_none()
            || self.generation.load(Ordering::Acquire) != self.accepted
            || self.recent.undo_ticket().as_ref() != Some(ticket)
        {
            return None;
        }
        let mut matching = self
            .undo
            .iter()
            .filter(|(_, record)| ticket.matches(&record.opening));
        let (&id, record) = matching.next()?;
        let after = record.applied.as_ref()?;
        let layout = &after.layout;
        if matching.next().is_some()
            || record.original.snap.identity != after.snap.identity
            || !record.original.layout.same_context(layout)
            || !self
                .scope
                .undo_name(&layout.key, &layout.name, &self.layouts)
            || !public_apps(&self.root)(&layout.name)
            || self
                .watch
                .as_ref()?
                .tracked_instance(after.snap.identity)
                .ok()?
                != Some(id)
        {
            return None;
        }
        let now = current(after.raw, &self.root, false).ok()?;
        (now == *after && minimum::display_matches(&now)).then_some((id, now))
    }

    pub(super) fn undo_offer(&self) -> Option<Offer> {
        let ticket = self.recent.undo_ticket()?;
        let (_, now) = self.verified_undo(&ticket)?;
        Some((now.layout.name, ticket))
    }

    pub(super) fn undo_last(
        &mut self,
        ticket: UndoTicket,
        selection: Option<Selection>,
    ) -> Result<(), &'static str> {
        let selection = selection
            .filter(|s| s.valid(foreground(), target::input_tick()))
            .ok_or("前台或输入已变化，未撤销。")?;
        let (id, now) = self
            .verified_undo(&ticket)
            .ok_or("窗口或最近结果已变化，未撤销。")?;
        self.restore_checked(id, now, Some(selection))
    }
}
