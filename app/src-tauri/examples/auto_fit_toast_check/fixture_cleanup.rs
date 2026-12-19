//! 本轮隔离目录按创建句柄固定归属，退场只处理本轮内容。
use std::ffi::c_void;
use std::fs::{self, File, Metadata, OpenOptions};
use std::io::{self, ErrorKind};
use std::mem::size_of;
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::os::windows::io::{AsRawHandle, FromRawHandle};
use std::path::{Component, Path, PathBuf, Prefix};
use std::ptr::{null, null_mut};
use std::time::Duration;

use super::receipt_pair::{cleanup_backoff_ms, cleanup_retry_ms};

const READ_DIRECTORY_ID: u32 = 0x0010_00A0; // SYNCHRONIZE | FILE_READ_ATTRIBUTES | FILE_TRAVERSE
const READ_LOG: u32 = 0x0012_0089; // FILE_GENERIC_READ。
const FILE_NO_REPARSE: u32 = 0x0020_0060; // FILE_OPEN_REPARSE_POINT | FILE_SYNCHRONOUS_IO_NONALERT | FILE_NON_DIRECTORY_FILE。
const DELETE: u32 = 0x0001_0000;
const SHARE_READ_WRITE: u32 = 3;
const SHARE_ALL: u32 = 7;
const OPEN_EXISTING: u32 = 1; // FILE_OPEN
const CREATE_NEW: u32 = 2; // FILE_CREATE
const DIRECTORY_NO_REPARSE: u32 = 0x0020_0021; // FILE_OPEN_REPARSE_POINT | FILE_SYNCHRONOUS_IO_NONALERT | FILE_DIRECTORY_FILE

#[repr(C)]
struct UnicodeString {
    length: u16,
    maximum_length: u16,
    buffer: *const u16,
}

#[repr(C)]
struct ObjectAttributes {
    length: u32,
    root_directory: *mut c_void,
    object_name: *mut UnicodeString,
    attributes: u32,
    security_descriptor: *const c_void,
    security_quality_of_service: *const c_void,
}

#[repr(C)]
struct IoStatusBlock {
    status: isize,
    information: usize,
}

#[repr(C)]
#[derive(Default, PartialEq, Eq)]
struct FileId {
    volume: u64,
    id: [u8; 16],
}

#[link(name = "ntdll")]
extern "system" {
    fn NtCreateFile(
        handle: *mut *mut c_void,
        access: u32,
        attributes: *mut ObjectAttributes,
        status: *mut IoStatusBlock,
        allocation_size: *const i64,
        file_attributes: u32,
        sharing: u32,
        disposition: u32,
        options: u32,
        ea: *const c_void,
        ea_len: u32,
    ) -> i32;
    fn RtlNtStatusToDosError(status: i32) -> u32;
}

#[link(name = "kernel32")]
extern "system" {
    fn GetDriveTypeW(name: *const u16) -> u32;
    fn QueryDosDeviceW(device_name: *const u16, target_path: *mut u16, max_size: u32) -> u32;
    fn GetFileInformationByHandleEx(
        handle: *mut c_void,
        class: i32,
        data: *mut c_void,
        size: u32,
    ) -> i32;
    fn SetFileInformationByHandle(
        handle: *mut c_void,
        class: i32,
        data: *const c_void,
        size: u32,
    ) -> i32;
}

struct PinnedDirectory {
    path: PathBuf,
    name: String,
    pin: File,
    id: FileId,
}

pub(super) struct OwnedRoot {
    path: PathBuf,
    temp: File,
    root: PinnedDirectory,
    local: PinnedDirectory,
    webview: PinnedDirectory,
}

