//! 直接回放 #244 增量样例。写窗、应用启动和 Tauri 事件循环均不参与这些测试。

use std::cell::Cell;

use serde_json::{json, Value};
use wm_core::frame_geometry::Rect;

use crate::ipc::auto_fit::{
    AutoFitAction, AutoFitToastPhase, GetAutoFitToastStateResponse, ReportToastSurfaceEmptyRequest,
    ReportToastSurfaceEmptyResult,
};
use crate::ipc::error::IpcError;
use crate::ipc::toast_height::{
    ReportToastSurfaceHeightRequest as HeightRequest,
    ReportToastSurfaceHeightResponse as HeightResponse, ToastHeightResult,
};
use crate::runtime::auto_fit_toast::{AutoFitToastService, ToastEffects};
use crate::runtime::toast_height_host::require_toast_caller;
use crate::runtime::toast_height_runtime::verify_rect;
use crate::runtime::toast_height_state::toast_height_rect;

const HEIGHT_FIXTURE: &str =
    include_str!("../../../../ui/src/ipc/fixtures/m3a-toast-height-v1.json");
const NOW: u64 = 1_000;

fn fixture() -> Value {
    serde_json::from_str(HEIGHT_FIXTURE).unwrap()
}

fn command_request(doc: &Value) -> &Value {
    &doc["commands"]["report_toast_surface_height"]["request"]
}

fn request_from_sample(doc: &Value, sample: &Value) -> Value {
    let mut value = command_request(doc).clone();
    let fields = value.as_object_mut().unwrap();
    if let Some(overrides) = sample["requestOverride"].as_object() {
        fields.extend(overrides.clone());
    }
    if let Some(omitted) = sample["omit"].as_array() {
        for key in omitted {
            fields.remove(key.as_str().unwrap());
        }
    }
    value
}

#[test]
fn toast_height_fixture_wire_shapes() {
    let doc = fixture();
    let request = command_request(&doc);
    let parsed = HeightRequest::parse(request.clone()).unwrap();
    assert_eq!(serde_json::to_value(parsed).unwrap(), *request);
    for sample in doc["invalid_requests"].as_array().unwrap() {
        let error = HeightRequest::parse(request_from_sample(&doc, sample)).unwrap_err();
        assert_eq!(
            serde_json::to_value(error).unwrap(),
            json!({
                "code": "invalid_argument", "message": "请求不合契约",
                "field": "request", "reason": "invalid_request_shape"
            }),
            "{}",
            sample["name"]
        );
    }
    for sample in doc["invalid_responses"].as_array().unwrap() {
        assert!(
            serde_json::from_value::<HeightResponse>(sample.clone()).is_err(),
            "{sample}"
        );
    }
    for sample in doc["invalid_pull_responses"].as_array().unwrap() {
        assert!(
            serde_json::from_value::<GetAutoFitToastStateResponse>(sample.clone()).is_err(),
            "{sample}"
        );
    }
    use ToastHeightResult::{Applied, Inactive, Limited, StaleState};
    let wire_values = [Applied, Limited, StaleState, Inactive]
        .map(|result| serde_json::to_value(result).unwrap());
    assert_eq!(
        wire_values.as_slice(),
        doc["enums"]["result"].as_array().unwrap()
    );
    for result in wire_values {
        let value = json!({ "result": result });
        let decoded = serde_json::from_value::<HeightResponse>(value.clone()).unwrap();
        assert_eq!(serde_json::to_value(decoded).unwrap(), value);
    }
}

#[test]
fn toast_height_fixture_rejects_wrong_host_or_old_instance() {
    let doc = fixture();
    let action = AutoFitAction::ReportToastSurfaceHeight;
    for sample in doc["authorization"]["rejectedCallers"].as_array().unwrap() {
        let error = require_toast_caller(
            action,
            sample["callerLabel"].as_str().unwrap(),
            sample["hostLabel"].as_str().unwrap(),
            sample["currentInstance"].as_bool().unwrap(),
        )
        .unwrap_err();
        let wire = serde_json::to_value(error).unwrap();
        assert_eq!(wire["field"], "caller");
        assert_eq!(wire["reason"], sample["error"]);
    }
    assert!(require_toast_caller(action, "auto-fit-toast", "auto-fit-toast", true).is_ok());
}

fn rect(array: &Value) -> Rect {
    let values = array
        .as_array()
        .unwrap()
        .iter()
        .map(|value| i32::try_from(value.as_i64().unwrap()).unwrap())
        .collect::<Vec<_>>();
    let [x, y, width, height] = values.as_slice() else {
        panic!("矩形四字段")
    };
    Rect {
        x: *x,
        y: *y,
        width: *width,
        height: *height,
    }
}

