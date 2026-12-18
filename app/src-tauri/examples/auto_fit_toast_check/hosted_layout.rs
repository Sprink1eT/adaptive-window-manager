//! 托管虚拟机专用。本模块不启动产品运行时，也不发送输入。
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, RecvTimeoutError};
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use tauri::{WebviewUrl, WebviewWindow, WebviewWindowBuilder};
use webview2_com::ExecuteScriptCompletedHandler;
use webview2_com::Microsoft::Web::WebView2::Win32::{
    ICoreWebView2Controller3, COREWEBVIEW2_BOUNDS_MODE_USE_RAW_PIXELS,
};
use windows::Win32::Foundation::{BOOL, HWND, POINT};
use windows_core::{Interface, PCWSTR};
use wm_win::window_snapshot::WindowIdentity;

use super::{
    embedded_context, fixture_cleanup::OwnedRoot, retirement, run_verdict, stack_gate, ui,
};

const LABELS: &[&str] = &["hosted-stack-layout"];
const BRANCH: &str = "refs/heads/test/266-hosted-stack-2cd409b-v6";
const SAMPLE_SCRIPT: &str = "globalThis.__awmHostedLayoutResult ?? null";

#[link(name = "user32")]
extern "system" {
    fn WindowFromPoint(point: POINT) -> HWND;
    fn IsChild(parent: HWND, candidate: HWND) -> BOOL;
}

fn hit_owned_window(hwnd: usize, x: i32, y: i32) -> bool {
    let parent = HWND(hwnd as *mut _);
    // 只调用命中测试并核对是否落在已核身的自有子树。
    let hit = unsafe { WindowFromPoint(POINT { x, y }) };
    hit == parent || (!hit.0.is_null() && unsafe { IsChild(parent, hit) }.as_bool())
}

#[derive(Clone, Copy)]
struct Scene {
    name: &'static str,
    mode: &'static str,
    physical: [u32; 2],
    webview_scale: f64,
}

const fn scene(
    name: &'static str,
    mode: &'static str,
    physical: [u32; 2],
    webview_scale: f64,
) -> Scene {
    Scene {
        name,
        mode,
        physical,
        webview_scale,
    }
}

const SCENES: [Scene; 8] = [
    scene("single-96", "single", [320, 55], 1.0),
    scene("pair-96", "pair", [320, 72], 1.0),
    scene("single-144-model", "single", [480, 81], 1.5),
    scene("pair-144-model-105", "pair", [480, 105], 1.5),
    scene("pair-144-model-106", "pair", [480, 106], 1.5),
    scene("control", "pair", [320, 120], 1.0),
    scene("clip", "clip", [320, 120], 1.0),
    scene("revision", "revision", [320, 120], 1.0),
];

fn hosted_env() -> bool {
    [
        ("GITHUB_ACTIONS", "true"),
        ("RUNNER_ENVIRONMENT", "github-hosted"),
        ("RUNNER_OS", "Windows"),
        ("GITHUB_REPOSITORY", "Sprink1eT/adaptive-window-manager"),
        ("GITHUB_REF", BRANCH),
        ("AWM_266_HOSTED_PREFLIGHT", "verified"),
    ]
    .iter()
    .all(|(key, value)| std::env::var(key).as_deref() == Ok(*value))
}

