//! 只管理当前用户、本安装独占的登录命令。原始值和系统错误不离开原生端。
use super::Facts;
use std::ptr::null_mut;
use windows::{
    core::HSTRING,
    Win32::{
        Foundation::{CloseHandle, ERROR_FILE_NOT_FOUND, ERROR_MORE_DATA, ERROR_SUCCESS, HANDLE},
        Storage::FileSystem::{CommitTransaction, CreateTransaction},
        System::Registry::*,
    },
};
use wm_core::autostart::{RUN_SUBKEY, STARTUP_APPROVED_RUN_SUBKEY, VALUE_NAME};
const FAILED: &str = "unavailable";

struct Key(HKEY);
impl Drop for Key {
    fn drop(&mut self) {
        unsafe {
            let _ = RegCloseKey(self.0);
        }
    }
}

struct Transaction(HANDLE);
impl Drop for Transaction {
    fn drop(&mut self) {
        // 所有子键先关闭，未提交的事务随最后一个句柄关闭而撤销。
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

fn command() -> Result<Vec<u8>, &'static str> {
    let path = std::env::current_exe().map_err(|_| FAILED)?;
    let text = path.to_str().ok_or(FAILED)?;
    if !path.is_absolute()
        || !path.is_file()
        || !matches!(path.components().next(), Some(std::path::Component::Prefix(prefix))
            if matches!(prefix.kind(), std::path::Prefix::Disk(_)))
        || text.contains(['"', '%'])
        || text.chars().any(char::is_control)
    {
        return Err(FAILED);
    }
    let bytes: Vec<_> = format!("\"{text}\" --smart-tray-login\0")
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect();
    // 不登记无法完整交给 Run 的超长命令。
    if bytes.len() > 260 * 2 {
        return Err(FAILED);
    }
    Ok(bytes)
}

fn open(name: &str) -> Result<Option<Key>, &'static str> {
    let mut key = HKEY::default();
    match unsafe {
        RegOpenKeyExW(
            HKEY_CURRENT_USER,
            &HSTRING::from(name),
            0,
            KEY_QUERY_VALUE,
            &mut key,
        )
    } {
        ERROR_SUCCESS => Ok(Some(Key(key))),
        ERROR_FILE_NOT_FOUND => Ok(None),
        _ => Err(FAILED),
    }
}

// RegQueryValueExW 保留原始类型、内嵌 NUL 和结尾，不自动补零或展开变量。
// 超出最长合法命令的值也证明“已有其他项”，绝不能视为缺项。
fn query(key: Option<&Key>) -> Result<Option<(REG_VALUE_TYPE, Vec<u8>)>, &'static str> {
    let Some(key) = key else { return Ok(None) };
    let mut kind = REG_VALUE_TYPE::default();
    let mut data = vec![0u8; 520];
    let mut size = data.len() as u32;
    match unsafe {
        RegQueryValueExW(
            key.0,
            &HSTRING::from(VALUE_NAME),
            None,
            Some(&mut kind),
            Some(data.as_mut_ptr()),
            Some(&mut size),
        )
    } {
        ERROR_SUCCESS => {
            data.truncate(size as usize);
            Ok(Some((kind, data)))
        }
        ERROR_FILE_NOT_FOUND => Ok(None),
        ERROR_MORE_DATA => Ok(Some((REG_NONE, Vec::new()))),
        _ => Err(FAILED),
    }
}

fn inspect(run: Option<&Key>, expected: &[u8]) -> Result<Facts, &'static str> {
    let marker = match query(open(STARTUP_APPROVED_RUN_SUBKEY)?.as_ref())? {
        None => None,
        Some((REG_BINARY, bytes)) => Some(bytes.try_into().map_err(|_| FAILED)?),
        _ => return Err(FAILED),
    };
    let exact = query(run)?.map(|(kind, data)| kind == REG_SZ && data == expected);
    Facts::inspect(marker, exact)
}

pub(super) fn read() -> Result<Facts, &'static str> {
    inspect(open(RUN_SUBKEY)?.as_ref(), &command()?)
}

fn writable(tx: &Transaction, enable: bool) -> Result<Key, &'static str> {
    let mut key = HKEY::default();
    let name = HSTRING::from(RUN_SUBKEY);
    let access = KEY_QUERY_VALUE | KEY_SET_VALUE;
    let result = unsafe {
        if enable {
            RegCreateKeyTransactedW(
                HKEY_CURRENT_USER,
                &name,
                0,
                None,
                REG_OPTION_NON_VOLATILE,
                access,
                None,
                &mut key,
                None,
                tx.0,
                None,
            )
        } else {
            RegOpenKeyTransactedW(HKEY_CURRENT_USER, &name, 0, access, &mut key, tx.0, None)
        }
    };
    match result {
        ERROR_SUCCESS => Ok(Key(key)),
        ERROR_FILE_NOT_FOUND => Err("conflict"),
        _ => Err(FAILED),
    }
}

pub(super) fn change(
    enable: bool,
    valid: impl Fn(&Facts) -> Result<(), &'static str>,
) -> Result<(), &'static str> {
    let expected = command()?;
    let tx = Transaction(
        unsafe { CreateTransaction(null_mut(), null_mut(), 0, 0, 0, 3000, None) }
            .map_err(|_| FAILED)?,
    );
    let key = writable(&tx, enable)?;
    let before = inspect(Some(&key), &expected)?;
    valid(&before)?;
    let name = HSTRING::from(VALUE_NAME);
    let staged = unsafe {
        if enable {
            RegSetValueExW(key.0, &name, 0, REG_SZ, Some(&expected))
        } else {
            RegDeleteValueW(key.0, &name)
        }
    };
    if staged != ERROR_SUCCESS {
        return Err(FAILED);
    }
    // 已取得该值的事务写保护。再从事务外读取已提交的原值，防止第一次
    // 读与取得写保护之间被替换。系统禁用标记只读，不能随 Run 一并写回。
    valid(&read()?)?;
    unsafe { CommitTransaction(tx.0) }.map_err(|_| FAILED)?;
    drop(key);
    drop(tx);
    if read()?.state == if enable { "on" } else { "off" } {
        Ok(())
    } else {
        Err(FAILED)
    }
}
