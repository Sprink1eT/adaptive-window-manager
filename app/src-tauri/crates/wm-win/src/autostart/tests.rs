//! 管理器的内存假注册表单测：开启/查询/失效/关闭全流程不触碰真机注册表。

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::Path;

use wm_core::autostart::{
    build_autostart_command, AutostartCommandError, AutostartState, VALUE_NAME,
};

use super::{AutostartError, AutostartManager, RegistryBackend};

/// 内存假后端；`fail_set` 模拟写入被拒，证明失败不谎报成功。
#[derive(Default)]
struct FakeRegistry {
    values: RefCell<HashMap<String, String>>,
    approved: RefCell<HashMap<String, Vec<u8>>>,
    fail_set: bool,
}

impl FakeRegistry {
    fn seeded(command: &str) -> Self {
        let registry = Self::default();
        registry
            .values
            .borrow_mut()
            .insert(VALUE_NAME.to_string(), command.to_string());
        registry
    }
}

impl RegistryBackend for FakeRegistry {
    fn get_string(&self, value_name: &str) -> Result<Option<String>, AutostartError> {
        Ok(self.values.borrow().get(value_name).cloned())
    }

    fn set_string(&self, value_name: &str, value: &str) -> Result<(), AutostartError> {
        if self.fail_set {
            return Err(AutostartError::AccessDenied {
                api: "fake_set_string",
                code: 5,
            });
        }
        self.values
            .borrow_mut()
            .insert(value_name.to_string(), value.to_string());
        Ok(())
    }

    fn delete_value(&self, value_name: &str) -> Result<(), AutostartError> {
        self.values.borrow_mut().remove(value_name);
        Ok(())
    }

    fn get_startup_approved(&self, value_name: &str) -> Result<Option<Vec<u8>>, AutostartError> {
        Ok(self.approved.borrow().get(value_name).cloned())
    }
}

const CURRENT_EXE: &str = r"D:\App\AdaptiveWM.exe";

#[test]
fn enable_inspect_stale_then_disable_is_idempotent() {
    let manager = AutostartManager::new(FakeRegistry::default());
    let enabled = manager.set_enabled(true, Path::new(CURRENT_EXE)).unwrap();
    assert!(enabled.is_enabled_for_current());
    // 管理器写出的正是纯逻辑拼出的命令，没有第二套拼法。
    let stored = manager.backend().get_string(VALUE_NAME).unwrap().unwrap();
    assert_eq!(stored, build_autostart_command(CURRENT_EXE).unwrap());
    let inspected = manager.inspect(Path::new(CURRENT_EXE), |_| true).unwrap();
    assert!(inspected.is_enabled_for_current());
    // 模拟 exe 被删：优先报失效，而不是继续谎报启用。
    let stale = manager.inspect(Path::new(CURRENT_EXE), |_| false).unwrap();
    assert_eq!(
        stale,
        AutostartState::StaleMissingExecutable { command: stored }
    );
    assert_eq!(
        manager.set_enabled(false, Path::new(CURRENT_EXE)).unwrap(),
        AutostartState::Disabled
    );
    // 重复关闭幂等：目标状态已达成即成功。
    assert_eq!(
        manager.set_enabled(false, Path::new(CURRENT_EXE)).unwrap(),
        AutostartState::Disabled
    );
    assert_eq!(
        manager.inspect(Path::new(CURRENT_EXE), |_| true).unwrap(),
        AutostartState::Disabled
    );
}

#[test]
fn write_failure_is_reported_and_not_claimed_as_success() {
    let backend = FakeRegistry {
        fail_set: true,
        ..FakeRegistry::default()
    };
    let manager = AutostartManager::new(backend);
    let error = manager
        .set_enabled(true, Path::new(CURRENT_EXE))
        .unwrap_err();
    assert_eq!(
        error,
        AutostartError::AccessDenied {
            api: "fake_set_string",
            code: 5
        }
    );
    assert_eq!(
        manager.inspect(Path::new(CURRENT_EXE), |_| true).unwrap(),
        AutostartState::Disabled
    );
}

#[test]
fn inspect_distinguishes_other_install_and_system_disabled() {
    let python_command = r#""C:\venv\pythonw.exe" -m wm.app --autostart"#;
    let manager = AutostartManager::new(FakeRegistry::seeded(python_command));
    assert_eq!(
        manager.inspect(Path::new(CURRENT_EXE), |_| true).unwrap(),
        AutostartState::EnabledOtherInstall {
            command: python_command.to_string(),
            executable_exists: true,
        }
    );

    let backend = FakeRegistry::seeded(&build_autostart_command(CURRENT_EXE).unwrap());
    backend.approved.borrow_mut().insert(
        VALUE_NAME.to_string(),
        vec![0x03, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
    );
    let manager = AutostartManager::new(backend);
    let state = manager.inspect(Path::new(CURRENT_EXE), |_| true).unwrap();
    assert!(!state.is_enabled_for_current());
    assert!(matches!(state, AutostartState::DisabledBySystem { .. }));
}

#[test]
fn set_enabled_rejects_illegal_exe_paths_without_writing() {
    let manager = AutostartManager::new(FakeRegistry::default());
    let error = manager.set_enabled(true, Path::new("")).unwrap_err();
    assert_eq!(
        error,
        AutostartError::InvalidCommand(AutostartCommandError::EmptyExecutablePath)
    );
    let error = manager
        .set_enabled(true, Path::new("C:\\a\"b.exe"))
        .unwrap_err();
    assert_eq!(
        error,
        AutostartError::InvalidCommand(AutostartCommandError::ContainsQuote)
    );
    assert_eq!(
        manager.inspect(Path::new(CURRENT_EXE), |_| true).unwrap(),
        AutostartState::Disabled
    );
}

#[test]
fn inspect_rejects_non_utf8_current_exe_instead_of_silently_degrading() {
    use std::ffi::OsString;
    use std::os::windows::ffi::OsStringExt;
    use std::path::PathBuf;

    let manager = AutostartManager::new(FakeRegistry::default());
    // `C` 后跟孤立高代理项：Windows 路径合法携带这种 UTF-16，
    // 但转不了 Rust 字符串；inspect 必须显式报错而不是按空串误判。
    let weird_exe = PathBuf::from(OsString::from_wide(&[0x0043, 0xD800]));
    let error = manager.inspect(&weird_exe, |_| true).unwrap_err();
    assert_eq!(error, AutostartError::InvalidInput { api: "inspect" });
}

#[test]
fn error_display_never_embeds_command_or_paths() {
    let error = AutostartError::AccessDenied {
        api: "RegOpenKeyExW",
        code: 5,
    };
    let text = error.to_string();
    assert!(text.contains("RegOpenKeyExW"), "{text}");
    assert!(!text.contains("AdaptiveWM"), "{text}");
    assert!(!text.contains('\\'), "{text}");
}
