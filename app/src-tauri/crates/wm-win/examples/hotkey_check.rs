//! 由主管显式运行的隔离热键检查：只用 `Ctrl+Alt+Shift+F19/F20/F21`，只与自建
//! 消息窗口交互，绝不碰外部窗口或常用热键；执行者只编译、不运行（任务 83a）。
//! 链路：占位触发启动 1409 跳过 -> 互换 -> 真实回调 -> 暂停忽略 -> 1409 回滚 -> 零残留。
#[cfg(windows)]
mod check {
    use std::ffi::c_void;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::mpsc::{channel, Receiver, Sender};
    use std::sync::Arc;
    use std::thread::{self, JoinHandle};
    use std::time::Duration;
    use windows::core::PCWSTR;
    use windows::Win32::Foundation::{
        GetLastError, SetLastError, ERROR_SUCCESS, HINSTANCE, HWND, LPARAM, LRESULT, WPARAM,
    };
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        RegisterHotKey, SendInput, UnregisterHotKey, HOT_KEY_MODIFIERS, INPUT, INPUT_0,
        INPUT_KEYBOARD, KEYBDINPUT, KEYBD_EVENT_FLAGS, KEYEVENTF_KEYUP, VIRTUAL_KEY, VK_CONTROL,
        VK_F19, VK_MENU, VK_SHIFT,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, PeekMessageW, HWND_MESSAGE, MSG,
        PEEK_MESSAGE_REMOVE_TYPE, WINDOW_EX_STYLE, WINDOW_STYLE, WNDPROC,
    };
    use wm_core::hotkey::{BindingTable, HotkeyCombo};
    use wm_win::hotkey::{
        HotkeyLogEntry, HotkeyLogger, RebindOutcome, StartupSkipReason, Win32HotkeyRuntime,
    };

    const OCCUPIER_ID: i32 = 0x7001;

    const PROBE_ID: i32 = 0x7002;
    /// 占位与探针共用的原始注册（清零错误码、失败紧读码，与引擎约定一致）。
    fn register_raw(hwnd: HWND, id: i32, combo: HotkeyCombo) -> Result<(), u32> {
        let result = unsafe {
            SetLastError(ERROR_SUCCESS);
            RegisterHotKey(
                hwnd,
                id,
                HOT_KEY_MODIFIERS(u32::from(combo.register_modifiers(false))),
                u32::from(combo.vk()),
            )
        };
        match result {
            Ok(()) => Ok(()),
            Err(_) => Err(unsafe { GetLastError() }.0),
        }
    }

    fn unregister_raw(hwnd: HWND, id: i32) -> Result<(), u32> {
        let result = unsafe {
            SetLastError(ERROR_SUCCESS);
            UnregisterHotKey(hwnd, id)
        };
        match result {
            Ok(()) => Ok(()),
            Err(_) => Err(unsafe { GetLastError() }.0),
        }
    }
    /// 本地等价声明的 `WNDCLASSW`（`RegisterClassW` 绑定受 Gdi feature 门控）。
    #[repr(C)]
    struct NativeWndClassW {
        style: u32,
        wndproc: WNDPROC,
        class_extra: i32,
        window_extra: i32,
        instance: HINSTANCE,
        icon: *mut c_void,
        cursor: *mut c_void,
        background: *mut c_void,
        menu_name: *const u16,
        class_name: *const u16,
    }
    #[link(name = "user32")]
    extern "system" {
        fn RegisterClassW(class: *const NativeWndClassW) -> u16;
        fn UnregisterClassW(class_name: *const u16, instance: *mut c_void) -> i32;
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn GetModuleHandleW(module_name: *const u16) -> *mut c_void;
    }
    unsafe extern "system" fn occupier_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
    }
    /// 占位线程自建的消息窗口：类仅本实例可见，退出时毁窗并注销类。
    struct MessageWindow {
        hwnd: HWND,
        class_name: Vec<u16>,
        instance: HINSTANCE,
    }

    impl MessageWindow {
        fn create() -> Result<Self, u32> {
            static NEXT: AtomicUsize = AtomicUsize::new(0);
            let serial = NEXT.fetch_add(1, Ordering::Relaxed);
            let name = format!("AdaptiveWM_HotkeyCheck_{}_{}", std::process::id(), serial);
            let class_name: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
            let class_ptr = class_name.as_ptr();
            let instance = HINSTANCE(unsafe { GetModuleHandleW(std::ptr::null()) });
            let class = NativeWndClassW {
                style: 0,
                wndproc: Some(occupier_proc),
                class_extra: 0,
                window_extra: 0,
                instance,
                icon: std::ptr::null_mut(),
                cursor: std::ptr::null_mut(),
                background: std::ptr::null_mut(),
                menu_name: std::ptr::null(),
                class_name: class_ptr,
            };
            if unsafe { RegisterClassW(&class) } == 0 {
                return Err(unsafe { GetLastError() }.0);
            }
            let hwnd = unsafe {
                CreateWindowExW(
                    WINDOW_EX_STYLE(0),
                    PCWSTR(class_ptr),
                    PCWSTR(class_ptr),
                    WINDOW_STYLE(0),
                    0,
                    0,
                    0,
                    0,
                    HWND_MESSAGE,
                    None,
                    instance,
                    None,
                )
            };
            match hwnd {
                Ok(hwnd) => Ok(Self {
                    hwnd,
                    class_name,
                    instance,
                }),
                Err(_) => {
                    let code = unsafe { GetLastError() }.0;
                    let _ = unsafe { UnregisterClassW(class_ptr, instance.0) };
                    Err(code)
                }
            }
        }
    }

    impl Drop for MessageWindow {
        fn drop(&mut self) {
            let _ = unsafe { DestroyWindow(self.hwnd) };
            let _ = unsafe { UnregisterClassW(self.class_name.as_ptr(), self.instance.0) };
        }
    }
    /// 独立占位线程：自建消息窗原始注册测试键，收到释放信号才注销退出。
    struct Occupier {
        release: Sender<()>,
        thread: Option<JoinHandle<()>>,
    }

    impl Occupier {
        fn start(combo: HotkeyCombo) -> Self {
            let (ready_tx, ready_rx) = channel::<Result<(), u32>>();
            let (release_tx, release_rx) = channel::<()>();
            let thread = thread::spawn(move || {
                let window = match MessageWindow::create() {
                    Ok(window) => window,
                    Err(code) => {
                        let _ = ready_tx.send(Err(code));
                        return;
                    }
                };
                if let Err(code) = register_raw(window.hwnd, OCCUPIER_ID, combo) {
                    let _ = ready_tx.send(Err(code));
                    return;
                }
                let _ = ready_tx.send(Ok(()));
                let _ = release_rx.recv();
                let _ = unregister_raw(window.hwnd, OCCUPIER_ID);
            });
            match ready_rx.recv() {
                Ok(Ok(())) => Self {
                    release: release_tx,
                    thread: Some(thread),
                },
                Ok(Err(code)) => panic!("占位线程注册测试键失败: code={code}"),
                Err(_) => panic!("占位线程建窗阶段退出"),
            }
        }
        fn stop(mut self) {
            let _ = self.release.send(());
            self.thread
                .take()
                .expect("占位线程句柄应在")
                .join()
                .expect("占位线程不应 panic");
        }
    }

    impl Drop for Occupier {
        fn drop(&mut self) {
            if let Some(thread) = self.thread.take() {
                let _ = self.release.send(());
                let _ = thread.join();
            }
        }
    }
    /// 按下守卫：记录已按下的虚拟键，析构时按逆序必全部抬起（含修饰键）。
    #[derive(Default)]
    struct KeyGuard {
        pressed: Vec<VIRTUAL_KEY>,
    }

    impl KeyGuard {
        fn down(&mut self, vk: VIRTUAL_KEY) {
            assert_eq!(send_key(vk, false), 1, "SendInput 应完整注入一个按键事件");
            self.pressed.push(vk);
        }
        fn release_all(&mut self) {
            for vk in self.pressed.drain(..).rev() {
                let sent = send_key(vk, true);
                if !std::thread::panicking() {
                    assert_eq!(sent, 1, "SendInput 应完整注入一个按键事件");
                }
            }
        }
    }

    impl Drop for KeyGuard {
        fn drop(&mut self) {
            self.release_all();
        }
    }

    fn send_key(vk: VIRTUAL_KEY, key_up: bool) -> u32 {
        let input = INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: vk,
                    wScan: 0,
                    dwFlags: if key_up {
                        KEYEVENTF_KEYUP
                    } else {
                        KEYBD_EVENT_FLAGS(0)
                    },
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        };
        unsafe { SendInput(&[input], std::mem::size_of::<INPUT>() as i32) }
    }
    /// 合成 `Ctrl+Alt+Shift+<vk>`：修饰先按、目标键入，短暂保持后逆序全抬起。
    fn press_combo(vk: VIRTUAL_KEY) {
        let mut guard = KeyGuard::default();
        guard.down(VK_CONTROL);
        guard.down(VK_MENU);
        guard.down(VK_SHIFT);
        guard.down(vk);
        thread::sleep(Duration::from_millis(80));
        guard.release_all();
    }
    /// 控制台日志：只打印匿名条目字段，正好演示脱敏边界。
    struct PrintLogger;

    impl HotkeyLogger for PrintLogger {
        fn record_hotkey_event(&self, entry: &HotkeyLogEntry) {
            println!(
                "  日志 action={} combo={} stage={:?} ok={} err={:?}",
                entry.action, entry.combo, entry.stage, entry.succeeded, entry.last_error
            );
        }
    }

    fn expect_event(rx: &Receiver<(String, HotkeyCombo)>, action: &str, combo: HotkeyCombo) {
        match rx.recv_timeout(Duration::from_secs(5)) {
            Ok((got_action, got_combo)) => {
                assert_eq!(got_action, action, "回调动作应为 {action}");
                assert_eq!(got_combo, combo, "回调组合应为 {combo}");
            }
            Err(error) => panic!("等待真实 WM_HOTKEY 回调超时: {error:?}"),
        }
    }
    /// 零残留探针：null HWND 原始注册应立即可用，验完立即注销。
    fn assert_combo_free(combo: HotkeyCombo) {
        // null HWND 的热键归本线程，先 PeekMessage 逼系统建好本线程消息队列。
        let mut message = MSG::default();
        let _ = unsafe { PeekMessageW(&mut message, None, 0, 0, PEEK_MESSAGE_REMOVE_TYPE(0)) };
        let null_hwnd = HWND(std::ptr::null_mut());
        register_raw(null_hwnd, PROBE_ID, combo)
            .unwrap_or_else(|code| panic!("探针注册 {combo} 应成功（零残留）: code={code}"));
        unregister_raw(null_hwnd, PROBE_ID).expect("探针注销应成功");
    }

    fn parse(text: &str) -> HotkeyCombo {
        HotkeyCombo::parse(text).expect("测试组合必须合法")
    }

    fn binding(action: &str, combo: HotkeyCombo) -> (String, HotkeyCombo) {
        (action.to_string(), combo)
    }

    pub(super) fn run() {
        let f19 = parse("Ctrl+Alt+Shift+F19");
        let f20 = parse("Ctrl+Alt+Shift+F20");
        let f21 = parse("Ctrl+Alt+Shift+F21");
        println!("隔离热键检查：仅使用 {f19} / {f20} / {f21}，不触碰任何外部窗口。");
        // 1) 占位线程先占 F19：启动注册该项应以 1409 跳过，F20 一项正常注册。
        let occupier = Occupier::start(f19);
        let (event_tx, event_rx) = channel::<(String, HotkeyCombo)>();
        let on_hotkey = Arc::new(move |action: String, combo: HotkeyCombo| {
            let _ = event_tx.send((action, combo));
        });
        let mut runtime =
            Win32HotkeyRuntime::new(Arc::new(PrintLogger), on_hotkey).expect("运行时应启动");
        let startup: BindingTable = [binding("alpha", f19), binding("beta", f20)]
            .into_iter()
            .collect();
        let report = runtime.register_startup(&startup).expect("启动注册应答应");
        assert_eq!(report.registered, ["beta".to_string()]);
        assert_eq!(report.skipped.len(), 1);
        assert_eq!(report.skipped[0].action, "alpha");
        assert_eq!(
            report.skipped[0].reason,
            StartupSkipReason::AlreadyRegistered
        );
        println!("场景「启动占键仅跳过该项」：通过");
        // 2) 释放占位后互换两键：先全注销再全注册，应整表生效。
        occupier.stop();
        let swapped: BindingTable = [binding("alpha", f20), binding("beta", f19)]
            .into_iter()
            .collect();
        match runtime.rebind_atomic(&swapped).expect("互换应答应") {
            RebindOutcome::Applied { active } => assert_eq!(active, swapped),
            other => panic!("互换应 Applied，实际: {other:?}"),
        }
        println!("场景「运行中互换两键」：通过");
        // 3) 真实回调：合成 F19 应分发到互换后的 beta（现绑 F19）。
        press_combo(VK_F19);
        expect_event(&event_rx, "beta", f19);
        println!("场景「真实 WM_HOTKEY 回调送达」：通过");
        // 4) 暂停保留注册但忽略回调；恢复后再次合成应正常分发。
        runtime.set_paused(true).expect("暂停应答应");
        press_combo(VK_F19);
        match event_rx.recv_timeout(Duration::from_secs(1)) {
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
            Ok((action, combo)) => panic!("暂停态不应分发: {action} {combo}"),
            Err(error) => panic!("等待暂停态静默时通道异常: {error:?}"),
        }
        runtime.set_paused(false).expect("恢复应答应");
        press_combo(VK_F19);
        expect_event(&event_rx, "beta", f19);
        println!("场景「暂停忽略且恢复分发」：通过");
        // 5) 占位 F21 后把 alpha 改向 F21：运行中 1409 应原子回滚回互换表。
        let occupier = Occupier::start(f21);
        let target: BindingTable = [binding("alpha", f21), binding("beta", f19)]
            .into_iter()
            .collect();
        match runtime.rebind_atomic(&target).expect("回滚场景应答应") {
            RebindOutcome::RolledBack {
                failed_action,
                failed_combo,
                active,
                ..
            } => {
                assert_eq!(failed_action, "alpha");
                assert_eq!(failed_combo, f21);
                assert_eq!(active, swapped);
            }
            other => panic!("应 RolledBack，实际: {other:?}"),
        }
        assert_eq!(runtime.active_registered().expect("回读应答应"), swapped);
        occupier.stop();
        println!("场景「运行中 1409 原子回滚」：通过");
        // 6) 退出后探针：三键均可立即重新注册，证明零热键残留。
        runtime.shutdown().expect("退出应答应");
        assert_combo_free(f19);
        assert_combo_free(f20);
        assert_combo_free(f21);
        println!("场景「shutdown 后零残留探针」：通过");
        println!("热键隔离检查：全部通过");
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
