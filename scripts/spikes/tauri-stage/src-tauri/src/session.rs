//! 叠放组运行时：把纯状态机（logic）与 Windows 适配（adapter）、窗口（dock）接起来。
//! 控制器只产出 Effect；这里负责计时、激活、预览，并把结果当作 Intent 喂回去。
use crate::adapter::registry::Registry;
use crate::adapter::{activate, preview, uia, winid};
use crate::config::{epoch_ms, log};
use crate::demo::{self, DemoArgs};
use crate::dock::{self, Geometry};
use crate::logic::anchor::{self, Rect as LogicRect, Side, TargetState};
use crate::logic::appearance::{AppearanceSettings, DockAnchor, Material};
use crate::logic::stack::{
    privacy_action, Activation, Effect, Intent, MemberId, PrivacyAction, StackController, StackGroup,
};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use tauri::{AppHandle, Emitter, Manager};
use window_vibrancy::{apply_acrylic, apply_mica, clear_acrylic, clear_mica};

static SESSION: OnceLock<Arc<Session>> = OnceLock::new();

pub fn get() -> Option<Arc<Session>> {
    SESSION.get().cloned()
}

#[derive(Default, Clone, Copy)]
struct Counter {
    preview_attempts: u32,
    thumbnails: u32,
    icon_fallbacks: u32,
}

pub struct Session {
    app: AppHandle,
    ctl: Mutex<StackController>,
    reg: Registry,
    settings: Mutex<AppearanceSettings>,
    geo: Geometry,
    tokens: Value,
    scale: f64,
    work: windows::Win32::Foundation::RECT,
    args: DemoArgs,
    dark: AtomicBool,
    counters: Mutex<HashMap<MemberId, Counter>>,
    shrink_token: AtomicU64,
    notice: Mutex<Option<(MemberId, String)>>,
    /// 激活请求队列：由唯一的工作线程按序执行，避免多个激活线程完成顺序错乱导致最终前台不是最后一次目标
    act_tx: Sender<(MemberId, u64)>,
    /// 上次摆位时的吸附指纹（当前成员/目标矩形/状态/模式/行数/工作区）：轮询线程靠它发现目标移动
    target_fp: Mutex<Option<Fingerprint>>,
}

/// 吸附跟随的指纹：任一项变化都要重新摆位。工作区存四个坐标（RECT 不好直接比较）。
type Fingerprint = (Option<MemberId>, Option<LogicRect>, TargetState, DockAnchor, usize, (i32, i32, i32, i32));

struct Computed {
    placement: anchor::Placement,
    fingerprint: Fingerprint,
    target_id: Option<MemberId>,
    target_rect: Option<LogicRect>,
}

fn to_logic(r: windows::Win32::Foundation::RECT) -> LogicRect {
    LogicRect::new(r.left, r.top, r.right, r.bottom)
}

fn to_win32(r: LogicRect) -> windows::Win32::Foundation::RECT {
    windows::Win32::Foundation::RECT { left: r.left, top: r.top, right: r.right, bottom: r.bottom }
}

fn arr(r: LogicRect) -> [i32; 4] {
    [r.left, r.top, r.right, r.bottom]
}

fn tag(id: MemberId) -> String {
    format!("成员#{id}")
}

