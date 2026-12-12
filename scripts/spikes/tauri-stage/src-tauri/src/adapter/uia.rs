//! 只读 UIA 分析器：只取控件类型、层级、可见性与矩形，不读名称、文本、值、URL，更不保存完整树。
//! 后台线程 + 有限并发 + 超时：卡住的应用只会占住一个工作线程，结果过期即丢弃，不阻塞调用方。
use super::winid::{is_protected, to_hwnd};
use crate::logic::uia_infer::{infer_columns, Inference, Node, Rect};
use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{mpsc, Mutex};
use std::time::{Duration, Instant};
use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED};
use windows::Win32::UI::Accessibility::*;

/// 首轮等待预算（报告建议 300 ms）。
pub const BUDGET_MS: u64 = 300;
const FIRST_DEPTH: u8 = 3;
const DEEP_DEPTH: u8 = 5;
const MAX_NODES: usize = 600;
/// 同时最多这么多个读取在途；再多就直接报“忙”，避免每次悬停都新增卡住的线程
const MAX_IN_FLIGHT: usize = 2;

static IN_FLIGHT: AtomicUsize = AtomicUsize::new(0);
static CALLS: Mutex<Option<HashMap<isize, u32>>> = Mutex::new(None);

/// 某窗口被真正发起过多少次 UIA 读取（受保护窗口必须为 0）。
pub fn calls_for(hwnd: isize) -> u32 {
    CALLS.lock().unwrap().as_ref().and_then(|m| m.get(&hwnd).copied()).unwrap_or(0)
}

fn count_call(hwnd: isize) {
    *CALLS.lock().unwrap().get_or_insert_with(HashMap::new).entry(hwnd).or_insert(0) += 1;
}

#[derive(Clone, Debug)]
pub enum Outcome {
    Columns(u8),
    /// 明确的“未知”，不假设一栏。原因只用固定短语，不含窗口内容
    Unknown(&'static str),
    Skipped(&'static str),
}

#[derive(Clone, Debug)]
pub struct Report {
    pub outcome: Outcome,
    pub nodes: Vec<Node>,
    pub window: Rect,
    pub depth_used: u8,
    pub elapsed_ms: f64,
}

/// 故障注入：模拟 UIA 卡住（工作线程睡过预算）。
#[derive(Clone, Copy, Default)]
pub struct Fault {
    pub hang_ms: u64,
}

fn kind_name(id: UIA_CONTROLTYPE_ID) -> &'static str {
    match id.0 {
        50000 => "Button", 50002 => "CheckBox", 50003 => "ComboBox", 50004 => "Edit", 50006 => "Image",
        50007 => "ListItem", 50008 => "List", 50011 => "MenuItem", 50014 => "ScrollBar", 50018 => "Tab",
        50019 => "TabItem", 50020 => "Text", 50021 => "ToolBar", 50023 => "Tree", 50024 => "TreeItem",
        50025 => "Custom", 50026 => "Group", 50028 => "DataGrid", 50030 => "Document", 50032 => "Window",
        50033 => "Pane", 50034 => "Header", 50036 => "Table", 50037 => "TitleBar",
        _ => "Other",
    }
}

fn rel(r: windows::Win32::Foundation::RECT, o: windows::Win32::Foundation::RECT) -> Rect {
    Rect { left: r.left - o.left, top: r.top - o.top, right: r.right - o.left, bottom: r.bottom - o.top }
}

struct Walk<'a> {
    walker: &'a IUIAutomationTreeWalker,
    cache: &'a IUIAutomationCacheRequest,
    origin: windows::Win32::Foundation::RECT,
    deadline: Instant,
    max_depth: u8,
    nodes: Vec<Node>,
    timed_out: bool,
}

impl Walk<'_> {
    fn visit(&mut self, parent: &IUIAutomationElement, depth: u8) -> windows::core::Result<()> {
        if depth > self.max_depth {
            return Ok(());
        }
        let mut child = unsafe { self.walker.GetFirstChildElementBuildCache(parent, self.cache) }.ok();
        while let Some(el) = child {
            if Instant::now() >= self.deadline || self.nodes.len() >= MAX_NODES {
                self.timed_out = Instant::now() >= self.deadline;
                return Ok(());
            }
            let (kind, off, rect) = unsafe { (el.CachedControlType()?, el.CachedIsOffscreen()?, el.CachedBoundingRectangle()?) };
            self.nodes.push(Node { depth, kind: kind_name(kind), offscreen: off.as_bool(), rect: rel(rect, self.origin) });
            self.visit(&el, depth + 1)?;
            child = unsafe { self.walker.GetNextSiblingElementBuildCache(&el, self.cache) }.ok();
        }
        Ok(())
    }
}