pub(super) fn preflight() -> Result<(), &'static str> {
    use tauri::utils::assets::AssetKey;
    if tauri::is_dev() {
        return Err("hosted_embedded_assets_required");
    }
    let context = embedded_context();
    let assets = context.assets();
    let has = |marker: &str| {
        assets.iter().any(|(key, _)| {
            key.ends_with(".js")
                && assets
                    .get(&AssetKey::from(key.as_ref()))
                    .is_some_and(|bytes| {
                        bytes
                            .windows(marker.len())
                            .any(|part| part == marker.as_bytes())
                    })
        })
    };
    if !has("__awmHostedLayoutResult") || !has(super::stack_layout::ASSET_MARKER) {
        return Err("hosted_layout_assets_missing");
    }
    Ok(())
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Page {
    #[serde(default, skip_serializing)]
    viewport_trace: Vec<ViewportSample>,
    viewport: [f64; 2],
    dpr: f64,
    card_rects: Vec<[f64; 4]>,
    #[serde(skip_serializing)]
    slots: Vec<[u32; 2]>,
    natural_height: Option<u32>,
    stable: bool,
    animation_seen: bool,
    reduced_motion: bool,
    motion_styles_disabled: bool,
    reported_height: Option<u32>,
    report_current: bool,
    identity_matched: bool,
    pending_height: bool,
    pending_revision: bool,
    complete: bool,
    separated: bool,
    ancestor_clipped: bool,
    dom_button_hit: bool,
    #[serde(skip_serializing)]
    button_point: Option<[f64; 2]>,
    armed: bool,
    revision_rejected: bool,
    revision_synced: bool,
}

#[derive(Deserialize, Serialize, Clone)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ViewportSample {
    inner: [f64; 2],
    visual: Option<[Option<f64>; 5]>,
    dpr: f64,
    elapsed_ms: u32,
    animating: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct GeometryEvidence {
    requested: [u32; 2],
    client: Option<[u32; 2]>,
    outer: Option<[u32; 2]>,
    system_scale: Option<f64>,
    effective: [f64; 2],
    dpr: f64,
    delta: [f64; 2],
    client_delta: Option<[f64; 2]>,
    axes: [bool; 2],
    card_rects: Vec<[f64; 4]>,
    natural_height: Option<u32>,
    reported_height: Option<u32>,
    report_current: bool,
    trace: Vec<ViewportSample>,
}

impl GeometryEvidence {
    fn capture(
        scene: Scene,
        page: &Page,
        client: Option<[u32; 2]>,
        outer: Option<[u32; 2]>,
        system_scale: Option<f64>,
    ) -> Self {
        let physical = page.viewport.map(|value| value * page.dpr);
        let delta_from = |size: [u32; 2]| {
            [
                physical[0] - f64::from(size[0]),
                physical[1] - f64::from(size[1]),
            ]
        };
        let delta = delta_from(scene.physical);
        Self {
            requested: scene.physical,
            client,
            outer,
            system_scale,
            effective: page.viewport,
            dpr: page.dpr,
            delta,
            client_delta: client.map(delta_from),
            axes: [0, 1].map(|axis| page.viewport[axis] > 0.0 && delta[axis].abs() <= 1.0),
            card_rects: page.card_rects.clone(),
            natural_height: page.natural_height,
            reported_height: page.reported_height,
            report_current: page.report_current,
            trace: page.viewport_trace.clone(),
        }
    }
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Reply {
    Measured(Page),
    Incomplete(String),
}

impl Page {
    fn motion_evidence(&self) -> &'static str {
        match (
            self.reduced_motion,
            self.motion_styles_disabled,
            self.animation_seen,
        ) {
            (false, false, true) => "normal_observed",
            (true, true, false) => "reduced_styles_verified",
            _ => "normal_unverified",
        }
    }

    fn geometry_issue(&self, scene: Scene) -> Option<&'static str> {
        let bounded = |value: &f64| (-1000.0..=2000.0).contains(value);
        let count = if scene.mode == "single" { 1 } else { 2 };
        if self.dpr != scene.webview_scale {
            Some("hosted_geometry_dpr")
        } else if !self
            .viewport
            .iter()
            .zip(scene.physical)
            .all(|(logical, physical)| {
                *logical > 0.0 && (logical * self.dpr - f64::from(physical)).abs() <= 1.0
            })
        {
            Some("hosted_geometry_viewport")
        } else if self.card_rects.len() != count
            || !self.card_rects.iter().flatten().all(bounded)
            || !self.card_rects.iter().all(|[l, t, r, b]| l < r && t < b)
        {
            Some("hosted_geometry_card_rects")
        } else if !self
            .button_point
            .is_none_or(|point| point.iter().all(bounded))
        {
            Some("hosted_geometry_button_point")
        } else if !self
            .natural_height
            .is_some_and(|height| (1..=512).contains(&height))
        {
            Some("hosted_geometry_natural_height")
        } else if !self
            .reported_height
            .is_some_and(|height| (1..=256).contains(&height))
        {
            Some("hosted_geometry_reported_height")
        } else if self.reported_height != self.natural_height.map(|height| height.min(256)) {
            Some("hosted_geometry_height_mismatch")
        } else if !self.stable {
            Some("hosted_geometry_unstable")
        } else if !self.report_current {
            Some("hosted_geometry_report_stale")
        } else {
            None
        }
    }

    #[cfg(test)]
    fn plausible(&self, scene: Scene) -> bool {
        self.geometry_issue(scene).is_none()
    }
}

