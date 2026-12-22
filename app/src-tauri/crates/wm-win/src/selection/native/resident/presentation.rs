use super::WindowInstance;

#[derive(Clone, Copy)]
pub(super) struct Frame {
    pub shown: Option<WindowInstance>,
    pub current: Option<WindowInstance>,
    pub changed: bool,
    pub stable: bool,
    pub hidden: bool,
}
impl Frame {
    pub fn accept(self) -> bool {
        !self.hide() && !self.changed && self.shown == self.current
    }
    pub fn hide(self) -> bool {
        !self.stable || self.hidden || self.current.is_none()
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use wm_core::auto_fit_policy::WindowId;
    fn id(n: u64) -> WindowInstance {
        WindowInstance {
            window_id: WindowId::new(n).unwrap(),
            generation: 1,
        }
    }
    fn initial() -> Frame {
        Frame {
            shown: Some(id(3)),
            current: Some(id(3)),
            changed: false,
            stable: true,
            hidden: false,
        }
    }
    #[test]
    fn review_click_menu_and_due_wheel_cannot_outlive_presented_foreground() {
        let f = initial();
        assert!(f.accept());
        for stale in [
            Frame {
                current: None,
                changed: true,
                hidden: true,
                ..f
            },
            Frame {
                current: Some(id(4)),
                changed: true,
                ..f
            },
            Frame {
                current: Some(id(4)),
                ..f
            },
            Frame { changed: true, ..f },
            Frame { shown: None, ..f },
            Frame { hidden: true, ..f },
        ] {
            assert!(!stale.accept(), "前台变化后不得消费旧点击、确认或到期滚轮");
        }
    }
    #[test]
    fn review_unstable_route_sample_or_quiet_must_withdraw_before_retry() {
        for hidden in [false, true] {
            let unstable = Frame {
                stable: false,
                hidden,
                ..initial()
            };
            assert!(unstable.hide());
            assert!(!unstable.accept());
        }
    }
}
