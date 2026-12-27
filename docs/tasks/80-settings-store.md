# 80 · 设置存储：SQLite（rusqlite）持久化与旧版配置/库只读导入

基线 `origin/main` `08804aa7419055b7121ab418c70e5e74a97ada2b`（73–79 已全部合入），分支 `feat/80-settings-store`，PR 目标 `main`。先单独提交本任务书，再提交实现。读过 `AGENTS.md`（规则 6、8、9、10）、[迁移计划](../current/plan-v0.4-tauri.md)（§2、§4、§5 M1）、[77](77-ipc-contract.md)、[78](78-hotkey-core.md) 与旧版 `src/wm/settings.py`、`src/wm/store.py`。

## 定位与范围

新建独立 workspace crate `app/src-tauri/crates/wm-store/`，基于 `rusqlite` 实现 v0.4 的设置、热键表、隐私仅本地应用列表持久化，以及对旧版 `settings.json` 与 `profiles.db` 的**一次性只读导入**。本任务只做存储层和纯逻辑对拍，不接 Tauri IPC 命令、不注册真实热键、不动真实窗口。

- **可写路径**：
  - `app/src-tauri/crates/wm-store/**`
  - `app/src-tauri/Cargo.toml`（仅将 `"crates/wm-store"` 加入 `[workspace].members`）
  - `app/src-tauri/Cargo.lock`（随 `wm-store` 新增依赖更新）
  - `tests/test_settings_store_parity.py`（Python 侧导出旧版配置/库对拍样例并校验旧实现行为一致；**严禁提交任何 `*.db` 文件进仓库**）
  - `docs/tasks/80-settings-store.md`
- **禁止路径**：`app/src-tauri/crates/wm-core/**`、`app/src-tauri/crates/wm-win/**`、`app/src-tauri/src/**`、`app/ui/**`、`src/wm/**`、`AGENTS.md`、`.github/**`。
- **新增依赖与理由**：
  - `rusqlite = { version = "0.32", features = ["bundled"] }`（或 crates.io 上兼容 MSRV 1.92 的最新稳定版）：迁移计划指定的 SQLite 存储引擎；启用 `bundled` 让 Windows 真机与 CI 自包含编译，不依赖外部 `sqlite3.dll`。
  - `serde = { version = "1", features = ["derive"] }` 与 `serde_json = "=1.0.157"`：复用 workspace 已锁定的同一版本，用于只读解析旧版 `settings.json` 与核对 77 契约 JSON 样例。

## 与旧版的差异及理由（迁移不是照搬）

