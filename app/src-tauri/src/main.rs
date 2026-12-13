// 发布版禁止控制台窗口：Windows GUI 子系统生效，调试输出走本机日志文件。
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::fs::OpenOptions;
use std::io::Write;
use std::path::PathBuf;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use tauri::menu::{Menu, MenuItem};
use tauri::tray::TrayIconBuilder;
use tauri::RunEvent;

/// 前后端 IPC 契约 v1：类型、错误与命令签名，见 docs/tasks/77-ipc-contract.md。
mod ipc;

/// 运行时协调器：存储、热键、窗口后端与撤销服务接线（任务 83c）。
mod runtime;

/// 托盘“退出”菜单项 id，与菜单事件里比对的字符串保持一致。
const QUIT_MENU_ID: &str = "quit";
/// 托盘图标 id：后台确认只按这个静态 id 在主线程查图标，不持有图标本身。
const TRAY_ID: &str = "adaptive-wm";
/// 日志文件名（只追加，不存窗口标题、内容或截图）。
const LOG_FILE_NAME: &str = "adaptive-wm.log";

/// 本机日志路径：`%LOCALAPPDATA%\AdaptiveWM\logs\adaptive-wm.log`。
/// 找不到 LOCALAPPDATA 时不写别处，直接跳过记录（规则：日志限本机该目录）。
fn log_file_path() -> Option<PathBuf> {
    let local_app_data = std::env::var_os("LOCALAPPDATA")?;
    let mut path = wm_core::log_dir(&PathBuf::from(local_app_data));
    path.push(LOG_FILE_NAME);
    Some(path)
}

/// 追加一行带 Unix 秒时间戳的日志；目录不存在时创建。
/// 写日志失败不影响程序运行（空壳的日志只是排查线索，不是安全网）。
fn append_log(message: &str) {
    let Some(path) = log_file_path() else {
        return;
    };
    if let Some(parent) = path.parent() {
        if std::fs::create_dir_all(parent).is_err() {
            return;
        }
    }
    let seconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0);
    if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(&path) {
        let _ = writeln!(file, "[{seconds}] {message}");
    }
}

/// 在主线程建立托盘图标与中文退出菜单。
/// 空壳只有“退出”一项：不接管热键、旧库、开机启动或任何窗口操作。
/// 注意：build 成功不等于图标已注册（tray-icon 0.27 在 NIM_ADD 失败时仍返回 Ok），
/// 真实注册须在主线程闭包内查 TrayIcon::rect() 复核后才记就绪（见
/// tray_registration_confirmed）。本函数返回后不再交出图标句柄。
fn setup_tray(app: &tauri::App) -> Result<(), Box<dyn std::error::Error>> {
    let quit_item = MenuItem::with_id(app, QUIT_MENU_ID, "退出", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&quit_item])?;

    let mut builder = TrayIconBuilder::with_id(TRAY_ID)
        .menu(&menu)
        .tooltip("自适应窗口管理器")
        // 显式关闭左键弹菜单：空壳左键不做事，菜单只由右键打开（默认左键也会弹，易误解）。
        .show_menu_on_left_click(false);
    // 图标复用打包时嵌入的应用图标（scripts/assets/app.ico 的副本，见 icons/icon.ico）。
    // 没有图标就等于没有托盘入口，空壳将无处退出，所以直接报错交由调用方终止进程。
    if let Some(icon) = app.default_window_icon() {
        builder = builder.icon(icon.clone());
    } else {
        return Err("default window icon missing; tray would have no visible entry".into());
    }

    // build 返回的句柄在此（setup 所在的主线程）随语句结束析构；
    // 注册进 Tauri 资源表的那一份由框架持有，之后所有查找/克隆/析构只许在主线程发生。
    builder
        .on_menu_event(|app, event| {
            if event.id().as_ref() == QUIT_MENU_ID {
                append_log("exit requested via tray menu");
                // app.exit 立即走 Tauri 退出流程，RunEvent::Exit 里再记一行完成日志。
                app.exit(0);
            }
        })
        .build(app)?;
    Ok(())
}

