//! 仅第二次按住排布键才进入预览。任何失焦、过期、组变化或预览失效均取消。
use super::super::preview::Preview;
use super::*;
use crate::arrange::{self, ArrangePreview};
use crate::window_snapshot::{WindowIdentity, WindowSnapshot};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, VIRTUAL_KEY, VK_ESCAPE, VK_SPACE,
};
use wm_core::auto_fit_policy::WindowId;
use wm_core::layout::Size;

type Selected = (WindowInstance, WindowIdentity);

pub trait LayoutRuntime {
    fn preferred_size(&self, snapshot: &WindowSnapshot) -> Option<Size>;
    fn local_only_apps(&self) -> Option<Vec<String>>;
    fn confirm(
        &self,
        plan: &ArrangePreview,
        index: usize,
        selected: &[Selected],
        stacks: &[&[WindowId]],
        stable: &dyn Fn() -> bool,
    ) -> &'static str;
}

pub(super) fn register(s: &mut Session, keys: &mut Vec<i32>) -> bool {
    let chord = default_bindings()["arrange"];
    if s.backend
        .register(4, chord.register_modifiers(false).into(), chord.vk().into())
        .is_err()
    {
        return false;
    }
    keys.push(4);
    true
}

fn held(vk: u16) -> bool {
    unsafe { GetAsyncKeyState(i32::from(vk)) < 0 }
}

fn verified_selection(s: &mut Session, members: &[WindowInstance]) -> Option<Vec<Selected>> {
    members
        .iter()
        .map(|&id| {
            if s.host.recheck(id) != Target::Ordinary(id) {
                return None;
            }
            Some((id, s.host.source.identity_for(id)?))
        })
        .collect()
}

fn stable(s: &Session) -> bool {
    (unsafe { GetForegroundWindow() == s.host.sampled })
        && events::quiet(|h| s.host.source.tracks(h))
}

pub(super) fn run(
    s: &mut Session,
    g: &mut Groups,
    runtime: &dyn LayoutRuntime,
    flash: &mut Flash,
    stop: &impl Fn() -> bool,
) -> Result<(), Error> {
    let members = s.selection.members().to_vec();
    let deadline = s.selection.deadline_ms().unwrap();
    cancel(s, g);
    if s.retired.is_some() {
        return Err(Error::Cleanup);
    }
    let groups: Vec<Vec<_>> = g
        .active()
        .iter()
        .filter(|group| group.members.iter().any(|id| members.contains(id)))
        .map(|group| group.members.iter().map(|id| id.window_id).collect())
        .collect();
    let mut keys = vec![];
    if !register_preview_key(s, &mut keys, VK_ESCAPE) {
        if !unregister(&mut s.backend, keys) {
            return Err(Error::Cleanup);
        }
        return flash.show("预览按键被占用，已取消排布");
    }
    let mut preview = Preview::default();
    let result = (|| {
        let Some(selected) = verified_selection(s, &members) else {
            flash.show("只能排布可核实的普通窗口")?;
            return Ok(None);
        };
        let Some(apps) = runtime.local_only_apps() else {
            flash.show("无法核实应用保护设置")?;
            return Ok(None);
        };
        let stacks: Vec<_> = groups.iter().map(Vec::as_slice).collect();
        let plan = match arrange::preview_with_preferences(&selected, &stacks, &apps, |w| {
            runtime.preferred_size(w)
        }) {
            Ok(plan) => plan,
            Err(error) => {
                flash.show(match error.reason_code() {
                    "partial_stack" => "请选中同组全部窗口",
                    "unknown_minimum_size" | "layout_unavailable" => "当前工作区放不下所选窗口",
                    "search_limit" => "计算超时，请减少窗口数量",
                    _ => "无法安全排布，请检查窗口状态",
                })?;
                return Ok(None);
            }
        };
        // 求解期间仅接收取消，显示预览时才占用空格。
        if !register_preview_key(s, &mut keys, VK_SPACE) {
            flash.show("空格键已占用，已取消排布")?;
            return Ok(None);
        }
        let index = choose(s, g, &plan, &mut preview, &keys[2..], &members, stop)?;
        Ok::<_, Error>(index.map(|index| (index, plan, selected)))
    })();
    let closed = preview.close();
    if !unregister(&mut s.backend, keys) || !closed {
        return Err(Error::Cleanup);
    }
    let Some((index, plan, selected)) = result? else {
        return Ok(());
    };
    let stacks: Vec<_> = groups.iter().map(Vec::as_slice).collect();
    if verified_selection(s, &members).as_ref() != Some(&selected) {
        return flash.show("窗口已变化，排布取消");
    }
    let valid = || !stop() && s.host.now_ms() < deadline && stable(s);
    if !valid() {
        return Ok(());
    }
    flash.show(runtime.confirm(&plan, index, &selected, &stacks, &valid))
}

