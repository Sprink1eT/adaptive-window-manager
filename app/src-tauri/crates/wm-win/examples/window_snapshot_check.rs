//! 由主管显式运行的隔离窗口检查。

#[cfg(windows)]
mod check {
    use windows::core::w;
    use windows::Win32::Foundation::{HWND, RECT};
    use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessHandleCount};
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DestroyWindow, GetWindowRect, IsWindow, SW_SHOWNORMAL, WS_EX_NOACTIVATE,
        WS_EX_TOOLWINDOW, WS_POPUP, WS_THICKFRAME, WS_VISIBLE,
    };
    use wm_win::ensure_per_monitor_v2_aware;
    use wm_win::window_snapshot::{
        read_window_snapshot, verify_window_identity, FrameSource, SnapshotError, WindowFrame,
        WindowState,
    };

    struct TestWindow(Option<HWND>);

    impl TestWindow {
        fn create(x: i32) -> Self {
            // 使用系统内置类，避免额外注册资源。窗口只属于本线程且不获焦点。
            let hwnd = unsafe {
                CreateWindowExW(
                    WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
                    w!("STATIC"),
                    w!(""),
                    WS_POPUP | WS_THICKFRAME | WS_VISIBLE,
                    x,
                    48,
                    240,
                    160,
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

    fn process_handle_count() -> u32 {
        let mut count = 0;
        unsafe { GetProcessHandleCount(GetCurrentProcess(), &mut count) }
            .expect("读取本进程句柄数失败");
        count
    }

    pub(super) fn run() {
        assert_eq!(ensure_per_monitor_v2_aware(), 0, "隔离工具设置 PMv2 失败");
        let mut first = TestWindow::create(48);
        let mut second = TestWindow::create(312);
        let (first_hwnd, second_hwnd) = (first.hwnd(), second.hwnd());
        let snapshot = read_window_snapshot(first_hwnd).expect("读取首个隔离窗口失败");
        let other = read_window_snapshot(second_hwnd).expect("读取第二个隔离窗口失败");
        assert_eq!(snapshot.state, WindowState::Normal);
        assert_eq!(snapshot.placement.show_cmd, SW_SHOWNORMAL.0 as u32);
        let [left, top, right, bottom] = snapshot.placement.normal_rect;
        assert!(right > left && bottom > top);
        let WindowFrame::Current(frame) = snapshot.frame else {
            panic!("隔离窗口缺少当前边框");
        };
        let mut outer = RECT::default();
        unsafe { GetWindowRect(first_hwnd, &mut outer) }.expect("直接回读隔离窗口外框失败");
        assert_eq!(
            (
                frame.outer.x,
                frame.outer.y,
                frame.outer.width,
                frame.outer.height
            ),
            (
                outer.left,
                outer.top,
                outer.right - outer.left,
                outer.bottom - outer.top
            )
        );
        assert!(frame.visible.width > 0 && frame.visible.height > 0);
        verify_window_identity(first_hwnd, &snapshot.identity).expect("有效身份复核失败");
        match frame.source {
            FrameSource::Dwm => println!("有效窗口与身份：通过（DWM）"),
            FrameSource::OuterFallback { .. } => println!("有效窗口与身份：通过（外框回退）"),
        }
        assert_eq!(
            verify_window_identity(first_hwnd, &other.identity),
            Err(SnapshotError::IdentityMismatch)
        );
        println!("错误身份拒绝：通过");

        let handles_before = process_handle_count();
        for _ in 0..64 {
            read_window_snapshot(first_hwnd).expect("重复读取失败");
            verify_window_identity(first_hwnd, &snapshot.identity).expect("重复复核失败");
        }
        assert_eq!(process_handle_count(), handles_before, "本进程句柄数变化");

        first.close();
        second.close();
        assert!(!unsafe { IsWindow(first_hwnd) }.as_bool());
        assert!(!unsafe { IsWindow(second_hwnd) }.as_bool());
        assert_eq!(
            read_window_snapshot(first_hwnd),
            Err(SnapshotError::WindowGone)
        );
        assert_eq!(
            verify_window_identity(first_hwnd, &snapshot.identity),
            Err(SnapshotError::WindowGone)
        );
        println!("关闭后读取和复核拒绝：通过");
        println!("资源清理：通过");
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