fn geometry_gate(
    scene: Scene,
    client: [u32; 2],
    system_scale: f64,
    page: &Page,
) -> Result<(), &'static str> {
    if client != scene.physical {
        Err("hosted_geometry_client_size")
    } else if !system_scale.is_finite() || !(1.0..=4.0).contains(&system_scale) {
        Err("hosted_geometry_system_scale")
    } else {
        page.geometry_issue(scene).map_or(Ok(()), Err)
    }
}

fn classify(scene: Scene, page: &Page, native: bool) -> (&'static str, i32) {
    let comparison = page
        .slots
        .as_slice()
        .try_into()
        .ok()
        .map(|cards| stack_gate::Sample {
            token: 1,
            returned_at_ms: 0,
            cards,
            pending_revision: page.pending_revision,
            complete: page.complete,
            button_hit: page.dom_button_hit && native,
            host_and_separation_valid: page.separated,
            undo_selected: true,
            gap_lower_hit: false,
            pending_height: page.pending_height && !page.ancestor_clipped,
            animating: !page.stable,
        });
    let ready = page.identity_matched
        && page.armed
        && !page.ancestor_clipped
        && stack_gate::decide_layout(comparison, 1, 1) == stack_gate::LayoutDecision::Ready;
    let good = (scene.name != "control" || ready)
        && (scene.mode != "clip"
            || page.identity_matched
                && page.separated
                && !page.armed
                && page.ancestor_clipped
                && !page.complete)
        && (scene.mode != "revision" || ready && page.revision_rejected && page.revision_synced);
    if !good {
        return ("control_mismatch", run_verdict::FAIL);
    }
    if scene.name == "control" && page.motion_evidence() == "normal_unverified" {
        return ("animation_unverified", run_verdict::PHASE_UNVERIFIED);
    }
    if scene.mode == "clip" {
        return ("expected_reject", run_verdict::PASS);
    }
    if scene.name == "control" || scene.mode == "revision" {
        return ("control_matched", run_verdict::PASS);
    }
    let label = if ready {
        "pair_ready"
    } else if scene.mode == "single"
        && page.identity_matched
        && page.complete
        && page.dom_button_hit
        && native
    {
        "single_fits"
    } else if page.pending_height {
        "pending_height"
    } else if page.pending_revision {
        "pending_revision"
    } else {
        "not_ready"
    };
    let verdict = if matches!(scene.name, "pair-144-model-105" | "pair-144-model-106") && !ready {
        run_verdict::PHASE_UNVERIFIED
    } else {
        run_verdict::PASS
    };
    (label, verdict)
}

struct Bound {
    view: WebviewWindow,
    hwnd: usize,
    identity: WindowIdentity,
    baseline: usize,
    stop: Arc<AtomicBool>,
}

