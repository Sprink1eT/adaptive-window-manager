//! 右键菜单单独持有打开时的组版本和成员。确认页不复用“解散整组”的原点击位置。
use super::{
    layout::MenuLayout, paint, pointer, Anchor, Class, Error, Group, Groups, Intent, Owned, Tab,
};
use crate::{monitor::monotonic_ms, selection::intent::Action};
use windows::Win32::Foundation::POINT;
use windows::Win32::UI::WindowsAndMessaging::{MSG, WM_LBUTTONDOWN};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Page {
    Choices,
    Confirm,
}
impl Page {
    pub fn labels(self, index: usize) -> [String; 2] {
        match self {
            Self::Choices => [format!("移出第 {} 个窗口", index + 1), "解散整组".into()],
            Self::Confirm => ["确认解散整组".into(), "取消".into()],
        }
    }
}

pub(super) struct Menu {
    pub window: Owned,
    binding: Intent,
    anchor: Anchor,
    layout: MenuLayout,
    page: Page,
    index: usize,
    shown: u32,
    private: Vec<bool>,
}

enum Decision {
    Confirm,
    Close,
    Submit(Action),
}
fn decide(page: Page, row: usize) -> Decision {
    match (page, row) {
        (Page::Choices, 0) => Decision::Submit(Action::Remove),
        (Page::Choices, 1) => Decision::Confirm,
        (Page::Confirm, 0) => Decision::Submit(Action::Dissolve),
        _ => Decision::Close,
    }
}

impl Menu {
    pub fn open(
        tab: &Tab,
        index: usize,
        point: POINT,
        class: &Class,
    ) -> Result<Option<Self>, Error> {
        // 无处安放只是这次没有菜单。先算位置，不创建空窗，也不停止其他编组。
        let Some(layout) = MenuLayout::at(tab.anchor, tab.place, [point.x, point.y]) else {
            return Ok(None);
        };
        let mut menu = Self {
            binding: Intent::member(&tab.group, index, true).ok_or(Error::Interrupted)?,
            window: class.create(Default::default())?,
            layout,
            page: Page::Choices,
            index,
            shown: 0,
            private: tab.paint.private.clone(),
            anchor: tab.anchor,
        };
        menu.show()?;
        Ok(Some(menu))
    }
    fn show(&mut self) -> Result<(), Error> {
        let hwnd = self.window.live().ok_or(Error::Receiver)?;
        paint::present(hwnd, self.layout, self.page, self.index)?;
        self.shown = monotonic_ms() as u32;
        Ok(())
    }
    pub fn binds(&self, group: &Group, anchor: Anchor, private: &[bool]) -> bool {
        group.revision == self.binding.revision && anchor == self.anchor && private == self.private
    }

    pub fn valid(&self, g: &Groups, tabs: &[Tab]) -> bool {
        let matches = |group: &Group| group.revision == self.binding.revision;
        let Some(tab) = tabs
            .iter()
            .find(|t| self.binds(&t.group, t.anchor, &t.paint.private))
        else {
            return false;
        };
        g.active().iter().any(matches)
            && self.window.live().is_some_and(paint::painted)
            && pointer()
                .is_some_and(|(_, h)| self.window.live() == Some(h) || tab.window.live() == Some(h))
    }
    /// 返回 true 表示关闭菜单，点击标签之外的消息不透传给其他标签。
    pub fn click(&mut self, msg: &MSG) -> Result<(bool, Option<Intent>), Error> {
        let hwnd = self.window.live().ok_or(Error::Receiver)?;
        if msg.hwnd != hwnd
            || msg.message != WM_LBUTTONDOWN
            || !paint::painted(hwnd)
            || (msg.time.wrapping_sub(self.shown) as i32) <= 0
        {
            return Ok((true, None));
        }
        let Some(hit) = self.layout.hit(msg.pt.x, msg.pt.y) else {
            return Ok((true, None));
        };
        if !pointer()
            .is_some_and(|(point, at)| at == hwnd && self.layout.hit(point.x, point.y) == Some(hit))
        {
            return Ok((true, None));
        }
        match decide(self.page, hit) {
            Decision::Confirm => {
                self.page = Page::Confirm;
                self.show()?;
                Ok((false, None))
            }
            Decision::Close => Ok((true, None)),
            Decision::Submit(action) => Ok((
                true,
                Some(Intent {
                    action,
                    protection: Some(self.private.clone()),
                    ..self.binding.clone()
                }),
            )),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn dissolve_requires_a_distinct_confirmation_and_double_click_cancels() {
        assert!(matches!(
            decide(Page::Choices, 0),
            Decision::Submit(Action::Remove)
        ));
        assert!(matches!(decide(Page::Choices, 1), Decision::Confirm));
        assert!(matches!(decide(Page::Confirm, 1), Decision::Close));
        assert!(matches!(
            decide(Page::Confirm, 0),
            Decision::Submit(Action::Dissolve)
        ));
    }
}
