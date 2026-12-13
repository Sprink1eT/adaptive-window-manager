//! 开机自启的平台适配：读写 HKCU Run 值并识别系统禁用态。
//!
//! 为什么失败必须返回结构化错误而不是旧版的布尔假值：写入失败时若谎报
//! 成功，设置页会勾上却永远不自启，用户无从排查。错误只携带 API 名与
//! 错误码，绝不拼接用户路径，避免把本机目录写进日志与公开错误文本。

mod native;
#[cfg(test)]
mod tests;

use std::path::Path;

use wm_core::autostart::{
    build_autostart_command, evaluate_autostart_state, parse_autostart_command,
    AutostartCommandError, AutostartState, RUN_SUBKEY, STARTUP_APPROVED_RUN_SUBKEY, VALUE_NAME,
};

/// 注册表读写失败的分类；携带 API 名与 Win32 错误码便于定位，不含路径。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AutostartError {
    /// 权限不足（`ERROR_ACCESS_DENIED`），与普通 API 失败分开报便于提示。
    AccessDenied { api: &'static str, code: u32 },
    /// 其他 Win32 调用失败。
    ApiFailure { api: &'static str, code: u32 },
    /// 开机自启命令构造被纯逻辑拒绝（空路径、NUL、控制字符或引号）。
    InvalidCommand(AutostartCommandError),
    /// 注册表值的类型或数据不合约定（如字符串值位置存了非字符串）。
    InvalidData { api: &'static str },
    /// 调用方传入的当前 exe 路径无法表达为字符串（如非法 UTF-16 尾）。
    InvalidInput { api: &'static str },
    /// 取不到当前进程的 exe 路径，无法构造自启命令。
    CurrentExeUnavailable,
}

impl AutostartError {
    /// 稳定码字符串，供日志与上层透传（不是自由文案）。
    pub fn code(&self) -> &'static str {
        match self {
            Self::AccessDenied { .. } => "access_denied",
            Self::ApiFailure { .. } => "api_failure",
            Self::InvalidCommand(_) => "invalid_command",
            Self::InvalidData { .. } => "invalid_data",
            Self::InvalidInput { .. } => "invalid_input",
            Self::CurrentExeUnavailable => "current_exe_unavailable",
        }
    }
}

impl std::fmt::Display for AutostartError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::AccessDenied { api, code } => {
                write!(
                    formatter,
                    "开机自启注册表操作 {api} 权限不足（错误码 {code}）"
                )
            }
            Self::ApiFailure { api, code } => {
                write!(formatter, "开机自启注册表操作 {api} 失败（错误码 {code}）")
            }
            Self::InvalidCommand(error) => write!(formatter, "开机自启命令非法: {error}"),
            Self::InvalidData { api } => write!(formatter, "开机自启注册表数据非法（{api}）"),
            Self::InvalidInput { api } => write!(formatter, "开机自启输入非法（{api}）"),
            Self::CurrentExeUnavailable => write!(formatter, "取不到当前程序路径"),
        }
    }
}

impl std::error::Error for AutostartError {}

impl From<AutostartCommandError> for AutostartError {
    fn from(error: AutostartCommandError) -> Self {
        Self::InvalidCommand(error)
    }
}

/// 注册表后端最小接口；抽成 trait 是为了单测注入内存假实现，不触碰真机注册表。
pub trait RegistryBackend {
    /// 读取字符串值；键或值不存在返回 `Ok(None)`。
    fn get_string(&self, value_name: &str) -> Result<Option<String>, AutostartError>;
    /// 写入字符串值（键不存在时创建）。
    fn set_string(&self, value_name: &str, value: &str) -> Result<(), AutostartError>;
    /// 删除值；键或值不存在幂等成功。
    fn delete_value(&self, value_name: &str) -> Result<(), AutostartError>;
    /// 读取 `StartupApproved` 二进制值；键或值不存在返回 `Ok(None)`。
    fn get_startup_approved(&self, value_name: &str) -> Result<Option<Vec<u8>>, AutostartError>;
}

/// Win32 注册表后端。默认指向生产 Run 与 StartupApproved 子键；
/// 隔离验证时用 [`Win32RegistryBackend::with_subkeys`] 指向测试子键，
/// 两者共用同一套读写代码，避免验证代码与正式代码行为漂移。
#[derive(Clone, Debug)]
pub struct Win32RegistryBackend {
    run_subkey: String,
    approved_subkey: String,
}

