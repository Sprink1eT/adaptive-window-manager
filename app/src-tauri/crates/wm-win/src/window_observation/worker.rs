//! 观察运行时工作线程：钩子安装、消息泵、命令分发与全量清理（零残留）。
//! 钩子 FFI 本地声明说明见本文件 `SetWinEventHook` 旁注（主管确认备选路线）。
use std::sync::mpsc::{Receiver, Sender};
use std::sync::Arc;

use windows::Win32::Foundation::{
    GetLastError, SetLastError, ERROR_SUCCESS, HWND, LPARAM, LRESULT, WPARAM,
};
use windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use windows::Win32::UI::WindowsAndMessaging::{
    DefWindowProcW, KillTimer, PostQuitMessage, SetTimer, EVENT_OBJECT_CREATE,
    EVENT_OBJECT_LOCATIONCHANGE, EVENT_SYSTEM_MOVESIZEEND, EVENT_SYSTEM_MOVESIZESTART,
    WINEVENT_OUTOFCONTEXT, WM_TIMER,
};

use super::core::ObservationCore;
use super::native::NativeObservationApi;
use super::runtime::{Command, CommandReply, ObservationSink, WM_APP_COMMAND};
use super::{ObservationConfig, ObservationEvent};
use crate::win32_common::{create_message_window, destroy_message_window, message_loop};

/// 一个钩子句柄的 RAII 守卫：注销恰好一次，重复调用为空操作。
struct WinEventHook(HWINEVENTHOOK);

impl WinEventHook {
    fn install(event_min: u32, event_max: u32, process_id: u32) -> Result<Self, u32> {
        let hook = unsafe {
            SetLastError(ERROR_SUCCESS);
            SetWinEventHook(
                event_min,
                event_max,
                None,
                Some(win_event_proc),
                process_id,
                0,
                WINEVENT_OUTOFCONTEXT,
            )
        };
        if hook.0.is_null() {
            // 调用后立即读错误码，避免残留码误报启动失败原因。
            Err(unsafe { GetLastError() }.0)
        } else {
            Ok(Self(hook))
        }
    }

    fn unhook(&mut self) {
        if !self.0 .0.is_null() {
            let _ = unsafe { UnhookWinEvent(self.0) };
            self.0 = HWINEVENTHOOK(std::ptr::null_mut());
        }
    }
}

impl Drop for WinEventHook {
    /// 析构兜底再注销一次（已手动注销时空指针为空操作）：panic 路径也不留监听残留。
    fn drop(&mut self) {
        self.unhook();
    }
}

const LAUNCH_TIMER: usize = 1;
const POLL_MS: u32 = 32;

/// 钩子与计时器在同一消息线程串行处理，停机销毁消息窗时一并撤销计时器。
struct WorkerState {
    hwnd: HWND,
    polling: bool,
    core: ObservationCore<NativeObservationApi>,
    commands: Receiver<Command>,
    sink: Arc<dyn ObservationSink>,
    hooks: Vec<WinEventHook>,
}

thread_local! {
    static WORKER: std::cell::RefCell<Option<WorkerState>> = const { std::cell::RefCell::new(None) };
}

pub(super) fn emit(
    sink: &Arc<dyn ObservationSink>,
    events: Vec<ObservationEvent>,
    mut sample: Option<super::PendingManualSample>,
) {
    for event in &events {
        // 回调是外部代码：捕获其 panic，绝不让它穿透 FFI 边界。
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            if matches!(event, ObservationEvent::ManualMoveSizeEnded { .. }) {
                if let Some(sample) = sample.take() {
                    return sink.on_manual_sample(event, sample);
                }
            }
            sink.on_observation(event);
        }));
    }
}

/// 钩子回调（在本线程泵消息时被系统调用）：只把事件喂核心，不做阻塞工作。
unsafe extern "system" fn win_event_proc(
    _hook: HWINEVENTHOOK,
    event: u32,
    hwnd: HWND,
    id_object: i32,
    id_child: i32,
    _thread_id: u32,
    event_time: u32,
) {
    let collected = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        WORKER.with(|state| {
            let mut state = state.try_borrow_mut().ok()?;
            let worker = state.as_mut()?;
            let (events, sample) = worker
                .core
                .dispatch_timed(event, hwnd, id_object, id_child, event_time);
            if worker.core.timer_needed && !worker.polling {
                worker.polling = unsafe { SetTimer(worker.hwnd, LAUNCH_TIMER, POLL_MS, None) } != 0;
                if !worker.polling {
                    worker.core.cancel_launches();
                }
            }
            Some((worker.sink.clone(), events, sample))
        })
    }));
    if let Ok(Some((sink, events, sample))) = collected {
        emit(&sink, events, sample);
    }
}

/// 窗口过程：命令消息驱动队列，其余消息走默认过程。
unsafe extern "system" fn window_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_TIMER && wparam.0 == LAUNCH_TIMER {
        let _ = std::panic::catch_unwind(|| {
            let collected = WORKER.with(|state| {
                let mut state = state.try_borrow_mut().ok()?;
                let worker = state.as_mut()?;
                let events = worker.core.poll_launches();
                if !worker.core.timer_needed {
                    let _ = unsafe { KillTimer(hwnd, LAUNCH_TIMER) };
                    worker.polling = false;
                }
                Some((worker.sink.clone(), events))
            });
            if let Some((sink, events)) = collected {
                emit(&sink, events, None);
            }
        });
        return LRESULT(0);
    }
    if msg == WM_APP_COMMAND {
        let _ = std::panic::catch_unwind(drain_commands);
        return LRESULT(0);
    }
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

