mod auto_fit_geometry;

use super::*;
use serde_json::{json, Value};
use std::cell::RefCell;
use std::collections::VecDeque;

const HANDLE: HWND = HWND(std::ptr::without_provenance_mut(1));
const OTHER_HANDLE: HWND = HWND(std::ptr::without_provenance_mut(2));
const DEFAULT_OWNER: Owner = Owner { pid: 10, tid: 20 };
const READ_ERROR: SnapshotError = SnapshotError::ApiFailure {
    api: "GetWindowRect",
    hresult: -2147467259,
};

struct Fake {
    owners: RefCell<VecDeque<Result<Owner, SnapshotError>>>,
    creation_times: RefCell<VecDeque<Result<u64, SnapshotError>>>,
    placements: RefCell<VecDeque<Result<WindowPlacement, SnapshotError>>>,
    placement: WindowPlacement,
    outer: Result<Edges, SnapshotError>,
    dwm: Result<Edges, i32>,
    pm_v2: bool,
}

impl Default for Fake {
    fn default() -> Self {
        Self {
            owners: RefCell::default(),
            creation_times: RefCell::default(),
            placements: RefCell::default(),
            placement: WindowPlacement {
                flags: 0,
                show_cmd: SW_SHOWNORMAL.0 as u32,
                min_pos: [-1, -1],
                max_pos: [-1, -1],
                normal_rect: [100, 100, 1300, 900],
            },
            outer: Ok([93, 100, 1307, 907]),
            dwm: Ok([100, 100, 1300, 900]),
            pm_v2: true,
        }
    }
}

impl SnapshotApi for Fake {
    fn is_pm_v2(&self) -> bool {
        self.pm_v2
    }

    fn owner(&self, _: HWND) -> Result<Owner, SnapshotError> {
        self.owners
            .borrow_mut()
            .pop_front()
            .unwrap_or(Ok(DEFAULT_OWNER))
    }

    fn process_creation_time(&self, _: u32) -> Result<u64, SnapshotError> {
        self.creation_times
            .borrow_mut()
            .pop_front()
            .unwrap_or(Ok(1234))
    }

    fn placement(&self, _: HWND) -> Result<WindowPlacement, SnapshotError> {
        self.placements
            .borrow_mut()
            .pop_front()
            .unwrap_or(Ok(self.placement))
    }

    fn outer_frame(&self, _: HWND) -> Result<Edges, SnapshotError> {
        self.outer
    }

    fn dwm_frame(&self, _: HWND) -> Result<Edges, i32> {
        self.dwm
    }
}

#[test]
fn policy_denial_and_replacement_stop_before_placement() {
    for allowed in [false, true] {
        let fake = Fake::default();
        // 读到摆放就会消耗哨兵，事后丢掉结果也不能通过。
        fake.placements.replace([Err(READ_ERROR)].into());
        let result = checked_snapshot(&fake, HANDLE, |_| {
            if allowed {
                fake.creation_times.replace([Ok(9876)].into());
            }
            allowed
        });
        if allowed {
            assert_eq!(result, Err(SnapshotError::IdentityMismatch));
        } else {
            assert!(matches!(result, Err(SnapshotError::AccessDenied { .. })));
        }
        assert_eq!(fake.placements.borrow().len(), 1);
    }
    let fake = Fake::default();
    assert_eq!(
        checked_snapshot(&fake, HANDLE, |_| true),
        read_snapshot(&fake, HANDLE)
    );
}

#[test]
fn verifies_match_and_rejects_replaced_owner_or_other_handle() {
    let fake = Fake::default();
    let identity = read_snapshot(&fake, HANDLE).unwrap().identity;
    assert_eq!(verify_identity(&fake, HANDLE, &identity), Ok(()));
    assert_eq!(
        verify_identity(&fake, OTHER_HANDLE, &identity),
        Err(SnapshotError::IdentityMismatch)
    );
    for replacement in [
        Owner {
            pid: 11,
            ..DEFAULT_OWNER
        },
        Owner {
            tid: 21,
            ..DEFAULT_OWNER
        },
    ] {
        fake.owners.replace([Ok(replacement)].into());
        assert_eq!(
            verify_identity(&fake, HANDLE, &identity),
            Err(SnapshotError::IdentityMismatch)
        );
    }
}

#[test]
fn detects_recycled_process_and_thread_ids_in_snapshot_and_recheck() {
    let fake = Fake::default();
    fake.creation_times.replace([Ok(100), Ok(200)].into());
    assert_eq!(
        read_snapshot(&fake, HANDLE),
        Err(SnapshotError::IdentityMismatch)
    );
    let identity = read_snapshot(&fake, HANDLE).unwrap().identity;
    fake.creation_times.replace([Ok(200)].into());
    assert_eq!(
        verify_identity(&fake, HANDLE, &identity),
        Err(SnapshotError::IdentityMismatch)
    );
}