impl OwnedRoot {
    pub(super) fn create(name: &str) -> Result<Self, &'static str> {
        Self::create_in(&std::env::temp_dir(), name)
    }

    fn create_in(temp_path: &Path, name: &str) -> Result<Self, &'static str> {
        let prefix = format!("AdaptiveWM-auto-fit-toast-check-{}-", std::process::id());
        if !name
            .strip_prefix(&prefix)
            .is_some_and(|tail| !tail.is_empty() && tail.bytes().all(|byte| byte.is_ascii_digit()))
        {
            return Err("isolated_root_name");
        }
        verify_local_path(temp_path).map_err(|_| "isolated_temp_unverified")?;
        let canonical_temp = fs::canonicalize(temp_path).map_err(|_| "isolated_temp_unverified")?;
        let normal_temp =
            normal_disk_path(&canonical_temp).map_err(|_| "isolated_temp_unverified")?;
        verify_local_path(&normal_temp).map_err(|_| "isolated_temp_unverified")?;
        let temp = open_path(&canonical_temp).map_err(|_| "isolated_temp_unverified")?;
        let normal = open_path(&normal_temp).map_err(|_| "isolated_temp_unverified")?;
        let temp_id = file_id(&temp).map_err(|_| "isolated_temp_unverified")?;
        if file_id(&normal).map_err(|_| "isolated_temp_unverified")? != temp_id {
            return Err("isolated_temp_unverified");
        }
        let root = PinnedDirectory::create(&temp, &canonical_temp, name)
            .map_err(|_| "isolated_root_create")?;
        let local = PinnedDirectory::create(&root.pin, &root.path, "local")
            .map_err(|_| "isolated_local_create")?;
        let webview = PinnedDirectory::create(&root.pin, &root.path, "webview")
            .map_err(|_| "isolated_webview_create")?;
        // 从固定树导出 WebView2 兼容的普通路径，不再使用 TEMP 别名。
        let path = normal_temp.join(name);
        let fixture = Self {
            path,
            temp,
            root,
            local,
            webview,
        };
        fixture
            .verify_runtime_paths()
            .map_err(|_| "isolated_root_identity")?;
        Ok(fixture)
    }

    pub(super) fn path(&self) -> &Path {
        &self.path
    }

    pub(super) fn verify_runtime_paths(&self) -> io::Result<()> {
        verify_local_path(&self.path)?;
        for (directory, path) in [
            (&self.root, self.path.clone()),
            (&self.local, self.path.join("local")),
            (&self.webview, self.path.join("webview")),
        ] {
            if file_id(&open_path(&path)?)? != directory.id {
                return Err(invalid_directory());
            }
        }
        Ok(())
    }

    pub(super) fn open_height_log(&self) -> io::Result<File> {
        self.verify_runtime_paths()?;
        // 相对已固定的 local 句柄逐层打开，不重新解析 TEMP 或跟随重解析点。
        let app = open_relative_directory(
            &self.local.pin,
            wm_core::APP_NAME,
            OPEN_EXISTING,
            READ_DIRECTORY_ID,
            SHARE_READ_WRITE,
        )?;
        let logs = open_relative_directory(
            &app,
            "logs",
            OPEN_EXISTING,
            READ_DIRECTORY_ID,
            SHARE_READ_WRITE,
        )?;
        open_relative(
            &logs,
            "adaptive-wm.log",
            OPEN_EXISTING,
            READ_LOG,
            SHARE_READ_WRITE,
            FILE_NO_REPARSE,
        )
    }

    pub(super) fn webview_profile_empty(&self) -> io::Result<bool> {
        self.verify_runtime_paths()?;
        let empty = fs::read_dir(self.path.join("webview"))?
            .next()
            .transpose()?
            .is_none();
        self.verify_runtime_paths()?;
        Ok(empty)
    }

    pub(super) fn finish(self) -> Result<(), &'static str> {
        self.preflight().map_err(|_| "isolated_cleanup_identity")?;
        let Self {
            root,
            local,
            webview,
            temp,
            ..
        } = self;
        let mut budget = CleanupBudget::default();
        if let Err(failure) = webview.retire_webview(&root.pin, &mut budget) {
            failure.report(&budget);
            return Err("isolated_webview_cleanup");
        }
        println!(
            "OBSERVED stage=cleanup webview_retries={} vanished_children={} late_checks={} confirm_checks={}",
            budget.retries, budget.vanished_children, budget.late_checks, budget.confirm_checks
        );
        local.clear().map_err(|_| "isolated_local_cleanup")?;
        local
            .delete_empty(&root.pin)
            .map_err(|_| "isolated_local_cleanup")?;
        root.delete_empty(&temp)
            .map_err(|_| "isolated_root_cleanup")
    }

    fn preflight(&self) -> io::Result<()> {
        // 任一固定目录预检失败时，连其它自有目录也不清，保留证据和测量锁。
        self.verify_runtime_paths()?;
        for entry in fs::read_dir(&self.root.path)? {
            let name = entry?.file_name();
            if name != "local" && name != "webview" {
                return Err(invalid_directory());
            }
        }
        Ok(())
    }
}

