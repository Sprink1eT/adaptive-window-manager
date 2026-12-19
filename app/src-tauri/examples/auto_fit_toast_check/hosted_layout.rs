//! 托管虚拟机专用。本模块不启动产品运行时，也不发送输入。
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, RecvTimeoutError};
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use tauri::{PhysicalSize, WebviewUrl, WebviewWindow, WebviewWindowBuilder};
use webview2_com::ExecuteScriptCompletedHandler;
use webview2_com::Microsoft::Web::WebView2::Win32::{
    ICoreWebView2Controller, ICoreWebView2Controller3, COREWEBVIEW2_BOUNDS_MODE_USE_RAW_PIXELS,
};
use windows::Win32::Foundation::{BOOL, HWND, POINT};
use windows_core::{Interface, PCWSTR};
use wm_core::frame_geometry::Rect;
use wm_win::window_snapshot::WindowIdentity;

use super::{
    embedded_context, fixture_cleanup::OwnedRoot, retirement, run_verdict, stack_gate, ui,
};

const LABELS: &[&str] = &["hosted-stack-layout"];
const BRANCH: &str = "refs/heads/test/266-hosted-stack-fdf7aa5-native";
const PREPARE_SCRIPT: &str = "globalThis.__awmPrepareHostedLayout?.() === true ? (globalThis.__awmHostedLayoutResult ?? globalThis.__awmHostedNaturalHeight ?? null) : null";
const TOAST_WIDTH: f64 = 320.0;
const PREPARE_HEIGHT: f64 = 256.0;

fn sample_script(client: Rect, scale: f64) -> String {
    format!(
        "globalThis.__awmStartHostedLayout?.([{},{},{}]) === true ? (globalThis.__awmHostedLayoutResult ?? null) : null",
        client.width, client.height, scale,
    )
}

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
}

const SCENES: [Scene; 3] = [
    Scene {
        name: "pair-native",
        mode: "pair",
    },
    Scene {
        name: "revision-native",
        mode: "revision",
    },
    Scene {
        name: "clip-native",
        mode: "clip",
    },
];

#[derive(Clone, Copy)]
struct Geometry {
    physical: [u32; 2],
    scale: f64,
}

