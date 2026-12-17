//! 只读取本场提示 WebView 的卡片几何与命中布尔值。
use std::sync::mpsc::channel;
use std::time::Duration;

use serde::Deserialize;
use tauri::Manager;
use webview2_com::ExecuteScriptCompletedHandler;
use windows_core::PCWSTR;
use wm_core::frame_geometry::Rect;

use super::ui;

const MEASURE: &str = r#"(() => {
    const cards = [...document.querySelectorAll('.toast-stack > .toast-card')];
    if (cards.length !== 2 || cards.some(card => card.getAnimations()
        .some(animation => animation.playState === 'running' || animation.pending))) return null;
    const [older, current] = cards.map(card => card.getBoundingClientRect());
    const undo = cards[1].querySelector('button.button--primary:enabled');
    const center = rect => [(rect.left + rect.right) / 2, (rect.top + rect.bottom) / 2];
    const inside = rect => rect.width > 0 && rect.height > 0 && rect.left >= 0 &&
        rect.top >= 0 && rect.right <= innerWidth && rect.bottom <= innerHeight;
    const gapX = (Math.max(older.left, current.left) + Math.min(older.right, current.right)) / 2;
    const gapY = (older.bottom + current.top) / 2;
    return {
        viewport: [innerWidth, innerHeight],
        dpr: devicePixelRatio,
        older: [older.top, older.bottom],
        current: [current.top, current.bottom],
        gap: [gapX, gapY],
        gapClear: !cards.some(card => card.contains(document.elementFromPoint(gapX, gapY))),
        complete: cards.every((card, index) => {
            const rect = index === 0 ? older : current;
            return inside(rect) && card.contains(document.elementFromPoint(...center(rect))) &&
                getComputedStyle(card).opacity === '1';
        }),
        undoHit: !!undo && inside(undo.getBoundingClientRect()) &&
            undo.contains(document.elementFromPoint(...center(undo.getBoundingClientRect()))),
    };
})()"#;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Layout {
    viewport: [f64; 2],
    dpr: f64,
    older: [f64; 2],
    current: [f64; 2],
    gap: [f64; 2],
    gap_clear: bool,
    complete: bool,
    undo_hit: bool,
}

pub(super) fn sample(app: &tauri::AppHandle, hwnd: usize) -> Option<Layout> {
    let view = app.get_webview_window("auto-fit-toast")?;
    if view.hwnd().ok()?.0 as usize != hwnd {
        return None;
    }
    let (send, reply) = channel();
    view.with_webview(move |platform| unsafe {
        let Ok(webview) = platform.controller().CoreWebView2() else {
            return;
        };
        let script: Vec<u16> = MEASURE.encode_utf16().chain(Some(0)).collect();
        let completed = ExecuteScriptCompletedHandler::create(Box::new(move |status, json| {
            let _ = send.send(status.ok().and_then(|()| serde_json::from_str(&json).ok()));
            Ok(())
        }));
        let _ = webview.ExecuteScript(PCWSTR(script.as_ptr()), &completed);
    })
    .ok()?;
    reply
        .recv_timeout(Duration::from_millis(150))
        .ok()
        .flatten()
}

impl Layout {
    pub(super) fn report(&self, host: Rect, lower: usize, hwnd: usize, scale: f64) {
        println!(
            "OBSERVED stage=stack_dom viewport={:?} dpr={} older={:?} current={:?} complete={} undo_dom_hit={} gap_dom_clear={}",
            self.viewport, self.dpr, self.older, self.current, self.complete, self.undo_hit,
            self.gap_clear,
        );
        let gap_height = self.current[0] - self.older[1];
        let matches_host = self.dpr == scale
            && (self.viewport[0] * scale - f64::from(host.width)).abs() <= 1.0
            && (self.viewport[1] * scale - f64::from(host.height)).abs() <= 1.0;
        if !(matches_host && self.gap_clear && gap_height > 0.0) {
            println!("UNVERIFIED code=stack_gap_mapping");
            return;
        }
        let hit = ui::window_at(
            host.x + (self.gap[0] * scale).floor() as i32,
            host.y + (self.gap[1] * scale).floor() as i32,
        );
        println!(
            "OBSERVED stage=stack_gap_probe logical_height={gap_height} lower_hit={} host_hit={}",
            hit == lower,
            hit == hwnd,
        );
    }
}
