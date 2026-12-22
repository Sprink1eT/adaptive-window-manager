//! 右键菜单单独持有打开时的组版本和成员。确认页不复用“解散整组”的原点击位置。
use super::{paint, pointer, Anchor, Class, Error, Group, Groups, Intent, Owned, Paint, Rect, Tab};
use crate::{monitor::monotonic_ms, selection::intent::Action};
use windows::Win32::Foundation::POINT;
use windows::Win32::UI::WindowsAndMessaging::{MSG, WM_LBUTTONDOWN};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Page {
    Choices,
    Confirm,
}
impl Page {
    pub fn labels(self) -> [&'static str; 2] {
        match self {
            Self::Choices => ["移出这个窗口", "解散整组"],
            Self::Confirm => ["确认解散整组", "取消"],
        }
    }
}

pub(super) struct Menu {
    pub window: Owned,
    binding: Intent,
    anchor: Anchor,
    bounds: Rect,
    page: Page,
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
fn row(r: Rect, p: POINT) -> Option<usize> {
    let x = p.x.checked_sub(r.x)?;
    let y = p.y.checked_sub(r.y)?;
    if !(3..r.width - 3).contains(&x) {
        return None;
    }
    super::layout::hit(r.height, y, 2)
}
fn position(a: Anchor, r: Rect, p: POINT) -> Option<Rect> {
    let w = a.work;
    let width = 176 * a.dpi / 96;
    let height = 76 * a.dpi / 96;
    if w.width < width || w.height < height {
        return None;
    }
    let x =
        p.x.saturating_sub(width / 2)
            .clamp(w.x, w.x + w.width - width);
    let bottom = r.y + r.height;
    let y = if bottom <= w.y + w.height - height {
        bottom
    } else {
        r.y.saturating_sub(height).max(w.y)
    };
    Some(Rect {
        x,
        y,
        width,
        height,
    })
}

impl Menu {
    pub fn open(tab: &Tab, index: usize, point: POINT, class: &Class) -> Result<Self, Error> {
        let mut menu = Self {
            binding: Intent::member(&tab.group, index, true).ok_or(Error::Interrupted)?,
            window: class.create()?,
            bounds: position(tab.anchor, tab.bounds, point).ok_or(Error::Receiver)?,
            page: Page::Choices,
            shown: 0,
            private: tab.paint.private.clone(),
            anchor: tab.anchor,
        };
        menu.show()?;
        Ok(menu)
    }
    fn show(&mut self) -> Result<(), Error> {
        let hwnd = self.window.live().ok_or(Error::Receiver)?;
        let paint = Paint {
            menu: Some(self.page),
            vertical: true,
            ..Paint::default()
        };
        paint::present(hwnd, self.bounds, &paint)?;
        self.shown = monotonic_ms() as u32;
        Ok(())
    }
    pub fn valid(&self, g: &Groups, tabs: &[Tab]) -> bool {
        let matches = |group: &Group| group.revision == self.binding.revision;
        let Some(tab) = tabs.iter().find(|t| matches(&t.group)) else {
            return false;
        };
        g.active().iter().any(matches)
            && tab.anchor == self.anchor
            && tab.paint.private == self.private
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
        let Some(hit) = row(self.bounds, msg.pt) else {
            return Ok((true, None));
        };
        if !pointer().is_some_and(|(point, at)| at == hwnd && row(self.bounds, point) == Some(hit))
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
