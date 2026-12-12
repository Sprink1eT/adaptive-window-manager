//! 叠放组运行时：把纯状态机（logic）与 Windows 适配（adapter）、窗口（dock）接起来。
//! 控制器只产出 Effect；这里负责计时、激活、预览，并把结果当作 Intent 喂回去。
use crate::adapter::registry::Registry;
use crate::adapter::{activate, preview, uia, winid};
use crate::config::{epoch_ms, log};
use crate::demo::{self, DemoArgs};
use crate::dock::{self, Geometry};
use crate::logic::appearance::{AppearanceSettings, Material};
use crate::logic::stack::{Activation, Effect, Intent, MemberId, StackController, StackGroup};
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
        preview::spawn();
        let (act_tx, act_rx) = channel();
        let s = Arc::new(Session {
            app: app.clone(),
            ctl: Mutex::new(StackController::new(StackGroup::new(members, first))),
            reg,
            settings: Mutex::new(AppearanceSettings::default()),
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
        });
        s.spawn_activation_worker(act_rx);
        let _ = SESSION.set(s.clone());
        dock::build(app).map_err(|e| format!("创建坞窗口失败：{e}"))?;
        s.place_dock(false);
        log(&format!("坞 启动 成员数={} 缩放={} 工作区={}", s.members_len(), scale, winid::fmt_rect(&s.work)));
        s.spawn_dead_member_watch();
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
        let fx = self.ctl.lock().unwrap().handle(intent);
        for e in fx {
            self.run(e);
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

    fn rows_px(&self) -> (i32, i32) {
        let rows = self.members_len();
        (Geometry::px(self.geo.expanded_w, self.scale), Geometry::px(self.geo.expanded_h(rows), self.scale))
    }

    fn radius_px(&self, expanded: bool) -> i32 {
        let shape = |k: &str, d: f64| {
            self.tokens.pointer(&format!("/color_typography_from_tokens_py/shape/{k}")).and_then(Value::as_f64).unwrap_or(d)
        };
        let logical = if expanded { shape("md", 12.0) } else { self.geo.collapsed_w / 2.0 };
        if self.settings.lock().unwrap().material == Material::Minimal { 0 } else { Geometry::px(logical, self.scale) }
    }

    fn place_dock(&self, expanded: bool) {
        let (w, h) = if expanded {
            self.rows_px()
        } else {
            (Geometry::px(self.geo.collapsed_w, self.scale), Geometry::px(self.geo.collapsed_h, self.scale))
        };
        let rect = dock::rect_for(self.work, w, h);
        dock::place(&self.app, rect, self.radius_px(expanded));
        log(&format!("坞 摆位 状态={} 矩形={}", if expanded { "展开" } else { "收起" }, winid::fmt_rect(&rect)));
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
        let (pw, ph) = self.rows_px();
        let panel = dock::rect_for(self.work, pw, ph);
        let px = |v| Geometry::px(v, self.scale);
        preview::ShowCmd {
            src,
            anchor_right: panel.left - px(g.preview_gap),
            anchor_top: panel.top,
            work: self.work,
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