impl Win32RegistryBackend {
    /// 生产后端：真实 HKCU Run 项与任务管理器禁用态记录。
    pub fn production() -> Self {
        Self {
            run_subkey: RUN_SUBKEY.to_string(),
            approved_subkey: STARTUP_APPROVED_RUN_SUBKEY.to_string(),
        }
    }

    /// 自定义子键后端（隔离验证专用）：只决定读写哪两个子键，不改代码路径。
    pub fn with_subkeys(run_subkey: impl Into<String>, approved_subkey: impl Into<String>) -> Self {
        Self {
            run_subkey: run_subkey.into(),
            approved_subkey: approved_subkey.into(),
        }
    }
}

/// 自启状态的查询与开关：构造命令、写值、回读判定都收敛在这里。
pub struct AutostartManager<B: RegistryBackend> {
    backend: B,
}

impl<B: RegistryBackend> AutostartManager<B> {
    pub fn new(backend: B) -> Self {
        Self { backend }
    }

    /// 借出后端，供隔离验证直接读写同一子键的原始值。
    pub fn backend(&self) -> &B {
        &self.backend
    }

    /// 读取注册表事实并归一化为结构化状态。
    ///
    /// `exists` 由调用方注入（真机查文件系统，单测模拟文件被删），本函数
    /// 不自己探盘，保证判定优先级只由纯函数 `evaluate_autostart_state` 决定。
    pub fn inspect(
        &self,
        current_exe: &Path,
        exists: impl Fn(&Path) -> bool,
    ) -> Result<AutostartState, AutostartError> {
        // 与 set_enabled 对称：当前 exe 不是合法字符串时显式报错，
        // 静默降级成空串会把“当前安装”误判成其他安装，掩盖真正的输入问题。
        let current = current_exe
            .to_str()
            .ok_or(AutostartError::InvalidInput { api: "inspect" })?;
        let registered = self.backend.get_string(VALUE_NAME)?;
        // 先算存在性再读禁用标记：文件已删时按优先级直接报失效，
        // 不为一个反正要报“失效”的状态多读一次只读键。
        let registered_exe_exists = match registered.as_deref() {
            Some(command) => parse_autostart_command(command)
                .is_some_and(|parsed| exists(Path::new(&parsed.executable))),
            None => false,
        };
        let approved = if registered_exe_exists {
            Some(self.backend.get_startup_approved(VALUE_NAME)?)
        } else {
            None
        };
        let approved_bytes = approved.flatten();
        Ok(evaluate_autostart_state(
            registered.as_deref(),
            current,
            registered_exe_exists,
            approved_bytes.as_deref(),
        ))
    }

    /// 开启或关闭开机自启，并回读最终状态（不拿“写入调用没报错”冒充已启用）。
    ///
    /// 开启后回读时把当前 exe 视为存在：它正是正在运行的进程，文件必然在；
    /// 若之后被用户删除，下一次 `inspect` 会如实报 `StaleMissingExecutable`。
    /// 关闭时删值幂等：键或值不存在也算达成目标状态。
    pub fn set_enabled(
        &self,
        enabled: bool,
        current_exe: &Path,
    ) -> Result<AutostartState, AutostartError> {
        if !enabled {
            self.backend.delete_value(VALUE_NAME)?;
            return Ok(AutostartState::Disabled);
        }
        let exe = current_exe
            .to_str()
            .ok_or(AutostartError::InvalidInput { api: "set_enabled" })?;
        let command = build_autostart_command(exe)?;
        self.backend.set_string(VALUE_NAME, &command)?;
        self.inspect(current_exe, |_| true)
    }
}

/// 生产便捷入口：以当前进程 exe 查询真实自启状态。
pub fn inspect_current_autostart() -> Result<AutostartState, AutostartError> {
    let current_exe = current_exe_path()?;
    let manager = AutostartManager::new(Win32RegistryBackend::production());
    manager.inspect(&current_exe, |path| path.is_file())
}

/// 生产便捷入口：以当前进程 exe 开/关真实自启。
pub fn set_current_autostart(enabled: bool) -> Result<AutostartState, AutostartError> {
    let current_exe = current_exe_path()?;
    let manager = AutostartManager::new(Win32RegistryBackend::production());
    manager.set_enabled(enabled, &current_exe)
}

fn current_exe_path() -> Result<std::path::PathBuf, AutostartError> {
    std::env::current_exe().map_err(|_| AutostartError::CurrentExeUnavailable)
}
