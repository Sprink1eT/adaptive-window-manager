# 81 · 开机自启：HKCU Run 注册表项、系统禁用态识别与隔离验证

基线 `origin/main` `89f9e1ab2660ada568690305235ccc832bb2a20f`（73–79 与 #122 已合入），分支 `feat/81-autostart`，PR 目标 `main`。先单独提交本任务书，再提交实现。读过 `AGENTS.md`（规则 8、9、10）、[迁移计划](../current/plan-v0.4-tauri.md)（§4、§5 M1）与旧版 `src/wm/autostart.py`、`tests/test_autostart.py`。

## 方案选型与理由

| 方案 | 做法 | 代价 | 结论 |
| --- | --- | --- | --- |
| **HKCU Run 注册表项 + 只读检测 `StartupApproved\Run`（本任务采用）** | 沿用 `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` 下的 `REG_SZ` 值 `AdaptiveWM`，命令 `"<exe>" --autostart`；额外只读检查 `Explorer\StartupApproved\Run` 识别任务管理器禁用态 | 仅覆盖当前用户、普通权限登录启动；需自行处理新旧路径识别与命令解析 | **采用**。免管理员权限、受 Windows“任务管理器 → 启动应用”和系统设置原生管理；直接用已有 `windows` crate 启用 `Win32_System_Registry` feature，不增第三方依赖 |
| 任务计划程序（Task Scheduler） | 通过 COM 或 `schtasks` 注册登录触发任务 | 实现复杂、不在系统“启动应用”列表中直观管理；本工具无需提权常驻 | 不用 |
| 启动文件夹快捷方式（`shell:startup` `.lnk`） | COM `IShellLink` 创建二进制快捷方式 | 跨语言/调试不直观、额外 COM 样板代码 | 不用 |
| `tauri-plugin-autostart` | 引入官方 Tauri 插件 | 新增插件依赖链与权限；不识别旧版 Python `AdaptiveWM` 值、不支持自定义隔离测试子键 | 不用 |

## 定位与范围

- **纯逻辑**（`app/src-tauri/crates/wm-core/src/autostart.rs`）：命令行构造与合法性校验、命令行解析（带引号/不带引号/`--autostart` 独立参数识别）、Windows 路径规范化比对、`StartupApproved` 12 字节二进制禁用态解析、结构化状态机判定。
- **平台适配**（`app/src-tauri/crates/wm-win/src/autostart.rs`）：通过抽象 `RegistryBackend` trait（方便无注册表副作用的单元测试）与 `Win32RegistryBackend`（支持自定义隔离测试子键，默认指向生产 `Run` 与 `StartupApproved\Run`），安全读写 UTF-16 `REG_SZ` 值并识别 `StartupApproved` 二进制状态。
- **可写路径**：
  - `app/src-tauri/crates/wm-core/src/autostart.rs`、`app/src-tauri/crates/wm-core/src/lib.rs`
  - `app/src-tauri/crates/wm-core/tests/fixtures/autostart.json`、`app/src-tauri/crates/wm-core/tests/autostart.rs`
  - `app/src-tauri/crates/wm-win/Cargo.toml`（仅启用 `windows` crate 的 `"Win32_System_Registry"` feature，不新增外部 crate）
  - `app/src-tauri/crates/wm-win/src/autostart.rs`（可按需拆 `autostart/native.rs`、`autostart/tests.rs`）、`app/src-tauri/crates/wm-win/src/lib.rs`
  - `app/src-tauri/crates/wm-win/examples/autostart_check.rs`（隔离验证示例；**执行者只编译、严禁运行**）
  - `tests/test_autostart_parity.py`
  - `docs/tasks/81-autostart.md`
- **禁止路径**：`app/src-tauri/Cargo.toml`、`app/src-tauri/Cargo.lock`、`app/src-tauri/src/**`、`app/ui/**`、`src/wm/**`、`AGENTS.md`、`.github/**`、`uv.lock`。

## 与旧版的差异及理由（迁移不是照搬）