impl PinnedDirectory {
    fn create(parent: &File, parent_path: &Path, name: &str) -> io::Result<Self> {
        // 创建和无 DELETE 共享的句柄由同一内核调用取得；运行时不请求 DELETE 权限。
        let pin = open_relative_directory(
            parent,
            name,
            CREATE_NEW,
            READ_DIRECTORY_ID,
            SHARE_READ_WRITE,
        )?;
        let id = file_id(&pin)?;
        let directory = Self {
            path: parent_path.join(name),
            name: name.to_owned(),
            pin,
            id,
        };
        directory.verify()?;
        Ok(directory)
    }

    fn verify(&self) -> io::Result<File> {
        let current = open_path(&self.path)?;
        if file_id(&current)? != self.id {
            return Err(invalid_directory());
        }
        Ok(current)
    }

    fn clear(&self) -> io::Result<()> {
        self.clear_children(&mut 0)
    }

    fn clear_children(&self, vanished: &mut u32) -> io::Result<()> {
        // 只从固定父目录枚举；本目录自身缺失或换身份始终失败。
        self.verify()?;
        for entry in fs::read_dir(&self.path)? {
            if !clear_child_entry(&entry?.path())? {
                self.verify()?;
                *vanished = vanished.saturating_add(1);
            }
        }
        Ok(())
    }

    fn clear_webview(&self, budget: &mut CleanupBudget) -> CleanupResult<()> {
        loop {
            if let Err(error) = self.verify() {
                budget
                    .wait(error)
                    .map_err(CleanupFailure::at("verify_directory"))?;
                continue;
            }
            match self.clear_children(&mut budget.vanished_children) {
                Ok(()) => return Ok(()),
                Err(error) => budget
                    .wait(error)
                    .map_err(CleanupFailure::at("clear_children"))?,
            }
        }
    }

    fn empty_for_delete(&self) -> io::Result<()> {
        self.verify()?;
        if fs::read_dir(&self.path)?.next().transpose()?.is_some() {
            return Err(ErrorKind::DirectoryNotEmpty.into());
        }
        Ok(())
    }

    fn settle_empty(&self, budget: &mut CleanupBudget) -> CleanupResult<()> {
        loop {
            match self.empty_for_delete() {
                Ok(()) => return Ok(()),
                Err(error) if error.kind() == ErrorKind::DirectoryNotEmpty => {
                    budget.wait_for_late_child(error, "check_empty")?;
                    self.clear_webview(budget)?;
                }
                Err(error) => budget
                    .wait(error)
                    .map_err(CleanupFailure::at("check_empty"))?,
            }
        }
    }

