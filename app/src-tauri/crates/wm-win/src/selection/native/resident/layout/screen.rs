use super::*;
use windows::Win32::Foundation::BOOL;
use windows::Win32::Foundation::{HWND, LPARAM};
use windows::Win32::Graphics::Gdi::{MonitorFromWindow, HMONITOR, MONITOR_DEFAULTTONULL};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_ALL, COINIT_APARTMENTTHREADED,
};
use windows::Win32::UI::Shell::{IVirtualDesktopManager, VirtualDesktopManager};

struct Apartment;
impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { CoUninitialize() }
    }
}

pub(super) struct Screen {
    monitor: HMONITOR,
    desktops: IVirtualDesktopManager,
    _apartment: Apartment,
}

impl Screen {
    pub(super) fn current(hwnd: HWND) -> Option<Self> {
        let monitor = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONULL) };
        if monitor.0.is_null() {
            return None;
        }
        unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }
            .ok()
            .ok()?;
        let apartment = Apartment;
        let desktops =
            unsafe { CoCreateInstance(&VirtualDesktopManager, None, CLSCTX_ALL) }.ok()?;
        let screen = Self {
            monitor,
            desktops,
            _apartment: apartment,
        };
        screen.includes(hwnd).then_some(screen)
    }

    fn includes(&self, h: HWND) -> bool {
        unsafe {
            MonitorFromWindow(h, MONITOR_DEFAULTTONULL) == self.monitor
                && self
                    .desktops
                    .IsWindowOnCurrentVirtualDesktop(h)
                    .is_ok_and(|b| b.as_bool())
        }
    }

    pub(super) fn valid(&self, foreground: HWND, selected: &[Selected]) -> bool {
        self.includes(foreground) && selected.iter().all(|(_, id)| self.includes(id.hwnd()))
    }

    pub(super) fn members(&self, s: &mut Session) -> Option<Vec<WindowInstance>> {
        // EnumWindows 同步调用。回调只收集句柄，避免跨进程检查重入枚举。
        unsafe extern "system" fn collect(h: HWND, data: LPARAM) -> BOOL {
            unsafe { (*(data.0 as *mut Vec<HWND>)).push(h) };
            BOOL(1)
        }
        let mut handles: Vec<HWND> = vec![];
        unsafe {
            EnumWindows(
                Some(collect),
                LPARAM(std::ptr::from_mut(&mut handles) as isize),
            )
        }
        .ok()?;
        handles.sort_by_key(|h| *h != s.host.sampled);
        let mut members = Vec::new();
        for hwnd in handles {
            if !unsafe {
                IsWindowVisible(hwnd).as_bool()
                    && !IsIconic(hwnd).as_bool()
                    && !IsZoomed(hwnd).as_bool()
            } || !self.includes(hwnd)
            {
                continue;
            }
            let Some(id) = s.host.source.layout_member(hwnd, s.host.policy) else {
                continue;
            };
            let identity = s.host.source.identity_for(id)?;
            if arrange::eligible((id, identity), s.host.policy.local_only_apps) {
                members.push(id);
            }
        }
        Some(members)
    }
}