#[test]
fn rejects_owner_change_during_process_query_even_when_query_fails() {
    let fake = Fake::default();
    fake.owners.replace(
        [
            Ok(DEFAULT_OWNER),
            Ok(Owner {
                pid: 11,
                ..DEFAULT_OWNER
            }),
        ]
        .into(),
    );
    fake.creation_times
        .replace([Err(SnapshotError::AccessDenied { api: "OpenProcess" })].into());
    assert_eq!(
        read_snapshot(&fake, HANDLE),
        Err(SnapshotError::IdentityMismatch)
    );
}

#[test]
fn denies_unverifiable_process_identity() {
    let fake = Fake::default();
    let identity = read_snapshot(&fake, HANDLE).unwrap().identity;
    for error in [
        SnapshotError::AccessDenied { api: "OpenProcess" },
        SnapshotError::ApiFailure {
            api: "GetProcessTimes",
            hresult: -2147467259,
        },
    ] {
        fake.creation_times.replace([Err(error)].into());
        assert_eq!(read_snapshot(&fake, HANDLE), Err(error));
        fake.creation_times.replace([Err(error)].into());
        assert_eq!(verify_identity(&fake, HANDLE, &identity), Err(error));
    }
}

#[test]
fn rejects_window_closed_during_frame_read_even_if_frame_read_failed() {
    let fake = Fake {
        outer: Err(READ_ERROR),
        ..Fake::default()
    };
    fake.owners.replace(
        [
            Ok(DEFAULT_OWNER),
            Ok(DEFAULT_OWNER),
            Err(SnapshotError::WindowGone),
        ]
        .into(),
    );
    assert_eq!(read_snapshot(&fake, HANDLE), Err(SnapshotError::WindowGone));
    assert_eq!(read_snapshot(&fake, HANDLE), Err(READ_ERROR));
}

#[test]
fn rejects_failed_unknown_or_changed_placement() {
    let fake = Fake::default();
    let error = SnapshotError::ApiFailure {
        api: "GetWindowPlacement",
        hresult: -2147467259,
    };
    fake.placements.replace([Err(error)].into());
    assert_eq!(read_snapshot(&fake, HANDLE), Err(error));
    let changed = WindowPlacement {
        show_cmd: SW_SHOWMAXIMIZED.0 as u32,
        ..fake.placement
    };
    fake.placements
        .replace([Ok(fake.placement), Ok(changed)].into());
    assert_eq!(
        read_snapshot(&fake, HANDLE),
        Err(SnapshotError::PlacementChanged)
    );
    fake.placements.replace(
        [Ok(WindowPlacement {
            show_cmd: 0,
            ..fake.placement
        })]
        .into(),
    );
    assert_eq!(
        read_snapshot(&fake, HANDLE),
        Err(SnapshotError::UnsupportedShowCommand(0))
    );
}

#[test]
fn minimized_placeholder_has_no_visible_frame_or_margins() {
    let mut fake = Fake::default();
    fake.placement.show_cmd = SW_SHOWMINIMIZED.0 as u32;
    let placeholder = [-32000, -32000, -31840, -31972];
    fake.outer = Ok(placeholder);
    // 最小化分支无需尝试读 DWM。
    fake.dwm = Err(E_ACCESSDENIED.0);
    let snapshot = read_snapshot(&fake, HANDLE).unwrap();
    assert_eq!(snapshot.state, WindowState::Minimized);
    assert_eq!(
        snapshot.frame,
        WindowFrame::Minimized {
            raw_outer_edges: placeholder
        }
    );
    assert_eq!(snapshot.placement, fake.placement);
}

#[test]
fn distinguishes_dwm_denial_and_disappearance_from_fallback() {
    let mut fake = Fake {
        dwm: Err(-2147467259),
        ..Fake::default()
    };
    let WindowFrame::Current(frame) = read_snapshot(&fake, HANDLE).unwrap().frame else {
        panic!("预期当前窗口边框");
    };
    assert_eq!(
        frame.source,
        FrameSource::OuterFallback {
            dwm_hresult: -2147467259
        }
    );
    assert_eq!(frame.visible, frame.outer);
    fake.dwm = Err(E_ACCESSDENIED.0);
    assert_eq!(
        read_snapshot(&fake, HANDLE),
        Err(SnapshotError::AccessDenied {
            api: "DwmGetWindowAttribute"
        })
    );
    fake.dwm = Err(ERROR_INVALID_WINDOW_HANDLE.to_hresult().0);
    assert_eq!(read_snapshot(&fake, HANDLE), Err(SnapshotError::WindowGone));
}

