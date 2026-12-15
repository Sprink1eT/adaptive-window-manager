// 发布版禁止控制台窗口：Windows GUI 子系统生效，调试输出走本机日志文件。
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::fs::OpenOptions;
use std::io::Write;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use tauri::RunEvent;

/// 前后端 IPC 契约 v1：类型、错误与命令签名，见 docs/tasks/77-ipc-contract.md。
mod ipc;

/// 运行时协调器：存储、热键、窗口后端与撤销服务接线（任务 83c）。
mod runtime;

/// 托盘接线：动态菜单、暂停图标与退出收敛（任务 84c）。
mod tray;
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

/// 入口 PMv2 核验：Windows 走真实设置+回读，非 Windows 构造未通过报告。
///
/// 产品仅支持 Windows；非 Windows 侧没有可核验的线程 DPI 上下文，
/// 按 Fail-Closed 报告为未通过（后续动窗路径本就拒绝），仅保证编译。
fn verify_pm_v2_at_startup() -> wm_core::dpi::DpiInitReport {
    #[cfg(windows)]
    {
        wm_win::ensure_and_verify_pm_v2()
    }
    #[cfg(not(windows))]
    {
        wm_core::dpi::evaluate_dpi_init(0, wm_core::dpi::DpiAwarenessLevel::Unknown)
    }
}
fn main() {
    // 入口第一件事：设置并回读核验 PMv2（必须赶在任何窗口/WebView 创建之前；
    // 清单已声明与兼容垫片锁定同码返回，单看 HRESULT 分不出已配置/已降级，
    // 故以回读级别为准，见 wm_core::dpi 与 wm_win::dpi 的判定说明）。
    let dpi_report = verify_pm_v2_at_startup();
    // 启动模式只看本次命令行：验收演示绝不持久化、绝不随自启带入（IC-5）。
    let args: Vec<String> = std::env::args().collect();
    let launch_mode = runtime::parse_launch_mode(&args);
    let start_tray = move || {
        append_log(&format!(
            "starting ({} acceptance_demo={})",
            dpi_report.format_log_fields(),
            launch_mode == runtime::LaunchMode::AcceptanceDemo
        ));
        if !dpi_report.is_pm_v2_verified() {
            // 未核验通过不退出空壳本身：动窗路径由演示层 Fail-Closed 拒绝，
            // 这里只留下一行明确告警供真机排查（坐标可能已被系统缩放）。
            append_log("dpi pmv2 not verified; window-moving paths will fail closed");
        }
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
    // 开发开关默认关闭（#168）：仅本机环境变量显式置 1 时本次启动启用，
    // 绝不落盘、不随自启带入；验收演示模式由运行时内部拒绝。
    #[cfg(windows)]
    if std::env::var("ADAPTIVE_WM_ENABLE_AUTO_FIT_DEV").as_deref() == Ok("1")
        && runtime.enable_auto_fit_dev()
    {
        append_log("auto_fit dev switch enabled via env");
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
            // 三路退出（菜单/注册超时/初始化失败）统一走这扇防重入收敛门：
            // 只首次触发真正退出且退出码不被篡改（见 tray::ExitGate）。
            let exit_gate = tray::ExitGate::from_app_handle(app.handle().clone());
            // 托盘是唯一的退出入口：没有图标就等于没有托盘入口，初始化
            // 失败必须经收敛门以退出码 1 终止进程，绝不留下无人能退的空壳。
            let Some(default_icon) = app.default_window_icon() else {
                exit_gate.request_exit(wm_core::tray::ExitTrigger::TrayInitFailed);
                return Ok(());
            };
            let icons = Arc::new(tray::TrayIcons::from_default_window_icon(default_icon));
            // 先注册刷新回调再建托盘：建托盘后任何快照变化都会刷新到它。
            tray::register_tray_refresh_callback(
                &runtime_for_setup,
                app.handle().clone(),
                icons.clone(),
            );
            let presentation =
                wm_core::tray::build_tray_presentation(runtime_for_setup.tray_inputs());
            match tray::setup_tray(
                app,
                runtime_for_setup.clone(),
                exit_gate.clone(),
                icons.clone(),
                &presentation,
            ) {
                Ok(()) => {
                    // 仅表示构建完成；真实注册待后台确认（见 tray 模块）。
                    // 后台只交出 AppHandle 与收敛门，不交图标句柄。
                    append_log("tray built; awaiting registration confirmation");
                    tray::spawn_tray_registration_watcher(app.handle().clone(), exit_gate);
                }
                Err(error) => {
                    append_log(&format!("tray init failed, exiting: {error}"));
                    exit_gate.request_exit(wm_core::tray::ExitTrigger::TrayInitFailed);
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

    // run 会直接结束进程。退出时有序清理：先停运行时（演示线程 → 热键
    // 线程注销热键 → 关存储），再在主线程移除托盘图标，最后记完成日志；
    // 函数返回后外层单实例守卫释放互斥量（顺序见任务 83c/84c 约定）。
    app.run_return(move |app_handle, event| {
        if let RunEvent::Exit = event {
            runtime_for_exit.shutdown();
            // RunEvent 回调运行在主线程，直接移除并在本作用域析构返回值：
            // 托盘句柄的查找/析构不许发生在后台线程（见 tray 模块红线）。
            let _removed_tray = app_handle.remove_tray_by_id(tray::TRAY_ID);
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