impl Session {
    /// 读夹具 → 建组 → 建坞窗口（隐藏，等第一次状态再显示）。
    pub fn start(app: &AppHandle, args: DemoArgs) -> Result<Arc<Session>, String> {
        let tokens: Value = std::fs::read_to_string(args.fixtures.join("tokens.json"))
            .map_err(|e| format!("读取 tokens.json 失败：{e}"))
            .and_then(|t| serde_json::from_str(&t).map_err(|e| format!("tokens.json 格式错误：{e}")))?;
        let reg = Registry::load(&args.fixtures.join("run").join("members.json"))?;
        let members = reg.members();
        let first = members.first().map(|m| m.id).ok_or("夹具没有可用成员")?;
        let scale = app.primary_monitor().ok().flatten().map_or(1.0, |m| m.scale_factor());
        // 吸附位置单独落盘、重启保留（demo::load_anchor）；其余外观仍是会话内保存，--settings 可覆盖
        let mut initial_settings = AppearanceSettings::default();
        if let Some(a) = demo::load_anchor() {
            initial_settings.apply_patch(&json!({ "dock_anchor": a }));
        }
        preview::spawn();
        let (act_tx, act_rx) = channel();
        let s = Arc::new(Session {
            app: app.clone(),
            ctl: Mutex::new(StackController::new(StackGroup::new(members, first))),
            reg,
            settings: Mutex::new(initial_settings),
            geo: Geometry::from_tokens(&tokens),
            tokens,
            scale,
            work: dock::work_area(),
            args,
            dark: AtomicBool::new(true),
            counters: Mutex::new(HashMap::new()),
            shrink_token: AtomicU64::new(0),
            notice: Mutex::new(None),
            act_tx,
            target_fp: Mutex::new(None),
        });
        s.spawn_activation_worker(act_rx);
        let _ = SESSION.set(s.clone());
        dock::build(app).map_err(|e| format!("创建坞窗口失败：{e}"))?;
        s.place_dock(false);
        log(&format!("坞 启动 成员数={} 缩放={} 工作区={}", s.members_len(), scale, winid::fmt_rect(&s.work)));
        s.spawn_dead_member_watch();
        s.spawn_target_watch();
        s.spawn_privacy_watch();
        if s.args.uia_diag {
            std::thread::spawn(uia::warm_up);
        }
        if let Some(p) = s.args.initial_settings.clone() {
            s.apply_settings(&p);
        }
        Ok(s)
    }

    fn members_len(&self) -> usize {
        self.ctl.lock().unwrap().group().len()
    }

    // ---------- 意图与效果 ----------

    pub fn dispatch(self: &Arc<Self>, intent: Intent) {
        let before = self.ctl.lock().unwrap().group().current();
        let fx = self.ctl.lock().unwrap().handle(intent);
        for e in fx {
            self.run(e);
        }
        // 当前成员变了（激活成功/当前项被移除）吸附目标随之更换，立即按当前展开态重新摆位。
        // 注意：锁守卫必须在内层块里释放，否则下面的 emit_state 再取 ctl 锁会自锁（真机踩过）。
        let reposition = {
            let ctl = self.ctl.lock().unwrap();
            (ctl.group().current() != before && ctl.visible()).then(|| ctl.expanded())
        };
        if let Some(expanded) = reposition {
            self.place_dock(expanded);
        }
        self.emit_state();
    }

    fn run(self: &Arc<Self>, e: Effect) {
        match e {
            Effect::Expand => {
                self.shrink_token.fetch_add(1, Ordering::SeqCst); // 作废尚未执行的“收起后缩窗”
                self.place_dock(true);
            }
            Effect::Collapse => self.schedule_shrink(),
            Effect::HideDock => dock::hide(&self.app),
            Effect::Activate { id, version } => self.activate_async(id, version),
            Effect::ScheduleLeave { token } => self.after(250, Intent::LeaveElapsed { token }),
            Effect::ScheduleDwell { id, token } => self.after(300, Intent::DwellElapsed { id, token }),
            Effect::ShowPreview { id, version } => self.preview_async(id, version),
            Effect::HidePreview => {
                std::thread::spawn(|| preview::hide());
                log("预览 动作=释放 结果=成功");
            }
            // 隐私释放必须立即：同步等辅窗真隐藏（SendMessage 回来即完成），耗时由发起检测的轮询线程量好记日志
            Effect::HidePreviewForPrivacy { .. } => preview::hide(),
            Effect::PreviewSkipped { id, reason } => {
                log(&format!("预览 {} 结果=跳过 原因={reason}", tag(id)));
                log(&format!("UIA {} 结果=跳过 原因={reason}", tag(id)));
                self.write_counters();
            }
            Effect::Notice { id, text } => {
                *self.notice.lock().unwrap() = Some((id, text.clone()));
                log(&format!("提示 {} 内容={text}", tag(id)));
            }
        }
    }

