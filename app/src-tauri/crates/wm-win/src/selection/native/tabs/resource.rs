//! ADR 0014：只读已核实进程的本地 EXE 资源。窗口、任务栏和 Shell 都不是图标来源。
use super::{icon::Icon, layer};
use crate::window_snapshot::{verify_window_identity, WindowIdentity};
use std::{
    fs::{File, OpenOptions},
    os::windows::fs::{MetadataExt, OpenOptionsExt},
};
use windows::{
    core::{Owned, PCWSTR, PWSTR},
    Win32::{
        Foundation::{BOOL, FILETIME, HINSTANCE, HMODULE},
        System::{
            LibraryLoader::{
                EnumResourceNamesExW, LoadLibraryExW, LOAD_LIBRARY_AS_DATAFILE_EXCLUSIVE,
                LOAD_LIBRARY_AS_IMAGE_RESOURCE, RESOURCE_ENUM_LN, RESOURCE_ENUM_VALIDATE,
            },
            Threading::{
                GetProcessTimes, OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_NATIVE,
                PROCESS_QUERY_LIMITED_INFORMATION,
            },
        },
        UI::WindowsAndMessaging::{
            GetWindowThreadProcessId, LoadImageW, HICON, IMAGE_ICON, LR_DEFAULTCOLOR, RT_GROUP_ICON,
        },
    },
};

fn local_image(native: &str) -> Option<String> {
    let tail = native.strip_prefix(r"\Device\HarddiskVolume")?;
    let (volume, rest) = tail.split_once('\\')?;
    if volume.is_empty()
        || !volume.bytes().all(|c| c.is_ascii_digit())
        || rest.contains(['/', ':', '\0'])
        || rest.split('\\').any(|s| matches!(s, "" | "." | ".."))
        || rest.split('\\').count() > 48
    {
        return None;
    }
    let name = rest.rsplit('\\').next()?.to_ascii_lowercase();
    if !name.ends_with(".exe")
        || crate::is_shared_app_host(&name)
        || matches!(
            name.as_str(),
            "dllhost.exe" | "rundll32.exe" | "svchost.exe" | "taskhostw.exe" | "runtimebroker.exe"
        )
    {
        return None;
    }
    Some(format!(r"\\?\GLOBALROOT{native}"))
}

// PROCESS_NAME_NATIVE 排除 UNC、映射盘及设备别名。逐级核对本地路径，拒绝重解析点、
// 脱机或需要召回的文件。取图期间持有不共享删除的读句柄，避免属性句柄不能阻止改名。
fn hold_local(path: &str, birth: u64) -> Option<Vec<File>> {
    const FLAGS: u32 = 0x00200000 | 0x00100000 | 0x02000000; // OPEN_REPARSE_POINT | OPEN_NO_RECALL | BACKUP_SEMANTICS
    const UNTRUSTED: u32 = 0x400 | 0x1000 | 0x40000 | 0x400000; // REPARSE_POINT | OFFLINE | RECALL_ON_OPEN / DATA_ACCESS
    let mut held = Vec::new();
    for end in path
        .match_indices('\\')
        .map(|(i, _)| i)
        .skip(6)
        .chain([path.len()])
    {
        let file = end == path.len();
        let handle = OpenOptions::new()
            .access_mode(0x81) // READ_ATTRIBUTES + READ_DATA（目录为 LIST_DIRECTORY），不枚举目录
            .custom_flags(FLAGS)
            .share_mode(if file { 1 } else { 3 })
            .open(&path[..end])
            .ok()?;
        let info = handle.metadata().ok()?;
        if info.file_attributes() & UNTRUSTED != 0
            || (file
                && (!info.is_file()
                    || info.creation_time() > birth
                    || info.last_write_time() > birth))
        {
            return None;
        }
        held.push(handle);
    }
    Some(held)
}

struct Choice {
    side: i32,
    icon: Option<Owned<HICON>>,
}

// 名称指针只在本次同步枚举内有效。只取首个静态图标组，不使用 LR_SHARED。
unsafe extern "system" fn first(module: HMODULE, _: PCWSTR, name: PCWSTR, context: isize) -> BOOL {
    let choice = unsafe { &mut *(context as *mut Choice) };
    if let Ok(icon) = unsafe {
        LoadImageW(
            HINSTANCE(module.0),
            name,
            IMAGE_ICON,
            choice.side,
            choice.side,
            LR_DEFAULTCOLOR,
        )
    } {
        choice.icon = Some(unsafe { Owned::new(HICON(icon.0)) });
    }
    BOOL(0)
}

pub(super) fn read(identity: WindowIdentity, side: i32) -> Option<Icon> {
    let hwnd = identity.hwnd();
    let process = unsafe {
        Owned::new(OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, identity.pid()).ok()?)
    };
    let mut times = [FILETIME::default(); 4];
    let [birth, exit, kernel, user] = &mut times;
    unsafe { GetProcessTimes(*process, birth, exit, kernel, user) }.ok()?;
    let birth = (u64::from(birth.dwHighDateTime) << 32) | u64::from(birth.dwLowDateTime);
    let thread = unsafe { GetWindowThreadProcessId(hwnd, None) };
    if !identity.matches_owner(identity.pid(), thread, birth) {
        return None;
    }
    verify_window_identity(hwnd, &identity).ok()?;
    let mut buffer = [0u16; 1024];
    let mut length = buffer.len() as u32;
    unsafe {
        QueryFullProcessImageNameW(
            *process,
            PROCESS_NAME_NATIVE,
            PWSTR(buffer.as_mut_ptr()),
            &mut length,
        )
    }
    .ok()?;
    let image = local_image(&String::from_utf16(buffer.get(..length as usize)?).ok()?)?;
    let _held = hold_local(&image, birth)?;
    let path: Vec<_> = image.encode_utf16().chain([0]).collect();
    // 按纯资源映射，不执行入口点，不解析导入表。所有句柄均由 Owned 自动释放。
    let module = unsafe {
        Owned::new(
            LoadLibraryExW(
                PCWSTR(path.as_ptr()),
                None,
                LOAD_LIBRARY_AS_DATAFILE_EXCLUSIVE | LOAD_LIBRARY_AS_IMAGE_RESOURCE,
            )
            .ok()?,
        )
    };
    let mut choice = Choice { side, icon: None };
    let _ = unsafe {
        EnumResourceNamesExW(
            *module,
            RT_GROUP_ICON,
            Some(first),
            std::ptr::from_mut(&mut choice) as isize,
            RESOURCE_ENUM_LN | RESOURCE_ENUM_VALIDATE,
            0,
        )
    };
    let icon = layer::rasterize(*choice.icon?, side)?;
    verify_window_identity(hwnd, &identity).ok()?;
    Some(icon)
}

#[cfg(test)]
mod tests {
    use super::local_image;
    #[test]
    fn only_an_unambiguous_local_program_is_an_icon_source() {
        assert!(local_image(r"\Device\HarddiskVolume42\工具\App.EXE").is_some());
        for other in [
            r"\Device\Mup\host\share\app.exe",
            r"\\host\shared\app.exe",
            r"\Device\HarddiskVolumeX\app.exe",
            r"\Device\HarddiskVolume1\app.exe:alias.exe",
            r"\Device\HarddiskVolume1\..\test.exe",
            r"\Device\HarddiskVolume1\file.ico",
            r"\Device\HarddiskVolume1\WWAHost.exe",
            r"\Device\HarddiskVolume1\ApplicationFrameHost.exe",
        ] {
            assert!(local_image(other).is_none());
        }
    }
}