fn register_preview_key(s: &mut Session, keys: &mut Vec<i32>, key: VIRTUAL_KEY) -> bool {
    // 松开修饰键后仍能操作。
    for modifiers in [0, 3] {
        let id = s.next_id;
        if id > crate::hotkey::MAX_HOTKEY_ID
            || s.backend
                .register(id, modifiers | u32::from(MOD_NOREPEAT), key.0.into())
                .is_err()
        {
            return false;
        }
        keys.push(id);
        s.next_id += 1;
    }
    true
}

fn choose(
    s: &mut Session,
    g: &mut Groups,
    plan: &ArrangePreview,
    preview: &mut Preview,
    keys: &[i32],
    members: &[WindowInstance],
    stop: &impl Fn() -> bool,
) -> Result<Option<usize>, Error> {
    let vk = default_bindings()["arrange"].vk();
    let deadline = Instant::now() + Duration::from_secs(15);
    if !held(vk) || !stable(s) || stop() {
        return Ok(None);
    }
    let mut index = 0;
    let mut redraw = true;
    let mut since = Instant::now();
    let receiver = s.backend.window.live().ok_or(Error::Receiver)?;
    while !stop() && Instant::now() < deadline {
        if redraw {
            // 求解结果按内部标识排序，预览编号须始终遵循本轮选窗顺序。
            let placements = &plan.candidates()[index].placements;
            let targets = members
                .iter()
                .map(|member| {
                    placements
                        .iter()
                        .find(|p| p.window == member.window_id)
                        .map(|p| p.target)
                })
                .collect::<Option<Vec<_>>>()
                .ok_or(Error::Interrupted)?;
            if !preview.show(plan.work(), &targets, index, plan.candidates().len()) || !held(vk) {
                return Ok(None);
            }
            since = Instant::now();
            redraw = false;
        }
        if !events::wait(16) {
            return Err(Error::Observer);
        }
        let (batch, msg) = events::pump(receiver).ok_or(Error::Observer)?;
        let source = g.session();
        let mut lost_member = false;
        for &(kind, h, _) in &batch.lifecycle {
            if let Some(id) = s.host.source.lifecycle(kind, h, 0, 0) {
                lost(s, g, &source, id)?;
                lost_member = true;
            }
        }
        if lost_member
            || batch.foreground_seen()
            || batch.ambiguous_key
            || !batch.pointer.is_empty()
            || !preview.visible()
            || !stable(s)
            || held(VK_ESCAPE.0)
        {
            return Ok(None);
        }
        if let Some(msg) = msg {
            if !keys.contains(&(msg.wParam.0 as i32)) || (msg.lParam.0 >> 16) != VK_SPACE.0 as isize
            {
                return Ok(None);
            }
            index = (index + 1) % plan.candidates().len();
            redraw = true;
        } else if !held(vk) {
            // 快速点按或尚未看清刚切换的方案不能触发真实写窗。
            return Ok((since.elapsed() >= Duration::from_millis(120)).then_some(index));
        }
    }
    Ok(None)
}
