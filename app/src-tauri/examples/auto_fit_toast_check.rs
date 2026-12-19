//! #170 Phase 2 隔离验收示例（执行者只编译不运行，主管真机运行）：
//! 驱动真实生产运行时与 Tauri 双窗（main + auto-fit-toast），仅操作本进程自建窗
//! 与隔离临时库，分三阶段机械核对：
//! A 不抢焦点：焦点基线窗保持前台时完成适配签提示，提示显隐全程不夺前台。
//! B 双窗隔离：提示窗可见且非前台；提示快照序列化零 windowId/reasonCode 泄露；
//!   绑定撤销只撤绑定组并恢复原位。
//! C 失败开主窗：销毁靶窗后绑定撤销转常驻失败提示，经最小意图打开并聚焦主窗，
//!   放弃后提示收尾 closed。
//!
//! 现场前置、命令和证据范围见 auto_fit_toast_check/README.md。
#![cfg_attr(not(windows), allow(dead_code))]

#[cfg(windows)]
use std::sync::atomic::{AtomicBool, Ordering};
#[cfg(windows)]
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError};
#[cfg(windows)]
use std::sync::Arc;
#[cfg(windows)]
use std::time::{Duration, Instant};

#[cfg(windows)]
use adaptive_wm::ipc;
#[cfg(windows)]
use adaptive_wm::runtime::auto_fit::AutoFitAuditRecord;
#[cfg(windows)]
use adaptive_wm::runtime::production::create_acceptance_runtime;
#[cfg(windows)]
use adaptive_wm::runtime::ProductionRuntime;
#[cfg(windows)]
use tauri::Manager;
#[cfg(windows)]
use wm_core::frame_geometry::Rect;
#[cfg(windows)]
use wm_win::window_actions::snapshot_for_identity;
#[cfg(windows)]
use wm_win::window_observation::ObservationEvent;
#[cfg(windows)]
use wm_win::window_snapshot::{WindowFrame, WindowIdentity, WindowSnapshot};

#[cfg(windows)]
#[path = "auto_fit_toast_check/failed_card.rs"]
mod failed_card;
#[cfg(windows)]
#[path = "auto_fit_toast_check/failed_rules.rs"]
mod failed_rules;
#[cfg(windows)]
#[path = "auto_fit_toast_check/fixture_cleanup.rs"]
mod fixture_cleanup;
#[cfg(windows)]
#[path = "auto_fit_toast_check/hosted_layout.rs"]
mod hosted_layout;
#[cfg(windows)]
#[path = "auto_fit_toast_check/phases.rs"]
mod phases;
#[cfg(windows)]
#[path = "auto_fit_toast_check/preflight_rules.rs"]
mod preflight_rules;
#[cfg(windows)]
#[path = "auto_fit_toast_check/receipt.rs"]
mod receipt;
#[cfg(windows)]
#[path = "auto_fit_toast_check/receipt_pair.rs"]
mod receipt_pair;
#[cfg(windows)]
#[path = "auto_fit_toast_check/retirement.rs"]
mod retirement;
#[cfg(windows)]
#[path = "auto_fit_toast_check/retirement_rules.rs"]
mod retirement_rules;
#[cfg(windows)]
#[path = "auto_fit_toast_check/run_verdict.rs"]
mod run_verdict;
#[cfg(windows)]
#[path = "auto_fit_toast_check/scene_dpi.rs"]
mod scene_dpi;
#[cfg(windows)]
#[path = "auto_fit_toast_check/stack.rs"]
mod stack;
#[cfg(windows)]
#[path = "auto_fit_toast_check/stack_draw.rs"]
mod stack_draw;
#[cfg(windows)]
#[path = "auto_fit_toast_check/stack_focus.rs"]
mod stack_focus;
#[cfg(windows)]
#[path = "auto_fit_toast_check/stack_gate.rs"]
mod stack_gate;
#[cfg(windows)]
#[path = "auto_fit_toast_check/stack_invitation.rs"]
mod stack_invitation;
#[cfg(windows)]
#[path = "auto_fit_toast_check/stack_layout.rs"]
mod stack_layout;
#[cfg(windows)]
#[path = "auto_fit_toast_check/stack_round.rs"]
mod stack_round;
#[cfg(windows)]
#[path = "auto_fit_toast_check/stack_rules.rs"]
mod stack_rules;
#[cfg(windows)]
#[path = "auto_fit_toast_check/stack_undo.rs"]
mod stack_undo;
#[cfg(windows)]
#[path = "auto_fit_toast_check/target_style.rs"]
mod target_style;
#[cfg(windows)]
#[path = "auto_fit_toast_check/ui.rs"]
mod ui;

