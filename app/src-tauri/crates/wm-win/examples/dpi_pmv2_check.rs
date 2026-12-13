//! 由主管显式运行的隔离 PMv2 检查：只查本进程并自建一个隔离窗口。
//!
//! 本示例严禁调用任何获取外部 HWND 的 API（枚举、按名查找、前台窗口等），
//! 所有 HWND 都来自本进程刚创建的窗口，退出前必销毁并复核。
//! 执行者只编译、不运行（任务 84a 红线）：禁止在本示例运行时触碰真实窗口。

#[cfg(windows)]
mod check {
    use std::path::Path;

    use windows::core::w;
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::HiDpi::GetDpiForWindow;
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DestroyWindow, IsWindow, WS_EX_NOACTIVATE, WS_OVERLAPPEDWINDOW, WS_VISIBLE,
    };
    use wm_core::frame_geometry::Rect;
    use wm_win::dpi::{
        current_thread_dpi_awareness, ensure_and_verify_pm_v2, verify_exe_manifest_pm_v2,
        DpiAwarenessLevel,
    };
    use wm_win::monitor::window_work_area;
    use wm_win::window_snapshot::{read_window_snapshot, WindowFrame};

    struct TestWindow(Option<HWND>);

    impl TestWindow {
        fn create() -> Self {
            // 带边框的标准窗口类，样式含 NOACTIVATE 不抢焦点；只用自建窗口采样。
            let hwnd = unsafe {
                CreateWindowExW(
                    WS_EX_NOACTIVATE,
                    w!("STATIC"),
                    w!(""),
                    WS_OVERLAPPEDWINDOW | WS_VISIBLE,
                    60,
                    60,
                    640,
                    420,
                    None,
                    None,
                    None,
                    None,
                )
            }
            .expect("创建隔离窗口失败");
            Self(Some(hwnd))
        }

        fn hwnd(&self) -> HWND {
            self.0.expect("隔离窗口已经销毁")
        }

        fn close(&mut self) {
            unsafe { DestroyWindow(self.hwnd()) }.expect("销毁隔离窗口失败");
            self.0 = None;
        }
    }

    impl Drop for TestWindow {
        fn drop(&mut self) {
            if let Some(hwnd) = self.0 {
                let _ = unsafe { DestroyWindow(hwnd) };
            }
        }
    }

    /// 设置进程为 PMv2 并回读核验：只看 HRESULT 分不出清单已配与垫片降级，
    /// 故打印结构化日志字段并断言回读级别为 PMv2。
    fn check_main_thread() {
        let report = ensure_and_verify_pm_v2();
        println!("{}", report.format_log_fields());
        assert!(report.is_pm_v2_verified());
    }

    /// 新线程应继承进程级感知；用 spawn 真实建线程再回读，不复用主线程结论。
    fn check_worker_thread() {
        let level = std::thread::spawn(current_thread_dpi_awareness)
            .join()
            .expect("工作线程异常退出");
        println!("工作线程 dpi_level={}", level.as_str());
        assert_eq!(level, DpiAwarenessLevel::PerMonitorAwareV2);
    }

    fn visible_rect(hwnd: HWND) -> Rect {
        match read_window_snapshot(hwnd).expect("读取隔离窗口失败").frame {
            WindowFrame::Current(frame) => frame.visible,
            WindowFrame::Minimized { .. } => panic!("预期当前可见边框"),
        }
    }

    /// 只对自建窗口打印 DPI、可见框与工作区物理矩形，不改系统缩放。
    fn check_isolated_window() {
        let mut win = TestWindow::create();
        let hwnd = win.hwnd();
        let dpi = unsafe { GetDpiForWindow(hwnd) };
        // 96 DPI 对应 100% 缩放；其余按比例换算，仅作打印不写系统设置。
        println!("隔离窗口 dpi={dpi} scale_percent={}", dpi * 100 / 96);

        let snapshot = read_window_snapshot(hwnd).expect("读取隔离窗口失败");
        let visible = visible_rect(hwnd);
        let work = window_work_area(hwnd, &snapshot.identity).expect("读取工作区失败");
        println!("隔离窗口 visible_rect={visible:?} work_area_rect={work:?}");

        // 销毁后同进程复核句柄确已失效，证明退出零残留。
        win.close();
        assert!(!unsafe { IsWindow(hwnd) }.as_bool(), "隔离窗口应已销毁");
    }

    fn exe_arg(args: &[String]) -> Option<&str> {
        args.windows(2)
            .find(|pair| pair[0] == "--exe")
            .map(|pair| pair[1].as_str())
    }

    /// 可选 `--exe <path>`：只打印布尔与稳定原因码，不打印完整路径；
    /// 传了孤立 `--exe` 却没有后续路径属于用法错误，直接报错退出不静默跳过。
    fn check_exe_manifest(args: &[String]) {
        let raw_path = match exe_arg(args) {
            Some(path) => path,
            None if args.iter().any(|arg| arg == "--exe") => {
                panic!("--exe 后缺少 exe 路径参数")
            }
            None => return,
        };
        let result = verify_exe_manifest_pm_v2(Path::new(raw_path));
        match &result {
            Ok(declared) => println!("manifest_pmv2={declared}"),
            Err(error) => println!("manifest_pmv2=false reason={}", error.reason_code()),
        }
        assert_eq!(result, Ok(true), "指定 exe 应真实声明 PerMonitorV2");
    }

    pub(super) fn run() {
        let args: Vec<String> = std::env::args().skip(1).collect();
        check_main_thread();
        check_worker_thread();
        check_isolated_window();
        check_exe_manifest(&args);
        println!("PMv2 隔离检查：全部通过");
    }
}

#[cfg(windows)]
fn main() {
    check::run();
}

#[cfg(not(windows))]
fn main() {
    eprintln!("此检查仅适用于 Windows");
    std::process::exit(1);
}