    fn retire_webview(self, parent: &File, budget: &mut CleanupBudget) -> CleanupResult<()> {
        self.clear_webview(budget)?;
        self.settle_empty(budget)?;
        let reference = loop {
            match self.verify() {
                Ok(reference) => break reference,
                Err(error) => budget
                    .wait(error)
                    .map_err(CleanupFailure::at("verify_before_delete"))?,
            }
        };
        let Self {
            path,
            name,
            pin,
            id,
        } = self;
        // 回收子项时始终持有禁止共享 DELETE 的身份已核实句柄。
        // 只在切换句柄时放开旧 pin，其间不访问或删除子项。
        drop(pin);
        let pin = loop {
            match open_owned_for_delete(parent, &name, &id) {
                Ok(pin) => break pin,
                Err(error) => budget
                    .wait(error)
                    .map_err(CleanupFailure::at("open_for_delete"))?,
            }
        };
        let owned = Self {
            path,
            name,
            pin,
            id,
        };
        loop {
            owned.settle_empty(budget)?;
            match mark_delete_by_handle(&owned.pin) {
                Ok(()) => break,
                Err(error) if error.kind() == ErrorKind::DirectoryNotEmpty => {
                    budget.wait_for_late_child(error, "mark_delete")?;
                }
                Err(error) => budget
                    .wait(error)
                    .map_err(CleanupFailure::at("mark_delete"))?,
            }
        }
        let Self { name, id, pin, .. } = owned;
        drop(pin);
        drop(reference);
        confirm_webview_absent(parent, &name, &id, budget)
    }

    fn delete_empty(self, parent: &File) -> io::Result<()> {
        let reference = self.verify()?;
        self.empty_for_delete()?;
        let Self {
            path,
            name,
            pin,
            id,
        } = self;
        // local 和根目录沿用原非递归删除，保持与 WebView2 不同的清理约定。
        drop(pin);
        mark_empty_directory(parent, &name, &id)?;
        drop(reference);
        match fs::symlink_metadata(path) {
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
            _ => Err(invalid_directory()),
        }
    }
}

fn clear_child_entry(path: &Path) -> io::Result<bool> {
    let remove = || {
        let meta = fs::symlink_metadata(path)?;
        if meta.file_attributes() & REPARSE_POINT != 0 {
            return Err(invalid_directory());
        }
        if meta.is_dir() {
            fs::remove_dir_all(path)
        } else {
            fs::remove_file(path)
        }
    };
    match remove() {
        Ok(()) => Ok(true),
        // 只在一次已枚举子项操作中处理消失，调用方复核父目录并再次检查是否为空。
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error),
    }
}

type CleanupResult<T> = Result<T, CleanupFailure>;

#[derive(Debug)]
struct CleanupFailure {
    stage: &'static str,
    error: io::Error,
}

impl CleanupFailure {
    fn at(stage: &'static str) -> impl FnOnce(io::Error) -> Self {
        move |error| Self { stage, error }
    }

    fn report(&self, budget: &CleanupBudget) {
        let class = match (self.error.raw_os_error(), self.error.kind()) {
            (Some(303), _) => "delete_pending",
            (Some(32), _) => "sharing_violation",
            (Some(33), _) => "lock_violation",
            (_, ErrorKind::NotFound) => "not_found",
            (_, ErrorKind::PermissionDenied) => "access_denied",
            (_, ErrorKind::DirectoryNotEmpty) => "directory_not_empty",
            (_, ErrorKind::InvalidData) => "identity_or_reparse",
            _ => "other_io",
        };
        eprintln!(
            "UNVERIFIED stage=webview_cleanup step={} class={} retries={} vanished_children={} late_checks={} confirm_checks={}",
            self.stage, class, budget.retries, budget.vanished_children, budget.late_checks, budget.confirm_checks
        );
    }
}

#[derive(Default)]
struct CleanupBudget {
    retries: usize,
    vanished_children: u32,
    late_checks: u32,
    confirm_checks: u32,
    #[cfg(test)]
    on_confirm_blocked: Option<Box<dyn FnOnce()>>,
}

impl CleanupBudget {
    fn wait(&mut self, error: io::Error) -> io::Result<()> {
        let delay = cleanup_retry_ms(
            self.retries,
            error.raw_os_error(),
            error.kind() == ErrorKind::DirectoryNotEmpty,
        );
        self.pause(delay, error)
    }

    fn pause(&mut self, delay: Option<u64>, error: io::Error) -> io::Result<()> {
        let Some(delay) = delay else {
            return Err(error);
        };
        std::thread::sleep(Duration::from_millis(delay));
        self.retries += 1;
        Ok(())
    }