impl Bound {
    fn verify(&self) -> Result<(), &'static str> {
        if self.stop.load(Ordering::Acquire)
            || self.baseline == 0
            || ui::foreground() != self.baseline
            || ui::owned_identity(self.hwnd) != Some(self.identity)
            || !ui::is_visible(self.hwnd)
        {
            return Err("hosted_scope_changed");
        }
        Ok(())
    }

    fn sample(&self, overall: Instant) -> Result<Option<Page>, &'static str> {
        self.verify()?;
        let deadline = overall.min(Instant::now() + Duration::from_millis(400));
        let (send, reply) = channel();
        let hwnd = self.hwnd;
        let identity = self.identity;
        let baseline = self.baseline;
        let stop = self.stop.clone();
        self.view
            .with_webview(move |platform| unsafe {
                if Instant::now() >= deadline
                    || stop.load(Ordering::Acquire)
                    || ui::owned_identity(hwnd) != Some(identity)
                    || ui::foreground() != baseline
                {
                    return;
                }
                let Ok(core) = platform.controller().CoreWebView2() else {
                    return;
                };
                let completed =
                    ExecuteScriptCompletedHandler::create(Box::new(move |status, json| {
                        let result = status
                            .ok()
                            .and_then(|()| serde_json::from_str::<Option<Reply>>(&json).ok());
                        let _ = send.send(result);
                        Ok(())
                    }));
                let script: Vec<u16> = SAMPLE_SCRIPT.encode_utf16().chain(Some(0)).collect();
                let _ = core.ExecuteScript(PCWSTR(script.as_ptr()), &completed);
            })
            .map_err(|_| "hosted_script_dispatch")?;
        let duration = deadline
            .checked_duration_since(Instant::now())
            .ok_or("hosted_sample_expired")?;
        let result = match reply.recv_timeout(duration) {
            Ok(Some(result)) => result,
            Err(RecvTimeoutError::Timeout) => return Err("hosted_sample_timeout"),
            _ => return Err("hosted_sample_decode"),
        };
        self.verify()?;
        if Instant::now() >= deadline {
            return Err("hosted_sample_expired");
        }
        match result {
            Some(Reply::Measured(page)) => Ok(Some(page)),
            Some(Reply::Incomplete(reason)) if reason == "incomplete" => {
                Err("hosted_page_incomplete")
            }
            Some(Reply::Incomplete(_)) => Err("hosted_sample_unexpected"),
            None => Ok(None),
        }
    }

    fn observe(
        &self,
        scene: Scene,
        evidence: &mut Option<GeometryEvidence>,
    ) -> Result<(Page, bool, i32), &'static str> {
        let deadline = Instant::now() + Duration::from_secs(18);
        let page = loop {
            if Instant::now() >= deadline {
                return Err("hosted_page_timeout");
            }
            if let Some(page) = self.sample(deadline)? {
                break page;
            }
            std::thread::sleep(Duration::from_millis(25));
        };
        let size = self.view.inner_size().ok();
        let scale = self.view.scale_factor().ok();
        let outer = self
            .view
            .outer_size()
            .ok()
            .map(|size| [size.width, size.height]);
        *evidence = Some(GeometryEvidence::capture(
            scene,
            &page,
            size.map(|size| [size.width, size.height]),
            outer,
            scale,
        ));
        let size = size.ok_or("hosted_geometry_client_size_read")?;
        let scale = scale.ok_or("hosted_geometry_system_scale_read")?;
        self.verify()?;
        geometry_gate(scene, [size.width, size.height], scale, &page)?;
        self.verify()?;
        let top_left = self
            .view
            .inner_position()
            .map_err(|_| "hosted_geometry_client_origin_read")?;
        let hit = page.button_point.is_some_and(|point| {
            let [x, y] = point.map(|position| (position * page.dpr).floor() as i32);
            (0..size.width as i32).contains(&x)
                && (0..size.height as i32).contains(&y)
                && hit_owned_window(self.hwnd, top_left.x + x, top_left.y + y)
        });
        self.verify()?;
        Ok((page, hit, (scale * 96.0).round() as i32))
    }
}