| 旧版行为（`settings.py` + `store.py`） | 新版行为（`wm-store`） | 理由 |
| --- | --- | --- |
| 设置存 `settings.json`（整文件 `.tmp` + `os.replace`），Profile 缓存存 `profiles.db`，跨文件无原子性 | 统一使用独立 SQLite 库 `%LOCALAPPDATA%\AdaptiveWM\adaptive-wm.db`（WAL 模式、`busy_timeout = 5000ms`、`PRAGMA user_version = 1`），事务原子落盘 | 与旧版文件完全不重名，支持新旧并存与随时回退 v0.3；设置、热键、隐私列表与导入标记在单事务内一致落盘，避免半写状态 |
| `Settings.validate()` 把空串或缺失动作强制填回 `DEFAULT_HOTKEYS`，用户无法持久化“解绑某个快捷键” | `hotkey_bindings` 表允许 `chord TEXT NULL`：表内尚无任何行时返回默认绑定表；已显式保存 `chord = None` 的动作持久化为 `NULL`，重启后保持解绑 | 对齐 77 契约 `chord: null` 语义，修复旧版“解绑快捷键重启后复活”的缺陷（须用反例单测证明） |
| 设置文件直接存原始热键字符串，可能把未规范化写法、非持久化键（仅 `Shift+F`）、保留键 `Win+L` 或内部重复写入磁盘 | 写入热键表前经 78 `HotkeyCombo::parse_persistent` 与 `find_conflicts(..., RESERVED_COMBOS)` 全表校验，仅存规范化字符串；任一违规则整批拒绝且数据库零改动 | 把热键不变量锁在存储边界，避免把脏表落盘；78 审查指出的 `is_persistent` 校验在存储层即先守住 |
| 旧版 `settings.json` 损坏/非法值静默吞掉；旧版迁移 `Ctrl+Alt+\`` 依赖无结构的字典操作 | 只读导入旧版 `settings.json` 保持“宽进不崩”，同时返回结构化 `LegacyImportReport`（状态与稳定码 warning，不含路径/标题）；反引号迁移先复用 78 规范化判重，导入异常项/重复项按规则降级，确保落库表零冲突 | 既保证老用户升级不崩溃，又让上层与日志能准确知道发生了哪些降级与迁移，且导入结果满足零冲突不变量 |
| 旧版无跨版本只读导入 | `import_legacy_if_needed(legacy_dir)` 以只读方式读取 `settings.json` 与 `profiles.db`（`SQLITE_OPEN_READ_ONLY` + `PRAGMA query_only = ON`），写入新版表并记录一次性导入标记 | 满足迁移计划 §4“只读导入，不回写旧库”；导入前后旧文件逐字节不变、旧目录不生成 `-wal`/`-shm` 临时文件 |
| `store.py` 靠自定义表 `schema_version` 守版本 | 使用 SQLite 原生 `PRAGMA user_version`（当前 `1`）；遇到高于 `1` 的库直接返回 `StoreError::UnsupportedSchemaVersion` | 防止旧二进制误开未来版本数据库导致静默损坏 |

## 数据库路径与 Schema（`user_version = 1`）

- 默认新库路径：`default_db_path(local_app_data: &Path) -> PathBuf` → `<local_app_data>/AdaptiveWM/adaptive-wm.db`。
- 旧版只读源路径：`legacy_settings_path(local_app_data)` → `.../AdaptiveWM/settings.json`；`legacy_profiles_db_path(local_app_data)` → `.../AdaptiveWM/profiles.db`。
- 表结构（全部在初始化事务内创建）：
  1. `app_settings`：单行表（`id INTEGER PRIMARY KEY CHECK (id = 1)`），列 `window_background TEXT NOT NULL`、`motion_level TEXT NOT NULL`、`updated_at_ms INTEGER NOT NULL`。
  2. `hotkey_bindings`：`action TEXT PRIMARY KEY`、`chord TEXT NULL`、`updated_at_ms INTEGER NOT NULL`。初始化写入全部 10 个默认动作行；之后每条动作都显式存在一行，`chord IS NULL` 表示用户解绑。
  3. `privacy_apps`：`app_id TEXT PRIMARY KEY`（小写规范化可执行名，如 `wechat.exe`）。读取与写入始终强制包含内置 `["wechat.exe", "weixin.exe"]`，不可移除（规则 6）。
  4. `legacy_import_meta`：`source TEXT PRIMARY KEY`（`"settings_json"` / `"profiles_db"`）、`status TEXT NOT NULL`、`imported_at_ms INTEGER NOT NULL`、`imported_count INTEGER NOT NULL`、`warning_count INTEGER NOT NULL`。
  5. `imported_profiles`：字段完整对齐旧版 `src/wm/store.py` 的 `profiles` 表（复合主键 `(process_name, class_name, title_rule, res_w, res_h, dpi, source)`），供 M3 直接读取。
  6. `imported_envelopes`：字段完整对齐旧版 `src/wm/store.py` 的 `envelopes` 表（主键 `app_id`），供 M4 直接读取。

## 公共类型与接口（`wm_store`）