#[cfg(windows)]
use ui::{foreground, is_visible, spawn_ui_thread, UiThread};

#[cfg(windows)]
struct Ctx {
    expected_dpi: i32,
    auxiliary_identities: Vec<WindowIdentity>,
    runtime: ProductionRuntime,
    ui: UiThread,
    events: Receiver<ObservationEvent>,
    outcomes: Receiver<AutoFitAuditRecord>,
    failures: Vec<String>,
    permit: Option<(usize, WindowIdentity, u32)>,
    preparation: Option<receipt_pair::Preparation>,
    input_observation: Option<(Instant, std::cell::Cell<(u32, u32)>)>,
    cancelled: Arc<AtomicBool>,
}

#[cfg(windows)]
impl Ctx {
    fn check(&mut self, name: &str, cond: bool, detail: &str) {
        if cond {
            println!("OBSERVED {name}：{detail}");
        } else {
            println!("FAIL {name}：{detail}");
            self.failures.push(format!("{name}:{detail}"));
        }
    }
    #[allow(clippy::too_many_arguments)]
    fn create(
        &mut self,
        ex: u32,
        class: &str,
        text: &str,
        style: u32,
        x: i32,
        y: i32,
        w: i32,
        h: i32,
    ) -> usize {
        self.ui
            .create(
                ex,
                class,
                text,
                style,
                Rect {
                    x,
                    y,
                    width: w,
                    height: h,
                },
                None,
            )
            .unwrap_or_else(|code| fail(code))
    }
    fn require_active(&self) {
        require(!self.cancelled.load(Ordering::Acquire), "exit_requested");
    }

    fn require_quiet(&self) {
        self.require_active();
        if let Some((hwnd, identity, _)) = self.permit {
            ui::verify_baseline(hwnd, identity).unwrap_or_else(|code| fail(code));
        }
        self.observe_input();
    }

    fn observe_input(&self) {
        if let Some((started, state)) = &self.input_observation {
            let (previous, count) = state.get();
            if let Some(tick) = receipt_pair::observed_input(previous, ui::last_input_tick()) {
                let count = count.saturating_add(1);
                state.set((tick, count));
                println!(
                    "OBSERVED stage=probe_input_clock elapsed_ms={} changes={count}",
                    started.elapsed().as_millis()
                );
            }
        }
    }

    fn seat(&mut self, hwnd: usize, identity: WindowIdentity) {
        let deadline = Instant::now() + Duration::from_secs(20);
        self.await_seat(hwnd, identity, deadline, false);
        let quiet_deadline = deadline.min(Instant::now() + Duration::from_secs(5));
        self.preparation = Some(receipt_pair::Preparation::new(quiet_deadline));
    }

