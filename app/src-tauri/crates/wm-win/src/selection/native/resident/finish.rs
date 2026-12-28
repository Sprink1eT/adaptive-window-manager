use super::{Duration, Error, Flash, Instant, Notice};

pub(super) fn worker(
    result: Result<(), Error>,
    unregistered: bool,
    notice: &mut Flash,
    stop: impl Fn() -> bool,
) -> Result<(), Error> {
    let conflict = result == Err(Error::Rejected(Notice::PartialKeys));
    let shown = if conflict {
        notice.show("快捷键已占用，未启用选窗")
    } else {
        Ok(())
    };
    if conflict && shown.is_ok() {
        // 只保留冲突提示，退出时无需等满显示期。
        let until = Instant::now() + Duration::from_millis(1400);
        while !stop() {
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                break;
            }
            std::thread::sleep(left.min(Duration::from_millis(40)));
        }
    }
    outcome(result, unregistered, shown, notice.window.close())
}

fn outcome(
    result: Result<(), Error>,
    unregistered: bool,
    shown: Result<(), Error>,
    closed: bool,
) -> Result<(), Error> {
    if !unregistered || !closed {
        return Err(Error::Cleanup);
    }
    shown.and(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cleanup_failure_takes_priority_even_if_conflict_banner_fails() {
        let rejected = Err(Error::Rejected(Notice::PartialKeys));
        let failed = Err(Error::Receiver);
        for (unregistered, closed) in [(false, true), (true, false), (false, false)] {
            assert_eq!(
                outcome(rejected, unregistered, failed, closed),
                Err(Error::Cleanup)
            );
        }
        assert_eq!(outcome(rejected, true, failed, true), failed);
        assert_eq!(outcome(rejected, true, Ok(()), true), rejected);
    }
}
