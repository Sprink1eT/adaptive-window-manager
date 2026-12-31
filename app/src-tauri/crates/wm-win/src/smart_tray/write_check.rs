//! 登记与回读都可能等待观察线程。等待前的窗口状态不能充当等待后的许可。
pub(super) fn verified<W: Eq>(
    expected: W,
    observe: impl FnOnce() -> Option<W>,
    target: impl FnOnce() -> bool,
    mut active: impl FnMut() -> bool,
) -> bool {
    active() && observe() == Some(expected) && target() && active()
}

// 等待期间可能换了前台，或同一窗口句柄已复用。核对身份后再确认前台，只读取原目标。
pub(super) fn read_opening<T>(
    expected: usize,
    mut foreground: impl FnMut() -> usize,
    verify: impl FnOnce() -> bool,
    read: impl FnOnce(usize) -> Option<T>,
) -> Option<T> {
    if expected == 0 || foreground() != expected || !verify() || foreground() != expected {
        return None;
    }
    read(expected)
}

#[cfg(test)]
mod tests {
    use super::{read_opening, verified};

    #[test]
    fn opening_checks_foreground_and_identity_before_reading_details() {
        for (before, verified, after) in [(0, true, 0), (2, true, 2), (1, false, 1), (1, true, 2)] {
            let mut samples = [before, after].into_iter();
            let result = read_opening(
                1,
                || samples.next().unwrap(),
                || {
                    assert_eq!(before, 1, "切走后不再探测身份");
                    verified
                },
                |_| panic!("不应读取替换窗口或未知目标的详情"),
            );
            assert_eq!(result, None::<usize>);
        }
        assert_eq!(read_opening(1, || 1, || true, Some), Some(1));
    }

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
