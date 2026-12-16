//! 只锁定当前几何算法的行为，包括滞后与回退的假成功风险。
use super::{read_snapshot, Fake, HANDLE};
use crate::window_snapshot::{FrameSource, SnapshotError, WindowFrame, WindowSnapshot};
use crate::window_write::{
    test_support::{rect, CollectLogger, Fake as Writer},
    write_auto_fit_with_api, FailedStage, WriteOutcome, WriteRejectReason,
};
use wm_core::frame_geometry::{GeometryError, Rect};

fn sample(outer: Rect, dwm: Result<Rect, i32>) -> Result<WindowSnapshot, SnapshotError> {
    let edges = |r: Rect| [r.x, r.y, r.x + r.width, r.y + r.height];
    let api = Fake {
        outer: Ok(edges(outer)),
        dwm: dwm.map(edges),
        ..Fake::default()
    };
    let snapshot = read_snapshot(&api, HANDLE)?;
    let WindowFrame::Current(frame) = snapshot.frame else {
        panic!("必须为普通态")
    };
    assert_eq!(frame.outer, outer);
    assert_eq!(frame.visible, dwm.unwrap_or(outer));
    assert_eq!(
        frame.source,
        match dwm {
            Ok(_) => FrameSource::Dwm,
            Err(dwm_hresult) => FrameSource::OuterFallback { dwm_hresult },
        }
    );
    Ok(snapshot)
}

fn run(
    reads: Vec<Result<WindowSnapshot, SnapshotError>>,
    requests: &[Rect],
    expected: WriteOutcome,
) {
    let before = sample(rect(93, 100, 1214, 807), Ok(rect(100, 100, 1200, 800))).unwrap();
    let writer = Writer::with_snapshots(std::iter::once(Ok(before)).chain(reads).collect());
    writer
        .roles
        .borrow_mut()
        .extend(vec![(Some(0), Some(0)); requests.len()]);
    let logger = CollectLogger::default();
    let result = write_auto_fit_with_api(
        &writer,
        HANDLE,
        &before.identity,
        rect(200, 150, 1000, 700),
        &logger,
    );
    assert_eq!(*writer.targets.borrow(), vec![HANDLE; requests.len()]);
    assert_eq!(*writer.set_outers.borrow(), requests);
    assert!(writer.snapshots.borrow().is_empty());
    assert_eq!(result, expected);
    assert!(result.counts_as_affected());
    assert_eq!(logger.0.borrow()[0].outcome, result);
}

#[test]
fn same_top_level_per_attempt_geometry() {
    let target = rect(200, 150, 1000, 700);
    let first = rect(193, 150, 1014, 707);
    let success = WriteOutcome::Succeeded {
        actual: target,
        changed: true,
    };
    run(vec![sample(first, Ok(target))], &[first], success);

    let stale = sample(first, Ok(rect(100, 100, 1200, 800)));
    let second = rect(293, 200, 814, 607);
    let overshoot = rect(300, 200, 800, 600);
    run(
        vec![stale, sample(second, Ok(overshoot))],
        &[first, second],
        WriteOutcome::Partial { actual: overshoot },
    );
    // 第二次仍慢一拍，可见框碰巧命中，但外框已过冲。
    run(
        vec![stale, sample(second, Ok(target))],
        &[first, second],
        success,
    );

    run(
        vec![sample(first, Ok(rect(0, 0, 0, 0)))],
        &[first],
        WriteOutcome::FailedAfterChange {
            stage: FailedStage::AfterWrite,
            actual: None,
            reason: WriteRejectReason::ReadbackFailed(SnapshotError::Geometry(
                GeometryError::InvalidSize,
            )),
        },
    );
    // 连续查询失败，第二次按零边距写，只有外框可证。
    run(
        vec![sample(first, Err(-1)), sample(target, Err(-1))],
        &[first, target],
        success,
    );
    let shifted = rect(466, 410, 1000, 700);
    let rewritten = sample(rect(459, 410, 1014, 707), Ok(shifted));
    run(
        vec![rewritten, rewritten],
        &[first, first],
        WriteOutcome::Partial { actual: shifted },
    );
}