    fn await_seat(
        &mut self,
        hwnd: usize,
        identity: WindowIdentity,
        deadline: Instant,
        retry: bool,
    ) {
        self.require_active();
        let result = self
            .ui
            .seat(hwnd, identity, deadline, retry, self.expected_dpi)
            .unwrap_or_else(|| fail("entry_arm"));
        let tick = loop {
            self.require_active();
            if retry {
                ui::verify_baseline(hwnd, identity).unwrap_or_else(|code| fail(code));
            }
            let left = deadline
                .checked_duration_since(Instant::now())
                .unwrap_or_else(|| fail("entry_click_timeout"));
            match result.recv_timeout(left.min(Duration::from_millis(25))) {
                Ok(tick) => {
                    self.require_active();
                    require(Instant::now() < deadline, "entry_click_timeout");
                    break tick.unwrap_or_else(|code| fail(code));
                }
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                    fail("entry_click_disconnected")
                }
            }
        };
        self.permit = Some((hwnd, identity, tick));
        println!("OBSERVED stage=entry_receipt click_pair=true foreground=true retry={retry} readiness_unverified=true");
    }

    fn create_business_window(
        &self,
        rect: Rect,
        permit: Option<ui::CreationPermit>,
    ) -> Result<usize, &'static str> {
        scene_dpi::primary(self.expected_dpi)?;
        self.ui.create(
            target_style::BUSINESS_EX_STYLE,
            "STATIC",
            "",
            target_style::BUSINESS_STYLE,
            rect,
            permit,
        )
    }

    fn create_first_probe(&mut self, rect: Rect, deadline: Instant) -> usize {
        loop {
            let (hwnd, identity, tick) = self
                .permit
                .unwrap_or_else(|| fail("probe_input_baseline_missing"));
            let permit = ui::ProbePermit {
                hwnd,
                identity,
                tick,
                deadline,
                cancelled: self.cancelled.clone(),
            };
            match self.wait_seed_idle(&permit).and_then(|()| {
                self.create_business_window(rect, Some(ui::CreationPermit::First(permit)))
            }) {
                Ok(probe) => {
                    // 所有业务写入均在首个探针创建之后，包括播种落库。
                    self.preparation.as_mut().unwrap().start_probe();
                    self.input_observation = Some((
                        Instant::now(),
                        std::cell::Cell::new((ui::last_input_tick().unwrap_or(tick), 0)),
                    ));
                    self.require_quiet();
                    require(
                        self.ui.prompt(hwnd, identity, ui::Prompt::Wait),
                        "entry_prompt_write",
                    );
                    println!(
                        "OBSERVED stage=seed_input quiet_satisfied=true preparation_closed=true"
                    );
                    return probe;
                }
                Err("probe_quiet_resample") => {}
                Err(code) => fail(code),
            }
        }
    }

    fn create_target(&mut self, rect: Rect) -> (usize, WindowSnapshot) {
        self.create_target_with_gate(rect, None)
    }

    fn create_target_with_gate(
        &mut self,
        rect: Rect,
        gate: Option<ui::TargetGate>,
    ) -> (usize, WindowSnapshot) {
        let preparation = self
            .preparation
            .as_ref()
            .unwrap_or_else(|| fail("probe_input_baseline_missing"));
        let hwnd = if let Some(deadline) = preparation.deadline() {
            require(gate.is_none(), "stack_entry_not_prepared");
            self.create_first_probe(rect, deadline)
        } else {
            self.require_quiet();
            self.create_business_window(rect, gate.clone().map(ui::CreationPermit::Stack))
                .unwrap_or_else(|code| fail(code))
        };
        let expected = ui::owned_identity(hwnd).unwrap_or_else(|| fail("target_hidden_identity"));
        require(!is_visible(hwnd), "target_initially_visible");
        self.require_quiet();
        let baseline = foreground();
        let original = self
            .ui
            .show_with_gate(hwnd, expected, self.expected_dpi, gate)
            .unwrap_or_else(|code| fail(code));
        let after = foreground();
        if after != baseline {
            fail(if after == hwnd {
                "target_activated"
            } else {
                "target_show_other_foreground"
            });
        }
        self.require_quiet();
        let WindowFrame::Current(frame) = original.frame else {
            fail("target_original_frame");
        };
        println!(
            "OBSERVED stage=target visible={:?} outer={:?} foreground=false",
            frame.visible, frame.outer
        );
        (hwnd, original)
    }
    fn wait_seed_idle(&self, permit: &ui::ProbePermit) -> Result<(), &'static str> {
        loop {
            if permit.ready()? {
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(25));
        }
    }

    fn known_auxiliary(&self, identity: WindowIdentity) -> bool {
        if let Some((hwnd, verified, _)) = self.permit {
            if verified == identity && ui::owned_identity(hwnd) == Some(verified) {
                return true;
            }
        }
        receipt_pair::cached_auxiliary_matches(&self.auxiliary_identities, &identity, |known| {
            snapshot_for_identity(known).is_ok()
        })
    }

    fn wait_new(&mut self, expected: WindowIdentity) -> (u64, WindowIdentity, String) {
        let deadline = Instant::now() + Duration::from_secs(15);
        let mut counts = receipt_pair::ObservationCounts::default();
        let observed = loop {
            self.require_quiet();
            let Some(left) = deadline.checked_duration_since(Instant::now()) else {
                break Err("target_observation_timeout");
            };
            let received = self
                .events
                .recv_timeout(left.min(Duration::from_millis(25)));
            if received.is_ok() && Instant::now() >= deadline {
                break Err("target_observation_timeout");
            }
            match received {
                Ok(ObservationEvent::NewWindowAppeared {
                    identity,
                    window,
                    app_key,
                    ..
                }) => {
                    self.require_quiet();
                    let known_auxiliary = identity != expected && self.known_auxiliary(identity);
                    match counts.candidate(
                        Instant::now() < deadline,
                        identity == expected,
                        known_auxiliary,
                    ) {
                        Ok(true) => break Ok((window.window_id.raw(), app_key)),
                        Ok(false) => {}
                        Err(code) => break Err(code),
                    }
                }
                Ok(ObservationEvent::Skipped { reason, .. }) => {
                    // Skipped 没有完整 HWND/PID/进程代次令牌，不把这些计数归给指定靶窗。
                    counts.note(reason.reason_code());
                }
                Ok(_) | Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                    break Err("target_observation_disconnected");
                }
            }
        };
        println!("OBSERVED stage=target_observation auxiliary_candidate={} unexpected_candidate={} unbound_permission_denied={} unbound_permission_unknown={} unbound_interaction_unknown={} unbound_unknown_origin={} unbound_duplicate={} unbound_existing={} unbound_other={}",
            counts.auxiliary_candidate, counts.unexpected_candidate,
            counts.permission_denied, counts.permission_unknown, counts.interaction_unknown,
            counts.unknown_origin, counts.duplicate_event, counts.existing_at_startup, counts.other);
        let (serial, app_key) = observed.unwrap_or_else(|code| fail(code));
        require(
            snapshot_for_identity(&expected).is_ok(),
            "target_observed_identity_changed",
        );
        (
            serial,
            expected,
            app_key
                .unwrap_or_else(|| fail("target_app_key_missing"))
                .as_str()
                .to_owned(),
        )
    }

    fn wait_outcome(&self, serial: u64) -> AutoFitAuditRecord {
        let outcome = wait_matching(
            &self.outcomes,
            serial,
            || self.require_quiet(),
            |record| Some((record.serial, record)),
        )
        .unwrap_or_else(|| fail("target_outcome_missing"));
        if !outcome.adapted && outcome.reason_code != "no_cached_geometry" {
            println!(
                "OBSERVED stage=target_adaptation reached=false typing_deferred_or_skipped={}",
                outcome.reason_code == "user_interacting_typing"
            );
        }
        outcome
    }

    fn wait_adapted(&self, serial: u64) {
        require(self.wait_outcome(serial).adapted, "target_adapt_failed");
    }
}

