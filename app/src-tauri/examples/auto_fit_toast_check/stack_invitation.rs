//! 验收邀请只认同一代次的绘制与 WebView 确认。
pub(crate) fn open<T>(
    token: u64,
    mut live: impl FnMut() -> bool,
    paint: impl FnOnce() -> Option<(u64, T)>,
    verify: impl Fn(&T) -> bool,
    activate: impl FnOnce(u64) -> Option<u64>,
) -> Result<T, &'static str> {
    if !live() {
        return Err("stack_invitation_not_live");
    }
    let Some((generation, cue)) = paint() else {
        return Err("stack_invitation_draw_unverified");
    };
    if generation != token || !live() || !verify(&cue) {
        return Err("stack_invitation_draw_unverified");
    }
    if activate(token) != Some(token) || !live() || !verify(&cue) {
        return Err("stack_invitation_activation_unverified");
    }
    Ok(cue)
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
                Some((42, ()))
            },
            |_| true,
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
                    draw.map(|generation| (generation, ()))
                },
                |_| true,
                |_| panic!("无当前有效绘制回执")
            )
            .is_err());
        }
    }

    #[test]
    fn loss_after_activation_rejects_the_same_cue() {
        let present = Cell::new(true);
        assert_eq!(
            open(
                42,
                || true,
                || Some((42, ())),
                |_| present.get(),
                |token| {
                    present.set(false);
                    Some(token)
                }
            ),
            Err("stack_invitation_activation_unverified")
        );
    }

    #[test]
    fn queued_or_late_activation_never_reaches_action_stage() {
        let live = Cell::new(true);
        assert!(open(
            42,
            || false,
            || -> Option<(u64, ())> { panic!("过期指令不能绘制") },
            |_| true,
            |_| None
        )
        .is_err());
        assert!(open(
            42,
            || live.get(),
            || Some((42, ())),
            |_| true,
            |_| {
                live.set(false);
                Some(42)
            }
        )
        .is_err());
        assert!(open(42, || true, || Some((42, ())), |_| true, |_| Some(41)).is_err());
        assert!(open(42, || true, || Some((42, ())), |_| true, |_| None).is_err());
    }
}

// 要求完整矩形可绘区域；包住整个区域的复杂裁剪仍可能有空洞。
pub(crate) fn covered(complexity: i32, clip: [i32; 4], size: [i32; 2]) -> bool {
    complexity == 2 && clip[0] <= 0 && clip[1] <= 0 && clip[2] >= size[0] && clip[3] >= size[1]
}

#[derive(Clone, Copy)]
pub(crate) struct CueEvidence {
    pub(crate) same_child: bool,
    pub(crate) visible: bool,
    pub(crate) same_region: bool,
    pub(crate) full_clip: bool,
    pub(crate) host_clear: bool,
}

impl CueEvidence {
    pub(crate) fn complete(self) -> bool {
        self.same_child && self.visible && self.same_region && self.full_clip && self.host_clear
    }
}

pub(crate) struct CueGate {
    generation: u64,
    invalid: std::cell::Cell<bool>,
}

impl CueGate {
    pub(crate) fn new(generation: u64) -> Self {
        Self {
            generation,
            invalid: std::cell::Cell::new(false),
        }
    }

    pub(crate) fn check(&self, generation: u64, observe: impl FnOnce() -> bool) -> bool {
        if self.invalid.get() || generation != self.generation || !observe() {
            self.invalid.set(true);
            return false;
        }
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
        use super::CueEvidence;
        let intact = CueEvidence {
            same_child: true,
            visible: true,
            same_region: true,
            full_clip: true,
            host_clear: true,
        };
        for evidence in [
            CueEvidence {
                same_child: false,
                ..intact
            },
            CueEvidence {
                visible: false,
                ..intact
            },
            CueEvidence {
                same_region: false,
                ..intact
            },
            CueEvidence {
                full_clip: false,
                ..intact
            },
            CueEvidence {
                host_clear: false,
                ..intact
            },
        ] {
            let gate = CueGate::new(42);
            assert!(gate.check(42, || intact.complete()));
            assert!(gate.check(42, || intact.complete()));
            assert!(!gate.check(42, || evidence.complete()));
            assert!(!gate.check(42, || panic!("失效已锁存，不再为补点取证")));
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
