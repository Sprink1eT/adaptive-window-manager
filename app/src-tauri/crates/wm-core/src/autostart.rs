//! 开机自启的纯逻辑：命令行构造/解析、路径比对与状态判定（不碰注册表）。
//!
//! 为什么返回结构化状态而不是旧版的布尔值：新旧版并存期，注册表里可能
//! 还留着旧版 Python 的启动命令。只报“已启用”会让用户误以为开机起的是
//! 新版；必须区分当前安装、其他安装、失效路径与被系统禁用四种情形。

/// HKCU Run 子键：当前用户登录时由系统执行其中的值。
pub const RUN_SUBKEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";

/// 任务管理器“启动应用”禁用状态的只读子键。
pub const STARTUP_APPROVED_RUN_SUBKEY: &str =
    r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";

/// Run 子键下的值名，与旧版一致，便于并存期识别同一产品。
pub const VALUE_NAME: &str = "AdaptiveWM";

/// 自启启动时带的独立参数，应用据此区分手动启动与登录自启。
pub const AUTOSTART_ARGUMENT: &str = "--autostart";

/// 构造自启命令时的非法路径类别。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AutostartCommandError {
    /// 路径为空或全空白。
    EmptyExecutablePath,
    /// 路径含 NUL 字符：UTF-16 写入时会被截断成两个值。
    ContainsNullByte,
    /// 路径含控制字符（含换行）：会损坏一行一个值的注册表命令行。
    ContainsControlChar,
    /// 路径含双引号：外层引号将无法界定 exe 边界。
    ContainsQuote,
}

impl std::fmt::Display for AutostartCommandError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let text = match self {
            Self::EmptyExecutablePath => "可执行文件路径不能为空",
            Self::ContainsNullByte => "可执行文件路径不能包含 NUL 字符",
            Self::ContainsControlChar => "可执行文件路径不能包含控制字符",
            Self::ContainsQuote => "可执行文件路径不能包含双引号",
        };
        write!(formatter, "{text}")
    }
}

impl std::error::Error for AutostartCommandError {}

/// 一条自启命令行解析后的结构，参数以独立令牌精确识别。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParsedAutostartCommand {
    /// 抽出的可执行文件路径（已去外层引号）。
    pub executable: String,
    /// 参数列表中是否有独立的 `--autostart`（`--autostart-foo` 不算）。
    pub has_autostart_arg: bool,
}

/// 注册表里自启项的归一化状态：应用内开关只认 `EnabledCurrent`。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AutostartState {
    /// 没有注册表值（或值为空白）：未开启。
    Disabled,
    /// 指向当前 exe 且带 `--autostart`：真正启用。
    EnabledCurrent { command: String },
    /// 存在但不是当前安装在管：可能是旧版 Python 或另一份安装。
    EnabledOtherInstall {
        command: String,
        /// 注册表指向的 exe 是否还存在（此态下恒为真，留作诊断）。
        executable_exists: bool,
    },
    /// 无法解析出 exe，或 exe 已被删除/移动：需要重新勾选修复。
    StaleMissingExecutable { command: String },
    /// 系统任务管理器已禁用此启动项：值还在，登录时不会运行。
    DisabledBySystem { command: String },
}

impl AutostartState {
    /// 只有当前安装正常自启时才为真；其他安装/失效/被禁用都不是。
    pub fn is_enabled_for_current(&self) -> bool {
        matches!(self, Self::EnabledCurrent { .. })
    }
}

/// 把当前 exe 拼成写入 Run 项的命令行：`"<exe>" --autostart`。
///
/// 路径必须加引号，否则安装在带空格目录时解析失败；含引号/NUL/控制字符
/// 的路径直接拒绝，避免写出无法被系统正确解析的命令行。
pub fn build_autostart_command(exe_path: &str) -> Result<String, AutostartCommandError> {
    if exe_path.trim().is_empty() {
        return Err(AutostartCommandError::EmptyExecutablePath);
    }
    if exe_path.contains('\0') {
        return Err(AutostartCommandError::ContainsNullByte);
    }
    if exe_path.contains('"') {
        return Err(AutostartCommandError::ContainsQuote);
    }
    if exe_path.chars().any(char::is_control) {
        return Err(AutostartCommandError::ContainsControlChar);
    }
    Ok(format!("\"{exe_path}\" {AUTOSTART_ARGUMENT}"))
}

