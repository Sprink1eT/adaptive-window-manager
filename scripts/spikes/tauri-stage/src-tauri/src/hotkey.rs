//! 全局快捷键：独立线程里 RegisterHotKey + 消息循环，收到 WM_HOTKEY 的瞬间就取时间戳（M3/M4 的起点）。
//! 不用 tauri-plugin-global-shortcut：少一层事件转发，起点更准；代价是自己写 ~30 行 Win32。

use crate::config::epoch_ms;
use tauri::AppHandle;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    RegisterHotKey, HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT,
};
use windows::Win32::UI::WindowsAndMessaging::{GetMessageW, MSG, WM_HOTKEY};

pub const ID_ARRANGE: i32 = 1; // Ctrl+Alt+F11
pub const ID_UNDO: i32 = 2; // Ctrl+Alt+F12
pub const ID_SETTINGS: i32 = 3; // Ctrl+Alt+F10（仅为测量脚本能自动打开设置窗口）

const VK_F10: u32 = 0x79;
const VK_F11: u32 = 0x7A;
const VK_F12: u32 = 0x7B;

pub fn spawn(app: AppHandle, on_hotkey: fn(&AppHandle, i32, f64)) {
    std::thread::spawn(move || {
        let mods: HOT_KEY_MODIFIERS = MOD_CONTROL | MOD_ALT | MOD_NOREPEAT;
        for (id, vk) in [(ID_ARRANGE, VK_F11), (ID_UNDO, VK_F12), (ID_SETTINGS, VK_F10)] {
            if let Err(e) = unsafe { RegisterHotKey(None, id, mods, vk) } {
                crate::config::log(&format!("热键 id={id} 注册失败 原因={e}"));
            }
        }
        let mut msg = MSG::default();
        while unsafe { GetMessageW(&mut msg, None, 0, 0) }.as_bool() {
            if msg.message == WM_HOTKEY {
                on_hotkey(&app, msg.wParam.0 as i32, epoch_ms());
            }
        }
    });
}

/// 坞演示模式：只注册 Ctrl+Alt+F11（复用 ID_ARRANGE 的值，表示设置）与 Ctrl+Alt+F12（退出）。
pub fn spawn_dock(app: AppHandle, on_hotkey: fn(&AppHandle, i32, f64)) {
    std::thread::spawn(move || {
        let mods: HOT_KEY_MODIFIERS = MOD_CONTROL | MOD_ALT | MOD_NOREPEAT;
        for (id, vk) in [(ID_ARRANGE, VK_F11), (ID_UNDO, VK_F12)] {
            if let Err(e) = unsafe { RegisterHotKey(None, id, mods, vk) } {
                crate::config::log(&format!("热键 id={id} 注册失败 原因={e}"));
            }
        }
        let mut msg = MSG::default();
        while unsafe { GetMessageW(&mut msg, None, 0, 0) }.as_bool() {
            if msg.message == WM_HOTKEY {
                on_hotkey(&app, msg.wParam.0 as i32, epoch_ms());
            }
        }
    });
}
