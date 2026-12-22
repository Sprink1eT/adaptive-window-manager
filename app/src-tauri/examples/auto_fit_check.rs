//! #168 隔离自动验收（仅供主管理在测量锁下显式运行，执行者只编译不运行）：
//! 直接驱动真实生产运行时（含 `AppRuntime`、观察生命周期与 `UndoService`），
//! 仅以只读审计旁路（观察事件/判定结果）统计结果，不另建镜像状态机；
//! 仅观察本进程自建靶窗（`idProcess` = 本进程），隔离临时库，绝不注入输入。
//!
//! `--manual-preference` 仅在主管持有真机锁、已明确约定两次手拖时运行。
//! 模式：`--auto` 全自动机械验收（见 `phases`）；`--manual-drag` 人工拖动配合。
#![cfg_attr(not(windows), allow(dead_code))]

#[cfg(windows)]
#[path = "auto_fit_check/click_open_diag.rs"]
mod click_open_diag;
#[cfg(windows)]
#[path = "auto_fit_check/diag.rs"]
mod diag;
#[cfg(windows)]
#[path = "auto_fit_check/ffi.rs"]
mod ffi;
#[cfg(windows)]
#[path = "auto_fit_check/focus.rs"]
mod focus;
#[cfg(windows)]
#[path = "auto_fit_check/hosted.rs"]
mod hosted;
#[cfg(windows)]
#[path = "auto_fit_check/hosted_gate.rs"]
mod hosted_gate;
#[cfg(windows)]
#[path = "auto_fit_check/idle.rs"]
mod idle;
#[cfg(windows)]
#[path = "auto_fit_check/manual.rs"]
mod manual;
#[cfg(windows)]
#[path = "auto_fit_check/phases.rs"]
mod phases;
#[cfg(windows)]
#[path = "auto_fit_check/preference.rs"]
mod preference;
#[cfg(windows)]
#[path = "auto_fit_check/prompt_win.rs"]
mod prompt_win;
#[cfg(windows)]
#[path = "auto_fit_check/ui_native.rs"]
mod ui_native;
#[cfg(windows)]
#[path = "auto_fit_check/ui_thread.rs"]
mod ui_thread;

#[cfg(windows)]
use std::path::{Path, PathBuf};
#[cfg(windows)]
use std::sync::mpsc::{channel, Receiver};
#[cfg(windows)]
use std::sync::Arc;
#[cfg(windows)]
use std::time::Duration;

#[cfg(windows)]
use adaptive_wm::runtime::auto_fit::AutoFitAuditRecord;
#[cfg(windows)]
use adaptive_wm::runtime::production::{create_acceptance_runtime, ProductionInitError};
#[cfg(windows)]
use adaptive_wm::runtime::ProductionRuntime;
#[cfg(windows)]
use wm_core::frame_geometry::Rect;
#[cfg(windows)]
use wm_win::monitor::MonitorInfo;
#[cfg(windows)]
use wm_win::window_actions::{snapshot_for_identity, snapshot_monitor_info};
#[cfg(windows)]
use wm_win::window_observation::ObservationEvent;
#[cfg(windows)]
use wm_win::window_snapshot::{WindowFrame, WindowIdentity};

/// 最近一次新窗的脱敏上下文（序列号 + 已核实身份 + 发现信号 + 原矩形）。
#[cfg(windows)]
#[derive(Clone)]
pub(crate) struct WindowInfo {
    pub(crate) serial: u64,
    pub(crate) identity: WindowIdentity,
    pub(crate) signals: wm_win::window_observation::InteractionSignals,
    pub(crate) rect: Option<Rect>,
}

/// 隔离临时根 RAII 守卫：析构必清理；主路径退出前仍显式核验删除（P2-2）。
#[cfg(windows)]
pub(crate) struct TempRootGuard {
    path: PathBuf,
}

#[cfg(windows)]
impl TempRootGuard {
    pub(crate) fn new(tag: &str) -> Self {
        let path = std::env::temp_dir().join(format!(
            "AdaptiveWM-auto-fit-check-{tag}-{}",
            std::process::id()
        ));
        // 旧进程遗留的同名目录不属于本轮，禁止导入或删除其中的数据。
        std::fs::create_dir(&path).expect("创建独占临时根失败");
        Self { path }
    }

    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    /// 显式删除并核验不存在（主路径收尾用，删除失败即失败项）。
    pub(crate) fn cleanup_now(&mut self) -> bool {
        let _ = std::fs::remove_dir_all(&self.path);
        if matches!(self.path.try_exists(), Ok(false)) {
            // 不在 Drop 中再次删除可能被他人重建的同名目录。
            self.path.clear();
            true
        } else {
            false
        }
    }
}

#[cfg(windows)]
impl Drop for TempRootGuard {
    fn drop(&mut self) {
        if !self.path.as_os_str().is_empty() {
            let _ = std::fs::remove_dir_all(&self.path);
        }
    }
}