#[test]
fn toast_height_fixture_geometry() {
    for sample in fixture()["geometry"].as_array().unwrap() {
        let work = rect(&sample["workAreaPhysical"]);
        let scale = sample["scale"].as_f64().unwrap();
        let height = i32::try_from(sample["contentHeight"].as_i64().unwrap()).unwrap();
        match toast_height_rect(work, scale, height) {
            Ok((target, result)) => {
                assert_eq!(target, rect(&sample["expectedRectPhysical"]));
                assert_eq!(serde_json::to_value(result).unwrap(), sample["result"]);
            }
            Err(error) => {
                assert!(sample["expectedRectPhysical"].is_null());
                assert_eq!(
                    serde_json::to_value(error).unwrap()["code"],
                    sample["result"]
                );
            }
        }
    }
    let work = Rect {
        x: 0,
        y: 0,
        width: 1920,
        height: 1040,
    };
    for scale in [0.0, -1.0, f64::NAN, f64::INFINITY] {
        assert!(toast_height_rect(work, scale, 68).is_err());
    }
}

fn sample_service(doc: &Value, sample: &Value) -> (AutoFitToastService, HeightRequest) {
    let baseline = &doc["state_baseline"];
    let state = |key: &str| sample.get(key).unwrap_or(&baseline[key]);
    let mut svc = AutoFitToastService::new(state("sessionId").as_str().unwrap().into(), NOW);
    let mut effects = ToastEffects::default();
    let first = svc.issue(1, 1, None, NOW, &mut effects);
    let latest = svc.issue(2, 1, None, NOW, &mut effects);
    assert_eq!(latest.toast_seq, state("lastToastSeq").as_u64().unwrap());
    if sample["retainedFailure"] == true {
        svc.enter_undo_failed(&first.toast_id, None, NOW, &mut effects);
    }
    let snapshot = &mut svc.records.get_mut(&latest.toast_id).unwrap().snapshot;
    snapshot.revision = state("lastRevision").as_u64().unwrap();
    if sample["latestPhase"] == "closed" {
        snapshot.phase = AutoFitToastPhase::Closed;
    }
    let mut seed = request_from_sample(doc, &Value::Null);
    for key in [
        "sessionId",
        "surfaceEpoch",
        "lastToastSeq",
        "lastRevision",
        "layoutSeq",
    ] {
        seed[key] = state(key).clone();
    }
    let seed = HeightRequest::parse(seed).unwrap();
    svc.surface
        .height
        .start_document(seed.surface_epoch.clone());
    if state("visible") == &Value::Bool(true) && sample["afterInactive"] != true {
        svc.surface.height.shown();
        assert!(svc.accept_height_report(&seed, NOW).is_ok());
    } else {
        assert_eq!(
            svc.accept_height_report(&seed, NOW).err(),
            Some(ToastHeightResult::Inactive)
        );
        if sample["afterInactive"] == true {
            svc.surface.height.shown();
        }
    }
    (svc, seed)
}

fn replay(
    svc: &mut AutoFitToastService,
    request: &HeightRequest,
    sample: &Value,
    writes: &Cell<u32>,
) -> Result<HeightResponse, IpcError> {
    let result = match svc.accept_height_report(request, NOW) {
        Ok(reservation) => {
            if sample["dispatchFailed"] == true {
                return Err(IpcError::internal());
            }
            let before = &sample["beforeWrite"];
            if before["visible"] == false {
                svc.surface.height.begin_hide(svc.toast_watermark());
            }
            if let Some(next) = before["layoutSeq"].as_u64() {
                let mut newer = request.clone();
                newer.layout_seq = next;
                assert!(svc.accept_height_report(&newer, NOW).is_ok());
            }
            if before["displayChanged"] == true {
                svc.surface.height.hidden();
                svc.surface.height.shown();
            }
            match svc.recheck_height_report(request, reservation, NOW) {
                Ok(()) => {
                    let work = Rect {
                        x: 0,
                        y: 0,
                        width: 1920,
                        height: 1040,
                    };
                    let (target, result) = toast_height_rect(work, 1.0, request.content_height)?;
                    let initial_height = sample["currentHeight"].as_i64().unwrap_or(144) as i32;
                    let initial = toast_height_rect(work, 1.0, initial_height)?.0;
                    let current = Cell::new(if sample["sameRect"] == true {
                        target
                    } else {
                        initial
                    });
                    verify_rect(
                        target,
                        || Ok(current.get()),
                        |rect| {
                            writes.set(writes.get() + 1);
                            current.set(rect);
                            Ok(())
                        },
                        |_| IpcError::internal(),
                    )?;
                    result
                }
                Err(result) => result,
            }
        }
        Err(result) => result,
    };
    Ok(HeightResponse { result })
}

