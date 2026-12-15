use super::*;
use crate::window_snapshot::SnapshotError;
use crate::window_write::test_support::{identity, rect, HANDLE};
use std::cell::RefCell;
use std::collections::VecDeque;

#[derive(Default)]
struct FakeMonitor {
    is_pm_v2: bool,
    verify_results: RefCell<VecDeque<Result<(), SnapshotError>>>,
    areas: RefCell<VecDeque<Result<Rect, MonitorError>>>,
    verify_calls: RefCell<usize>,
    area_calls: RefCell<usize>,
}

impl MonitorApi for FakeMonitor {
    fn is_pm_v2(&self) -> bool {
        self.is_pm_v2
    }

    fn verify_identity(&self, _: HWND, _: &WindowIdentity) -> Result<(), SnapshotError> {
        *self.verify_calls.borrow_mut() += 1;
        self.verify_results
            .borrow_mut()
            .pop_front()
            .unwrap_or(Ok(()))
    }

    fn work_area(&self, _: HWND) -> Result<Rect, MonitorError> {
        *self.area_calls.borrow_mut() += 1;
        self.areas
            .borrow_mut()
            .pop_front()
            .expect("预置工作区队列已用完")
    }

    fn monitor_info(&self, _: HWND) -> Result<MonitorInfo, MonitorError> {
        Ok(MonitorInfo {
            monitor_key: "mon_fake".to_owned(),
            work_area: self.work_area(HWND(std::ptr::null_mut()))?,
            dpi: Some(96),
        })
    }
}

fn fake(pm_v2: bool, area: Result<Rect, MonitorError>) -> FakeMonitor {
    let fake = FakeMonitor {
        is_pm_v2: pm_v2,
        ..Default::default()
    };
    fake.areas.borrow_mut().push_back(area);
    fake
}

#[test]
fn 线程非pmv2_直接拒绝不查窗口() {
    let fake = fake(false, Ok(rect(0, 0, 1920, 1040)));
    let error = window_work_area_with(&fake, HANDLE, &identity()).expect_err("应拒绝");
    assert_eq!(error, MonitorError::DpiContext);
    assert_eq!(error.reason_code(), "dpi_context");
    assert_eq!(*fake.verify_calls.borrow(), 0);
    assert_eq!(*fake.area_calls.borrow(), 0);
}

#[test]
fn 查前身份失败_映射且不查工作区() {
    for (snapshot_error, expected) in [
        (SnapshotError::WindowGone, MonitorError::WindowGone),
        (
            SnapshotError::IdentityMismatch,
            MonitorError::IdentityMismatch,
        ),
        (
            SnapshotError::DpiContext,
            MonitorError::Snapshot(SnapshotError::DpiContext),
        ),
    ] {
        let fake = fake(true, Ok(rect(0, 0, 1920, 1040)));
        fake.verify_results
            .borrow_mut()
            .push_back(Err(snapshot_error));
        let error = window_work_area_with(&fake, HANDLE, &identity()).expect_err("应失败");
        assert_eq!(error, expected);
        assert_eq!(*fake.area_calls.borrow(), 0);
    }
}

#[test]
fn 查后身份失败_不返回工作区() {
    let fake = fake(true, Ok(rect(0, 0, 1920, 1040)));
    fake.verify_results
        .borrow_mut()
        .extend([Ok(()), Err(SnapshotError::WindowGone)]);
    let error = window_work_area_with(&fake, HANDLE, &identity()).expect_err("应失败");
    assert_eq!(error, MonitorError::WindowGone);
    assert_eq!(*fake.verify_calls.borrow(), 2);
    assert_eq!(*fake.area_calls.borrow(), 1);
}

#[test]
fn 前后复核通过_返回物理工作区() {
    let area = rect(-1920, 0, 1920, 1040);
    let fake = fake(true, Ok(area));
    assert_eq!(window_work_area_with(&fake, HANDLE, &identity()), Ok(area));
    assert_eq!(*fake.verify_calls.borrow(), 2);
}

#[test]
fn 工作区四边换矩形_校验正宽高与溢出() {
    assert_eq!(
        rect_from_work_area_edges([0, 0, 1920, 1040]),
        Ok(rect(0, 0, 1920, 1040))
    );
    assert_eq!(
        rect_from_work_area_edges([-1920, -100, 0, 940]),
        Ok(rect(-1920, -100, 1920, 1040))
    );
    // 零/负宽高一律无效。
    for edges in [
        [0, 0, 0, 10],
        [10, 0, 0, 10],
        [0, 10, 10, 10],
        [0, 0, 10, 0],
    ] {
        assert_eq!(
            rect_from_work_area_edges(edges),
            Err(MonitorError::InvalidWorkArea),
            "{edges:?}"
        );
    }
    // 端点跨度超出 i32 时判无效，绝不截断成错误尺寸。
    assert_eq!(
        rect_from_work_area_edges([i32::MIN, 0, i32::MAX, 10]),
        Err(MonitorError::InvalidWorkArea)
    );
    assert_eq!(
        MonitorError::InvalidWorkArea.reason_code(),
        "invalid_work_area"
    );
}

#[test]
fn 显示器键_稳定且不含原始设备名() {
    let key = monitor_key_for_device(r"\\.\DISPLAY1");
    assert_eq!(key, monitor_key_for_device(r"\\.\DISPLAY1"));
    assert_ne!(key, monitor_key_for_device(r"\\.\DISPLAY2"));
    assert!(key.starts_with("mon_"), "键格式异常: {key}");
    assert!(
        !key.contains("DISPLAY"),
        "不透明键不得携带原始设备名: {key}"
    );
    assert!(key.len() <= 128);
    // 存储层键面字符集（字母数字与下划线）内。
    assert!(key.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'));
}
