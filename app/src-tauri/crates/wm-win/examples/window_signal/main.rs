//! #412 仅本人在本机发起。没有静默询问开关，不把结果写到终端、日志或剪贴板。
#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(windows)]
use wm_win::{process_privacy, window_actions, window_observation, window_snapshot, window_write};
#[cfg(windows)]
mod measure;

#[cfg(windows)]
mod local {
    use super::measure;
    use std::{
        fs::{File, OpenOptions},
        os::windows::fs::OpenOptionsExt,
        path::Path,
        thread,
        time::{Duration, Instant},
    };
    use windows::{
        core::{w, PCWSTR},
        Win32::UI::WindowsAndMessaging::*,
    };

    fn dialog(text: &str, buttons: MESSAGEBOX_STYLE) -> MESSAGEBOX_RESULT {
        let wide: Vec<u16> = text.encode_utf16().chain([0]).collect();
        unsafe {
            MessageBoxW(
                None,
                PCWSTR(wide.as_ptr()),
                w!("适窗 · 仅本机尺寸核对"),
                buttons,
            )
        }
    }

    fn lock() -> Result<File, &'static str> {
        let path = Path::new(r"G:\Temp\awm-spike-measure.lock");
        if !Path::new(r"G:\Temp").is_dir() {
            return Err(r"未找到可用的 G:\Temp 测量目录，本次已停止。无需新建盘符或提升权限。");
        }
        if path
            .with_extension("lock.wait")
            .try_exists()
            .map_err(|_| "无法核对测量队列，本次跳过。")?
        {
            return Err("已有核对在排队，本次跳过。请稍后再试。");
        }
        // 独占建锁，句柄关闭只清理自己的文件。等待选择和阅读结果时不持锁。
        OpenOptions::new()
            .write(true)
            .create_new(true)
            .share_mode(0)
            .custom_flags(0x0400_0000)
            .open(path)
            .map_err(|e| match e.kind() {
                std::io::ErrorKind::AlreadyExists => "已有测量在进行，请稍后再试。请勿手动删锁。",
                _ => r"无法在 G:\Temp 取得独占测量锁，本次已停止。无需提升权限。",
            })
    }

    fn once() -> Result<String, &'static str> {
        // 先让用户自己决定是否开始。无锁时立即给出原因，不采样。
        drop(lock()?);
        thread::sleep(Duration::from_secs(5));
        let selected = {
            let _lock = lock()?;
            measure::select()?
        };
        // 不删标点或截断后让两款程序看起来一样。名称不便核实时不主动发消息。
        let name = selected.name();
        if name.chars().count() > 60
            || !name
                .chars()
                .all(|c| c.is_ascii_graphic() || c == ' ' || ('\u{4e00}'..='\u{9fff}').contains(&c))
        {
            return Err("无法清楚显示程序名，未询问下限。");
        }
        let v = selected.visible;
        let o = selected.outer;
        let a = selected.original;
        let b = selected.less;
        let summary = format!(
            "你切到的窗口（程序名 {name}）\n当前可见 {} × {}，含边框 {} × {}，{} DPI。\n\
             原建议 {} × {}，少改宽高 {} × {}。均未执行。\n以上为物理像素，不代表内容可读。",
            v.width,
            v.height,
            o.width,
            o.height,
            selected.dpi(),
            a.width,
            a.height,
            b.width,
            b.height,
        );
        let start = Instant::now();
        if dialog(
            &format!(
                "{summary}\n\n请在 40 秒内确认。只有确定是要核对的主窗，才选择“是”。\n\n\
             是　向这一扇窗问一次最小拖动尺寸。会调用该程序的消息处理，等待上限设为 250 毫秒。\n\
             否　只看上面的外框，不发消息。\n\n\
             选“是”后请在 2 秒内切回同一扇窗，再停手 2 秒。"
            ),
            MB_YESNO | MB_DEFBUTTON2,
        ) != IDYES
        {
            return Ok("只看外框，未询问下限。".into());
        }
        thread::sleep(Duration::from_secs(4));
        if start.elapsed() > Duration::from_secs(44) {
            return Err("选择时间已过，未询问。");
        }
        let hints = {
            let _lock = lock()?;
            selected.ask_once()?
        };
        let axis = |i: usize| {
            let base = hints.baseline[i];
            let reply = hints.reply[i];
            if reply > base {
                format!("{reply}（高于系统默认 {base}）")
            } else {
                format!("与系统默认 {base} 相同，未知")
            }
        };
        let compare = |below| {
            if below {
                "可能过小"
            } else {
                "未发现低于已知线索"
            }
        };
        let mut result = format!(
            "本次拖动下限线索（含边框，物理像素）\n宽　{}\n高　{}",
            axis(0),
            axis(1)
        );
        if hints.reply != hints.baseline {
            result.push_str(&format!(
                "\n\n按当前边距估计\n原建议　{}\n少改宽高　{}",
                compare(hints.caution[0]),
                compare(hints.caution[1])
            ));
        }
        Ok(format!(
            "{result}\n\n一次回复只供排查。没有验证侧栏、可读性或舒适范围。"
        ))
    }

    pub fn run() {
        if let Err(msg) = measure::init() {
            dialog(msg, MB_OK);
            return;
        }
        let mut prompt = "请先打开要核对的普通主窗。无需改变大小。\n\n按“确定”后，3 秒内切到它，再停手 2 秒。只核对当时的前台窗口，跳过隐私窗口。不截图、不读标题和内容、不调窗、不上传。\n\n之后可自行决定是否再问一次拖动下限。".to_owned();
        let mut initial = MB_SETFOREGROUND;
        while dialog(&prompt, MB_OKCANCEL | MB_DEFBUTTON2 | initial) == IDOK {
            initial = MESSAGEBOX_STYLE(0);
            let answer = once().unwrap_or_else(str::to_owned);
            prompt =
                format!("{answer}\n\n按“确定”后，3 秒内切到下一扇要核对的主窗，再停手 2 秒。\n按“取消”结束。");
        }
    }
}

#[cfg(windows)]
fn main() {
    local::run();
}
#[cfg(not(windows))]
fn main() {}