    fn wait_for_late_child(&mut self, error: io::Error, stage: &'static str) -> CleanupResult<()> {
        self.late_checks = self.late_checks.saturating_add(1);
        self.wait(error).map_err(CleanupFailure::at(stage))
    }
}

fn confirm_webview_absent(
    parent: &File,
    name: &str,
    id: &FileId,
    budget: &mut CleanupBudget,
) -> CleanupResult<()> {
    const DELETE_PENDING: i32 = 303;
    loop {
        budget.confirm_checks = budget.confirm_checks.saturating_add(1);
        let error = match open_relative_directory(
            parent,
            name,
            OPEN_EXISTING,
            READ_DIRECTORY_ID,
            SHARE_ALL,
        ) {
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(()),
            Err(error) => error,
            Ok(handle) => {
                if &file_id(&handle).map_err(CleanupFailure::at("confirm_identity"))? != id {
                    return Err(CleanupFailure::at("confirm_identity")(invalid_directory()));
                }
                // 成功标记过的同一目录仍被看到，只等最后句柄释放。
                io::Error::from_raw_os_error(DELETE_PENDING)
            }
        };
        #[cfg(test)]
        if let Some(on_blocked) = budget.on_confirm_blocked.take() {
            on_blocked();
        }
        if error.raw_os_error() == Some(DELETE_PENDING) {
            budget
                .pause(cleanup_backoff_ms(budget.retries), error)
                .map_err(CleanupFailure::at("confirm_absent"))?;
        } else {
            budget
                .wait(error)
                .map_err(CleanupFailure::at("confirm_absent"))?;
        }
    }
}

fn open_owned_for_delete(parent: &File, name: &str, id: &FileId) -> io::Result<File> {
    let handle = open_relative_directory(
        parent,
        name,
        OPEN_EXISTING,
        READ_DIRECTORY_ID | DELETE,
        SHARE_READ_WRITE,
    )?;
    if &file_id(&handle)? != id {
        return Err(invalid_directory());
    }
    Ok(handle)
}

fn mark_empty_directory(parent: &File, name: &str, id: &FileId) -> io::Result<()> {
    mark_delete_by_handle(&open_owned_for_delete(parent, name, id)?)
}

