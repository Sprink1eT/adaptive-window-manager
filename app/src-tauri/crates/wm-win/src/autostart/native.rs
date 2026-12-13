//! Win32 注册表读写：HKCU 下 UTF-16 `REG_SZ` 值与 `REG_BINARY` 禁用标记。
//!
//! 句柄一律由 RAII 守卫在 `Drop` 时关闭；缺失的键/值统一映射为 `Ok(None)`
//! 或删值幂等成功，只有真实的权限/API 错误才返回错误，绝不静默吞掉。

use windows::core::PCWSTR;
use windows::Win32::Foundation::{ERROR_ACCESS_DENIED, ERROR_FILE_NOT_FOUND, ERROR_MORE_DATA};
use windows::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyExW, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW,
    HKEY, HKEY_CURRENT_USER, KEY_READ, KEY_SET_VALUE, REG_BINARY, REG_EXPAND_SZ,
    REG_OPTION_NON_VOLATILE, REG_SAM_FLAGS, REG_SZ,
};

use super::{AutostartError, RegistryBackend, Win32RegistryBackend};

impl RegistryBackend for Win32RegistryBackend {
    fn get_string(&self, value_name: &str) -> Result<Option<String>, AutostartError> {
        let Some(key) = open_key_read(&self.run_subkey)? else {
            return Ok(None);
        };
        let Some(queried) = query_value(key.get(), value_name)? else {
            return Ok(None);
        };
        // 只接受字符串型：类型不对说明该值被写坏，按数据错误报而不是硬猜内容。
        if queried.value_type != REG_SZ && queried.value_type != REG_EXPAND_SZ {
            return Err(AutostartError::InvalidData {
                api: "RegQueryValueExW",
            });
        }
        Ok(Some(decode_reg_sz(&queried.bytes)))
    }

    fn set_string(&self, value_name: &str, value: &str) -> Result<(), AutostartError> {
        let key = create_key_set_value(&self.run_subkey)?;
        let name = wide(value_name);
        // REG_SZ 长度含尾 NUL：wide 已多加一个 0 单元，展开成小端字节后长度随之包含它。
        let data: Vec<u8> = wide(value)
            .iter()
            .flat_map(|unit| unit.to_le_bytes())
            .collect();
        // Win32 的 cbdata 是 u32：显式校验防止超长值被静默截断后写出半截命令。
        let _byte_len = u32::try_from(data.len()).map_err(|_| AutostartError::InvalidInput {
            api: "RegSetValueExW",
        })?;
        let result =
            unsafe { RegSetValueExW(key.get(), PCWSTR(name.as_ptr()), 0, REG_SZ, Some(&data)) };
        check_win32("RegSetValueExW", result)
    }

    fn delete_value(&self, value_name: &str) -> Result<(), AutostartError> {
        let Some(key) = open_key(&self.run_subkey, KEY_SET_VALUE)? else {
            return Ok(()); // 键不存在：目标状态已达成，幂等成功。
        };
        let name = wide(value_name);
        let result = unsafe { RegDeleteValueW(key.get(), PCWSTR(name.as_ptr())) };
        if result == ERROR_FILE_NOT_FOUND {
            return Ok(()); // 值不存在同样幂等。
        }
        check_win32("RegDeleteValueW", result)
    }

    fn get_startup_approved(&self, value_name: &str) -> Result<Option<Vec<u8>>, AutostartError> {
        let Some(key) = open_key_read(&self.approved_subkey)? else {
            return Ok(None);
        };
        let Some(queried) = query_value(key.get(), value_name)? else {
            return Ok(None);
        };
        // 与 get_string 对称地校验类型：非 REG_BINARY 的脏数据绝不流入判定函数，
        // 否则 REG_SZ 文本的奇偶首字节会被误读成系统禁用标记。
        validate_approved_value_type(queried.value_type)?;
        Ok(Some(queried.bytes))
    }
}

/// `StartupApproved` 值只接受 `REG_BINARY`；抽成辅助函数便于无注册表单测该判别。
fn validate_approved_value_type(
    value_type: windows::Win32::System::Registry::REG_VALUE_TYPE,
) -> Result<(), AutostartError> {
    if value_type != REG_BINARY {
        return Err(AutostartError::InvalidData {
            api: "RegQueryValueExW",
        });
    }
    Ok(())
}

/// 打开的注册表句柄守卫：离开作用域必关，杜绝长驻进程句柄泄漏。
struct RegKey(HKEY);

impl RegKey {
    fn get(&self) -> HKEY {
        self.0
    }
}

impl Drop for RegKey {
    fn drop(&mut self) {
        // 关闭失败没有可补救的后续动作；句柄随守卫被遗忘由系统在进程退出时回收。
        let _ = unsafe { RegCloseKey(self.0) };
    }
}

fn open_key_read(subkey: &str) -> Result<Option<RegKey>, AutostartError> {
    open_key(subkey, KEY_READ)
}

fn open_key(subkey: &str, access: REG_SAM_FLAGS) -> Result<Option<RegKey>, AutostartError> {
    let subkey_wide = wide(subkey);
    // windows 0.58 的注册表 API 以 WIN32_ERROR 返回、出参取句柄，与本文件的
    // check_win32 归类口径一致；先以空句柄占位，成功后由守卫接管关闭。
    let mut handle = HKEY(std::ptr::null_mut());
    let result = unsafe {
        RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(subkey_wide.as_ptr()),
            0,
            access,
            &mut handle,
        )
    };
    if result == ERROR_FILE_NOT_FOUND {
        return Ok(None);
    }
    check_win32("RegOpenKeyExW", result)?;
    Ok(Some(RegKey(handle)))
}

