use super::*;
#[derive(Default)]
pub(super) struct Flash {
    pub(super) window: Owned,
    until: Option<Instant>,
}
impl Flash {
    pub(super) fn reason(&mut self, reason: Option<Notice>) -> Result<(), Error> {
        let Some(reason) = reason else { return Ok(()) };
        self.show(match reason {
            Notice::Full => "已达到组数上限",
            Notice::Owned => "已在其他组",
            Notice::PartialKeys => "选择按键已被占用",
            Notice::HintFailed => "无法持续显示选择提示",
            Notice::Elevated => "窗口权限不足",
            Notice::FullscreenBlocked => "全屏时无法显示提示",
            Notice::Unknown => "无法核实窗口身份",
            _ => "无法选择这个窗口",
        })
    }
    pub(super) fn show(&mut self, text: &str) -> Result<(), Error> {
        if !self.window.close() {
            return Err(Error::Cleanup);
        }
        let msg: Vec<_> = text.encode_utf16().chain([0]).collect();
        let hwnd = unsafe {
            CreateWindowExW(
                WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
                w!("STATIC"),
                PCWSTR(msg.as_ptr()),
                WS_POPUP | WS_BORDER | WINDOW_STYLE(0x201),
                32,
                32,
                320,
                48,
                None,
                None,
                None,
                None,
            )
        }
        .map_err(|_| Error::Receiver)?;
        self.window = Owned::bind(hwnd)?;
        unsafe {
            SetWindowPos(
                hwnd,
                HWND_TOPMOST,
                0,
                0,
                0,
                0,
                SWP_NOACTIVATE | SWP_SHOWWINDOW | SWP_NOMOVE | SWP_NOSIZE,
            )
        }
        .map_err(|_| Error::Receiver)?;
        self.until = Some(Instant::now() + Duration::from_millis(1400));
        Ok(())
    }
    pub(super) fn tick(&mut self) -> Result<(), Error> {
        if self.until.is_some_and(|t| Instant::now() >= t) {
            if !self.window.close() {
                return Err(Error::Cleanup);
            }
            self.until = None;
        }
        Ok(())
    }
}
