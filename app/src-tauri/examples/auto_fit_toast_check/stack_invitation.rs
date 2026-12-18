//! 验收邀请只认同一代次的绘制与 WebView 确认。
pub(crate) fn open(
    token: u64,
    mut live: impl FnMut() -> bool,
    paint: impl FnOnce() -> Option<u64>,
    activate: impl FnOnce(u64) -> Option<u64>,
) -> Result<(), &'static str> {
    if !live() {
        return Err("stack_invitation_not_live");
    }
    if paint() != Some(token) || !live() {
        return Err("stack_invitation_draw_unverified");
    }
    if activate(token) != Some(token) || !live() {
        return Err("stack_invitation_activation_unverified");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::open;
    use std::cell::Cell;

    #[test]
    fn current_draw_receipt_reaches_webview_in_order() {
        let step = Cell::new(0);
        let result = open(
            42,
            || true,
            || {
                assert_eq!(step.replace(1), 0);
                Some(42)
            },
            |token| {
                assert_eq!(step.replace(2), 1);
                Some(token)
            },
        );
        assert_eq!(result, Ok(()));
        assert_eq!(step.get(), 2);
    }

    #[test]
    fn empty_old_or_expired_draw_never_opens_click_gate() {
        for (draw, live_after) in [(None, true), (Some(41), true), (Some(42), false)] {
            let live = Cell::new(true);
            assert!(open(
                42,
                || live.get(),
                || {
                    live.set(live_after);
                    draw
                },
                |_| panic!("无当前有效绘制回执")
            )
            .is_err());
        }
    }

    #[test]
    fn queued_or_late_activation_never_reaches_action_stage() {
        let live = Cell::new(true);
        assert!(open(42, || false, || panic!("过期指令不能绘制"), |_| None).is_err());
        assert!(open(
            42,
            || live.get(),
            || Some(42),
            |_| {
                live.set(false);
                Some(42)
            }
        )
        .is_err());
        assert!(open(42, || true, || Some(42), |_| Some(41)).is_err());
        assert!(open(42, || true, || Some(42), |_| None).is_err());
    }
}