fn read_tree(hwnd: isize, deadline: Instant, fault: Fault) -> Result<Report, &'static str> {
    let start = Instant::now();
    if fault.hang_ms > 0 {
        std::thread::sleep(Duration::from_millis(fault.hang_ms));
    }
    unsafe {
        let uia: IUIAutomation = CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER).map_err(|_| "UIA 不可用")?;
        let cache = uia.CreateCacheRequest().map_err(|_| "UIA 缓存请求失败")?;
        for p in [UIA_ControlTypePropertyId, UIA_BoundingRectanglePropertyId, UIA_IsOffscreenPropertyId] {
            cache.AddProperty(p).map_err(|_| "UIA 属性登记失败")?;
        }
        let root = uia.ElementFromHandleBuildCache(to_hwnd(hwnd), &cache).map_err(|_| "无法取得窗口元素")?;
        let origin = root.CachedBoundingRectangle().map_err(|_| "无法取得窗口矩形")?;
        let window = rel(origin, origin);
        let walker = uia.RawViewWalker().map_err(|_| "UIA 遍历器失败")?;
        let (mut nodes, mut depth_used) = (Vec::new(), FIRST_DEPTH);
        for depth in [FIRST_DEPTH, DEEP_DEPTH] {
            let mut walk = Walk { walker: &walker, cache: &cache, origin, deadline, max_depth: depth, nodes: Vec::new(), timed_out: false };
            walk.visit(&root, 1).map_err(|_| "读取控件失败")?;
            nodes = walk.nodes;
            depth_used = depth;
            if walk.timed_out {
                return Err("超时");
            }
            // 3 层已能判断就不再深入（少读就少打扰应用）
            if matches!(infer_columns(window, &nodes), Inference::Columns(_)) {
                break;
            }
        }
        let outcome = match infer_columns(window, &nodes) {
            Inference::Columns(n) => Outcome::Columns(n),
            Inference::Unknown(why) => Outcome::Unknown(why),
        };
        Ok(Report { outcome, nodes, window, depth_used, elapsed_ms: start.elapsed().as_secs_f64() * 1000.0 })
    }
}

struct InFlight;
impl InFlight {
    fn acquire() -> Option<Self> {
        (IN_FLIGHT.fetch_add(1, Ordering::SeqCst) < MAX_IN_FLIGHT).then_some(Self).or_else(|| {
            IN_FLIGHT.fetch_sub(1, Ordering::SeqCst);
            None
        })
    }
}
impl Drop for InFlight {
    fn drop(&mut self) {
        IN_FLIGHT.fetch_sub(1, Ordering::SeqCst);
    }
}

fn skipped(why: &'static str, started: Instant) -> Report {
    let zero = Rect { left: 0, top: 0, right: 0, bottom: 0 };
    Report { outcome: Outcome::Skipped(why), nodes: vec![], window: zero, depth_used: 0, elapsed_ms: started.elapsed().as_secs_f64() * 1000.0 }
}

/// 对一个明确选择的窗口做只读分析。受保护窗口在这里直接跳过，且不计入 UIA 调用次数。
pub fn analyze(hwnd: isize, budget: Duration, fault: Fault) -> Report {
    let started = Instant::now();
    if is_protected(hwnd) {
        return skipped("隐私跳过", started);
    }
    let Some(slot) = InFlight::acquire() else { return skipped("忙：已有读取在途", started) };
    count_call(hwnd);
    let (tx, rx) = mpsc::channel();
    let deadline = started + budget;
    std::thread::spawn(move || {
        let _slot = slot; // 线程结束（含卡住后终于返回）才释放并发名额
        let com = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok();
        let _ = tx.send(read_tree(hwnd, deadline, fault));
        if com {
            unsafe { CoUninitialize() };
        }
    });
    match rx.recv_timeout(budget) {
        Ok(Ok(report)) => Report { elapsed_ms: started.elapsed().as_secs_f64() * 1000.0, ..report },
        Ok(Err(why)) => Report { outcome: Outcome::Unknown(why), ..skipped("", started) },
        // 过期结果：接收端随之丢弃，晚到的 send 会失败，不会被误用
        Err(_) => Report { outcome: Outcome::Unknown("超时"), ..skipped("", started) },
    }
}

/// 预热：第一次创建 CUIAutomation 要加载 UIAutomationCore，实测冷启动约 300 ms，会吃掉整个读取预算。
/// 诊断模式启动时在后台做一次，让首次悬停读取也落在温读取的耗时里。
pub fn warm_up() {
    let t = Instant::now();
    unsafe {
        let com = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok();
        let ok = CoCreateInstance::<_, IUIAutomation>(&CUIAutomation, None, CLSCTX_INPROC_SERVER).is_ok();
        if com {
            CoUninitialize();
        }
        crate::config::log(&format!("UIA 预热 结果={} 耗时={:.1}ms", if ok { "成功" } else { "失败" }, t.elapsed().as_secs_f64() * 1000.0));
    }
}
