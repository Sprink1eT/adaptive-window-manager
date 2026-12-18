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

// 红测先固定上一版只看角点、且不保留激活后证据的行为。
pub(crate) fn covered(complexity: i32, clip: [i32; 4], size: [i32; 2]) -> bool {
    complexity != 0 && clip[0] <= 0 && clip[1] <= 0 && clip[2] >= size[0] && clip[3] >= size[1]
}

pub(crate) struct CueGate(u64);
impl CueGate {
    pub(crate) fn new(generation: u64) -> Self {
        Self(generation)
    }
    pub(crate) fn check(&self, generation: u64, observe: impl FnOnce() -> bool) -> bool {
        let _ = (self.0, generation, observe);
        true
    }
}

#[cfg(test)]
mod cue_tests {
    use super::{covered, CueGate};

    #[test]
    fn surrounding_bounds_do_not_prove_a_region_with_a_middle_hole() {
        assert!(covered(2, [0, 0, 200, 32], [200, 32]));
        assert!(!covered(3, [0, 0, 200, 32], [200, 32]));
        assert!(!covered(2, [0, 0, 199, 32], [200, 32]));
    }

    #[test]
    fn cue_invalidation_during_pair_is_sticky() {
        for loss in ["destroyed", "hidden", "moved", "occluded"] {
            let gate = CueGate::new(42);
            assert!(gate.check(42, || true)); // 激活
            assert!(gate.check(42, || true)); // 等候/按下
            assert!(!gate.check(42, || false), "{loss}"); // 抬起回执验收
            assert!(!gate.check(42, || true), "{loss} cannot recover");
        }
    }

    #[test]
    fn a_stale_generation_cannot_certify_or_be_replaced() {
        let gate = CueGate::new(42);
        assert!(gate.check(42, || true));
        assert!(!gate.check(43, || panic!("wrong generation cannot probe")));
        assert!(!gate.check(42, || true));
    }

    #[test]
    fn complete_pair_can_stop_sampling_before_product_retirement() {
        let gate = CueGate::new(42);
        for _ in 0..4 {
            assert!(gate.check(42, || true));
        }
    }
}