fn create_key_set_value(subkey: &str) -> Result<RegKey, AutostartError> {
    let subkey_wide = wide(subkey);
    // CreateKey 在键缺失时新建：干净系统或隔离键都靠它建出完整路径。
    let mut handle = HKEY(std::ptr::null_mut());
    let result = unsafe {
        RegCreateKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(subkey_wide.as_ptr()),
            0,
            PCWSTR::null(),
            REG_OPTION_NON_VOLATILE,
            KEY_SET_VALUE,
            None,
            &mut handle,
            None,
        )
    };
    check_win32("RegCreateKeyExW", result)?;
    Ok(RegKey(handle))
}

/// 一次查询的结果：值类型与原始字节（尚未做字符串解码）。
struct QueriedValue {
    value_type: windows::Win32::System::Registry::REG_VALUE_TYPE,
    bytes: Vec<u8>,
}

/// 两步查询读值：先问长度再取数据；两次之间值变长时按 `ERROR_MORE_DATA` 重试。
fn query_value(hkey: HKEY, value_name: &str) -> Result<Option<QueriedValue>, AutostartError> {
    let name = wide(value_name);
    let mut value_type = windows::Win32::System::Registry::REG_NONE;
    let mut size: u32 = 0;
    let first = unsafe {
        RegQueryValueExW(
            hkey,
            PCWSTR(name.as_ptr()),
            None,
            Some(&mut value_type),
            None,
            Some(&mut size),
        )
    };
    if first == ERROR_FILE_NOT_FOUND {
        return Ok(None);
    }
    check_win32("RegQueryValueExW", first)?;
    for _ in 0..3 {
        let mut buffer = vec![0u8; size as usize];
        let mut actual = size;
        let result = unsafe {
            RegQueryValueExW(
                hkey,
                PCWSTR(name.as_ptr()),
                None,
                Some(&mut value_type),
                Some(buffer.as_mut_ptr()),
                Some(&mut actual),
            )
        };
        if result == ERROR_MORE_DATA {
            size = actual;
            continue;
        }
        if result == ERROR_FILE_NOT_FOUND {
            return Ok(None);
        }
        check_win32("RegQueryValueExW", result)?;
        buffer.truncate(actual as usize);
        return Ok(Some(QueriedValue {
            value_type,
            bytes: buffer,
        }));
    }
    Err(AutostartError::ApiFailure {
        api: "RegQueryValueExW",
        code: ERROR_MORE_DATA.0,
    })
}

/// UTF-16LE 字节解码：剥尾随 NUL，奇数尾字节与无尾 NUL 都不越界。
///
/// 脏数据宁可少看最后一个单字节，也不按错位拆分后续字符；无法配对的
/// 代理项用有损转换兜底，保证纯逻辑层拿到的一定是可比较的字符串。
fn decode_reg_sz(bytes: &[u8]) -> String {
    let mut units: Vec<u16> = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|chunk| u16::from_le_bytes(*chunk))
        .collect();
    while units.last() == Some(&0) {
        units.pop();
    }
    String::from_utf16_lossy(&units)
}

fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(std::iter::once(0)).collect()
}

/// WIN32 错误码入口：成功返回 Ok，权限不足与普通失败分开归类。
fn check_win32(
    api: &'static str,
    result: windows::Win32::Foundation::WIN32_ERROR,
) -> Result<(), AutostartError> {
    if result.is_ok() {
        Ok(())
    } else {
        Err(error_from_code(api, result.0))
    }
}

fn error_from_code(api: &'static str, code: u32) -> AutostartError {
    if code == ERROR_ACCESS_DENIED.0 {
        AutostartError::AccessDenied { api, code }
    } else {
        AutostartError::ApiFailure { api, code }
    }
}

#[cfg(test)]
mod tests {
    use windows::Win32::System::Registry::REG_DWORD;

    use super::*;

    #[test]
    fn approved_value_type_must_be_binary() {
        assert_eq!(validate_approved_value_type(REG_BINARY), Ok(()));
        for wrong_type in [REG_SZ, REG_DWORD, REG_EXPAND_SZ] {
            assert_eq!(
                validate_approved_value_type(wrong_type),
                Err(AutostartError::InvalidData {
                    api: "RegQueryValueExW"
                })
            );
        }
    }

    fn utf16le_bytes(units: &[u16]) -> Vec<u8> {
        units.iter().flat_map(|unit| unit.to_le_bytes()).collect()
    }

    #[test]
    fn decode_reg_sz_tolerates_dirty_bytes_without_panicking() {
        // 正常：单尾 NUL 与无尾 NUL 都解出原文。
        assert_eq!(decode_reg_sz(&utf16le_bytes(&[0x41, 0x42, 0])), "AB");
        assert_eq!(decode_reg_sz(&utf16le_bytes(&[0x41, 0x42])), "AB");
        // 多尾 NUL：全部剥掉，只留正文。
        assert_eq!(decode_reg_sz(&utf16le_bytes(&[0x41, 0, 0, 0])), "A");
        // 奇数字节：尾随单字节丢弃，不错位拆分前面的字符。
        let mut odd = utf16le_bytes(&[0x41, 0x42]);
        odd.push(0x43);
        assert_eq!(decode_reg_sz(&odd), "AB");
        // 孤立代理项：有损转换给出替换字符，而不是 panic 或错字。
        assert_eq!(decode_reg_sz(&utf16le_bytes(&[0xD800])), "\u{FFFD}");
        assert_eq!(decode_reg_sz(&[]), "");
    }
}