/// 真实生产运行时验收上下文（同一 `AppRuntime` 实例驱动全部阶段）。
#[cfg(windows)]
pub(crate) struct Ctx {
    pub(crate) runtime: Option<ProductionRuntime>,
    pub(crate) events: Receiver<ObservationEvent>,
    pub(crate) outcomes: Receiver<AutoFitAuditRecord>,
    pub(crate) failures: Vec<String>,
    pub(crate) app_key: Option<String>,
    pub(crate) monitor: Option<MonitorInfo>,
    pub(crate) good_target: Option<Rect>,
    pub(crate) adapt_elapsed: Vec<u64>,
    guard: TempRootGuard,
}

#[cfg(windows)]
impl Ctx {
    pub(crate) fn new(tag: &str) -> Self {
        Self::new_with(tag, |root| {
            create_acceptance_runtime(root, Some(std::process::id()))
        })
    }

    fn new_with(
        tag: &str,
        create: impl FnOnce(&Path) -> Result<ProductionRuntime, ProductionInitError>,
    ) -> Self {
        let guard = TempRootGuard::new(tag);
        let runtime = create(guard.path()).expect("验收运行时应创建（隔离临时库）");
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
        Self {
            runtime: Some(runtime),
            events: erx,
            outcomes: orx,
            failures: Vec::new(),
            app_key: None,
            monitor: None,
            good_target: None,
            adapt_elapsed: Vec::new(),
            guard,
        }
    }

    pub(crate) fn rt(&self) -> &ProductionRuntime {
        self.runtime.as_ref().expect("运行时已收尾")
    }

    /// 经与 `main` 相同的环境入口启用开发开关（示例启动已置位环境变量）。
    pub(crate) fn enable_dev(&self) -> bool {
        adaptive_wm::runtime::auto_fit::auto_fit_dev_env_enabled()
            && self.rt().enable_auto_fit_dev()
    }

    pub(crate) fn disable_dev(&self) {
        self.rt().disable_auto_fit_dev();
    }

    pub(crate) fn check(&mut self, name: &str, cond: bool, detail: &str) {
        if cond {
            println!("PASS {name}：{detail}");
        } else {
            println!("FAIL {name}：{detail}");
            self.failures.push(format!("{name}:{detail}"));
        }
    }

    /// 等待符合谓词的观察事件（旁路只读，判定仍在生产运行时内完成）。
    pub(crate) fn wait_event(
        &mut self,
        timeout: Duration,
        what: &str,
        pred: impl Fn(&ObservationEvent) -> bool,
    ) -> ObservationEvent {
        let deadline = std::time::Instant::now() + timeout;
        loop {
            let remaining = deadline.saturating_duration_since(std::time::Instant::now());
            assert!(!remaining.is_zero(), "等待「{what}」超时");
            let event = self
                .events
                .recv_timeout(remaining)
                .unwrap_or_else(|e| panic!("等待「{what}」通道异常: {e:?}"));
            if pred(&event) {
                return event;
            }
        }
    }

    /// 等待下一扇新窗并捕获上下文（应用键/显示器经只读门面补齐）。
    pub(crate) fn wait_new_window(&mut self, what: &str) -> WindowInfo {
        let event = self.wait_event(Duration::from_secs(10), what, |e| {
            matches!(e, ObservationEvent::NewWindowAppeared { .. })
        });
        let ObservationEvent::NewWindowAppeared {
            window,
            identity,
            app_key,
            rect,
            signals,
            ..
        } = event
        else {
            unreachable!("谓词已保证新窗事件");
        };
        if let Ok(snapshot) = snapshot_for_identity(&identity) {
            if let Ok(info) = snapshot_monitor_info(&snapshot) {
                self.monitor = Some(info);
            }
        }
        if let Some(key) = app_key.as_ref().map(|k| k.as_str().to_owned()) {
            self.app_key = Some(key);
        }
        WindowInfo {
            serial: window.window_id.raw(),
            identity,
            signals,
            rect,
        }
    }

    /// 等待指定窗口的判定审计记录（仅命中成功计入耗时统计，P2-1）。
    pub(crate) fn wait_outcome(
        &mut self,
        serial: u64,
        timeout: Duration,
        what: &str,
    ) -> AutoFitAuditRecord {
        self.wait_outcome_inner(serial, timeout, what, true)
    }

    fn wait_outcome_inner(
        &mut self,
        serial: u64,
        timeout: Duration,
        what: &str,
        record_elapsed: bool,
    ) -> AutoFitAuditRecord {
        let deadline = std::time::Instant::now() + timeout;
        loop {
            let remaining = deadline.saturating_duration_since(std::time::Instant::now());
            assert!(!remaining.is_zero(), "等待「{what}」判定超时");
            let record = self
                .outcomes
                .recv_timeout(remaining)
                .unwrap_or_else(|e| panic!("等待「{what}」判定通道异常: {e:?}"));
            if record.serial == serial {
                if record_elapsed && record.adapted {
                    self.adapt_elapsed.push(record.elapsed_ms);
                }
                return record;
            }
        }
    }