/// 在主线程查一次托盘是否真实注册，只回传布尔状态。
///
/// 线程边界（锁定源码 tauri 2.13 / tray-icon 0.27 核实）：Tauri 的 TrayIcon
/// 克隆会克隆内层 `Rc<RefCell<…>>`（非原子引用计数），且其 rect() 派发宏在
/// 调用线程先 clone 再投递主线程——若由后台线程持有/克隆/析构图标副本，可能与
/// 主线程的资源表清理交错成数据竞争。所以后台线程绝不持有、查找、clone 或
/// drop 任何 TrayIcon：本函数把 `tray_by_id` 与 `rect()` 全部放进
/// `run_on_main_thread` 闭包，在主线程内执行（含临时副本的析构），
/// 只把布尔结果经通道送回后台。在主线程上调用 rect() 也不会自等死锁：
/// 运行时在主线程调用 run_on_main_thread 是内联执行的。
/// 派发失败（主线程已不可用/正在退出）或有限等待超时都记「未确认」，
/// 交由上层状态机按总宽限判定；等待用 recv_timeout，绝不无限等。
fn tray_registration_confirmed(app_handle: &tauri::AppHandle<tauri::Wry>) -> bool {
    let (tx, rx) = std::sync::mpsc::channel();
    let task_handle = app_handle.clone();
    let dispatched = app_handle.run_on_main_thread(move || {
        let registered = task_handle
            .tray_by_id(TRAY_ID)
            .map(|tray| matches!(tray.rect(), Ok(Some(_))))
            .unwrap_or(false);
        let _ = tx.send(registered);
    });
    dispatched.is_ok()
        && rx
            .recv_timeout(wm_core::TRAY_CONFIRM_INTERVAL)
            .unwrap_or(false)
}

/// 后台短期确认托盘图标真实注册：确认前绝不记「就绪」。
///
/// 本函数的签名只接收 AppHandle（线程安全），刻意不接收、不返回 TrayIcon，
/// 从类型上禁止后台线程碰图标句柄；图标 id 是静态常量。
/// 在独立线程里每隔 TRAY_CONFIRM_INTERVAL 调 tray_registration_confirmed 短查。
/// 状态判定全在 wm_core 的 TrayRegistrationWatch 纯逻辑里：
/// 查到 → 记就绪并结束；宽限到期仍查不到 → 记失败并 exit(1)；
/// 用户先从菜单退出时进程直接结束，本线程随进程终止，不影响正常退出。
fn spawn_tray_registration_watcher(app_handle: tauri::AppHandle<tauri::Wry>) {
    std::thread::spawn(move || {
        let mut watch = wm_core::TrayRegistrationWatch::new(wm_core::TRAY_CONFIRM_TIMEOUT);
        let started = Instant::now();
        loop {
            std::thread::sleep(wm_core::TRAY_CONFIRM_INTERVAL);
            let registered = tray_registration_confirmed(&app_handle);
            match watch.observe(started.elapsed(), registered) {
                wm_core::TrayRegistrationState::Ready => {
                    append_log("tray ready: registration confirmed");
                    break;
                }
                wm_core::TrayRegistrationState::Failed => {
                    append_log("tray registration not confirmed within timeout; exiting");
                    app_handle.exit(1);
                    break;
                }
                wm_core::TrayRegistrationState::Pending => {}
            }
        }
    });
}

fn main() {
    // 入口第一件事：DPI 每显示器 V2（必须赶在任何窗口/WebView 创建之前）。
    let dpi_hresult = wm_win::ensure_per_monitor_v2_aware();
    // 启动模式只看本次命令行：验收演示绝不持久化、绝不随自启带入（IC-5）。
    let args: Vec<String> = std::env::args().collect();
    let launch_mode = runtime::parse_launch_mode(&args);
    let start_tray = move || {
        append_log(&format!(
            "starting (dpi_hresult={dpi_hresult} acceptance_demo={})",
            launch_mode == runtime::LaunchMode::AcceptanceDemo
        ));
        run_tray(launch_mode)
    };

    #[cfg(windows)]
    let exit_code = run_with_single_instance(
        wm_win::SingleInstanceGuard::acquire(),
        append_log,
        wm_win::show_running_instance_notice,
        start_tray,
    );
    #[cfg(not(windows))]
    let exit_code = start_tray();
    std::process::exit(exit_code);
}

