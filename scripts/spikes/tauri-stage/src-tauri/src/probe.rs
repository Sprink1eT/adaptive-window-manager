//! 命令行只读 UIA 探针：对“用户点选的一个窗口”（--pick）或夹具成员（--members）输出脱敏结果。
//! 输出只含控件类型、层级、可见性、矩形、推断栏数、未知/超时、耗时——没有任何文本、标题或 URL。
use crate::adapter::{registry::Registry, uia, winid};
use serde_json::{json, Value};
use std::io::Write;
use std::path::Path;
use std::time::Duration;
use windows::core::{w, BOOL};
use windows::Win32::Foundation::{HWND, LPARAM, POINT};
use windows::Win32::Storage::FileSystem::{CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_GENERIC_WRITE, FILE_SHARE_WRITE, OPEN_EXISTING};
use windows::Win32::System::Console::{AttachConsole, SetStdHandle, ATTACH_PARENT_PROCESS, STD_OUTPUT_HANDLE};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetAncestor, GetCursorPos, GetWindow, GetWindowThreadProcessId, IsWindowVisible, WindowFromPoint, GA_ROOT,
    GW_OWNER,
};

/// Release 是 GUI 子系统，没有控制台；从终端启动时挂到父控制台，输出才看得见。
fn attach_console() {
    unsafe {
        if AttachConsole(ATTACH_PARENT_PROCESS).is_ok() {
            if let Ok(h) = CreateFileW(w!("CONOUT$"), FILE_GENERIC_WRITE.0, FILE_SHARE_WRITE, None, OPEN_EXISTING, FILE_ATTRIBUTE_NORMAL, None) {
                let _ = SetStdHandle(STD_OUTPUT_HANDLE, h);
            }
        }
    }
}

fn pick_window() -> Option<isize> {
    println!("请在 20 秒内用鼠标左键点一下要分析的窗口（点击本身会正常交给该窗口）…");
    let start = std::time::Instant::now();
    let down = || unsafe { GetAsyncKeyState(VK_LBUTTON.0 as i32) } as u16 & 0x8000 != 0;
    while !down() {
        if start.elapsed() > Duration::from_secs(20) {
            return None;
        }
        std::thread::sleep(Duration::from_millis(15));
    }
    let mut p = POINT::default();
    unsafe {
        GetCursorPos(&mut p).ok()?;
        let root = GetAncestor(WindowFromPoint(p), GA_ROOT);
        (!root.0.is_null()).then_some(root.0 as isize)
    }
}

/// 找某进程的第一个可见顶层无属主窗口（用于分析“我自己启动的”样例进程，不必手点）。
fn window_of_pid(pid: u32) -> Option<isize> {
    struct Find { pid: u32, found: isize }
    unsafe extern "system" fn cb(h: HWND, lp: LPARAM) -> BOOL {
        let f = &mut *(lp.0 as *mut Find);
        let mut p = 0u32;
        GetWindowThreadProcessId(h, Some(&mut p));
        let top = GetWindow(h, GW_OWNER).map_or(true, |o| o.0.is_null());
        if p == f.pid && IsWindowVisible(h).as_bool() && top {
            f.found = h.0 as isize;
            return false.into();
        }
        true.into()
    }
    let mut f = Find { pid, found: 0 };
    unsafe { let _ = EnumWindows(Some(cb), LPARAM(&mut f as *mut Find as isize)); }
    (f.found != 0).then_some(f.found)
}

fn node_json(n: &crate::logic::uia_infer::Node) -> Value {
    json!({ "d": n.depth, "type": n.kind, "visible": !n.offscreen,
            "rect": [n.rect.left, n.rect.top, n.rect.right, n.rect.bottom] })
}

fn probe_one(target: &str, hwnd: isize, repeat: u32, with_nodes: bool, hang_ms: u64) -> Value {
    let protected = winid::is_protected(hwnd);
    let fault = uia::Fault { hang_ms };
    let reads: Vec<uia::Report> = (0..repeat.max(1))
        .map(|_| uia::analyze(hwnd, Duration::from_millis(uia::BUDGET_MS), fault))
        .collect();
    let first = &reads[0];
    let (outcome, columns, reason) = match first.outcome {
        uia::Outcome::Columns(n) => ("columns", Some(n), None),
        uia::Outcome::Unknown(w) => ("unknown", None, Some(w)),
        uia::Outcome::Skipped(w) => ("skipped", None, Some(w)),
    };
    let mut v = json!({
        "target": target, "protected": protected, "outcome": outcome, "columns": columns, "reason": reason,
        "timed_out": reason == Some("超时"), "depth_used": first.depth_used, "node_count": first.nodes.len(),
        "first_read_ms": first.elapsed_ms,
        "repeat_ms": reads.iter().skip(1).map(|r| r.elapsed_ms).collect::<Vec<_>>(),
        "uia_calls": uia::calls_for(hwnd),
    });
    if with_nodes {
        v["nodes"] = Value::Array(first.nodes.iter().map(node_json).collect());
    }
    v
}

pub fn run(args: &[String], fixtures: &Path) {
    attach_console();
    let flag = |f: &str| args.iter().any(|a| a == f);
    let val = |f: &str| args.iter().position(|a| a == f).and_then(|i| args.get(i + 1)).cloned();
    let repeat = val("--repeat").and_then(|v| v.parse().ok()).unwrap_or(3);
    let hang = val("--hang-ms").and_then(|v| v.parse().ok()).unwrap_or(0);
    let mut out = Vec::new();
    if flag("--members") {
        match Registry::load(&fixtures.join("run").join("members.json")) {
            Ok(reg) => {
                for id in reg.ids() {
                    let h = reg.get(id).map_or(0, |r| r.identity.hwnd);
                    out.push(probe_one(&format!("member#{id}"), h, repeat, flag("--nodes"), hang));
                }
            }
            Err(e) => out.push(json!({ "error": e })),
        }
    } else if let Some(pid) = val("--pid").and_then(|v| v.parse::<u32>().ok()) {
        match window_of_pid(pid) {
            Some(h) => out.push(probe_one("pid-window", h, repeat, flag("--nodes"), hang)),
            None => out.push(json!({ "error": "该进程没有可见顶层窗口" })),
        }
    } else if let Some(h) = pick_window() {
        out.push(probe_one("picked", h, repeat, flag("--nodes"), hang));
    } else {
        out.push(json!({ "error": "未点选窗口" }));
    }
    let text = serde_json::to_string_pretty(&out).unwrap_or_default();
    println!("{text}");
    let _ = std::io::stdout().flush();
    if let Some(path) = val("--out") {
        let _ = std::fs::write(path, text);
    }
}