#[cfg(windows)]
fn fail(code: &'static str) -> ! {
    // 普通断言中止可能是阶段缺证，只有专用的效果检查能确认 FAIL。
    unverified(code)
}

#[cfg(windows)]
struct EffectFailed;

#[cfg(windows)]
fn effect_failed(code: &'static str) -> ! {
    eprintln!("FAIL code={code}");
    std::panic::resume_unwind(Box::new(EffectFailed))
}

#[cfg(windows)]
fn unverified(code: &'static str) -> ! {
    eprintln!("UNVERIFIED code={code}");
    std::panic::resume_unwind(Box::new(()))
}

#[cfg(windows)]
fn require(condition: bool, code: &'static str) {
    if !condition {
        fail(code);
    }
}

#[cfg(windows)]
fn visible_rect(identity: &WindowIdentity) -> Option<Rect> {
    snapshot_for_identity(identity)
        .ok()
        .and_then(|snap| match snap.frame {
            WindowFrame::Current(frame) => Some(frame.visible),
            WindowFrame::Minimized { .. } => None,
        })
}

#[cfg(windows)]
fn within(actual: Option<Rect>, expected: Rect) -> bool {
    actual.is_some_and(|rect| {
        wm_core::window_write::classify_readback(expected, rect)
            == wm_core::window_write::ReadbackVerdict::WithinTolerance
    })
}

#[cfg(windows)]
fn wait_matching<E, K: Eq, V>(
    events: &Receiver<E>,
    expected: K,
    check: impl Fn(),
    extract: impl Fn(E) -> Option<(K, V)>,
) -> Option<V> {
    let deadline = std::time::Instant::now() + Duration::from_secs(15);
    loop {
        // 忽略无关事件不能续期，包括通道一直有数据的情况。
        let left = deadline.checked_duration_since(std::time::Instant::now())?;
        check();
        let event = match events.recv_timeout(left.min(Duration::from_millis(25))) {
            Ok(event) => event,
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => continue,
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return None,
        };
        check();
        if let Some((key, value)) = extract(event) {
            if key == expected {
                return Some(value);
            }
        }
    }
}