| 旧版行为（`src/wm/autostart.py`） | 新版行为（`wm-core::autostart` + `wm-win::autostart`） | 理由 |
| --- | --- | --- |
| `is_enabled()` 只返回布尔：只要注册表值里抽出的 exe 文件存在就返回 `True`，哪怕它指向旧版 Python（`pythonw.exe -m wm.app`）或另一份安装 | 返回结构化 `AutostartState`：`Disabled` / `EnabledCurrent` / `EnabledOtherInstall` / `StaleMissingExecutable` / `DisabledBySystem`，并明确区分 `is_enabled_for_current()` | 新旧并存期（迁移计划 §4），旧版 Python 开启自启后若新版误报“已启用”，用户以为开机起的是新版、实际起的仍是旧版（旧版缺陷反例 1） |
| 完全不检查 `Explorer\StartupApproved\Run` | 只读检查 `StartupApproved\Run` 的二进制值：若长度 `>= 12` 且首字节最低位为奇数（`(bytes[0] & 0x01) != 0`，如 `0x03`/`0x07`），归为 `DisabledBySystem` | Windows 10/11 任务管理器禁用启动项不会删除 `Run` 值，而是写 `StartupApproved\Run`；不查它会导致应用内一直假报“已启用”（旧版缺陷反例 2） |
| `build_command` 仅字符串拼接，不拦截空路径/NUL/换行/双引号；`_extract_exe` 对空引号或参数前缀易误判 | 纯函数 `build_autostart_command` 拒绝非法路径；`parse_autostart_command` 规范提取 exe 与独立参数列表，精确匹配 `--autostart` 独立参数而非子串（如不误认 `--autostart-foo`） | 防止损坏注册表命令行或因空格/中文路径解析出错（旧版缺陷反例 3） |
| `set_enabled` 失败静默返回 `False` 吞掉错误码 | 返回 `Result<..., AutostartError>`，携带 API 名与 Win32 错误码（不含用户敏感路径）；`delete` 遇到值或键不存在仍按幂等成功处理 | 上层与日志可准确区分权限不足、非法路径与读取失败 |
| 无真机隔离验证工具 | `Win32RegistryBackend::with_subkeys(run_subkey, approved_subkey)` 支持自定义子键；隔离示例 `examples/autostart_check.rs` 只在 `HKCU\Software\AdaptiveWM\TestAutostart\isolated_check` 测试并彻底删除测试子键 | 既在真实 Win32 注册表 API 上完成机械验收，又 100% 不污染用户真实 `Run` 启动项 |

## 公共接口

### 1. 纯逻辑：`wm_core::autostart`

```rust
pub const RUN_SUBKEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
pub const STARTUP_APPROVED_RUN_SUBKEY: &str =
    r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";
pub const VALUE_NAME: &str = "AdaptiveWM";
pub const AUTOSTART_ARGUMENT: &str = "--autostart";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AutostartCommandError {
    EmptyExecutablePath,
    ContainsNullByte,
    ContainsControlChar,
    ContainsQuote,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParsedAutostartCommand {
    pub executable: String,
    pub has_autostart_arg: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AutostartState {
    Disabled,
    EnabledCurrent { command: String },
    EnabledOtherInstall { command: String, executable_exists: bool },
    StaleMissingExecutable { command: String },
    DisabledBySystem { command: String },
}
// 便捷方法：AutostartState::is_enabled_for_current(&self) -> bool

pub fn build_autostart_command(exe_path: &str) -> Result<String, AutostartCommandError>;
pub fn parse_autostart_command(raw: &str) -> Option<ParsedAutostartCommand>;
pub fn paths_match_windows(left: &str, right: &str) -> bool;
pub fn is_startup_approved_disabled(raw_bytes: &[u8]) -> bool;
pub fn evaluate_autostart_state(
    registered_command: Option<&str>,
    current_exe: &str,
    registered_exe_exists: bool,
    startup_approved_bytes: Option<&[u8]>,
) -> AutostartState;
```

判定优先级（确定性不变量）：
1. `registered_command` 为 `None` 或去空白后为空 → `Disabled`。
2. `parse_autostart_command` 无法抽出可执行路径 → `StaleMissingExecutable`。
3. 先看 `registered_exe_exists`：若为 `false` → `StaleMissingExecutable`（无论是否当前路径，文件都不存在了）。
4. 若 `startup_approved_bytes` 经 `is_startup_approved_disabled` 判为 `true` → `DisabledBySystem`。
5. 若 `paths_match_windows(&parsed.executable, current_exe)` 且 `parsed.has_autostart_arg` → `EnabledCurrent`；否则 → `EnabledOtherInstall { command, executable_exists: true }`。

### 2. 平台封装：`wm_win::autostart`