#[cfg(windows)]
fn run_with_single_instance<E: std::fmt::Display>(
    acquired: Result<Option<wm_win::SingleInstanceGuard>, E>,
    mut log: impl FnMut(&str),
    notify: impl FnOnce() -> Result<(), E>,
    run: impl FnOnce() -> i32,
) -> i32 {
    match acquired {
        // run 返回（含启动失败）后释放句柄，再由 main 按原退出码结束进程。
        Ok(Some(_guard)) => run(),
        Ok(None) => {
            log("startup skipped: another instance is already running");
            if let Err(error) = notify() {
                log(&format!("MessageBoxW failed: {error}"));
            }
            0
        }
        Err(error) => {
            log(&format!(
                "single instance check failed (CreateMutexW): {error}"
            ));
            1
        }
    }
}

fn run_tray(launch_mode: runtime::LaunchMode) -> i32 {
    // 存储初始化与旧版一次性只读导入在建窗前完成；失败不启动半截进程。
    let local_app_data = match std::env::var_os("LOCALAPPDATA") {
        Some(value) => PathBuf::from(value),
        None => {
            append_log("runtime init failed: localappdata_missing");
            return 1;
        }
    };
    let runtime = match runtime::production::create_production_runtime(launch_mode, &local_app_data)
    {
        Ok(runtime) => runtime,
        Err(error) => {
            append_log(&format!("runtime init failed: {}", error.code()));
            return 1;
        }
    };
    // 先起演示工作线程再注册热键：注册完成瞬间到来的按键也能入队执行。
    if launch_mode == runtime::LaunchMode::AcceptanceDemo {
        runtime.start_demo_worker();
    }
    if let Err(error) = runtime.start() {
        append_log(&format!(
            "runtime startup failed: {}",
            runtime::ipc_error_code(&error)
        ));
        runtime.shutdown();
        return 1;
    }
    let runtime_for_setup = runtime.clone();
    let runtime_for_exit = runtime.clone();
    let app = match tauri::Builder::default()
        .manage(runtime)
        // 契约 v1 的 10 个命令：8 个已接运行时，窗口列表保持未实现。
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
        ])
        .setup(move |app| {
            // 句柄就绪后立刻注入事件发射器：此后的撤销相位变化才能发给前端。
            runtime_for_setup.set_app_handle(app.handle().clone());
            // 托盘是唯一的退出入口：初始化失败必须终止进程，
            // 绝不让一个没有托盘、没有窗口的进程留下来无人能退。
            match setup_tray(app) {
                Ok(()) => {
                    // 仅表示构建完成；真实注册待后台确认（见 spawn_tray_registration_watcher）。
                    // 后台只交出 AppHandle，不交图标句柄（线程边界见该函数注释）。
                    append_log("tray built; awaiting registration confirmation");
                    spawn_tray_registration_watcher(app.handle().clone());
                }
                Err(error) => {
                    append_log(&format!("tray init failed, exiting: {error}"));
                    app.handle().exit(1);
                }
            }
            Ok(())
        })
        .build(tauri::generate_context!())
    {
        Ok(app) => app,
        Err(error) => {
            append_log(&format!("init failed: {error}"));
            runtime_for_exit.shutdown();
            return 1;
        }
    };

    // run 会直接结束进程。退出时先停热键线程并注销全部热键、停演示线程、关存储，
    // 再由外层守卫释放单实例互斥量（顺序见任务 83c 退出清理约定）。
    app.run_return(move |_app_handle, event| {
        if let RunEvent::Exit = event {
            runtime_for_exit.shutdown();
            append_log("exited");
        }
    })
}

#[cfg(all(test, windows))]
mod tests {
    use super::run_with_single_instance;

    #[test]
    fn duplicate_notifies_and_exits_before_starting_tauri() {
        let mut messages = Vec::new();
        let mut notified = false;
        let code = run_with_single_instance(
            Ok(None),
            |message| messages.push(message.to_owned()),
            || {
                notified = true;
                Ok::<(), &str>(())
            },
            || panic!("重复实例不应进入 Tauri 启动流程"),
        );
        assert_eq!(code, 0);
        assert!(notified);
        assert_eq!(
            messages,
            ["startup skipped: another instance is already running"]
        );
    }

    #[test]
    fn api_error_logs_and_fails_before_starting_tauri() {
        let mut messages = Vec::new();
        let code = run_with_single_instance(
            Err("测试错误 (0x80070006)"),
            |message| messages.push(message.to_owned()),
            || panic!("API 错误不应显示重复实例提示"),
            || panic!("互斥量创建失败不应进入 Tauri 启动流程"),
        );
        assert_eq!(code, 1);
        assert_eq!(
            messages,
            ["single instance check failed (CreateMutexW): 测试错误 (0x80070006)"]
        );
    }
}