#[cfg(windows)]
fn query_main<T: Send + 'static>(
    handle: &tauri::AppHandle<tauri::Wry>,
    deadline: Instant,
    check: impl Fn(),
    operation: impl FnOnce(&tauri::AppHandle<tauri::Wry>) -> T + Send + 'static,
) -> T {
    check();
    require(Instant::now() < deadline, "fixture_tauri_lookup_timeout");
    let app = handle.clone();
    let (reply, received) = channel();
    handle
        .run_on_main_thread(move || {
            let value = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| operation(&app)));
            let _ = reply.send(value.ok());
        })
        .unwrap_or_else(|_| fail("fixture_tauri_lookup_dispatch"));
    loop {
        check();
        let left = deadline
            .checked_duration_since(Instant::now())
            .unwrap_or_else(|| fail("fixture_tauri_lookup_timeout"));
        match received.recv_timeout(Duration::from_millis(25).min(left)) {
            Ok(value) => {
                check();
                require(Instant::now() < deadline, "fixture_tauri_lookup_timeout");
                return value.unwrap_or_else(|| fail("fixture_tauri_lookup_unverified"));
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => fail("fixture_tauri_lookup_disconnected"),
        }
    }
}

#[cfg(windows)]
fn primary_surface(ctx: &Ctx, handle: &tauri::AppHandle<tauri::Wry>) -> (Rect, f64) {
    query_main(
        handle,
        Instant::now() + Duration::from_secs(4),
        || ctx.require_quiet(),
        receipt::former_toast_rect,
    )
}

#[cfg(windows)]
fn finish_phases(work: impl FnOnce() -> Option<i32>, exit: impl FnOnce(i32)) {
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(work))
        .ok()
        .flatten();
    exit(result.unwrap_or(run_verdict::UNVERIFIED));
}

#[cfg(windows)]
fn run_phases(
    handle: tauri::AppHandle<tauri::Wry>,
    runtime: ProductionRuntime,
    events: Receiver<ObservationEvent>,
    outcomes: Receiver<AutoFitAuditRecord>,
    (mode, expected_dpi): (receipt::Mode, i32),
    cancelled: Arc<AtomicBool>,
    auxiliary_identities: Vec<WindowIdentity>,
) -> Option<i32> {
    let mut ctx = Ctx {
        expected_dpi,
        auxiliary_identities,
        runtime,
        ui: spawn_ui_thread(),
        events,
        outcomes,
        failures: Vec::new(),
        permit: None,
        preparation: None,
        input_observation: None,
        cancelled,
    };
    let completed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        println!("STAGE name=entry");
        let (baseline, scenario_surface) = match mode {
            receipt::Mode::Legacy => (phases::focus_baseline(&mut ctx), None),
            receipt::Mode::Stack(_) | receipt::Mode::FailedCard { .. } => {
                let surface = primary_surface(&ctx, &handle);
                (receipt::focus_baseline_at(&mut ctx, surface), Some(surface))
            }
            _ => (receipt::focus_baseline(&mut ctx, &handle), None),
        };
        println!("STAGE name=seed");
        let monitor = phases::seed(&mut ctx);
        ctx.require_quiet();
        println!("STAGE name=target");
        match mode {
            receipt::Mode::Legacy => {
                phases::adapt_and_undo(&mut ctx, &handle, baseline, &monitor);
                phases::failure_open(&mut ctx, &handle);
            }
            receipt::Mode::Stack(action) => stack::run(
                &mut ctx,
                &handle,
                baseline,
                &monitor,
                scenario_surface.unwrap_or_else(|| fail("stack_primary_surface_missing")),
                action,
            ),
            receipt::Mode::FailedCard { outside, open_main } => failed_card::run(
                &mut ctx,
                &handle,
                baseline,
                scenario_surface.unwrap_or_else(|| fail("failed_primary_surface_missing")),
                outside,
                open_main,
            ),
            _ => receipt::run(&mut ctx, &handle, baseline, mode),
        }
    }));
    let phase = if ctx.cancelled.load(Ordering::Acquire) {
        run_verdict::PHASE_UNVERIFIED
    } else {
        match completed {
            Ok(()) if ctx.failures.is_empty() => run_verdict::PASS,
            Ok(()) => run_verdict::FAIL,
            Err(payload) if payload.is::<EffectFailed>() => run_verdict::FAIL,
            Err(_) => run_verdict::PHASE_UNVERIFIED,
        }
    };
    println!("STAGE name=shutdown");
    ctx.runtime.shutdown();
    ctx.ui.stop().then_some(phase)
}