    pub(crate) fn drain_events_quiet(&mut self, quiet: Duration) {
        while self.events.recv_timeout(quiet).is_ok() {}
    }

    pub(crate) fn drain_outcomes_quiet(&mut self, quiet: Duration) {
        loop {
            match self.outcomes.recv_timeout(quiet) {
                Ok(record) => {
                    if record.adapted {
                        self.adapt_elapsed.push(record.elapsed_ms);
                    }
                }
                Err(_) => return,
            }
        }
    }

    /// 只读可见矩形现查（验收断言用，不参与生产判定）。
    pub(crate) fn visible(&self, identity: &WindowIdentity) -> Option<Rect> {
        snapshot_for_identity(identity)
            .ok()
            .and_then(|snap| match snap.frame {
                WindowFrame::Current(frame) => Some(frame.visible),
                WindowFrame::Minimized { .. } => None,
            })
    }

    /// 收尾：先停运行时并释放句柄（SQLite 锁随存储关闭释放），
    /// 再关闭 UI 线程、显式删除并核验临时根（守卫 Drop 兜底）。
    pub(crate) fn finish(mut self) -> (Vec<String>, bool) {
        if let Some(runtime) = self.runtime.take() {
            runtime.shutdown();
            drop(runtime);
        }
        ffi::shutdown_target_ui_thread();
        let cleaned = self.guard.cleanup_now();
        (std::mem::take(&mut self.failures), cleaned)
    }
}

#[cfg(windows)]
impl Drop for Ctx {
    /// panic 路径同样先停运行时释放线程与文件锁、再关 UI 线程，
    /// 最后由 `guard` 析构删除临时根（字段按声明序在其后析构）。
    fn drop(&mut self) {
        if let Some(runtime) = self.runtime.take() {
            runtime.shutdown();
            drop(runtime);
        }
        ffi::shutdown_target_ui_thread();
    }
}

#[cfg(windows)]
pub(crate) fn within(actual: Option<Rect>, expected: Rect) -> bool {
    actual.is_some_and(|a| {
        wm_core::window_write::classify_readback(expected, a)
            == wm_core::window_write::ReadbackVerdict::WithinTolerance
    })
}

#[cfg(windows)]
fn run_auto() -> i32 {
    wm_win::ensure_per_monitor_v2_aware();
    std::env::set_var("ADAPTIVE_WM_ENABLE_AUTO_FIT_DEV", "1");
    println!("隔离自动验收 --auto：驱动真实生产运行时，仅本进程自建靶窗 + 隔离临时库。");
    let mut ctx = Ctx::new("main");
    phases::phase_probe(&mut ctx);
    phases::phase_default_off(&mut ctx);
    phases::phase_adapt_undo_rounds(&mut ctx);
    phases::phase_reopen(&mut ctx);
    phases::phase_empty_b(&mut ctx);
    phases::phase_offline(&mut ctx);
    phases::phase_mixed_dpi(&mut ctx);
    phases::phase_edge(&mut ctx);
    let missed = ctx.adapt_elapsed.iter().filter(|ms| **ms >= 100).count();
    println!(
        "事件到回读耗时(ms，仅命中成功)：{:?}（<100ms 目标未达次数={missed}，单列不计失败）",
        ctx.adapt_elapsed
    );
    let (failures, cleaned) = ctx.finish();
    let mut failures = failures;
    if !cleaned {
        failures.push("cleanup:临时根删除未成功".to_owned());
    }
    let manual_pending = "人工待验项（未在 --auto 中执行，不计入自动通过）：focus_kept（用户激活自建对照窗后适配保焦点）、real_drag_recorded（真实手动拖动结束）、wait_conflict_skipped（等待期真实交互冲突），请运行 --manual-drag 完成人工验收。";
    if failures.is_empty() {
        println!("隔离自动验收 --auto：全部通过（事件到回读耗时单列见上）");
        println!("{manual_pending}");
        0
    } else {
        println!(
            "隔离自动验收 --auto：失败 {} 项：{failures:?}",
            failures.len()
        );
        println!("{manual_pending}");
        1
    }
}

#[cfg(windows)]
fn main() {
    let args: Vec<String> = std::env::args().collect();
    let code = match args
        .iter()
        .skip(1)
        .map(String::as_str)
        .collect::<Vec<_>>()
        .as_slice()
    {
        ["--manual-preference"] => preference::run(),
        ["--auto", "--hosted"] => hosted::run(false),
        ["--auto", "--hosted", "--reject-offset"] => hosted::run(true),
        ["--manual-drag"] => manual::run(),
        [] | ["--auto"] => run_auto(),
        _ => 2,
    };
    std::process::exit(code);
}

#[cfg(not(windows))]
fn main() {
    eprintln!("此检查仅适用于 Windows");
    std::process::exit(1);
}
