// 每一阶段只在创建时指定尺寸，测完销毁。不移动窗口，不发送输入。
use super::*;
use std::{
    io::{self, Read},
    sync::mpsc::{self, Receiver, TryRecvError},
};
use windows_sys::{
    core::w,
    Win32::{
        Foundation::{HINSTANCE, POINT, WAIT_FAILED},
        Graphics::Gdi::ClientToScreen,
        System::LibraryLoader::GetModuleHandleW,
    },
};

const CASES: [(i32, i32); STAGES as usize] = [
    (0, 420),
    (0, 539),
    (0, 540),
    (0, 541),
    (0, 700),
    (1, 420),
    (1, 540),
    (1, 659),
    (1, 660),
    (1, 661),
    (1, 700),
];

unsafe fn pump() -> Check {
    let mut msg = MSG::default();
    while PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) != 0 {
        require(msg.message != WM_QUIT, 50)?;
        DispatchMessageW(&msg);
    }
    require(
        MsgWaitForMultipleObjects(0, null(), 0, 10, QS_ALLINPUT) != WAIT_FAILED,
        50,
    )
}

unsafe fn add_columns(list: HWND) -> Check {
    for (i, cx) in [150, 170, 160].into_iter().enumerate() {
        let col = LVCOLUMNW {
            mask: LVCF_WIDTH,
            cx,
            ..Default::default()
        };
        require(
            SendMessageW(list, LVM_INSERTCOLUMNW, i, &col as *const _ as isize) == i as isize,
            51,
        )?;
    }
    let row = LVITEMW {
        mask: LVIF_PARAM,
        ..Default::default()
    };
    require(
        SendMessageW(list, LVM_INSERTITEMW, 0, &row as *const _ as isize) == 0,
        52,
    )
}

// 只在宿主自己的 UI 线程传递本地结构。表头实际端点独立于读取方的滚动范围。
unsafe fn truth(t: Target) -> Check<[i32; 4]> {
    t.verify()?;
    let header = SendMessageW(t.list, LVM_GETHEADER, 0, 0) as HWND;
    require(
        t.owns(header, "SysHeader32")
            && GetParent(header) == t.list
            && SendMessageW(header, HDM_GETITEMCOUNT, 0, 0) == 3,
        53,
    )?;
    let mut client = RECT::default();
    let mut origin = POINT::default();
    require(
        GetClientRect(t.list, &mut client) != 0 && ClientToScreen(t.list, &mut origin) != 0,
        54,
    )?;
    let mut ends = [0; 2];
    for (n, i) in [0, 2].into_iter().enumerate() {
        let mut rect = RECT::default();
        require(
            SendMessageW(header, HDM_GETITEMRECT, i, &mut rect as *mut _ as isize) != 0,
            55,
        )?;
        let mut point = POINT {
            x: if n == 0 { rect.left } else { rect.right },
            y: 0,
        };
        require(ClientToScreen(header, &mut point) != 0, 56)?;
        ends[n] = point.x - origin.x;
    }
    let [left, right] = ends;
    require(right > left && client.right > 0, 57)?;
    Ok([
        left,
        right,
        client.right,
        (left >= 0 && right <= client.right) as i32,
    ])
}

fn reply(frame: String) -> Check {
    let mut pipe = io::stdout().lock();
    writeln!(pipe, "{frame}")
        .and_then(|_| pipe.flush())
        .map_err(|_| 58)
}

unsafe fn measure(t: Target, stage: u8, ack: &Receiver<u8>) -> Check<[i32; 4]> {
    t.verify()?;
    add_columns(t.list)?;
    let settle = Instant::now();
    while settle.elapsed() < Duration::from_millis(60) {
        pump()?;
    }
    let before = truth(t)?;
    let since = GetTickCount64() as i64;
    reply(format!(
        "{stage} {} {} {} {since}",
        t.tid, t.root as isize, t.list as isize
    ))?;
    loop {
        require(GetTickCount64() as i64 - since < 2 * FRESH_MS, 59)?;
        match ack.try_recv() {
            Ok(id) if id == stage => break,
            Err(TryRecvError::Empty) => pump()?,
            _ => return Err(60),
        }
    }
    require(before == truth(t)?, 61)?;
    Ok(before)
}

unsafe fn stage(instance: HINSTANCE, id: u8, layout: i32, outer: i32, ack: &Receiver<u8>) -> Check {
    isolated()?;
    // 同一起点和列宽。布局 0 给表格全部增量，布局 1 只给一半，其余留作侧栏。
    let width = 360 + (outer - 420) / (1 + layout);
    let root = CreateWindowExW(
        WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
        w!("AWM400Report"),
        null(),
        WS_POPUP | WS_VISIBLE | WS_CLIPCHILDREN,
        12,
        12,
        outer,
        160,
        null_mut(),
        null_mut(),
        instance,
        null(),
    );
    require(!root.is_null(), 62)?;
    let list = CreateWindowExW(
        0,
        WC_LISTVIEWW,
        null(),
        WS_CHILD | WS_VISIBLE | LVS_REPORT | LVS_NOSORTHEADER,
        8,
        8,
        width,
        140,
        root,
        null_mut(),
        instance,
        null(),
    );
    let target = Target {
        root,
        list,
        pid: std::process::id(),
        tid: GetCurrentThreadId(),
    };
    let result = measure(target, id, ack);
    require(
        target.owns(root, "AWM400Report")
            && DestroyWindow(root) != 0
            && IsWindow(root) == 0
            && IsWindow(list) == 0,
        63,
    )?;
    let [left, right, client, fits] = result?;
    reply(format!("{id} {layout} {left} {right} {client} {fits}"))
}

pub(super) unsafe fn run() -> Check {
    let instance = GetModuleHandleW(null());
    let class = WNDCLASSW {
        lpfnWndProc: Some(DefWindowProcW),
        hInstance: instance,
        lpszClassName: w!("AWM400Report"),
        ..Default::default()
    };
    require(!instance.is_null() && RegisterClassW(&class) != 0, 65)?;
    require(
        InitCommonControlsEx(&INITCOMMONCONTROLSEX {
            dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32,
            dwICC: ICC_LISTVIEW_CLASSES,
        }) != 0,
        66,
    )?;

    // 管道等待放到后台，UI 线程持续处理本阶段的限时列宽查询。
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let mut byte = [0u8];
        let mut input = io::stdin().lock();
        while input.read_exact(&mut byte).is_ok() && tx.send(byte[0]).is_ok() {}
    });
    for (id, (layout, outer)) in CASES.into_iter().enumerate() {
        stage(instance, id as u8, layout, outer, &rx)?;
    }
    isolated()
}