#[cfg(windows)]
fn embedded_context() -> tauri::Context<tauri::Wry> {
    tauri::generate_context!()
}

#[cfg(windows)]
fn startup_preflight(require_stack_diagnostics: bool) -> Result<(), &'static str> {
    use tauri::utils::assets::AssetKey;

    if tauri::is_dev() {
        return Err("embedded_frontend_required");
    }
    let context = embedded_context();
    let assets = context.assets();
    let keys: Vec<_> = assets.iter().map(|(key, _)| key.into_owned()).collect();
    let names: Vec<_> = keys.iter().map(String::as_str).collect();
    if require_stack_diagnostics
        && !assets.iter().any(|(key, _)| {
            key.ends_with(".js")
                && assets
                    .get(&AssetKey::from(key.as_ref()))
                    .is_some_and(|bytes| {
                        [
                            stack_layout::ASSET_MARKER,
                            stack_layout::PRESENTATION_MARKER,
                        ]
                        .iter()
                        .all(|marker| {
                            bytes
                                .windows(marker.len())
                                .any(|part| part == marker.as_bytes())
                        })
                    })
        })
    {
        return Err("stack_diagnostic_asset_required");
    }
    preflight_rules::check_build(include_str!("auto_fit_toast_check.rs"), &names, |key| {
        assets
            .get(&AssetKey::from(key))
            .map(|bytes| bytes.into_owned())
    })
}

#[cfg(windows)]
fn run(mode: Option<receipt::Mode>, expected_dpi: i32) -> i32 {
    std::panic::set_hook(Box::new(|_| eprintln!("UNVERIFIED code=unexpected_panic")));
    if let Err(code) = startup_preflight(matches!(mode, Some(receipt::Mode::Stack(_)))) {
        eprintln!("UNVERIFIED code={code}");
        return run_verdict::UNVERIFIED;
    }
    println!("OBSERVED stage=startup_preflight embedded_assets=true required_handlers=true");
    if !wm_win::dpi::ensure_and_verify_pm_v2()
        .actual_level
        .is_pm_v2()
    {
        eprintln!("UNVERIFIED code=pm_v2_unverified");
        return run_verdict::UNVERIFIED;
    }
    if mode.is_some() {
        if let Err(code) = scene_dpi::primary(expected_dpi) {
            eprintln!("UNVERIFIED code={code}");
            return run_verdict::UNVERIFIED;
        }
    }
    let root_name = format!(
        "AdaptiveWM-auto-fit-toast-check-{}-{}",
        std::process::id(),
        adaptive_wm::runtime::logging::now_ms()
    );
    let Ok(lock) = receipt::RunLock::acquire(&root_name) else {
        eprintln!("UNVERIFIED code=measurement_lock_unavailable");
        return run_verdict::UNVERIFIED;
    };
    std::thread::spawn(|| {
        std::thread::sleep(Duration::from_secs(120));
        let (message, code) = run_verdict::timeout();
        eprintln!("{message}");
        std::process::exit(code);
    });
    std::env::set_var("ADAPTIVE_WM_ENABLE_AUTO_FIT_DEV", "1");
    println!("隔离验收：仅本进程自建窗。请按本场景提示操作。");
    let root = match fixture_cleanup::OwnedRoot::create(&root_name) {
        Ok(root) => root,
        Err(code) => {
            eprintln!("UNVERIFIED code={code}");
            return run_verdict::UNVERIFIED;
        }
    };
    if root.verify_runtime_paths().is_err() {
        eprintln!("UNVERIFIED code=isolated_runtime_path_identity");
        return run_verdict::UNVERIFIED;
    }
    let local_data = root.path().join("local");
    std::env::set_var("LOCALAPPDATA", &local_data);
    let webview = root.path().join("webview");
    std::env::set_var("WEBVIEW2_USER_DATA_FOLDER", &webview);
    let mut code = match mode {
        None => std::panic::catch_unwind(|| retirement::probe(webview)).unwrap_or(2),
        Some(mode) => match create_acceptance_runtime(&local_data, Some(std::process::id())) {
            Ok(runtime) => {
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    run_app(runtime.clone(), (mode, expected_dpi), webview)
                }));
                runtime.shutdown();
                result.unwrap_or(2)
            }
            Err(_) => run_verdict::PHASE_UNVERIFIED,
        },
    };
    if code == retirement::EMPTY_INVENTORY_EARLY_FAILURE {
        let empty = root.webview_profile_empty().unwrap_or(false);
        code = retirement_rules::empty_inventory_code(run_verdict::PHASE_UNVERIFIED, true, empty);
        if code == run_verdict::PHASE_UNVERIFIED {
            println!("OBSERVED stage=webview_retirement inventory_empty=true profile_empty=true");
        }
    }
    if matches!(
        mode,
        Some(
            receipt::Mode::Outside
                | receipt::Mode::Undo
                | receipt::Mode::Stack(_)
                | receipt::Mode::FailedCard { .. }
        )
    ) {
        let log = receipt::summarize_height_log(&root);
        if code == run_verdict::PASS {
            code = log;
        }
    }
    if code == 2 {
        eprintln!("UNVERIFIED stage=cleanup code=exit_or_fixture_cleanup_unverified");
        return run_verdict::UNVERIFIED;
    }
    if let Err(code) = root.finish() {
        eprintln!("UNVERIFIED stage=cleanup code={code}");
        return run_verdict::UNVERIFIED;
    }
    if !lock.release() {
        eprintln!("UNVERIFIED stage=cleanup code=measurement_lock_cleanup");
        return run_verdict::UNVERIFIED;
    }
    println!("PASS stage=cleanup isolated_root_removed=true lock_released=true");
    if code == 0 {
        println!("PASS 已完成本次明确选择的场景，且已确认清理");
    }
    run_verdict::after_cleanup(code)
}