/// 排空命令队列并逐条执行；Shutdown 执行完（先在本线程注销全部钩子）请求退出。
fn drain_commands() {
    loop {
        let command = WORKER.with(|state| {
            state.try_borrow().ok().and_then(|s| {
                s.as_ref()
                    .and_then(|worker| worker.commands.try_recv().ok())
            })
        });
        let Some(command) = command else { break };
        if execute_command(command) {
            unsafe { PostQuitMessage(0) };
            break;
        }
    }
}

fn execute_command(command: Command) -> bool {
    WORKER.with(|state| {
        let Ok(mut state) = state.try_borrow_mut() else {
            return false;
        };
        let Some(worker) = state.as_mut() else {
            return false;
        };
        match command {
            Command::StartPreferences {
                window,
                tolerance,
                reply,
            } => {
                let session = worker.core.start_preferences(window, tolerance);
                let _ = reply.send(CommandReply::Preferences(session));
                false
            }
            Command::MarkIfIdle {
                window,
                cancelled,
                reply,
            } => {
                let marked = worker.core.mark_if_idle(&window, cancelled);
                let _ = reply.send(CommandReply::Marked(marked));
                false
            }
            Command::MarkProgrammatic { window, reply } => {
                let marked = worker.core.mark_programmatic_write(&window);
                let _ = reply.send(CommandReply::Marked(marked));
                false
            }
            Command::Instance { identity, reply } => {
                let instance = worker
                    .core
                    .tracked_cloned(identity.hwnd())
                    .filter(|t| t.identity == Some(identity))
                    .map(|t| t.observed());
                let _ = reply.send(CommandReply::Instance(instance));
                false
            }
            Command::MarkByIdentity { identity, reply } => {
                let marked = worker.core.mark_programmatic_write_by_identity(&identity);
                let _ = reply.send(CommandReply::Marked(marked));
                false
            }
            Command::WaitInteraction { window, reply } => {
                let state = worker.core.wait_interaction_state(&window);
                let _ = reply.send(CommandReply::WaitInteraction(state));
                false
            }
            Command::Shutdown { reply } => {
                for hook in &mut worker.hooks {
                    hook.unhook();
                }
                worker.hooks.clear();
                let _ = reply.send(CommandReply::Shutdown);
                true
            }
        }
    })
}

/// 装两段钩子：对象生命周期区间与系统移动/缩放区间，由同一回调分发。
fn install_hooks(hooks: &mut Vec<WinEventHook>, process_id: u32) -> Result<(), u32> {
    hooks.push(WinEventHook::install(
        EVENT_OBJECT_CREATE,
        EVENT_OBJECT_LOCATIONCHANGE,
        process_id,
    )?);
    hooks.push(WinEventHook::install(
        EVENT_SYSTEM_MOVESIZESTART,
        EVENT_SYSTEM_MOVESIZEEND,
        process_id,
    )?);
    Ok(())
}

/// 消息线程主体：建窗 → 装两段钩子 → 种子基线 → 回报就绪 → 泵消息 → 全量清理。
pub(super) fn run_worker(
    commands: Receiver<Command>,
    config: ObservationConfig,
    sink: Arc<dyn ObservationSink>,
    ready: Sender<Result<usize, u32>>,
) {
    let (hwnd, class_name, instance) =
        match create_message_window("AdaptiveWM_WindowObservation", Some(window_proc)) {
            Ok(created) => created,
            Err(code) => {
                let _ = ready.send(Err(code));
                return;
            }
        };
    // 两段钩子覆盖对象生命周期全程与系统移动缩放周期；任一失败即整体失败关闭，
    // 已装的半截钩子立刻回收，绝不以残缺监听冒充可用观察。
    let mut hooks = Vec::new();
    if let Err(code) = install_hooks(&mut hooks, config.watched_process_id) {
        for hook in &mut hooks {
            hook.unhook();
        }
        destroy_message_window(hwnd, &class_name, instance);
        let _ = ready.send(Err(code));
        return;
    }
    let mut core = ObservationCore::new(config, NativeObservationApi);
    // 钩子已生效而泵未开始：种子期间系统排队的 CREATE 会在泵启动后被判为已有窗。
    core.seed_baseline();
    WORKER.with(|state| {
        *state.borrow_mut() = Some(WorkerState {
            hwnd,
            polling: false,
            core,
            commands,
            sink,
            hooks,
        });
    });
    let _ = ready.send(Ok(hwnd.0 as usize));
    message_loop();
    // 循环退出（Shutdown 的 WM_QUIT 或取消息错误）后在本线程全量清理。
    WORKER.with(|state| {
        if let Some(mut worker) = state.borrow_mut().take() {
            for hook in &mut worker.hooks {
                hook.unhook();
            }
            worker.hooks.clear();
        }
    });
    destroy_message_window(hwnd, &class_name, instance);
}