fn natural_geometry(logical_height: u32, scale: f64) -> Option<Geometry> {
    if !(1..=256).contains(&logical_height) || !(1.0..=4.0).contains(&scale) {
        return None;
    }
    // 与生产普通显示器上的宽度与自然高换算同口径。这里用自有 WebView 替身宿主。
    Some(Geometry {
        physical: [
            (TOAST_WIDTH * scale).round() as u32,
            (f64::from(logical_height) * scale).ceil() as u32,
        ],
        scale,
    })
}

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
    if !has("__awmPrepareHostedLayout")
        || !has("__awmStartHostedLayout")
        || !has("__awmHostedLayoutResult")
        || !has(super::stack_layout::ASSET_MARKER)
    {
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
        geometry: Geometry,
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
        let delta = delta_from(geometry.physical);
        Self {
            requested: geometry.physical,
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
    Measured(Box<Page>),
    NaturalHeight(u32),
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

    fn geometry_issue(&self, geometry: Geometry) -> Option<&'static str> {
        let bounded = |value: &f64| (-1000.0..=2000.0).contains(value);
        if self.dpr != geometry.scale {
            Some("hosted_geometry_dpr")
        } else if !self
            .viewport
            .iter()
            .zip(geometry.physical)
            .all(|(logical, physical)| {
                *logical > 0.0 && (logical * self.dpr - f64::from(physical)).abs() <= 1.0
            })
        {
            Some("hosted_geometry_viewport")
        } else if self.card_rects.len() != 2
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
}

fn geometry_gate(
    geometry: Geometry,
    client: [u32; 2],
    system_scale: f64,
    planned_height: u32,
    page: &Page,
) -> Result<(), &'static str> {
    if client != geometry.physical {
        Err("hosted_geometry_client_size")
    } else if system_scale != geometry.scale {
        Err("hosted_geometry_system_scale")
    } else if page.natural_height != Some(planned_height) {
        Err("hosted_geometry_natural_height_changed")
    } else {
        page.geometry_issue(geometry).map_or(Ok(()), Err)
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
    let Some(sample) = comparison else {
        return ("control_mismatch", run_verdict::FAIL);
    };
    let ready = page.identity_matched
        && page.armed
        && !page.ancestor_clipped
        && stack_gate::decide_layout(Some(sample), 1, 1) == stack_gate::LayoutDecision::Ready;
    let expected_clip = page.identity_matched
        && page.separated
        && page.ancestor_clipped
        && !page.armed
        && !page.complete
        && !page.pending_revision
        && !page.pending_height
        && page.stable
        && stack_gate::layout_failure(sample, 1, 1) == Some("stack_layout_clipped");
    let passed = match scene.mode {
        "pair" if ready => "pair_ready",
        "revision" if ready && page.revision_rejected && page.revision_synced => "revision_ready",
        "clip" if expected_clip => "expected_reject",
        _ => return ("control_mismatch", run_verdict::FAIL),
    };
    if page.motion_evidence() == "normal_unverified" {
        return ("animation_unverified", run_verdict::PHASE_UNVERIFIED);
    }
    (passed, run_verdict::PASS)
}

fn rasterization_scale(
    controller: &ICoreWebView2Controller,
    hwnd: usize,
    client: Rect,
) -> Option<f64> {
    let version = controller.cast::<ICoreWebView2Controller3>().ok()?;
    let mut parent = Default::default();
    let mut mode = Default::default();
    let mut bounds = Default::default();
    let mut zoom = 0.0;
    let mut scale = 0.0;
    unsafe {
        controller.ParentWindow(&mut parent).ok()?;
        version.BoundsMode(&mut mode).ok()?;
        controller.Bounds(&mut bounds).ok()?;
        controller.ZoomFactor(&mut zoom).ok()?;
        version.RasterizationScale(&mut scale).ok()?;
    }
    let parent = HWND(parent.0);
    let own = HWND(hwnd as *mut _);
    let owned_parent = parent == own || unsafe { IsChild(own, parent) }.as_bool();
    (owned_parent
        && super::stack_draw::client_rect(parent.0 as usize) == Some(client)
        && mode == COREWEBVIEW2_BOUNDS_MODE_USE_RAW_PIXELS
        && zoom == 1.0
        && scale.is_finite()
        && scale > 0.0
        && (bounds.left, bounds.top, bounds.right, bounds.bottom)
            == (0, 0, client.width, client.height))
        .then_some(scale)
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

    fn sample(
        &self,
        overall: Instant,
        client: Rect,
        expected_scale: f64,
        prepare: bool,
        resizing: bool,
    ) -> Result<Option<Reply>, &'static str> {
        self.verify()?;
        let deadline = overall.min(Instant::now() + Duration::from_millis(400));
        let (send, reply) = channel();
        let hwnd = self.hwnd;
        let identity = self.identity;
        let baseline = self.baseline;
        let stop = self.stop.clone();
        if super::stack_draw::client_rect(hwnd) != Some(client) {
            return Err("hosted_geometry_client_changed");
        }
        self.view
            .with_webview(move |platform| unsafe {
                if Instant::now() >= deadline
                    || stop.load(Ordering::Acquire)
                    || ui::owned_identity(hwnd) != Some(identity)
                    || ui::foreground() != baseline
                {
                    return;
                }
                if super::stack_draw::client_rect(hwnd) != Some(client) {
                    return;
                }
                let controller = platform.controller();
                let Some(scale) = rasterization_scale(&controller, hwnd, client) else {
                    // Only the one explicit resize may leave the controller one frame behind.
                    if resizing {
                        let _ = send.send(Some(None));
                    }
                    return;
                };
                if scale != expected_scale {
                    return;
                }
                let Ok(core) = controller.CoreWebView2() else {
                    return;
                };
                let completed =
                    ExecuteScriptCompletedHandler::create(Box::new(move |status, json| {
                        let live = Instant::now() < deadline
                            && !stop.load(Ordering::Acquire)
                            && ui::owned_identity(hwnd) == Some(identity)
                            && ui::foreground() == baseline
                            && super::stack_draw::client_rect(hwnd) == Some(client)
                            && rasterization_scale(&controller, hwnd, client) == Some(scale);
                        let result = status
                            .ok()
                            .filter(|()| live)
                            .and_then(|()| serde_json::from_str::<Option<Reply>>(&json).ok());
                        let _ = send.send(result);
                        Ok(())
                    }));
                let script = if prepare {
                    PREPARE_SCRIPT.to_owned()
                } else {
                    sample_script(client, scale)
                };
                let script: Vec<u16> = script.encode_utf16().chain(Some(0)).collect();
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
        if super::stack_draw::client_rect(hwnd) != Some(client) {
            return Err("hosted_geometry_client_changed");
        }
        if Instant::now() >= deadline {
            return Err("hosted_sample_expired");
        }
        match result {
            Some(Reply::Incomplete(reason)) if reason == "incomplete" => {
                Err("hosted_page_incomplete")
            }
            Some(Reply::Incomplete(_)) => Err("hosted_sample_unexpected"),
            other => Ok(other),
        }
    }

    fn resize_once(&self, height: u32, deadline: Instant) -> Result<(), &'static str> {
        let hwnd = self.hwnd;
        let identity = self.identity;
        let baseline = self.baseline;
        let stop = self.stop.clone();
        let view = self.view.clone();
        let (send, reply) = channel();
        self.view
            .run_on_main_thread(move || {
                let live = Instant::now() < deadline
                    && !stop.load(Ordering::Acquire)
                    && ui::owned_identity(hwnd) == Some(identity)
                    && ui::foreground() == baseline
                    && ui::is_visible(hwnd);
                let result = if live {
                    view.inner_size()
                        .map_err(|_| "hosted_geometry_client_size_read")
                        .and_then(|size| {
                            view.set_size(PhysicalSize::new(size.width, height))
                                .map_err(|_| "hosted_geometry_resize")
                        })
                } else {
                    Err("hosted_scope_changed")
                };
                let _ = send.send(result);
            })
            .map_err(|_| "hosted_geometry_resize")?;
        let remaining = deadline
            .checked_duration_since(Instant::now())
            .ok_or("hosted_sample_expired")?;
        reply
            .recv_timeout(remaining)
            .map_err(|_| "hosted_geometry_resize")?
    }

    fn observe(
        &self,
        expected_scale: f64,
        evidence: &mut Option<GeometryEvidence>,
    ) -> Result<(Page, bool, i32, Geometry), &'static str> {
        let deadline = Instant::now() + Duration::from_secs(18);
        self.verify()?;
        let read_client =
            || super::stack_draw::client_rect(self.hwnd).ok_or("hosted_geometry_client_size_read");
        let initial = read_client()?;
        let logical_height = loop {
            if Instant::now() >= deadline {
                return Err("hosted_page_timeout");
            }
            match self.sample(deadline, initial, expected_scale, true, false)? {
                Some(Reply::NaturalHeight(height)) => break height,
                None => std::thread::sleep(Duration::from_millis(25)),
                _ => return Err("hosted_sample_unexpected"),
            }
        };
        let geometry = natural_geometry(logical_height, expected_scale)
            .ok_or("hosted_geometry_natural_height")?;
        if initial.width != geometry.physical[0] as i32 {
            return Err("hosted_geometry_client_size");
        }
        let wanted = Rect {
            height: geometry.physical[1] as i32,
            ..initial
        };
        let resize_end = deadline.min(Instant::now() + Duration::from_secs(2));
        self.resize_once(geometry.physical[1], resize_end)?;
        // 等待唯一一次尺寸变更的原生回读。布防前参数仍未传给页面。
        while Instant::now() < resize_end {
            self.verify()?;
            let observed = read_client()?;
            if observed == wanted {
                break;
            }
            if observed != initial {
                return Err("hosted_geometry_client_changed");
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        if Instant::now() >= resize_end {
            return Err("hosted_geometry_resize");
        }
        let page = loop {
            if Instant::now() >= deadline {
                return Err("hosted_page_timeout");
            }
            match self.sample(
                deadline,
                wanted,
                expected_scale,
                false,
                Instant::now() < resize_end,
            )? {
                Some(Reply::Measured(page)) => break *page,
                None => std::thread::sleep(Duration::from_millis(25)),
                _ => return Err("hosted_sample_unexpected"),
            }
        };
        let size = self.view.inner_size().ok();
        let scale = self.view.scale_factor().ok();
        let outer = self
            .view
            .outer_size()
            .ok()
            .map(|size| [size.width, size.height]);
        *evidence = Some(GeometryEvidence::capture(
            geometry,
            &page,
            Some([wanted.width as u32, wanted.height as u32]),
            outer,
            scale,
        ));
        let size = size.ok_or("hosted_geometry_client_size_read")?;
        let scale = scale.ok_or("hosted_geometry_system_scale_read")?;
        self.verify()?;
        geometry_gate(
            geometry,
            [size.width, size.height],
            scale,
            logical_height,
            &page,
        )?;
        if read_client()? != wanted {
            return Err("hosted_geometry_client_changed");
        }
        let raw = HWND(self.hwnd as *mut _);
        let dpi = wm_win::monitor::window_monitor_info(raw, &self.identity)
            .ok()
            .and_then(|monitor| monitor.dpi)
            .ok_or("hosted_geometry_system_scale_read")?;
        if f64::from(dpi) / 96.0 != scale {
            return Err("hosted_geometry_system_scale");
        }
        let hit = page.button_point.is_some_and(|point| {
            let [x, y] = point.map(|position| (position * page.dpr).floor() as i32);
            (0..wanted.width).contains(&x)
                && (0..wanted.height).contains(&y)
                && hit_owned_window(self.hwnd, wanted.x + x, wanted.y + y)
        });
        self.verify()?;
        if read_client()? != wanted {
            return Err("hosted_geometry_client_changed");
        }
        Ok((page, hit, dpi, geometry))
    }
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
        .inner_size(TOAST_WIDTH, PREPARE_HEIGHT)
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
    if bound.view.scale_factor().ok() != Some(scale) {
        return Err("hosted_geometry_system_scale");
    }
    Ok(bound)
}

struct Classified {
    page: Page,
    native: bool,
    dpi: i32,
    geometry: Geometry,
    observation: &'static str,
    verdict: i32,
}

fn measured_receipt(
    scene: Scene,
    result: Classified,
    evidence: Option<GeometryEvidence>,
    nonce: &str,
) -> serde_json::Value {
    serde_json::json!({
        "scene": scene.name, "systemDpi": result.dpi, "webviewScale": result.geometry.scale,
        "clientPhysical": result.geometry.physical, "observation": result.observation,
        "page": result.page, "geometryEvidence": evidence,
        "nativeButtonHit": result.native, "motionEvidence": result.page.motion_evidence(),
        "sceneExitCode": run_verdict::after_cleanup(result.verdict),
        "cleanup": { "nonce": nonce, "browserExitConfirmed": true, "rootRemoved": true },
    })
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
    if !(1.0..=4.0).contains(&scale) {
        return Err("hosted_geometry_system_scale");
    }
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
                    .and_then(|bound| bound.observe(scale, &mut evidence))
                    .map(|(page, native, dpi, geometry)| {
                        let (observation, verdict) = classify(scene, &page, native);
                        Classified {
                            page,
                            native,
                            dpi,
                            geometry,
                            observation,
                            verdict,
                        }
                    });
                let phase = result
                    .as_ref()
                    .map_or(run_verdict::PHASE_UNVERIFIED, |result| result.verdict);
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
    let result = match result {
        Ok(report) => report,
        Err(reason) if code == run_verdict::PHASE_UNVERIFIED => {
            println!(
                "AWM266_RECEIPT {}",
                serde_json::json!({
                    "scene": scene.name,
                    "observation": "scene_unverified",
                    "reason": reason,
                    "geometryEvidence": evidence,
                    "sceneExitCode": run_verdict::UNVERIFIED,
                    "cleanup": { "nonce": nonce, "browserExitConfirmed": true, "rootRemoved": true },
                })
            );
            return Ok(run_verdict::UNVERIFIED);
        }
        Err(reason) => return Err(reason),
    };
    if code != result.verdict {
        return Err("hosted_cancelled_during_retirement");
    }
    println!(
        "AWM266_RECEIPT {}",
        measured_receipt(scene, result, evidence, &nonce)
    );
    Ok(run_verdict::after_cleanup(code))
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
#[path = "hosted_layout_tests.rs"]
mod tests;