#[cfg(windows)]
fn run_app(
    runtime: ProductionRuntime,
    scenario: (receipt::Mode, i32),
    webview: std::path::PathBuf,
) -> i32 {
    runtime.start().expect("验收运行时应启动");
    let (etx, erx) = channel::<ObservationEvent>();
    let (otx, orx) = channel::<AutoFitAuditRecord>();
    runtime.set_auto_fit_audit_taps(
        Some(Arc::new(move |event| {
            let _ = etx.send(event.clone());
        })),
        Some(Arc::new(move |record| {
            let _ = otx.send(record.clone());
        })),
    );
    assert!(runtime.enable_auto_fit_dev(), "开发开关应经环境入口启用");
    let (result_tx, result_rx) = channel();
    let phase_runtime = runtime.clone();
    let cancelled = Arc::new(AtomicBool::new(false));
    let worker_cancel = cancelled.clone();
    let app = tauri::Builder::default()
        .manage(runtime)
        .invoke_handler(tauri::generate_handler![
            ipc::commands::ipc_handshake,
            ipc::commands::list_windows,
            ipc::commands::get_undo_state,
            ipc::commands::undo_last,
            ipc::commands::retry_undo,
            ipc::commands::abandon_undo,
            ipc::commands::list_hotkey_bindings,
            ipc::commands::set_hotkey_bindings,
            ipc::commands::get_settings,
            ipc::commands::set_settings,
            ipc::commands::get_auto_fit_state,
            ipc::commands::get_auto_fit_toast_state,
            ipc::commands::undo_auto_fit_toast,
            ipc::commands::set_auto_fit_toast_hold,
            ipc::commands::report_toast_surface_empty,
            ipc::commands::report_toast_surface_height,
            ipc::commands::open_main_for_undo,
        ])
        .setup(move |app| {
            let handle = app.handle().clone();
            phase_runtime.set_app_handle(handle.clone());
            // setup 在 Tauri 主线程。阶段线程只保留身份，不通过 Wry 等窗口句柄。
            let auxiliary_identities = [
                ipc::auto_fit::MAIN_WINDOW_LABEL,
                ipc::auto_fit::AUTO_FIT_TOAST_LABEL,
            ]
            .into_iter()
            .filter_map(|label| {
                handle
                    .get_webview_window(label)
                    .and_then(|window| window.hwnd().ok())
                    .and_then(|hwnd| ui::owned_identity(hwnd.0 as usize))
            })
            .collect();
            std::thread::Builder::new().spawn(move || {
                finish_phases(
                    || {
                        run_phases(
                            handle.clone(),
                            phase_runtime,
                            erx,
                            orx,
                            scenario,
                            worker_cancel,
                            auxiliary_identities,
                        )
                    },
                    |code| {
                        let _ = result_tx.send(code);
                        retirement::request_retirement(&handle);
                    },
                );
            })?;
            Ok(())
        })
        .build(embedded_context())
        .expect("验收 Tauri 应用应构建");
    retirement::run(
        app,
        webview,
        &[
            ipc::auto_fit::MAIN_WINDOW_LABEL,
            ipc::auto_fit::AUTO_FIT_TOAST_LABEL,
        ],
        result_rx,
        cancelled,
    )
}