```rust
pub const CURRENT_SCHEMA_VERSION: u32 = 1;
pub const BUILTIN_PRIVACY_APPS: &[&str] = &["wechat.exe", "weixin.exe"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WindowBackground { Mica, MicaAlt, Acrylic, Solid }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MotionLevel { Off, Reduced, Full }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AppSettings {
    pub window_background: WindowBackground, // 默认 Mica（对齐 contract-v1.json）
    pub motion_level: MotionLevel,           // 默认 Full（对齐 contract-v1.json）
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum HotkeyAction {
    Fit, Reprobe, Save, Undo, CycleStack,
    CycleStackBack, Arrange, VideoFit, ToggleCapsule, OpenSettings,
}
// 须提供 HotkeyAction::ALL、as_str()、from_str()；线缆名与 77/78 完全一致。

pub type StoredHotkeyTable = BTreeMap<HotkeyAction, Option<wm_core::hotkey::HotkeyCombo>>;
```

`SettingsStore` 核心方法：
- `open(path: &Path) -> Result<Self, StoreError>`（自动建父目录、设 `WAL`、`busy_timeout`、校验/迁移 `user_version`、初始化默认行）
- `open_in_memory() -> Result<Self, StoreError>`（单测用）
- `get_settings(&self) -> Result<AppSettings, StoreError>`
- `set_settings(&mut self, settings: AppSettings) -> Result<AppSettings, StoreError>`（落盘后回读返回）
- `get_hotkey_bindings(&self) -> Result<StoredHotkeyTable, StoreError>`
- `set_hotkey_bindings(&mut self, table: &StoredHotkeyTable) -> Result<StoredHotkeyTable, StoreError>`
  - 缺失动作视为 `None`（解绑），与 77 契约“整表语义：缺失等于解绑”一致；
  - 对每个 `Some(combo)` 强制校验 `combo.is_persistent()`（拒绝返回 `StoreError::HotkeyNotPersistent { action, chord }`）；
  - 转为 `wm_core::hotkey::BindingTable` 后调用 `find_conflicts(..., RESERVED_COMBOS)`：有重复返回 `StoreError::HotkeyConflict`，命中 `Win+L` 返回 `StoreError::HotkeyReserved`；
  - 校验全过才在单事务内更新全部 10 行并回读返回；任一失败库内零改动。
- `get_local_only_apps(&self) -> Result<Vec<String>, StoreError>`、`set_local_only_apps(&mut self, apps: &[String]) -> Result<Vec<String>, StoreError>`（去空白、小写、保序去重，且内置 `wechat.exe`/`weixin.exe` 始终置前强制保留）。
- `import_legacy_if_needed(&mut self, legacy_dir: &Path) -> Result<LegacyImportReport, StoreError>`
  - 幂等：若 `legacy_import_meta` 已有对应 source 记录，则该 source 返回 `AlreadyDone` 且不改动现有新版数据。
  - 某个来源暂不可读会返回 `Deferred` 和 `source_unavailable`，不写该来源标记。下次启动重试，不影响另一来源。旧版本已经写入的损坏标记没有细分原因，本次不自动清除。
  - `settings.json` 映射规则：
    - 接受普通 UTF-8 和带单个 UTF-8 BOM 的文件。该来源暂不可读时，当前会话不能使用或替换不完整的隐私名单。读完后只补充名单，不删除已有条目。
    - 新建库以 `updated_at_ms = -1` 标明初始行。仅初始化后尚未保存的设置和热键表接受旧值，分别判断。主动保存默认值也算编辑。无法确认是否改过的历史行保持原状。
    - `motion_style == "off"` → `MotionLevel::Off`；其余有效值或缺失 → `MotionLevel::Full`。`window_background` 保持默认 `Mica`（旧版无此项）。
    - `hotkeys`：若旧 JSON 不含 `hotkey_migration_notice` 键，先执行旧版反引号默认迁移（仅 `cycle_stack` / `cycle_stack_back` 仍为 `Ctrl+Alt+\`` / `Ctrl+Alt+Shift+\`` 且目标新默认未被其他动作规范化占用时迁移）；再逐动作按 `HotkeyAction::ALL` 顺序以 `HotkeyCombo::parse_persistent` 解析并判重/判保留键 `Win+L`。单条非法/非持久化/命中 `Win+L`/与先到动作重复时记录 `ImportWarning`，尝试回退该动作默认键（若默认键也已被占则置 `None`），保证落库零冲突。
    - `local_only_apps`：合并进 `privacy_apps`，强制保留内置微信进程名。
    - 缺失 → `NotFound`（不记入失败）；JSON 损坏或顶层非对象 → 保留默认值、`CorruptedFallback`。
  - `profiles.db` 映射规则：
    - 文件不存在 → `NotFound`。
    - 用 `SQLITE_OPEN_READ_ONLY | SQLITE_OPEN_NO_MUTEX` 和 `PRAGMA query_only = ON`，在同一只读事务内读取两表。沿用 5 秒忙锁等待。超时或中途读失败时整份旧库延后，不留下半份导入。缺表、缺列或确认损坏时仍按可用表导入并警告，均不可用时返回 `CorruptedFallback`。
    - 逐行读取 `profiles` 与 `envelopes`，合法行以 `INSERT OR IGNORE` 写入新版 `imported_profiles` / `imported_envelopes`（单事务），坏行跳过并记 warning。
    - 全程不修改旧库任何字节、不在旧目录创建任何文件。