/// 从一条注册表命令行抽出 exe 路径并识别独立的 `--autostart` 参数。
///
/// 支持带引号与不带引号两种写法（与旧版 `_extract_exe` 对拍）；引号未闭合
/// 或抽出的是空路径时返回 `None`，判定层据此归为失效项而不是误报启用。
pub fn parse_autostart_command(raw: &str) -> Option<ParsedAutostartCommand> {
    let command = raw.trim();
    if command.is_empty() {
        return None;
    }
    let (executable, rest) = if let Some(after_opening_quote) = command.strip_prefix('"') {
        let end = after_opening_quote.find('"')?;
        (&after_opening_quote[..end], &after_opening_quote[end + 1..])
    } else {
        match command.find(char::is_whitespace) {
            Some(index) => (&command[..index], &command[index..]),
            None => (command, ""),
        }
    };
    if executable.trim().is_empty() {
        return None;
    }
    // 精确匹配独立令牌，避免把 `--autostart-foo` 之类误认成自启参数。
    // 右引号后紧跟非空白（如 `"exe"--autostart`）说明参数区与 exe 粘连，
    // 没有空白分隔符时不认参数：命令格式已损坏，宁可判“其他安装”也不误报当前。
    let glued_to_quote = rest.chars().next().is_some_and(|c| !c.is_whitespace());
    let has_autostart_arg = !glued_to_quote
        && rest
            .split_whitespace()
            .any(|token| token == AUTOSTART_ARGUMENT);
    Some(ParsedAutostartCommand {
        executable: executable.to_string(),
        has_autostart_arg,
    })
}

/// Windows 路径等价判定：不分大小写、斜杠方向，`.`/`..` 段按字面折叠。
///
/// 注册表里的旧命令可能用正斜杠或不同大小写书写当前 exe；逐字比较会把
/// 同一文件误判成“其他安装”，让开关状态与实际启动行为对不上。
pub fn paths_match_windows(left: &str, right: &str) -> bool {
    if left.trim().is_empty() || right.trim().is_empty() {
        return false;
    }
    normalize_windows_path(left) == normalize_windows_path(right)
}

fn normalize_windows_path(path: &str) -> String {
    let replaced = path.trim().replace('/', "\\");
    let lowered = replaced.to_lowercase();
    // UNC 路径的前缀双反斜杠要保留，否则与本地相对路径混淆。
    let is_unc = lowered.starts_with("\\\\");
    let mut parts: Vec<&str> = Vec::new();
    for part in lowered.split('\\') {
        match part {
            "" | "." => {}
            ".." => {
                // 不越过盘符段（如 `c:`）向上折叠：根目录的 `..` 按字面丢弃。
                let is_drive = parts.last().is_some_and(|last| last.ends_with(':'));
                if !is_drive {
                    parts.pop();
                }
            }
            other => parts.push(other),
        }
    }
    let joined = parts.join("\\");
    if is_unc {
        format!("\\\\{joined}")
    } else {
        joined
    }
}

/// `StartupApproved\Run` 的禁用判定：至少 12 字节且首字节最低位为奇数。
///
/// 任务管理器禁用启动项不会删 Run 值，而是写这份二进制标记
/// （常见禁用值首字节为 `0x03`）；不足 12 字节多半是别的应用写坏的
/// 数据，不据此误判禁用，以免把正常自启误报成关闭。
pub fn is_startup_approved_disabled(raw_bytes: &[u8]) -> bool {
    raw_bytes.len() >= 12 && (raw_bytes[0] & 0x01) != 0
}