#[cfg(windows)]
fn main() {
    let mut args = std::env::args().skip(1).collect::<Vec<_>>();
    let expected_dpi = scene_dpi::parse(&mut args).unwrap_or_else(|code| {
        eprintln!("UNVERIFIED code={code}");
        std::process::exit(run_verdict::UNVERIFIED);
    });
    let run = |mode| run(mode, expected_dpi);
    match args.as_slice() {
        [flag] if flag == "--hosted-layout-preflight" => {
            if let Err(code) = hosted_layout::preflight() {
                eprintln!("UNVERIFIED code={code}");
                std::process::exit(run_verdict::UNVERIFIED);
            }
            println!("AWM266_PREFLIGHT embedded_fixture=true embedded_witness=true");
        }
        [flag, scene] if flag == "--hosted-layout" => std::process::exit(hosted_layout::run(scene)),
        [flag] if flag == "--preflight" || flag == "--preflight-stack" => {
            match startup_preflight(flag == "--preflight-stack") {
                Ok(()) => println!(
                    "OBSERVED stage=startup_preflight embedded_assets=true required_handlers=true"
                ),
                Err(code) => {
                    eprintln!("UNVERIFIED code={code}");
                    std::process::exit(run_verdict::UNVERIFIED);
                }
            }
        }
        [flag] if flag == "--start-single-card" => {
            std::process::exit(run(Some(receipt::Mode::Outside)))
        }
        [flag] if flag == "--start-undo" => std::process::exit(run(Some(receipt::Mode::Undo))),
        [flag] if flag == "--start-legacy" => std::process::exit(run(Some(receipt::Mode::Legacy))),
        [flag] if flag == "--start-stack" => {
            std::process::exit(run(Some(receipt::Mode::Stack(stack::Action::Observe))))
        }
        [flag, click] if flag == "--start-stack" && click == "--allow-vacated-click" => {
            std::process::exit(run(Some(receipt::Mode::Stack(stack::Action::VacatedClick))))
        }
        [flag, click] if flag == "--start-stack" && click == "--allow-undo" => {
            std::process::exit(run(Some(receipt::Mode::Stack(stack::Action::Undo))))
        }
        [flag, options @ ..] if flag == "--start-failed-card" => {
            let outside = options
                .iter()
                .filter(|arg| *arg == "--allow-outside-click")
                .count();
            let open_main = options
                .iter()
                .filter(|arg| *arg == "--allow-open-main")
                .count();
            if outside > 1 || open_main > 1 || outside + open_main != options.len() {
                eprintln!("失败卡只接受明确指定的卡外点按和打开适窗选项");
                std::process::exit(run_verdict::UNVERIFIED);
            }
            std::process::exit(run(Some(receipt::Mode::FailedCard {
                outside: outside == 1,
                open_main: open_main == 1,
            })));
        }
        [flag] if flag == "--start-cleanup-probe" => std::process::exit(run(None)),
        [flag] if flag == "--help" => {
            println!(
                "使用场景选项时可加 --dpi=96 / --dpi=120 / --dpi=144（默认 96）。\n用法: auto_fit_toast_check --start-single-card | --start-undo | --start-legacy | --start-cleanup-probe | --start-stack [--allow-vacated-click | --allow-undo] | --start-failed-card [--allow-outside-click] [--allow-open-main]"
            );
        }
        _ => {
            eprintln!("需要另行取得开始授权，并明确指定单个 --start 场景");
            std::process::exit(run_verdict::UNVERIFIED);
        }
    }
}

#[cfg(not(windows))]
fn main() {
    eprintln!("此检查仅适用于 Windows");
    std::process::exit(2);
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn 夹具跳过非靶窗并只接受匹配身份() {
        let target = (42, 7);
        let (tx, rx) = channel();
        for event in [
            None,
            Some(((11, 7), 1)),
            Some(((42, 8), 2)),
            Some((target, 3)),
        ] {
            tx.send(event).unwrap();
        }
        drop(tx);
        assert_eq!(wait_matching(&rx, target, || {}, |event| event), Some(3));
        assert_eq!(wait_matching(&rx, target, || {}, |event| event), None);
    }
}