fn set_view_scale(view: &WebviewWindow, value: f64) -> Result<(), &'static str> {
    let (send, reply) = channel();
    view.with_webview(move |platform| {
        let result = (|| unsafe {
            let controller = platform.controller();
            let version = controller.cast::<ICoreWebView2Controller3>()?;
            version.SetBoundsMode(COREWEBVIEW2_BOUNDS_MODE_USE_RAW_PIXELS)?;
            version.SetShouldDetectMonitorScaleChanges(false)?;
            version.SetRasterizationScale(value)?;
            controller.SetZoomFactor(1.0)?;
            let mut scale = 0.0;
            version.RasterizationScale(&mut scale)?;
            Ok::<_, windows_core::Error>(scale == value)
        })();
        let _ = send.send(result);
    })
    .map_err(|_| "hosted_webview_scale_dispatch")?;
    if !matches!(reply.try_recv(), Ok(Ok(true))) {
        return Err("hosted_webview_scale_unverified");
    }
    Ok(())
}

fn open_view(
    app: &tauri::App,
    data: std::path::PathBuf,
    scene: Scene,
    scale: f64,
    stop: Arc<AtomicBool>,
) -> Result<Bound, &'static str> {
    let baseline = ui::foreground();
    if baseline == 0 {
        return Err("hosted_desktop_not_interactive");
    }
    let [width, height] = scene.physical.map(|physical| f64::from(physical) / scale);
    let script = format!("globalThis.__awmHostedMode = {:?};", scene.mode);
    let view = WebviewWindowBuilder::new(app, LABELS[0], WebviewUrl::App("index.html".into()))
        .title("AdaptiveWM hosted geometry fixture")
        .decorations(false)
        .resizable(false)
        .focusable(false)
        .focused(false)
        .skip_taskbar(true)
        .always_on_top(true)
        .visible(true)
        .center()
        .inner_size(width, height)
        .data_directory(data)
        .disable_drag_drop_handler()
        .devtools(false)
        .on_navigation(|url| {
            matches!(
                (url.scheme(), url.host_str()),
                ("http" | "https", Some("tauri.localhost")) | ("tauri", Some("localhost"))
            ) && matches!(url.path(), "/" | "/index.html")
        })
        .initialization_script(script)
        .build()
        .map_err(|_| "hosted_webview_create")?;
    let hwnd = view.hwnd().map_err(|_| "hosted_hwnd")?.0 as usize;
    let identity = ui::owned_identity(hwnd).ok_or("hosted_window_identity")?;
    let bound = Bound {
        view,
        hwnd,
        identity,
        baseline,
        stop,
    };
    bound.verify()?;
    set_view_scale(&bound.view, scene.webview_scale)?;
    bound.verify()?;
    Ok(bound)
}