/// 把注册表原始事实归一化为 [`AutostartState`]。
///
/// 优先级是确定性不变量：无值 → 解析失败 → exe 不存在 → 系统禁用 →
/// 当前安装 → 其他安装。先查存在性再查禁用态，是为了让“文件已删”这类
/// 需要重新勾选修复的状态不被后写的禁用标记掩盖。
pub fn evaluate_autostart_state(
    registered_command: Option<&str>,
    current_exe: &str,
    registered_exe_exists: bool,
    startup_approved_bytes: Option<&[u8]>,
) -> AutostartState {
    let Some(command) = registered_command.filter(|value| !value.trim().is_empty()) else {
        return AutostartState::Disabled;
    };
    let Some(parsed) = parse_autostart_command(command) else {
        return AutostartState::StaleMissingExecutable {
            command: command.to_string(),
        };
    };
    if !registered_exe_exists {
        return AutostartState::StaleMissingExecutable {
            command: command.to_string(),
        };
    }
    if startup_approved_bytes.is_some_and(is_startup_approved_disabled) {
        return AutostartState::DisabledBySystem {
            command: command.to_string(),
        };
    }
    if parsed.has_autostart_arg && paths_match_windows(&parsed.executable, current_exe) {
        AutostartState::EnabledCurrent {
            command: command.to_string(),
        }
    } else {
        AutostartState::EnabledOtherInstall {
            command: command.to_string(),
            executable_exists: true,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state_name(state: &AutostartState) -> &'static str {
        match state {
            AutostartState::Disabled => "disabled",
            AutostartState::EnabledCurrent { .. } => "enabled_current",
            AutostartState::EnabledOtherInstall { .. } => "enabled_other_install",
            AutostartState::StaleMissingExecutable { .. } => "stale_missing_executable",
            AutostartState::DisabledBySystem { .. } => "disabled_by_system",
        }
    }

    fn verify_fixture(cases: &serde_json::Value) {
        let frozen = cases["build_frozen"].as_array().unwrap();
        let module = cases["build_module"].as_array().unwrap();
        let extract = cases["extract"].as_array().unwrap();
        // 写死的总数与 Python 侧双查：删任何一条都会在这里先炸。
        assert_eq!(frozen.len(), 3);
        assert_eq!(module.len(), 3);
        assert_eq!(extract.len(), 11);
        for case in frozen {
            let exe = case["exe"].as_str().unwrap();
            assert_eq!(
                build_autostart_command(exe).unwrap(),
                case["command"].as_str().unwrap(),
                "{exe}"
            );
        }
        for case in module {
            let parsed = parse_autostart_command(case["command"].as_str().unwrap()).unwrap();
            assert_eq!(parsed.executable, case["exe"].as_str().unwrap());
            assert!(parsed.has_autostart_arg);
        }
        for case in extract {
            let parsed = parse_autostart_command(case["command"].as_str().unwrap());
            let executable = case["executable"].as_str().unwrap();
            if executable.is_empty() {
                assert!(parsed.is_none(), "{case:?}");
            } else {
                let parsed = parsed.unwrap();
                assert_eq!(parsed.executable, executable, "{case:?}");
                assert_eq!(
                    parsed.has_autostart_arg,
                    case["has_autostart"].as_bool().unwrap(),
                    "{case:?}"
                );
            }
        }
    }

    #[test]
    fn shared_python_fixtures() {
        let cases: serde_json::Value =
            serde_json::from_str(include_str!("../tests/fixtures/autostart.json")).unwrap();
        verify_fixture(&cases);
    }

    #[test]
    fn truncated_fixture_is_rejected() {
        let mut fixture: serde_json::Value =
            serde_json::from_str(include_str!("../tests/fixtures/autostart.json")).unwrap();
        fixture["extract"].as_array_mut().unwrap().truncate(1);
        assert!(std::panic::catch_unwind(|| verify_fixture(&fixture)).is_err());
    }

    #[test]
    fn build_rejects_illegal_paths() {
        assert_eq!(
            build_autostart_command(""),
            Err(AutostartCommandError::EmptyExecutablePath)
        );
        assert_eq!(
            build_autostart_command("   "),
            Err(AutostartCommandError::EmptyExecutablePath)
        );
        assert_eq!(
            build_autostart_command("C:\\a\\\0b.exe"),
            Err(AutostartCommandError::ContainsNullByte)
        );
        assert_eq!(
            build_autostart_command("C:\\a\nb.exe"),
            Err(AutostartCommandError::ContainsControlChar)
        );
        assert_eq!(
            build_autostart_command("C:\\a\tb.exe"),
            Err(AutostartCommandError::ContainsControlChar)
        );
        assert_eq!(
            build_autostart_command("C:\\a\"b.exe"),
            Err(AutostartCommandError::ContainsQuote)
        );
    }

    #[test]
    fn build_quotes_spaces_and_chinese_paths() {
        let exe = r"C:\Users\Some One\某应用\AdaptiveWM.exe";
        assert_eq!(
            build_autostart_command(exe).unwrap(),
            format!("\"{exe}\" --autostart")
        );
    }

    #[test]
    fn parse_recognizes_only_independent_autostart_token() {
        let parsed =
            parse_autostart_command(r#""C:\App\AdaptiveWM.exe" --autostart-extra"#).unwrap();
        assert_eq!(parsed.executable, r"C:\App\AdaptiveWM.exe");
        assert!(!parsed.has_autostart_arg);
        let parsed = parse_autostart_command(r"C:\App\App.exe -m wm.app --autostart").unwrap();
        assert!(parsed.has_autostart_arg);
        assert!(parse_autostart_command("").is_none());
        assert!(parse_autostart_command("   ").is_none());
        assert!(parse_autostart_command(r#"" --autostart"#).is_none());
        assert!(parse_autostart_command(r#""C:\App\App.exe --autostart"#).is_none());
        // 右引号后无空白分隔：exe 仍可抽出，但粘连的参数不算独立参数。
        let glued = parse_autostart_command(r#""C:\a.exe"--autostart"#).unwrap();
        assert_eq!(glued.executable, r"C:\a.exe");
        assert!(!glued.has_autostart_arg);
        // 制表符同样是合格分隔符，不因分隔符种类不同而误判。
        let tabbed = parse_autostart_command("\"C:\\a.exe\"\t--autostart").unwrap();
        assert!(tabbed.has_autostart_arg);
    }

    #[test]
    fn paths_match_ignores_case_slashes_and_dot_segments() {
        assert!(paths_match_windows(
            "C:/App/AdaptiveWM.exe",
            r"c:\app\adaptivewm.exe"
        ));
        assert!(paths_match_windows(
            r"C:\App\.\sub\..\AdaptiveWM.exe",
            r"c:/app/adaptivewm.exe"
        ));
        assert!(paths_match_windows(
            r"\\Server\Share\App.exe",
            "//server/share/app.exe"
        ));
        assert!(!paths_match_windows(
            r"C:\App\AdaptiveWM.exe",
            r"D:\App\AdaptiveWM.exe"
        ));
        assert!(!paths_match_windows("", r"C:\App.exe"));
    }

    #[test]
    fn startup_approved_disabled_requires_twelve_bytes_and_odd_first_byte() {
        assert!(is_startup_approved_disabled(&[
            0x03, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0
        ]));
        assert!(is_startup_approved_disabled(&[
            0x07, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0
        ]));
        assert!(!is_startup_approved_disabled(&[
            0x02, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0
        ]));
        assert!(!is_startup_approved_disabled(&[0x03]));
        assert!(!is_startup_approved_disabled(&[]));
    }

    #[test]
    fn evaluate_follows_documented_priority() {
        let current = r"D:\App\AdaptiveWM.exe";
        let current_command = r#""D:\App\AdaptiveWM.exe" --autostart"#;
        assert_eq!(
            evaluate_autostart_state(None, current, true, None),
            AutostartState::Disabled
        );
        assert_eq!(
            evaluate_autostart_state(Some("   "), current, true, None),
            AutostartState::Disabled
        );
        assert_eq!(
            state_name(&evaluate_autostart_state(
                Some(r#"" --autostart"#),
                current,
                true,
                None
            )),
            "stale_missing_executable"
        );
        // 文件不存在优先于一切，包括系统禁用标记与“正是当前路径”。
        assert_eq!(
            state_name(&evaluate_autostart_state(
                Some(current_command),
                current,
                false,
                Some(&[0x03, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0])
            )),
            "stale_missing_executable"
        );
        assert_eq!(
            state_name(&evaluate_autostart_state(
                Some(current_command),
                current,
                true,
                Some(&[0x03, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0])
            )),
            "disabled_by_system"
        );
        let enabled = evaluate_autostart_state(
            Some(current_command),
            current,
            true,
            Some(&[0x02, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]),
        );
        assert!(enabled.is_enabled_for_current());
        // 指向当前 exe 但缺 --autostart 独立参数：不算当前安装已启用。
        let no_arg =
            evaluate_autostart_state(Some(r#""D:\App\AdaptiveWM.exe""#), current, true, None);
        assert!(!no_arg.is_enabled_for_current());
        assert_eq!(state_name(&no_arg), "enabled_other_install");
        // 大小写与斜杠不同仍认当前安装。
        assert!(evaluate_autostart_state(
            Some(r#""d:/app/adaptivewm.exe" --autostart"#),
            current,
            true,
            None,
        )
        .is_enabled_for_current());
    }

    #[test]
    fn evaluate_distinguishes_old_python_install() {
        let state = evaluate_autostart_state(
            Some(r#""C:\venv\pythonw.exe" -m wm.app --autostart"#),
            r"D:\App\AdaptiveWM.exe",
            true,
            None,
        );
        assert!(!state.is_enabled_for_current());
        assert_eq!(
            state,
            AutostartState::EnabledOtherInstall {
                command: r#""C:\venv\pythonw.exe" -m wm.app --autostart"#.to_string(),
                executable_exists: true,
            }
        );
    }
}
