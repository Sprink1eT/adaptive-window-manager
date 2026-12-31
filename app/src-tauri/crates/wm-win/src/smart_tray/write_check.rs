//! 登记与回读都可能等待观察线程。等待前的窗口状态不能充当等待后的许可。
pub(super) fn verified<W: Eq>(
    expected: W,
    observe: impl FnOnce() -> Option<W>,
    target: impl FnOnce() -> bool,
    mut active: impl FnMut() -> bool,
) -> bool {
    active() && observe() == Some(expected) && target() && active()
}

#[cfg(test)]
mod tests {
    use super::verified;

    #[test]
    fn reject_replacement_or_unknown_instance_even_with_same_frame() {
        let original = (1, 2, 3);
        for current in [None, Some((1, 3, 3)), Some((1, 2, 4))] {
            assert!(!verified(original, || current, || true, || true));
        }
        assert!(verified(original, || Some(original), || true, || true));
    }

    #[test]
    fn recheck_target_after_wait_and_control_after_target_probe() {
        use std::cell::Cell;
        let waiting = Cell::new(true);
        assert!(!verified(
            1,
            || {
                waiting.set(false);
                Some(1)
            },
            || waiting.get(),
            || true
        ));
        let active = Cell::new(true);
        assert!(!verified(
            1,
            || Some(1),
            || {
                active.set(false);
                true
            },
            || active.get()
        ));
        assert!(!verified(
            1,
            || panic!("已切走不再等观察线程"),
            || true,
            || false
        ));
    }
}