```rust
pub trait RegistryBackend {
    fn get_string(&self, value_name: &str) -> Result<Option<String>, AutostartError>;
    fn set_string(&self, value_name: &str, value: &str) -> Result<(), AutostartError>;
    fn delete_value(&self, value_name: &str) -> Result<(), AutostartError>;
    fn get_startup_approved(&self, value_name: &str) -> Result<Option<Vec<u8>>, AutostartError>;
}

pub struct Win32RegistryBackend { /* run_subkey, approved_subkey */ }
// 提供 Win32RegistryBackend::production() 与 Win32RegistryBackend::with_subkeys(run_subkey, approved_subkey)

pub struct AutostartManager<B: RegistryBackend> { /* backend */ }
// 核心方法：
// - inspect(&self, current_exe: &Path, exists: impl Fn(&Path) -> bool) -> Result<AutostartState, AutostartError>
// - set_enabled(&self, enabled: bool, current_exe: &Path) -> Result<AutostartState, AutostartError>
//   （enabled=true 时校验构造命令并写入 Run 项，再回读状态；enabled=false 时删除 Run 值，键或值不存在幂等返回 Disabled）
// - 生产便捷入口：inspect_current_autostart() / set_current_autostart(enabled: bool)（使用 std::env::current_exe() + Win32RegistryBackend::production()）
```

Win32 注册表实现注意：
- 所有键名、值名、字符串值以 UTF-16 NUL 结尾写入 `REG_SZ`（长度字节数包含末尾 NUL）；读取时严格按 `REG_SZ` / `REG_EXPAND_SZ` 处理并剥离尾随 `\0`（兼容奇数长度或无尾 NUL 脏数据，不越界）。
- 打开的 `HKEY` 必须由 RAII 守卫在 `Drop` 中 `RegCloseKey`，杜绝句柄泄漏。
- 读取不存在的键或值（`ERROR_FILE_NOT_FOUND`）返回 `Ok(None)`，不报错；删除不存在的键或值返回 `Ok(())`（幂等）。
- `AutostartError` 仅携带 API 名、错误码与稳定错误分类，不把用户目录路径拼进日志或公开错误文本。

## 对拍与反例测试

- `tests/test_autostart_parity.py` 导出共享 JSON 样例到 `app/src-tauri/crates/wm-core/tests/fixtures/autostart.json`（含条目计数防截断）：
  - 覆盖旧版 `build_command`（冻结 exe 路径，含带空格与中文路径）与 `_extract_exe` 的共有用例，Python 与 Rust 读同一份样例对拍。
- Rust 独立反例测试：
  1. 旧版 Python 命令 `"C:\venv\pythonw.exe" -m wm.app --autostart` 且文件存在，当前 exe 为 `D:\App\AdaptiveWM.exe` → `EnabledOtherInstall`（`is_enabled_for_current() == false`）。
  2. `StartupApproved\Run` 为 `[0x03, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]` → `DisabledBySystem`；`[0x02, 0, ...]`（12 字节偶数首字节）→ 仍为 `EnabledCurrent`；短于 12 字节 → 不误判为禁用。
  3. 含空格、引号、换行、NUL 字符或空路径传给 `build_autostart_command` 按对应错误拒绝；`--autostart-extra` 不被误认作 `--autostart`；大小写/斜杠不同的同路径（`C:/App/AdaptiveWM.exe` vs `c:\app\adaptivewm.exe`）正确匹配。
  4. `AutostartManager` fake 后端单测：开启 → 查询 `EnabledCurrent` → 模拟文件被删 → `StaleMissingExecutable` → 关闭 → `Disabled` → 重复关闭幂等成功；注册表写失败返回错误且不谎报成功。

## 隔离真机验证清单（主管执行，执行者只编译不跑）

执行者仅编译 `cargo build -p wm-win --example autostart_check --locked`；主管核查源码确认**绝不触碰真实 `Software\Microsoft\Windows\CurrentVersion\Run` 键**后运行 `cargo run -p wm-win --example autostart_check --locked`。

示例只在隔离测试键 `Software\AdaptiveWM\TestAutostart\isolated_check`（及 `...\StartupApproved`）下操作：
- [ ] 写入带空格与中文目录名的自建临时测试路径并回读，`inspect` 返回 `EnabledCurrent`。
- [ ] 写入旧版 Python 样式命令并回读，`inspect` 返回 `EnabledOtherInstall`。
- [ ] 在隔离 `StartupApproved` 键写入 12 字节禁用标记（首字节 `0x03`），`inspect` 返回 `DisabledBySystem`。
- [ ] 调用 `set_enabled(false)` 删除值后返回 `Disabled`，再次关闭幂等返回 `Disabled`。
- [ ] 结束前彻底删除 `Software\AdaptiveWM\TestAutostart` 临时测试键树并复核 `ERROR_FILE_NOT_FOUND`（零注册表残留）。

## 验收命令

- `app/src-tauri/`：`cargo fmt --all -- --check`、`cargo clippy --workspace --all-targets --locked -- -D warnings`、`cargo test --workspace --locked`、`cargo build -p wm-win --example autostart_check --locked`
- 仓库根目录：`uv run --locked pytest tests/test_autostart_parity.py tests/test_autostart.py`、`uv run ruff format --check .`、`uv run ruff check .`
