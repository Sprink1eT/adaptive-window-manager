//! 只读提取 PE 的 `RT_MANIFEST` 资源。
//!
//! 为什么手写 kernel32 FFI：任务限定零新增 Cargo feature，且不需要
//! `windows` crate 的模块加载封装；这几个调用参数简单，RAII 守卫
//! 负责保证 `FreeLibrary` 在任何错误路径都被执行。

use std::ffi::c_void;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use std::ptr;

use super::ManifestReadError;

/// 以数据文件方式打开：只读资源、不执行目标、也不触发 DLL 初始化。
const LOAD_LIBRARY_AS_DATAFILE: u32 = 0x0000_0002;
/// 允许把文件当镜像资源读取，与数据文件方式并用避免被当普通字节流误读。
const LOAD_LIBRARY_AS_IMAGE_RESOURCE: u32 = 0x0000_0020;

const MANIFEST_RESOURCE_ID: *mut c_void = std::ptr::without_provenance_mut(1);
const RT_MANIFEST: *mut c_void = std::ptr::without_provenance_mut(24);

#[link(name = "kernel32")]
extern "system" {
    fn LoadLibraryExW(file_name: *const u16, hfile: *mut c_void, flags: u32) -> *mut c_void;
    fn FreeLibrary(hlib: *mut c_void) -> i32;
    fn FindResourceW(
        hmodule: *mut c_void,
        name: *const c_void,
        res_type: *const c_void,
    ) -> *mut c_void;
    fn LoadResource(hmodule: *mut c_void, resource: *const c_void) -> *mut c_void;
    fn LockResource(hglobal: *const c_void) -> *mut c_void;
    fn SizeofResource(hmodule: *mut c_void, resource: *const c_void) -> u32;
    fn GetLastError() -> u32;
    fn SetLastError(code: u32);
}

/// 模块句柄的 RAII 守卫：离开作用域必释放，路径错误也不漏句柄。
struct LoadedModule(*mut c_void);

impl Drop for LoadedModule {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: 句柄只经成功加载产生且本守卫独占，释放一次即弃。
            let _ = unsafe { FreeLibrary(self.0) };
            self.0 = ptr::null_mut();
        }
    }
}

pub(super) fn read_embedded_manifest(exe_path: &Path) -> Result<String, ManifestReadError> {
    let wide_path = wide_path(exe_path)?;
    let module = load_as_datafile(&wide_path)?;
    // 字节必须在守卫释放前复制出来，其后才能当文本处理。
    let bytes = read_manifest_bytes(module.0)?;
    decode_manifest_bytes(&bytes)
}

fn wide_path(exe_path: &Path) -> Result<Vec<u16>, ManifestReadError> {
    // Win32 宽字符 API 需要 NUL 结尾；encode_wide 保证路径原文不经本地编码往返。
    // 路径本身含嵌入 NUL 时 API 只会读到截断处，必须先拒绝而不是静默加载别的文件。
    let mut wide: Vec<u16> = exe_path.as_os_str().encode_wide().collect();
    if wide.contains(&0) {
        return Err(ManifestReadError::InvalidPath);
    }
    wide.push(0);
    Ok(wide)
}

fn load_as_datafile(wide_path: &[u16]) -> Result<LoadedModule, ManifestReadError> {
    clear_last_error();
    // SAFETY: wide_path 以 NUL 结尾且调用期间存活；其余参数为只读加载标志。
    let handle = unsafe {
        LoadLibraryExW(
            wide_path.as_ptr(),
            ptr::null_mut(),
            LOAD_LIBRARY_AS_DATAFILE | LOAD_LIBRARY_AS_IMAGE_RESOURCE,
        )
    };
    if handle.is_null() {
        return Err(ManifestReadError::LoadLibraryFailed {
            last_error: unsafe { GetLastError() },
        });
    }
    Ok(LoadedModule(handle))
}

fn read_manifest_bytes(module: *mut c_void) -> Result<Vec<u8>, ManifestReadError> {
    let resource = find_manifest_resource(module)?;
    // 先取大小再锁定：大小失败或为空时不触碰资源内存，统一 Fail-Closed。
    let size = resource_size(module, resource)?;
    let global = load_resource(module, resource)?;
    let data = lock_resource(global)?;
    // SAFETY: data 指向已锁定的资源内存，size 为其真实字节数；复制后不再引用。
    Ok(unsafe { std::slice::from_raw_parts(data.cast::<u8>(), size) }.to_vec())
}

/// 每次系统调用前清零 last error，回读到的码才属于本次调用而不是陈旧值。
fn clear_last_error() {
    // SAFETY: 仅写入线程码 0，不涉及任何句柄或指针。
    unsafe { SetLastError(0) };
}

fn resource_access_failed(api: &'static str) -> ManifestReadError {
    ManifestReadError::ResourceAccessFailed {
        api,
        last_error: unsafe { GetLastError() },
    }
}

fn load_resource(
    module: *mut c_void,
    resource: *const c_void,
) -> Result<*mut c_void, ManifestReadError> {
    clear_last_error();
    // SAFETY: resource 来自本模块刚查到的资源，生命周期到模块释放为止。
    let global = unsafe { LoadResource(module, resource) };
    if global.is_null() {
        return Err(resource_access_failed("LoadResource"));
    }
    Ok(global)
}

fn lock_resource(global: *const c_void) -> Result<*mut c_void, ManifestReadError> {
    clear_last_error();
    // SAFETY: global 来自紧邻的 LoadResource 成功返回，锁定期间模块仍加载中。
    let data = unsafe { LockResource(global) };
    if data.is_null() {
        return Err(resource_access_failed("LockResource"));
    }
    Ok(data)
}

fn resource_size(module: *mut c_void, resource: *const c_void) -> Result<usize, ManifestReadError> {
    clear_last_error();
    // SAFETY: resource 来自本模块刚查到的资源；返回值 0 须结合清零后的错误码判读。
    let size = unsafe { SizeofResource(module, resource) };
    if size == 0 {
        // 有码是 API 真失败、无码是真零字节资源；两者都按错误处理，不返回空清单蒙混。
        let last_error = unsafe { GetLastError() };
        return Err(if last_error != 0 {
            ManifestReadError::ResourceAccessFailed {
                api: "SizeofResource",
                last_error,
            }
        } else {
            ManifestReadError::ManifestResourceEmpty
        });
    }
    Ok(size as usize)
}

fn find_manifest_resource(module: *mut c_void) -> Result<*mut c_void, ManifestReadError> {
    clear_last_error();
    // SAFETY: module 为本进程刚以数据文件方式加载的句柄；ID 1 即 CREATEPROCESS_MANIFEST_RESOURCE_ID。
    let resource = unsafe { FindResourceW(module, MANIFEST_RESOURCE_ID, RT_MANIFEST) };
    if resource.is_null() {
        return Err(ManifestReadError::ManifestResourceMissing);
    }
    Ok(resource)
}

/// 剥可选 UTF-8 BOM 并按 UTF-8 解码；坏编码不猜测、直接判无效清单。
pub(super) fn decode_manifest_bytes(bytes: &[u8]) -> Result<String, ManifestReadError> {
    let text = strip_utf8_bom(bytes);
    String::from_utf8(text.to_vec()).map_err(|_| ManifestReadError::InvalidManifestEncoding)
}

pub(super) fn strip_utf8_bom(bytes: &[u8]) -> &[u8] {
    bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes)
}