    fn after(self: &Arc<Self>, ms: u64, intent: Intent) {
        let s = self.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(ms));
            s.dispatch(intent);
        });
    }

    // ---------- 坞窗口 ----------

    fn radius_px(&self, expanded: bool) -> i32 {
        let shape = |k: &str, d: f64| {
            self.tokens.pointer(&format!("/color_typography_from_tokens_py/shape/{k}")).and_then(Value::as_f64).unwrap_or(d)
        };
        let logical = if expanded { shape("md", 12.0) } else { self.geo.collapsed_w / 2.0 };
        if self.settings.lock().unwrap().material == Material::Minimal { 0 } else { Geometry::px(logical, self.scale) }
    }

    /// 算一次摆位（纯函数 anchor::place）：目标是当前分组的前台成员，矩形取可见边框
    /// （DWMWA_EXTENDED_FRAME_BOUNDS，物理像素），状态决定是否退回屏幕边缘。每次都重读工作区。
    fn compute_placement(&self) -> Computed {
        let mode = self.settings.lock().unwrap().dock_anchor;
        let (current, rows) = {
            let ctl = self.ctl.lock().unwrap();
            (ctl.group().current(), ctl.group().len())
        };
        let work = dock::work_area();
        let (target_rect, state) = match current {
            Some(id) => match self.reg.verify(id) {
                Ok(rec) => {
                    let hwnd = rec.identity.hwnd;
                    (winid::frame_rect(hwnd).map(to_logic), winid::window_state(hwnd))
                }
                Err(_) => (None, TargetState::Unavailable),
            },
            None => (None, TargetState::Unavailable),
        };
        let g = &self.geo;
        let dims = anchor::Dims {
            capsule_w: g.collapsed_w,
            capsule_h: g.collapsed_h,
            panel_w: g.expanded_w,
            panel_h: g.expanded_h(rows),
            preview_w: g.preview_max_w,
            preview_h: g.preview_max_h,
            gap: g.preview_gap,
            preview_gap: g.preview_gap,
        };
        let work_logic = to_logic(work);
        let placement = anchor::place(mode, target_rect, state, work_logic, self.scale, dims);
        let fingerprint = (current, target_rect, state, mode, rows, (work.left, work.top, work.right, work.bottom));
        Computed { placement, fingerprint, target_id: current, target_rect }
    }

    fn place_dock(&self, expanded: bool) {
        let c = self.compute_placement();
        let p = c.placement;
        let rect = to_win32(if expanded { p.panel } else { p.capsule });
        dock::place(&self.app, rect, self.radius_px(expanded));
        *self.target_fp.lock().unwrap() = Some(c.fingerprint);
        // 夹具 v1.3：两种吸附模式都写（屏幕边缘模式下 driver 读到的是与旧几何一致的矩形）
        demo::write_dock_rects(arr(p.capsule), arr(p.panel), arr(p.preview));
        let target_tag = c.target_id.map_or("无".to_string(), |id| tag(id));
        let target_rect = c.target_rect.map_or("[]".to_string(), |r| r.fmt());
        log(&format!(
            "坞 摆位 状态={} 目标={target_tag} 目标矩形={target_rect} 侧={} 原因={} 胶囊={} 面板={} 预览={} 实际矩形={}",
            if expanded { "展开" } else { "收起" },
            p.side.label(),
            p.reason,
            p.capsule.fmt(),
            p.panel.fmt(),
            p.preview.fmt(),
            winid::fmt_rect(&rect),
        ));
    }

    /// 跟随目标移动：50 ms 轮询一次吸附指纹（当前成员、目标矩形/状态、工作区）。
    /// 没选 SetWinEventHook：钩子要自带消息泵线程、切换成员后要重注册，且事件里混着无关移动；
    /// 这里只有一个已知目标窗口，指纹读取本身就是为摆位准备的，50 ms 间隔离 300 ms 要求有余量。
    /// 只在指纹变化时摆位：收起动画进行中（展开标记已变、窗口还没缩）时指纹不变，不会被提前拉成胶囊。
    fn spawn_target_watch(self: &Arc<Self>) {
        let s = self.clone();
        std::thread::spawn(move || loop {
            std::thread::sleep(Duration::from_millis(50));
            if s.settings.lock().unwrap().dock_anchor != DockAnchor::Group {
                continue;
            }
            if !s.ctl.lock().unwrap().visible() {
                continue;
            }
            let fp = s.compute_placement().fingerprint;
            if s.target_fp.lock().unwrap().as_ref() != Some(&fp) {
                let expanded = s.ctl.lock().unwrap().expanded();
                s.place_dock(expanded);
            }
        });
    }

    /// 收起：先让页面播完收起动画，再缩小窗口（期间若重新展开则作废）。
    fn schedule_shrink(self: &Arc<Self>) {
        let token = self.shrink_token.fetch_add(1, Ordering::SeqCst) + 1;
        let s = self.clone();
        let wait = (180.0 / s.settings.lock().unwrap().speed.max(0.1)) as u64 + 60;
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(wait));
            if s.shrink_token.load(Ordering::SeqCst) == token && !s.ctl.lock().unwrap().expanded() && s.ctl.lock().unwrap().visible() {
                s.place_dock(false);
            }
        });
    }

    // ---------- 激活 ----------

    fn activate_async(&self, id: MemberId, version: u64) {
        let _ = self.act_tx.send((id, version));
    }

    /// 唯一的激活线程：队列里堆了多个请求时只执行最新一个（中间目标合并掉，不闪烁），保证最终前台 = 最后一次请求。
    fn spawn_activation_worker(self: &Arc<Self>, rx: Receiver<(MemberId, u64)>) {
        let s = self.clone();
        std::thread::spawn(move || {
            while let Ok(mut req) = rx.recv() {
                let mut merged = 0;
                while let Ok(newer) = rx.try_recv() {
                    req = newer;
                    merged += 1;
                }
                if merged > 0 {
                    log(&format!("激活 动作=合并 跳过中间目标={merged}个 最终目标={}", tag(req.0)));
                }
                s.run_activation(req.0, req.1);
            }
        });
    }

    fn run_activation(self: &Arc<Self>, id: MemberId, version: u64) {
        let t = Instant::now();
        let (result, fg, rect, note) = self.do_activate(id);
        let verdict = match &result {
            Activation::Ok => "成功".to_string(),
            Activation::Denied(w) | Activation::Gone(w) => format!("拒绝 原因={w}"),
        };
        let fg_tag = self.tag_of_hwnd(fg);
        log(&format!("激活 {} 目标矩形={} 前台={fg_tag} 耗时={:.1}ms 过程=[{note}] 结果={verdict}", tag(id), rect, t.elapsed().as_secs_f64() * 1000.0));
        self.dispatch(Intent::Activated { id, version, result });
    }

    fn do_activate(&self, id: MemberId) -> (Activation, isize, String, String) {
        let rec = match self.reg.verify(id) {
            Ok(r) => r,
            Err(rej) => return (Activation::Gone(rej.reason().into()), 0, "[]".into(), "身份校验未通过，未调用系统".into()),
        };
        let label = rec.label.to_uppercase();
        let hwnd = rec.identity.hwnd;
        let rect = winid::frame_rect(hwnd).map_or("[]".into(), |r| winid::fmt_rect(&r));
        if self.args.faults.deny_activation.contains(&label) {
            return (Activation::Denied("注入故障：拒绝激活".into()), 0, rect, "故障注入，未调用系统".into());
        }
        let (res, fg, note) = activate::activate(hwnd);
        (res, fg, rect, note)
    }

    fn tag_of_hwnd(&self, hwnd: isize) -> String {
        self.ctl
            .lock()
            .unwrap()
            .group()
            .members()
            .iter()
            .find(|m| self.reg.get(m.id).is_some_and(|r| r.identity.hwnd == hwnd))
            .map_or("非成员窗口".into(), |m| tag(m.id))
    }

    // ---------- 预览与 UIA ----------

    fn preview_cmd(&self, src: isize) -> preview::ShowCmd {
        let g = &self.geo;
        // 预览跟随当前摆位选侧：右侧吸附向右展开、左侧/边缘向左（原行为）
        let p = self.compute_placement().placement;
        let panel = to_win32(p.panel);
        let to_right = p.side == Side::Right;
        let px = |v| Geometry::px(v, self.scale);
        preview::ShowCmd {
            src,
            anchor: if to_right { panel.right + px(g.preview_gap) } else { panel.left - px(g.preview_gap) },
            to_right,
            anchor_top: panel.top,
            work: dock::work_area(),
            max_w: px(g.preview_max_w),
            max_h: px(g.preview_max_h),
            pad: px(6.0),
            fallback_w: px(160.0),
            fallback_h: px(100.0),
            icon_px: px(48.0),
            dark: self.dark.load(Ordering::Relaxed),
            inject_thumb_failure: self.args.faults.preview_fail,
        }
    }

    fn preview_async(self: &Arc<Self>, id: MemberId, version: u64) {
        let s = self.clone();
        std::thread::spawn(move || {
            let rec = match s.reg.verify(id) {
                Ok(r) => r,
                Err(rej) => return log(&format!("预览 {} 结果=拒绝 原因={}", tag(id), rej.reason())),
            };
            let hwnd = rec.identity.hwnd;
            s.counters.lock().unwrap().entry(id).or_default().preview_attempts += 1;
            // 建窗前最后一刻再查一次实时状态：组内标志可能还没被轮询追上（保护刚发生变化），
            // 受保护就连窗都不建，并把变化喂回控制器清掉在途预览项，迟到的结果随之作废
            if winid::is_protected(hwnd) {
                s.dispatch(Intent::ProtectionChanged { id, protected: true });
                log(&format!("预览 {} 结果=跳过 原因=隐私状态变化", tag(id)));
                s.write_counters();
                return;
            }
            let t = Instant::now();
            let shown = preview::show(s.preview_cmd(hwnd));
            let late = !s.ctl.lock().unwrap().preview_is_current(id, version);
            if late {
                preview::hide(); // 迟到结果：目标已切走或组版本变了，立即释放
            }
            let rect = winid::frame_rect(hwnd).map_or("[]".into(), |r| winid::fmt_rect(&r));
            let verdict = match (shown, late) {
                (_, true) => "跳过 原因=迟到结果已丢弃".to_string(),
                (Some(preview::Shown::Thumbnail), _) => "成功 方式=DWM缩略图".into(),
                (Some(preview::Shown::IconFallback), _) => "成功 方式=图标降级".into(),
                (None, _) => "失败 原因=预览窗不可用".into(),
            };
            log(&format!("预览 {} 源矩形={rect} 耗时={:.1}ms 结果={verdict}", tag(id), t.elapsed().as_secs_f64() * 1000.0));
            {
                let mut c = s.counters.lock().unwrap();
                let e = c.entry(id).or_default();
                match shown {
                    Some(preview::Shown::Thumbnail) if !late => e.thumbnails += 1,
                    Some(preview::Shown::IconFallback) if !late => e.icon_fallbacks += 1,
                    _ => {}
                }
            }
            if s.args.uia_diag && !late {
                s.uia_once(id, hwnd);
            }
            s.write_counters();
        });
    }

    fn uia_once(&self, id: MemberId, hwnd: isize) {
        let fault = uia::Fault { hang_ms: self.args.faults.uia_hang_ms };
        let r = uia::analyze(hwnd, Duration::from_millis(uia::BUDGET_MS), fault);
        let (verdict, why) = match r.outcome {
            uia::Outcome::Columns(n) => (format!("成功 栏数={n}"), String::new()),
            uia::Outcome::Unknown(w) => (format!("未知 原因={w}"), String::new()),
            uia::Outcome::Skipped(w) => (format!("跳过 原因={w}"), String::new()),
        };
        log(&format!("UIA {} 层={} 节点={} 耗时={:.1}ms 结果={verdict}{why}", tag(id), r.depth_used, r.nodes.len(), r.elapsed_ms));
    }

    fn write_counters(&self) {
        let c = self.counters.lock().unwrap();
        let mut out = serde_json::Map::new();
        for rec_id in self.reg.ids() {
            let Some(rec) = self.reg.get(rec_id) else { continue };
            let k = c.get(&rec_id).copied().unwrap_or_default();
            out.insert(
                rec.label.clone(),
                json!({ "preview_attempts": k.preview_attempts, "thumbnails": k.thumbnails,
                        "icon_fallbacks": k.icon_fallbacks, "uia_calls": uia::calls_for(rec.identity.hwnd),
                        "protected": rec.protected }),
            );
        }
        demo::write_counters(&Value::Object(out));
    }

    // ---------- 成员关闭监视、设置、状态推送 ----------

    /// 隐私状态持续确认：50 ms 一轮，对组内每个成员实时查 winid::is_protected（类名/`AWM_PROTECTED` 属性/隐私进程名），
    /// 与控制器已知状态不一致才喂回 ProtectionChanged。
    /// 没选事件：窗口属性是运行中用 SetProp 改的，SetWinEventHook 没有可订阅“自定义属性刚被改”的可靠通知，
    /// 自建钩子消息泵还要过滤无关事件；叠放组成员就几扇窗，50 ms 轮询的检测延迟上限约一个间隔，
    /// 远在 100 ms 门槛内（跟 spawn_target_watch 对摆位的取舍同一条理由）。
    /// 扫全部成员而不是只盯正在预览的那扇，是因为解除保护也要被及时知道：只盯预览项时，
    /// 保护标志一旦置上就没人清它，下一次悬停会被过期标志误拦。
    fn spawn_privacy_watch(self: &Arc<Self>) {
        let s = self.clone();
        std::thread::spawn(move || loop {
            std::thread::sleep(Duration::from_millis(50));
            let snapshot: (Option<MemberId>, Vec<(MemberId, bool)>) = {
                let ctl = s.ctl.lock().unwrap();
                (ctl.previewing(), ctl.group().members().iter().map(|m| (m.id, m.protected)).collect())
            };
            let (previewing, known) = snapshot;
            for (id, known_protected) in known {
                let Some(rec) = s.reg.get(id) else { continue };
                let protected_now = winid::is_protected(rec.identity.hwnd);
                match privacy_action(previewing, id, protected_now, known_protected) {
                    PrivacyAction::Ignore => {}
                    PrivacyAction::UpdateFlag => s.dispatch(Intent::ProtectionChanged { id, protected: protected_now }),
                    PrivacyAction::ReleasePreview => {
                        let detected_at = Instant::now();
                        // dispatch 在本线程同步执行 HidePreviewForPrivacy（等辅窗真隐藏），量到的耗时才是“检测到释放”
                        s.dispatch(Intent::ProtectionChanged { id, protected: true });
                        log(&format!(
                            "预览 {} 动作=释放 原因=隐私状态变化 从检测到释放耗时={:.1}ms",
                            tag(id),
                            detected_at.elapsed().as_secs_f64() * 1000.0
                        ));
                    }
                }
            }
        });
    }

    fn spawn_dead_member_watch(self: &Arc<Self>) {
        let s = self.clone();
        std::thread::spawn(move || loop {
            std::thread::sleep(Duration::from_millis(200));
            let ids: Vec<MemberId> = s.ctl.lock().unwrap().group().members().iter().map(|m| m.id).collect();
            for id in s.reg.dead_members(&ids) {
                log(&format!("成员 {} 动作=关闭检测 结果=移除", tag(id)));
                s.dispatch(Intent::Remove(id));
            }
        });
    }

    pub fn apply_settings(self: &Arc<Self>, patch: &Value) {
        let (changed, now) = {
            let mut st = self.settings.lock().unwrap();
            (st.apply_patch(patch), *st)
        };
        if !changed {
            return;
        }
        log(&format!("设置 变更={patch}"));
        // 吸附位置重启保留：随设置变更一起落盘（其余外观项仍只在会话内）
        demo::save_anchor(match now.dock_anchor {
            DockAnchor::ScreenEdge => "screen_edge",
            DockAnchor::Group => "group",
        });
        self.apply_material(now.material);
        self.dispatch(Intent::SetWheelEnabled(now.wheel_switch));
        self.dispatch(Intent::SetPreviewEnabled(now.hover_preview));
        let _ = self.app.emit("appearance", now);
        let expanded = self.ctl.lock().unwrap().expanded();
        self.place_dock(expanded); // 材质变化会改变圆角裁剪
    }

    /// 材质不可用（系统不支持）时降级为纯色并写日志，不让界面无背景。
    fn apply_material(&self, m: Material) {
        let Some(win) = self.app.get_webview_window(dock::LABEL) else { return };
        let _ = clear_mica(&win);
        let _ = clear_acrylic(&win);
        let dark = self.dark.load(Ordering::Relaxed);
        let r = match m {
            Material::Minimal => Ok(()),
            Material::Mica => apply_mica(&win, Some(dark)),
            Material::Glass => apply_acrylic(&win, Some(if dark { (32, 32, 32, 120) } else { (243, 243, 243, 120) })),
        };
        if let Err(e) = r {
            log(&format!("坞 材质 {m:?} 不可用，降级为纯色 原因={e}"));
            let _ = self.app.emit("material-fallback", m);
        }
    }

    /// 前端解析出明暗后上报；窗口级材质（云母/亚克力）的明暗是创建时定的，明暗变了要重新套用，否则文字与背景反色。
    pub fn report_theme(&self, dark: bool) {
        if self.dark.swap(dark, Ordering::Relaxed) != dark {
            let m = self.settings.lock().unwrap().material;
            if m != Material::Minimal {
                self.apply_material(m);
            }
        }
    }

    pub fn settings_now(&self) -> AppearanceSettings {
        *self.settings.lock().unwrap()
    }

    pub fn tokens(&self) -> Value {
        self.tokens.clone()
    }

    /// 前端只拿显示数据：临时 ID、标签、图标、是否受保护。没有句柄。
    pub fn members_json(&self) -> Value {
        let ctl = self.ctl.lock().unwrap();
        let list: Vec<Value> = ctl
            .group()
            .members()
            .iter()
            .map(|m| {
                let icon = self.reg.get(m.id).and_then(|r| r.icon_png_b64.clone());
                json!({ "id": m.id, "label": m.label, "protected": m.protected, "icon": icon })
            })
            .collect();
        Value::Array(list)
    }

    pub fn state_json(&self) -> Value {
        let ctl = self.ctl.lock().unwrap();
        let notice = self.notice.lock().unwrap().take();
        json!({
            "order": ctl.group().members().iter().map(|m| m.id).collect::<Vec<_>>(),
            "current": ctl.group().current(),
            "expanded": ctl.expanded(),
            "visible": ctl.visible(),
            "notice": notice.map(|(id, text)| json!({ "id": id, "text": text })),
            "t": epoch_ms(),
        })
    }

    fn emit_state(&self) {
        let _ = self.app.emit("dock-state", self.state_json());
    }

    /// 退出清理：释放预览与缩略图、关闭辅窗；其余线程随进程结束。
    pub fn shutdown(&self) {
        preview::shutdown();
        self.write_counters();
        log("坞 退出 已释放预览窗与缩略图");
    }
}