fn mark_delete_by_handle(handle: &File) -> io::Result<()> {
    let delete = 1_u8;
    // 仍用非递归 FileDispositionInfo；只有内核接受标记后才进入只读确认。
    if unsafe {
        SetFileInformationByHandle(
            handle.as_raw_handle(),
            4,
            (&delete as *const u8).cast(),
            size_of::<u8>() as u32,
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

fn open_relative_directory(
    parent: &File,
    name: &str,
    disposition: u32,
    access: u32,
    sharing: u32,
) -> io::Result<File> {
    let file = open_relative(
        parent,
        name,
        disposition,
        access,
        sharing,
        DIRECTORY_NO_REPARSE,
    )?;
    if !plain_dir(&file.metadata()?) {
        return Err(invalid_directory());
    }
    Ok(file)
}

fn open_relative(
    parent: &File,
    name: &str,
    disposition: u32,
    access: u32,
    sharing: u32,
    options: u32,
) -> io::Result<File> {
    if name.is_empty() || name == "." || name == ".." || name.contains(['\\', '/', ':', '\0']) {
        return Err(invalid_directory());
    }
    let wide: Vec<u16> = name.encode_utf16().collect();
    let length = u16::try_from(wide.len() * 2).map_err(|_| invalid_directory())?;
    let mut name = UnicodeString {
        length,
        maximum_length: length,
        buffer: wide.as_ptr(),
    };
    let mut attributes = ObjectAttributes {
        length: size_of::<ObjectAttributes>() as u32,
        root_directory: parent.as_raw_handle(),
        object_name: &mut name,
        attributes: 0x1040, // OBJ_DONT_REPARSE | OBJ_CASE_INSENSITIVE。
        security_descriptor: null(),
        security_quality_of_service: null(),
    };
    let mut status = IoStatusBlock {
        status: 0,
        information: 0,
    };
    let mut handle = null_mut();
    let result = unsafe {
        NtCreateFile(
            &mut handle,
            access,
            &mut attributes,
            &mut status,
            null(),
            0,
            sharing,
            disposition,
            options,
            null(),
            0,
        )
    };
    if result < 0 {
        return Err(io::Error::from_raw_os_error(
            unsafe { RtlNtStatusToDosError(result) } as i32,
        ));
    }
    if handle.is_null() {
        return Err(invalid_directory());
    }
    let file = unsafe { File::from_raw_handle(handle) };
    if status.information != disposition as usize
        || file.metadata()?.file_attributes() & REPARSE_POINT != 0
    {
        return Err(invalid_directory());
    }
    Ok(file)
}

fn normal_disk_path(canonical: &Path) -> io::Result<PathBuf> {
    let mut parts = canonical.components();
    let Some(Component::Prefix(prefix)) = parts.next() else {
        return Err(invalid_directory());
    };
    let Prefix::VerbatimDisk(drive) = prefix.kind() else {
        return Err(invalid_directory());
    };
    if parts.next() != Some(Component::RootDir) {
        return Err(invalid_directory());
    }
    let mut path = PathBuf::from(format!("{}:\\", char::from(drive)));
    for part in parts {
        match part {
            Component::Normal(name) => path.push(name),
            _ => return Err(invalid_directory()),
        }
    }
    Ok(path)
}

fn verify_local_path(path: &Path) -> io::Result<()> {
    let mut parts = path.components();
    let Some(Component::Prefix(prefix)) = parts.next() else {
        return Err(invalid_directory());
    };
    let Prefix::Disk(drive) = prefix.kind() else {
        return Err(invalid_directory());
    };
    if parts.next() != Some(Component::RootDir) || !fixed_disk(drive) {
        return Err(invalid_directory());
    }
    // 从盘根向下查，在遇到第一个非普通目录时停止，不访问联接指向的后代。
    let mut ancestor = PathBuf::from(format!("{}:\\", char::from(drive)));
    if !plain_dir(&fs::symlink_metadata(&ancestor)?) {
        return Err(invalid_directory());
    }
    for part in parts {
        let Component::Normal(name) = part else {
            return Err(invalid_directory());
        };
        ancestor.push(name);
        if !plain_dir(&fs::symlink_metadata(&ancestor)?) {
            return Err(invalid_directory());
        }
    }
    Ok(())
}

fn fixed_disk(drive: u8) -> bool {
    let root = [u16::from(drive), b':' as u16, b'\\' as u16, 0];
    let device = [u16::from(drive), b':' as u16, 0];
    let mut target = [0_u16; 256];
    if unsafe { GetDriveTypeW(root.as_ptr()) } != 3 {
        // DRIVE_FIXED。
        return false;
    }
    let len = unsafe { QueryDosDeviceW(device.as_ptr(), target.as_mut_ptr(), target.len() as u32) };
    if len == 0 {
        return false;
    }
    // 固定卷可能由盘符访问，但不接受 SUBST 等 DOS 路径别名。
    let mapping = String::from_utf16_lossy(target.split(|value| *value == 0).next().unwrap_or(&[]));
    mapping
        .strip_prefix(r"\Device\HarddiskVolume")
        .is_some_and(|number| {
            !number.is_empty() && number.bytes().all(|byte| byte.is_ascii_digit())
        })
}

const REPARSE_POINT: u32 = 0x400;

fn open_path(path: &Path) -> io::Result<File> {
    // 验证句柄允许最后的精确删除，不给运行期间的 pin 放开 DELETE 共享。
    let file = OpenOptions::new()
        .access_mode(READ_DIRECTORY_ID)
        .share_mode(SHARE_ALL)
        .custom_flags(0x0220_0000) // BACKUP_SEMANTICS | OPEN_REPARSE_POINT。
        .open(path)?;
    if !plain_dir(&file.metadata()?) {
        return Err(invalid_directory());
    }
    Ok(file)
}

fn file_id(file: &File) -> io::Result<FileId> {
    let mut id = FileId::default();
    if unsafe {
        GetFileInformationByHandleEx(
            file.as_raw_handle(),
            18,
            (&mut id as *mut FileId).cast(),
            size_of::<FileId>() as u32,
        )
    } != 0
    {
        Ok(id)
    } else {
        Err(io::Error::last_os_error())
    }
}

fn plain_dir(metadata: &Metadata) -> bool {
    metadata.is_dir() && metadata.file_attributes() & REPARSE_POINT == 0
}

fn invalid_directory() -> io::Error {
    io::Error::new(
        ErrorKind::InvalidData,
        "fixture directory identity or state changed",
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn isolated_name() -> String {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        format!(
            "AdaptiveWM-auto-fit-toast-check-{}-{stamp}",
            std::process::id()
        )
    }

    #[test]
    fn rejects_temp_with_a_nonordinary_ancestor_and_logs_at_a_junction() {
        use std::io::Read;
        let root = OwnedRoot::create(&isolated_name()).unwrap();
        let scoped_app = root.path().join("local").join(wm_core::APP_NAME);
        let logs = scoped_app.join("logs");
        let target = scoped_app.join("target");
        fs::create_dir_all(&logs).unwrap();
        fs::create_dir_all(target.join("descendant")).unwrap();
        let log = logs.join("adaptive-wm.log");
        fs::write(&log, b"owned log fixture").unwrap();
        let mut text = String::new();
        root.open_height_log()
            .unwrap()
            .read_to_string(&mut text)
            .unwrap();
        assert_eq!(text, "owned log fixture");
        fs::remove_file(&log).unwrap();
        fs::remove_dir(&logs).unwrap();
        fs::write(target.join("adaptive-wm.log"), b"replacement fixture").unwrap();

        // 固定参数，只在本轮隔离根内创建测试联接，不接触用户目录或设置。
        let junction = std::process::Command::new("cmd.exe")
            .args(["/D", "/C", "mklink", "/J", "logs", "target"])
            .current_dir(&scoped_app)
            .output()
            .unwrap();
        assert!(
            junction.status.success(),
            "temporary junction creation failed"
        );
        assert_ne!(
            fs::symlink_metadata(&logs).unwrap().file_attributes() & REPARSE_POINT,
            0
        );
        let alias_descendant = logs.join("descendant");
        assert!(alias_descendant.is_dir());
        assert!(matches!(
            OwnedRoot::create_in(&alias_descendant, &isolated_name()),
            Err("isolated_temp_unverified")
        ));
        assert!(root.open_height_log().is_err());
        fs::remove_dir(&logs).unwrap();
        assert!(target.join("descendant").is_dir());
        root.finish().unwrap();
    }

    #[test]
    fn freshly_created_directories_cannot_be_replaced_and_still_allow_profile_access() {
        let name = isolated_name();
        let root = OwnedRoot::create(&name).unwrap();
        let path = root.path().to_path_buf();
        let webview = path.join("webview");
        let local = path.join("local");
        assert!(root.webview_profile_empty().unwrap());
        assert!(OwnedRoot::create(&name).is_err());
        let marker = local.join("fixture-log.txt");
        fs::write(&marker, b"fixed fixture evidence").unwrap();

        // 模拟普通 profile 客户端，不要求它共享 DELETE。
        let reader = OpenOptions::new()
            .read(true)
            .share_mode(SHARE_READ_WRITE)
            .custom_flags(0x0200_0000)
            .open(&webview)
            .unwrap();
        fs::create_dir(webview.join("profile")).unwrap();
        fs::write(webview.join("profile").join("fixture"), b"fixture").unwrap();
        assert!(!root.webview_profile_empty().unwrap());
        assert!(fs::rename(&local, path.join("local-moved")).is_err());
        assert!(fs::rename(&webview, path.join("webview-moved")).is_err());
        assert!(fs::rename(&path, path.with_file_name(format!("{name}-moved"))).is_err());
        let unexpected = path.join("unexpected");
        fs::create_dir(&unexpected).unwrap();
        assert!(PinnedDirectory::create(&root.root.pin, &root.root.path, "unexpected").is_err());
        assert!(root.preflight().is_err());
        let wrong_id = file_id(&root.root.pin).unwrap();
        assert_eq!(
            mark_empty_directory(&root.root.pin, "unexpected", &wrong_id)
                .unwrap_err()
                .kind(),
            ErrorKind::InvalidData,
        );
        assert!(unexpected.is_dir());
        assert_eq!(fs::read(&marker).unwrap(), b"fixed fixture evidence");
        fs::remove_dir(&unexpected).unwrap();
        let close = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(175));
            drop(reader);
        });
        root.finish().unwrap();
        close.join().unwrap();
        assert_eq!(
            fs::symlink_metadata(&path).unwrap_err().kind(),
            ErrorKind::NotFound
        );
    }

    #[test]
    fn webview_child_that_disappeared_after_enumeration_can_be_rescanned() {
        let root = OwnedRoot::create(&isolated_name()).unwrap();
        let child = root.webview.path.join("short-lived");
        fs::write(&child, b"fixture").unwrap();
        let enumerated = fs::read_dir(&root.webview.path)
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        assert_eq!(enumerated, child);
        fs::remove_file(&child).unwrap();
        let result = clear_child_entry(&enumerated);
        root.finish().unwrap();
        assert!(!result.unwrap());
    }

    #[test]
    fn webview_late_child_is_rechecked_after_a_clear() {
        let root = OwnedRoot::create(&isolated_name()).unwrap();
        root.webview.clear().unwrap();
        fs::write(root.webview.path.join("late"), b"fixture").unwrap();
        let mut budget = CleanupBudget::default();
        let result = root.webview.settle_empty(&mut budget);
        root.finish().unwrap();
        assert!(result.is_ok(), "{result:?}");
        assert_eq!(budget.late_checks, 1);
    }

    #[test]
    fn webview_marked_delete_waits_for_a_share_delete_reader() {
        let fixture = OwnedRoot::create(&isolated_name()).unwrap();
        // 读端允许 DELETE，因此空目录标记可先成功；实体删除须等读端关闭。
        let reader = open_path(&fixture.webview.path).unwrap();
        let OwnedRoot {
            root,
            webview,
            local,
            temp,
            ..
        } = fixture;
        let mut budget = CleanupBudget {
            on_confirm_blocked: Some(Box::new(move || {
                // 只有确认逻辑实际尚未看到路径消失时，才验证目录待删除并释放读端。
                assert_directory_delete_pending(&reader);
                drop(reader);
            })),
            ..CleanupBudget::default()
        };
        let result = webview.retire_webview(&root.pin, &mut budget);
        let observed = budget.on_confirm_blocked.is_none();
        drop(budget.on_confirm_blocked.take());
        local.delete_empty(&root.pin).unwrap();
        root.delete_empty(&temp).unwrap();
        assert!(result.is_ok(), "{result:?}");
        assert!(observed);
        assert!(budget.confirm_checks >= 2);
    }

    fn assert_directory_delete_pending(reader: &File) {
        #[repr(C)]
        #[derive(Default)]
        struct FileStandardInfo {
            allocation_size: i64,
            end_of_file: i64,
            number_of_links: u32,
            delete_pending: u8,
            directory: u8,
        }

        let mut info = FileStandardInfo::default();
        assert_ne!(
            unsafe {
                GetFileInformationByHandleEx(
                    reader.as_raw_handle(),
                    1, // FileStandardInfo
                    (&mut info as *mut FileStandardInfo).cast(),
                    size_of::<FileStandardInfo>() as u32,
                )
            },
            0,
            "{:?}",
            io::Error::last_os_error()
        );
        assert_eq!(info.directory, 1);
        assert_eq!(info.delete_pending, 1);
    }
}