#[test]
fn rejects_nonphysical_context_and_invalid_or_overflowing_rectangles() {
    let mut fake = Fake {
        pm_v2: false,
        ..Fake::default()
    };
    assert_eq!(read_snapshot(&fake, HANDLE), Err(SnapshotError::DpiContext));
    fake.pm_v2 = true;
    fake.dwm = Ok([0, 0, 0, 0]);
    assert_eq!(
        read_snapshot(&fake, HANDLE),
        Err(SnapshotError::Geometry(GeometryError::InvalidSize))
    );
    fake.outer = Ok([i32::MIN, 0, i32::MAX, 100]);
    assert_eq!(
        read_snapshot(&fake, HANDLE),
        Err(SnapshotError::Geometry(GeometryError::Overflow))
    );
}

const FIXTURE: &str = include_str!("../../tests/fixtures/window_snapshot.json");
const CASE_NAMES: [&str; 5] = [
    "test_set_window_rect_asymmetric_high_dpi_margins",
    "test_set_window_rect_falls_back_when_dwm_fails",
    "test_set_window_rect_shadow_margin_compensation",
    "test_undo_stack_maximized_window_uses_placement_and_order",
    "test_undo_stack_minimized_window_restores_normal_then_minimized",
];

fn complete(cases: &[Value]) -> bool {
    let mut names: Vec<_> = cases.iter().map(|case| case["name"].as_str()).collect();
    names.sort_unstable();
    names == CASE_NAMES.map(Some)
}

fn raw_edges(value: &Value) -> Edges {
    std::array::from_fn(|index| i32::try_from(value[index].as_i64().unwrap()).unwrap())
}

fn frame_projection(frame: WindowFrame, fake: &Fake) -> Value {
    match frame {
        WindowFrame::Minimized { raw_outer_edges } => {
            assert_eq!(raw_outer_edges, fake.outer.unwrap());
            Value::Null
        }
        WindowFrame::Current(frame) => {
            let rect = frame.visible;
            let margins = frame.margins;
            assert_eq!(
                [
                    frame.outer.x,
                    frame.outer.y,
                    frame.outer.x + frame.outer.width,
                    frame.outer.y + frame.outer.height,
                ],
                fake.outer.unwrap()
            );
            let source = match fake.dwm {
                Ok(_) => FrameSource::Dwm,
                Err(dwm_hresult) => FrameSource::OuterFallback { dwm_hresult },
            };
            assert_eq!(frame.source, source);
            json!({
                "visible": [rect.x, rect.y, rect.x + rect.width, rect.y + rect.height],
                "margins": [margins.left, margins.top, margins.right, margins.bottom]
            })
        }
    }
}

#[test]
fn snapshot_replays_shared_python_cases() {
    let cases: Vec<Value> = serde_json::from_str(FIXTURE).unwrap();
    assert!(complete(&cases));
    for case in cases {
        let mut fake = Fake::default();
        fake.placement.normal_rect = raw_edges(&case["placement_normal_input"]);
        fake.placement.show_cmd = match (case["minimized"].as_bool(), case["maximized"].as_bool()) {
            (Some(true), Some(false)) => SW_SHOWMINIMIZED.0 as u32,
            (Some(false), Some(true)) => SW_SHOWMAXIMIZED.0 as u32,
            (Some(false), Some(false)) => SW_SHOWNORMAL.0 as u32,
            _ => panic!("夹具显示状态无效"),
        };
        fake.outer = Ok(raw_edges(&case["outer"]));
        let hr = i32::try_from(case["dwm_hresult"].as_i64().unwrap()).unwrap();
        fake.dwm = if hr == 0 {
            Ok(raw_edges(&case["dwm"]))
        } else {
            Err(hr)
        };
        let snapshot = read_snapshot(&fake, HANDLE).unwrap();
        let placement = snapshot.placement;
        let actual = json!({
            "state": [snapshot.state == WindowState::Minimized, snapshot.state == WindowState::Maximized],
            "placement": {
                "flags": placement.flags, "show_cmd": placement.show_cmd,
                "min_pos": placement.min_pos, "max_pos": placement.max_pos, "normal_rect": placement.normal_rect
            },
            "frame": frame_projection(snapshot.frame, &fake)
        });
        assert_eq!(actual, case["expected"], "{}", case["name"]);
    }
}

#[test]
fn rejects_empty_missing_and_duplicate_fixture_groups() {
    let mut cases: Vec<Value> = serde_json::from_str(FIXTURE).unwrap();
    assert!(complete(&cases));
    assert!(!complete(&[]));
    assert!(!complete(&cases[..cases.len() - 1]));
    let duplicate = cases[0].clone();
    *cases.last_mut().unwrap() = duplicate;
    assert!(!complete(&cases));
}