fn execute(scene: Scene) -> Result<i32, &'static str> {
    if !hosted_env() {
        return Err("hosted_environment_required");
    }
    preflight()?;
    if !wm_win::dpi::ensure_and_verify_pm_v2()
        .actual_level
        .is_pm_v2()
    {
        return Err("hosted_pm_v2_unverified");
    }
    let primary = wm_win::monitor::primary_monitor_info().map_err(|_| "hosted_system_dpi")?;
    let scale = f64::from(primary.dpi.ok_or("hosted_system_dpi")?) / 96.0;
    let nonce = std::env::var("AWM_266_SCENE_NONCE").map_err(|_| "hosted_nonce_missing")?;
    if nonce.len() != 32 || !nonce.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err("hosted_nonce_invalid");
    }
    let directory = format!(
        "AdaptiveWM-auto-fit-toast-check-{}-{nonce}",
        std::process::id()
    );
    let root = OwnedRoot::create(&directory)?;
    let data = root.path().join("webview");
    let userdata = data.clone();
    std::env::set_var("LOCALAPPDATA", root.path().join("local"));
    std::env::set_var("WEBVIEW2_USER_DATA_FOLDER", &data);

    let (phase_tx, phase_rx) = channel();
    let (report_tx, report_rx) = channel();
    let stop = Arc::new(AtomicBool::new(false));
    let phase_stop = stop.clone();
    let app = tauri::Builder::default()
        .setup(move |app| {
            let bound = open_view(app, userdata, scene, scale, phase_stop);
            let app_handle = app.handle().clone();
            std::thread::spawn(move || {
                let mut evidence = None;
                let result = bound
                    .and_then(|bound| bound.observe(scene, &mut evidence))
                    .map(|(page, native, dpi)| {
                        let (observation, verdict) = classify(scene, &page, native);
                        (page, native, dpi, observation, verdict)
                    });
                let phase = result
                    .as_ref()
                    .map_or(run_verdict::PHASE_UNVERIFIED, |result| result.4);
                let _ = report_tx.send((result, evidence));
                let _ = phase_tx.send(phase);
                retirement::request_retirement(&app_handle);
            });
            Ok(())
        })
        .build(embedded_context())
        .map_err(|_| "hosted_app_build")?;
    let code = retirement::run(app, data, LABELS, phase_rx, stop);
    if code == retirement::EMPTY_INVENTORY_EARLY_FAILURE
        && root.webview_profile_empty().unwrap_or(false)
    {
        root.finish()?;
        return Err("hosted_no_view");
    }
    if !matches!(
        code,
        run_verdict::PASS | run_verdict::FAIL | run_verdict::PHASE_UNVERIFIED
    ) {
        return Err("hosted_retirement_unverified");
    }
    root.finish()?;
    let (result, evidence) = report_rx.try_recv().map_err(|_| "hosted_report_missing")?;
    let (page, native, dpi, observation, verdict) = match result {
        Ok(report) => report,
        Err(reason)
            if code == run_verdict::PHASE_UNVERIFIED && reason.starts_with("hosted_geometry_") =>
        {
            println!(
                "AWM266_RECEIPT {}",
                serde_json::json!({
                    "scene": scene.name, "observation": "geometry_unverified", "geometryReason": reason, "geometryEvidence": evidence,
                    "sceneExitCode": run_verdict::UNVERIFIED,
                    "cleanup": { "nonce": nonce, "browserExitConfirmed": true, "rootRemoved": true },
                })
            );
            return Ok(run_verdict::UNVERIFIED);
        }
        Err(reason) => return Err(reason),
    };
    if code != verdict {
        return Err("hosted_cancelled_during_retirement");
    }
    println!(
        "AWM266_RECEIPT {}",
        serde_json::json!({
            "scene": scene.name, "systemDpi": dpi, "webviewScale": scene.webview_scale,
            "clientPhysical": scene.physical, "observation": observation, "page": page, "geometryEvidence": evidence,
            "nativeButtonHit": native, "motionEvidence": page.motion_evidence(), "sceneExitCode": run_verdict::after_cleanup(verdict),
            "cleanup": { "nonce": nonce, "browserExitConfirmed": true, "rootRemoved": true },
        })
    );
    Ok(run_verdict::after_cleanup(verdict))
}

