//! 注册成功即建立清理边界。报错对话框出现前结束本次面板资源的占用。
use super::*;
use windows::core::PCWSTR;

thread_local! {
    static STOPPED: Cell<bool> = const { Cell::new(false) };
    static WINDOW: Cell<Option<HWND>> = const { Cell::new(None) };
}

pub(super) fn stopped() {
    STOPPED.set(true);
}

pub(super) fn destroyed() {
    // 清理失败启动时不向随后的错误框投递 WM_QUIT。
    if WINDOW.take().is_some() {
        unsafe { PostQuitMessage(0) };
    }
}

struct Guard {
    instance: HINSTANCE,
    class: PCWSTR,
    worker: Option<std::thread::JoinHandle<()>>,
}

impl Drop for Guard {
    fn drop(&mut self) {
        STOPPING.set(true);
        manage::disconnect();
        CONTROL.take();
        RX.take();
        unsafe {
            if let Some(hwnd) = WINDOW.take() {
                // WM_DESTROY 同样负责撤掉托盘和快捷键，正常退出不会二次销毁。
                let _ = DestroyWindow(hwnd);
            }
            groups::finish();
            if let Some(worker) = self.worker.take() {
                let _ = worker.join();
            }
            layout::release();
            let _ = UnregisterClassW(self.class, self.instance);
        }
    }
}

pub(super) unsafe fn open(
    publisher: Option<crate::tray_session::Publisher>,
    login: bool,
) -> Result<(), &'static str> {
    let failed = "无法打开智能适配面板。";
    // 管理宿主已在 Tauri 初始化前设定进程 DPI，此处只核验新线程。
    let level = if publisher.is_some() {
        crate::current_thread_dpi_awareness()
    } else {
        ensure_and_verify_pm_v2().actual_level
    };
    if !level.is_pm_v2() {
        return Err("系统缩放无法核实。");
    }
    let _only = SingleInstanceGuard::acquire()
        .map_err(|_| failed)?
        .ok_or("适窗已在运行，请从系统托盘打开或退出其他版本。")?;
    if login && (!popup::hosted() || !crate::tray_session::control::login::enabled()) {
        return Err(failed);
    }
    STOPPED.set(false);
    let instance = HINSTANCE(GetModuleHandleW(None).map_err(|_| failed)?.0);
    let wc = WNDCLASSW {
        hInstance: instance,
        lpfnWndProc: Some(proc),
        hCursor: LoadCursorW(None, IDC_ARROW).map_err(|_| failed)?,
        hbrBackground: HBRUSH(GetStockObject(WHITE_BRUSH).0),
        lpszClassName: w!("AdaptiveWM.SmartTray"),
        ..Default::default()
    };
    if RegisterClassW(&wc) == 0 {
        return Err(failed);
    }
    let mut guard = Guard {
        instance,
        class: wc.lpszClassName,
        worker: None,
    };
    let hwnd = layout::create(instance, wc.lpszClassName)?;
    WINDOW.set(Some(hwnd));
    let key_error = key_page::setup(hwnd, popup::hosted());
    refresh_buttons(hwnd);
    // 登录必须先有可见的退出入口和可用的快捷键，才允许启动引擎。
    if login && key_error.is_some() {
        return Err(failed);
    }
    tray::install(hwnd, !login);
    if login && !tray::ready() {
        return Err(failed);
    }
    let raw = hwnd.0 as usize;
    let (tx, rx) = mpsc::channel();
    RX.replace(Some(rx));
    let route = publisher
        .as_ref()
        .map(|session| (session.route.clone(), session.invalidate.clone()));
    let (ctrl, worker) = Controller::new(
        0,
        publisher.is_some(),
        key_page::available(),
        move |event| {
            if let Some(session) = &publisher {
                session.observe(&event);
            }
            if tx.send(event).is_ok() {
                let _ = PostMessageW(HWND(raw as _), UPDATE, WPARAM(0), LPARAM(0));
            }
        },
    )?;
    guard.worker = Some(worker);
    let _connection = route.map(|route| manage::connect(route, &ctrl, raw));
    CONTROL.replace(Some(ctrl));
    tray_button(hwnd);
    // 锁、路由和托盘就绪后才请求首页。原生顶层窗从创建起就不可见，不先显示再隐藏。
    if !login {
        if menu::start_on_home(popup::hosted(), tray::ready(), key_error) {
            popup::open(hwnd);
        } else {
            let _ = ShowWindow(hwnd, SW_SHOWNORMAL);
        }
    }
    let mut msg = MSG::default();
    loop {
        match GetMessageW(&mut msg, None, 0, 0).0 {
            -1 => return Err(failed),
            0 => break,
            _ if msg.message == WM_HOTKEY || !IsDialogMessageW(hwnd, &msg).as_bool() => {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            _ => {}
        }
    }
    // 用户确认强制退出时保留既有行为，不等可能卡住的引擎。
    if WINDOW.get().is_none() && !STOPPED.get() {
        guard.worker.take();
    }
    Ok(())
}