- `list_imported_profiles(&self) -> Result<Vec<ImportedProfile>, StoreError>`、`list_imported_envelopes(&self) -> Result<Vec<ImportedEnvelope>, StoreError>`。

## 错误与隐私约束

- `StoreError`、`LegacyImportReport`、`ImportWarning` 及其 `Debug`/`Display` 严禁包含窗口标题、用户输入文本或密钥；warning 使用稳定枚举/码，不暴露旧文件完整路径中的用户名。
- 单文件不超过 400 行（建议拆分 `lib.rs`、`types.rs`、`schema.rs`、`legacy_import.rs`），关键函数用中文注释说明“为什么这样做”。

## 对拍与验收清单

- **契约一致性测试**：Rust 测试直接读取 `app/ui/src/ipc/fixtures/contract-v1.json`，断言 `WindowBackground`、`MotionLevel`、`HotkeyAction` 全部线缆枚举值与 `enums` 段完全一致，且默认 `AppSettings` 与样例 `get_settings` 响应一致。
- **新旧对拍（不入仓 `.db`）**：`tests/test_settings_store_parity.py` 导出共享 JSON 样例到 `app/src-tauri/crates/wm-store/tests/fixtures/legacy_import.json`（含条目计数防截断、旧版 `settings.json` 多场景用例：正常/反引号迁移/反引号冲突保旧/隐私合并/损坏 JSON，以及旧版 `profiles` 与 `envelopes` 样例行）；Python 侧用旧 `wm.settings` + 临时 `ProfileStore` 核验样例，Rust 侧在临时目录动态生成旧 `settings.json` 与旧 `profiles.db` 后调用 `import_legacy_if_needed` 逐字段对拍。
- **旧缺陷反例单测**：
  1. 显式解绑某动作（`None`）后重新 `open` 数据库，读回仍为 `None`（证明修复旧版解绑复活缺陷）。
  2. 尝试保存 `Shift+F`（非持久化）、`Win+L`（保留键）、两动作同键（规范化重复）均返回错误，且原库热键表零改动。
  3. 导入前后逐字节比对旧 `settings.json` 与旧 `profiles.db` 完全一致，且旧目录文件列表无新增 `-wal`/`-shm`。
  4. 二次调用 `import_legacy_if_needed` 幂等返回 `AlreadyDone`，不覆盖用户已改的新版设置。
  5. 打开 `user_version = 99` 的数据库返回 `StoreError::UnsupportedSchemaVersion`。
  6. 尝试把 `local_only_apps` 设为空列表时，读回仍强制包含 `wechat.exe`、`weixin.exe`。
- **检查命令**：
  - `app/src-tauri/`：`cargo fmt --all -- --check`、`cargo clippy --workspace --all-targets --locked -- -D warnings`、`cargo test --workspace --locked`
  - 仓库根：`uv run --locked pytest tests/test_settings_store_parity.py tests/test_settings.py tests/test_store.py`、`uv run ruff format --check .`、`uv run ruff check .`
- 本任务纯存储逻辑，不操作真实窗口，无需真机手动窗口清单。