#[test]
fn toast_height_fixture_replays_reports() {
    let doc = fixture();
    for sample in doc["state_scenarios"].as_array().unwrap() {
        let name = sample["name"].as_str().unwrap();
        let (mut svc, mut seed) = sample_service(&doc, sample);
        let request = HeightRequest::parse(request_from_sample(&doc, sample)).unwrap();
        let writes = Cell::new(0);
        let result = replay(&mut svc, &request, sample, &writes);
        match result {
            Ok(response) => assert_eq!(
                serde_json::to_value(response).unwrap(),
                sample["response"],
                "{name}"
            ),
            Err(error) => assert_eq!(
                serde_json::to_value(error).unwrap(),
                sample["error"],
                "{name}"
            ),
        }
        assert_eq!(
            writes.get(),
            u32::from(sample["write"].as_bool().unwrap()),
            "{name}"
        );
        assert_eq!(
            svc.surface.height.max_layout_seq(),
            sample["acceptedLayoutSeq"].as_u64(),
            "{name}"
        );
        seed.layout_seq = sample["acceptedLayoutSeq"].as_u64().unwrap();
        assert_eq!(
            svc.accept_height_report(&seed, NOW).err(),
            Some(ToastHeightResult::StaleState),
            "{name}"
        );
    }
}

#[test]
fn toast_height_fixture_display_race_and_reload() {
    let doc = fixture();
    let (mut svc, mut request) = sample_service(&doc, &json!({ "visible": false }));
    for sample in doc["displayRace"].as_array().unwrap() {
        if sample["visible"] == true {
            assert_eq!(sample["trigger"], "post_show_snapshot");
            svc.surface.height.shown();
        }
        request.layout_seq = sample["layoutSeq"].as_u64().unwrap();
        let response = replay(&mut svc, &request, &Value::Null, &Cell::new(0)).unwrap();
        assert_eq!(serde_json::to_value(response).unwrap(), sample["response"]);
    }
    request.layout_seq += 1;
    let in_flight = svc.accept_height_report(&request, NOW).unwrap();
    svc.surface.height.invalidate_document();
    assert!(svc.surface.height.epoch().is_none());
    assert_eq!(
        svc.recheck_height_report(&request, in_flight, NOW),
        Err(ToastHeightResult::StaleState)
    );
    let new_epoch = "11111111111111111111111111111111"
        .to_owned()
        .try_into()
        .unwrap();
    svc.surface.height.start_document(new_epoch);
    assert_eq!(
        svc.accept_height_report(&request, NOW).err(),
        Some(ToastHeightResult::StaleState)
    );
    request.surface_epoch = svc.surface.height.epoch().unwrap();
    request.layout_seq = 1;
    assert!(svc.accept_height_report(&request, NOW).is_ok());
}

#[test]
fn toast_height_empty_and_fallback_preempt_in_flight_write() {
    let doc = fixture();
    for empty_report in [false, true] {
        let (mut svc, mut request) = sample_service(&doc, &Value::Null);
        let mut effects = ToastEffects::default();
        let due = 70_000;
        assert!(svc.expire_if_due(due, &mut effects));
        request.layout_seq += 1;
        (request.last_toast_seq, request.last_revision) = svc.toast_watermark();
        let reserved = svc.accept_height_report(&request, due).unwrap();
        let now = if empty_report {
            let response = svc.report_toast_surface_empty(
                &ReportToastSurfaceEmptyRequest {
                    session_id: request.session_id.clone(),
                    last_toast_seq: request.last_toast_seq,
                    last_revision: request.last_revision,
                },
                due,
                &mut effects,
            );
            assert_eq!(response.result, ReportToastSurfaceEmptyResult::Hidden);
            due
        } else {
            effects.fallback.unwrap().deadline_ms
        };
        assert_eq!(
            svc.recheck_height_report(&request, reserved, now),
            Err(ToastHeightResult::Inactive)
        );
    }
}

#[test]
fn toast_height_mismatched_readback_returns_internal() {
    let doc = fixture();
    let geom = &doc["geometry"][0];
    let target = rect(&geom["expectedRectPhysical"]);
    let initial = Rect {
        y: target.y - 1,
        ..target
    };
    let reads = Cell::new(0);
    let writes = Cell::new(0);
    let error = verify_rect(
        target,
        || {
            reads.set(reads.get() + 1);
            Ok(initial)
        },
        |_| {
            writes.set(writes.get() + 1);
            Ok(())
        },
        |_| IpcError::internal(),
    )
    .unwrap_err();
    assert_eq!(reads.get(), 2);
    assert_eq!(writes.get(), 1);
    assert_eq!(serde_json::to_value(error).unwrap()["code"], "internal");
}