pub(super) fn run(name: &str) -> i32 {
    let result = SCENES
        .iter()
        .find(|scene| scene.name == name)
        .ok_or("hosted_scene_invalid")
        .and_then(|scene| execute(*scene));
    result.unwrap_or_else(|code| {
        eprintln!("UNVERIFIED code={code}");
        run_verdict::UNVERIFIED
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pair() -> Page {
        Page {
            viewport_trace: Vec::new(),
            viewport: [320.0, 120.0],
            dpr: 1.0,
            card_rects: vec![[0.0, 20.0, 320.0, 45.0], [0.0, 49.0, 320.0, 85.0]],
            slots: vec![[0, 1], [1, 2]],
            natural_height: Some(65),
            stable: true,
            animation_seen: true,
            reduced_motion: false,
            motion_styles_disabled: false,
            reported_height: Some(65),
            report_current: true,
            identity_matched: true,
            pending_height: false,
            pending_revision: false,
            complete: true,
            separated: true,
            ancestor_clipped: false,
            dom_button_hit: true,
            button_point: Some([290.0, 65.0]),
            armed: true,
            revision_rejected: true,
            revision_synced: true,
        }
    }

    #[test]
    fn the_size_and_dpr_are_mandatory_even_for_a_negative() {
        let scene = SCENES[6];
        let mut page = pair();
        assert!(page.plausible(scene));
        page.dpr = 1.5;
        assert!(!page.plausible(scene));
        page.dpr = 1.0;
        page.viewport[1] = 118.0;
        assert!(!page.plausible(scene));
    }

    #[test]
    fn controls_reject_missing_native_hit_or_missing_negative() {
        let mut page = pair();
        assert_eq!(classify(SCENES[5], &page, true), ("control_matched", 0));
        assert_eq!(classify(SCENES[5], &page, false), ("control_mismatch", 1));
        assert_eq!(classify(SCENES[6], &page, true), ("control_mismatch", 1));
        page.ancestor_clipped = true;
        page.complete = false;
        page.armed = false;
        assert_eq!(classify(SCENES[6], &page, true), ("expected_reject", 0));
    }

    #[test]
    fn revision_control_requires_both_pre_and_post_delivery() {
        let mut page = pair();
        assert_eq!(classify(SCENES[7], &page, true), ("control_matched", 0));
        page.revision_rejected = false;
        assert_eq!(classify(SCENES[7], &page, true), ("control_mismatch", 1));
    }

    #[test]
    fn control_requires_observed_normal_motion_or_verified_reduced_styles() {
        let mut page = pair();
        page.animation_seen = false;
        assert_eq!(classify(SCENES[5], &page, true).0, "animation_unverified");
        page.reduced_motion = true;
        assert_eq!(classify(SCENES[5], &page, true).0, "animation_unverified");
        page.motion_styles_disabled = true;
        assert_eq!(classify(SCENES[5], &page, true), ("control_matched", 0));
        assert_eq!(classify(SCENES[5], &page, false).0, "control_mismatch");
        page.animation_seen = true;
        assert_eq!(classify(SCENES[5], &page, true).0, "animation_unverified");
    }

    #[test]
    fn all_eight_scenarios_preserve_their_expectations_in_either_motion_mode() {
        let expected = [
            "single_fits",
            "pair_ready",
            "single_fits",
            "pair_ready",
            "pair_ready",
            "control_matched",
            "expected_reject",
            "control_matched",
        ];
        for reduced in [false, true] {
            for (scene, expected) in SCENES.into_iter().zip(expected) {
                let mut page = pair();
                page.animation_seen = !reduced;
                page.reduced_motion = reduced;
                page.motion_styles_disabled = reduced;
                if scene.mode == "clip" {
                    page.armed = false;
                    page.complete = false;
                    page.ancestor_clipped = true;
                } else if scene.mode == "single" {
                    page.slots.clear();
                    page.armed = false;
                }
                assert_eq!(
                    classify(scene, &page, true),
                    (expected, 0),
                    "{}",
                    scene.name
                );
            }
        }
    }

    #[test]
    fn exact_106_gate_keeps_all_checks_and_separates_rejection_reasons() {
        let scene = SCENES[4];
        let mut page = pair();
        page.dpr = 1.5;
        page.viewport = [320.0, 106.0 / 1.5];
        page.natural_height = Some(70);
        page.reported_height = Some(70);
        assert_eq!(geometry_gate(scene, [480, 106], 1.0, &page), Ok(()));
        assert_eq!(
            geometry_gate(scene, [480, 105], 1.0, &page),
            Err("hosted_geometry_client_size")
        );
        assert_eq!(
            geometry_gate(scene, [480, 106], f64::NAN, &page),
            Err("hosted_geometry_system_scale")
        );
        page.viewport[1] = 70.0;
        assert_eq!(page.geometry_issue(scene), None);
        page.viewport[1] = 69.0;
        assert_eq!(page.geometry_issue(scene), Some("hosted_geometry_viewport"));
        page.viewport[1] = 106.0 / 1.5;
        page.natural_height = Some(71);
        assert_eq!(
            page.geometry_issue(scene),
            Some("hosted_geometry_height_mismatch")
        );
        page.reported_height = Some(71);
        page.report_current = false;
        assert_eq!(
            page.geometry_issue(scene),
            Some("hosted_geometry_report_stale")
        );
        page.report_current = true;
        page.stable = false;
        assert_eq!(page.geometry_issue(scene), Some("hosted_geometry_unstable"));
    }
}
