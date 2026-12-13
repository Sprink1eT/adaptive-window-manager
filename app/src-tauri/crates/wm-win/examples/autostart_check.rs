//! 隔离注册表验证：只在测试子键下自启往返，退出前整树删除并复核零残留。
//!
//! 本示例没有任何触碰真实启动项的代码路径：所有键名都以 `TEST_ROOT`
//! 为前缀，主管运行前可对照审计；写禁用标记与删树直接调用本文件内的
//! Win32 小助手，同样只认隔离子键常量。

#[cfg(windows)]
mod check {
    use std::path::Path;

    use windows::core::PCWSTR;
    use windows::Win32::Foundation::ERROR_FILE_NOT_FOUND;
    use windows::Win32::System::Registry::{
        RegCloseKey, RegCreateKeyExW, RegDeleteTreeW, RegOpenKeyExW, RegSetValueExW, HKEY,
        HKEY_CURRENT_USER, KEY_READ, KEY_SET_VALUE, REG_BINARY, REG_OPTION_NON_VOLATILE,
    };
    use wm_core::autostart::{AutostartState, VALUE_NAME};
    use wm_win::autostart::{AutostartManager, RegistryBackend, Win32RegistryBackend};

    /// 隔离根键：全部测试痕迹都收敛在此一棵树下，删树即零残留。
    const TEST_ROOT: &str = r"Software\AdaptiveWM\TestAutostart";
    const RUN_SUBKEY: &str = r"Software\AdaptiveWM\TestAutostart\isolated_check\Run";
    const APPROVED_SUBKEY: &str =
        r"Software\AdaptiveWM\TestAutostart\isolated_check\StartupApproved";
    /// 带空格与中文的假 exe：只验证字符串往返与判定，不需要文件真实存在。
    const FAKE_EXE: &str = r"C:\Program Files\AdaptiveWM 测试\AdaptiveWM.exe";
    const PYTHON_COMMAND: &str = r#""C:\venv\pythonw.exe" -m wm.app --autostart"#;

    /// 守卫兜底：中途断言失败时 `Drop` 仍删测试树，不能把残留留给下次运行。
    struct CleanupGuard;

    impl Drop for CleanupGuard {
        fn drop(&mut self) {
            delete_test_tree();
        }
    }

    fn backend() -> Win32RegistryBackend {
        Win32RegistryBackend::with_subkeys(RUN_SUBKEY, APPROVED_SUBKEY)
    }

    fn wide(value: &str) -> Vec<u16> {
        value.encode_utf16().chain(std::iter::once(0)).collect()
    }

    /// 删除隔离测试树；键不存在视为已达成目标，其余错误大声失败。
    fn delete_test_tree() {
        let root = wide(TEST_ROOT);
        let result = unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, PCWSTR(root.as_ptr())) };
        if !result.is_ok() && result != ERROR_FILE_NOT_FOUND {
            panic!("删除隔离测试键失败（错误码 {}）", result.0);
        }
    }

    /// 复核隔离根键确实不存在：打开成功即代表有残留。
    fn assert_test_tree_gone() {
        let root = wide(TEST_ROOT);
        let mut handle = HKEY(std::ptr::null_mut());
        let result = unsafe {
            RegOpenKeyExW(
                HKEY_CURRENT_USER,
                PCWSTR(root.as_ptr()),
                0,
                KEY_READ,
                &mut handle,
            )
        };
        if result.is_ok() {
            let _ = unsafe { RegCloseKey(handle) };
            panic!("隔离测试键仍有残留: {TEST_ROOT}");
        }
        assert_eq!(
            result, ERROR_FILE_NOT_FOUND,
            "复核隔离测试键时出现非预期错误"
        );
    }

    /// 在隔离的 StartupApproved 子键写入 12 字节禁用标记（首字节 `0x03`）。
    fn write_approved_disabled() {
        let subkey = wide(APPROVED_SUBKEY);
        let mut handle = HKEY(std::ptr::null_mut());
        let created = unsafe {
            RegCreateKeyExW(
                HKEY_CURRENT_USER,
                PCWSTR(subkey.as_ptr()),
                0,
                PCWSTR::null(),
                REG_OPTION_NON_VOLATILE,
                KEY_SET_VALUE,
                None,
                &mut handle,
                None,
            )
        };
        assert!(
            created.is_ok(),
            "创建隔离 StartupApproved 子键失败（错误码 {}）",
            created.0
        );
        let name = wide(VALUE_NAME);
        let marker: [u8; 12] = [0x03, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        let result =
            unsafe { RegSetValueExW(handle, PCWSTR(name.as_ptr()), 0, REG_BINARY, Some(&marker)) };
        let _ = unsafe { RegCloseKey(handle) };
        assert!(
            result.is_ok(),
            "写入隔离禁用标记失败（错误码 {}）",
            result.0
        );
    }

    pub(super) fn run() {
        // 先清掉上次崩溃可能留下的测试树，保证每步断言都从干净状态开始。
        delete_test_tree();
        assert_test_tree_gone();
        let _guard = CleanupGuard;
        let manager = AutostartManager::new(backend());
        let fake_exe = Path::new(FAKE_EXE);

        // 1) 带空格/中文路径写入后回读：当前安装启用。
        let enabled = manager.set_enabled(true, fake_exe).expect("隔离开启失败");
        assert!(enabled.is_enabled_for_current(), "{enabled:?}");
        let inspected = manager.inspect(fake_exe, |_| true).expect("隔离查询失败");
        assert!(inspected.is_enabled_for_current(), "{inspected:?}");
        println!("隔离开启与回读：通过");

        // 2) 旧版 Python 样式命令：认出是其他安装，而不是当前安装。
        backend()
            .set_string(VALUE_NAME, PYTHON_COMMAND)
            .expect("隔离写入旧版命令失败");
        let other = manager.inspect(fake_exe, |_| true).expect("隔离查询失败");
        assert_eq!(
            other,
            AutostartState::EnabledOtherInstall {
                command: PYTHON_COMMAND.to_string(),
                executable_exists: true,
            }
        );
        println!("旧版命令识别为其他安装：通过");

        // 3) 系统禁用标记：值还在也必须报 DisabledBySystem。
        manager
            .set_enabled(true, fake_exe)
            .expect("隔离重写当前命令失败");
        write_approved_disabled();
        let disabled = manager.inspect(fake_exe, |_| true).expect("隔离查询失败");
        assert!(
            matches!(disabled, AutostartState::DisabledBySystem { .. }),
            "{disabled:?}"
        );
        println!("系统禁用识别：通过");

        // 4) 关闭并重复关闭：两次都是 Disabled（幂等）。
        assert_eq!(
            manager.set_enabled(false, fake_exe).expect("隔离关闭失败"),
            AutostartState::Disabled
        );
        assert_eq!(
            manager
                .set_enabled(false, fake_exe)
                .expect("隔离重复关闭失败"),
            AutostartState::Disabled
        );
        println!("关闭与幂等重复关闭：通过");

        // 5) 整树删除并复核零残留；守卫 Drop 再删一次也无害（不存在即成功）。
        delete_test_tree();
        assert_test_tree_gone();
        println!("隔离键清理与零残留复核：通过");
    }
}

#[cfg(windows)]
fn main() {
    check::run();
}

#[cfg(not(windows))]
fn main() {
    eprintln!("此检查仅适用于 Windows");
    std::process::exit(1);
}
