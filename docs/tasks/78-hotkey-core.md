# 78 · 热键纯逻辑（解析、规范化、冲突检测、安全批量重绑计划）

基线 `origin/main` `f354368ac9a2d1cfc102c55ce3807b5cccd52b2d`，分支 `feat/78-hotkey-core`，PR 目标 `main`。先提交本任务书，再提交实现。依赖迁移计划 M1「全局热键（含冲突检测、迁移、重绑）」；本任务只做 `wm-core` 纯逻辑，不注册真实热键、不动真实窗口。

## 范围

- 只改 `app/src-tauri/crates/wm-core/**`（新增 `src/hotkey.rs`、`src/lib.rs` 导出、`tests/hotkey.rs` 与样例 JSON）、新增 `tests/test_hotkey_parity.py`、本任务书，以及（如变化）`Cargo.lock`。不改旧版 Python 生产代码、`app/src-tauri/src`、`app/ui`，不新增依赖。
- 旧实现依据：`src/wm/_hotkey_probe.py`（`parse_hotkey`/`parse_persistent_hotkey`/`format_combo`/`find_internal_conflict`）、`src/wm/hotkey.py`（`HotkeyManager.reset_hotkeys`/`_restore_snapshot`）、`src/wm/app.py` 的批量重绑与回滚、`src/wm/settings.py` 的旧默认迁移判重，以及 `tests/test_hotkey.py`、`tests/test_app.py`、`tests/test_app_panel.py` 的热键用例。

## 旧实现的失败路径（先读懂，再设计）

1. **字符串比较冒充规范化比较。** `app.py` 批量重绑时用 `prev[0] != self.settings.hotkeys[name]` 判断“是否变更”，存的是原始字符串；`"alt+ctrl+f"` 与 `"Ctrl+Alt+F"` 语义相同却会被判为变更，白白注销再注册。规范化必须发生在类型层面，而不是靠调用方小心。
2. **互换键位互相占坑。** 两动作默认键互换时若逐个“先注册新键、再注销旧键”，第一个新键正被第二个动作的旧绑定占着，必然失败；旧版靠在循环外先统一注销所有变化的旧键才修好（`test_reset_hotkeys_handles_swapped_defaults`）。计划数据必须把这个顺序固化为不变量，执行层无从改错。
3. **回滚与正向重绑纠缠在活对象上。** `reset_hotkeys` 失败后走 `_restore_snapshot`，按条目对象是否相等推断“谁变了”，再逐个重注册；回滚本身再失败（键已被外部抢占）时只能把状态标成“未注册”了事，设置与实际绑定可能不一致。纯逻辑层应预先算出可回到原状态的恢复步骤，执行层只负责照单执行并报告每一步成败。
4. **冲突判定靠计数与布尔。** `app.py`/`reset_hotkeys` 用 `list(values).count(key) > 1` 找重复，`find_internal_conflict` 返回单个布尔且掺了草稿/暂挂的特殊合并逻辑。调用方拿不到“谁和谁撞了”，只能整批拒绝或猜。应返回结构化冲突组。
5. **非法与不适合持久化的原因被混为一谈。** `parse_persistent_hotkey` 对格式错误和“仅 Shift”都返回 `None`，上层无法区分该提示用户改格式还是加修饰键。

## 公共类型与函数（`wm_core::hotkey`）

### 组合键

- `HotkeyCombo`：修饰位集 `u8` + 主键虚拟键码 `vk: u16`，字段私有，只能经构造器得到。
  - 修饰常量沿用 Win32 值：`MOD_ALT=0x01`、`MOD_CONTROL=0x02`、`MOD_SHIFT=0x04`、`MOD_WIN=0x08`；`MOD_NOREPEAT=0x4000` 不存入组合，平台层通过 `register_modifiers(repeat: bool) -> u16` 在注册时附带（默认附带，`repeat=true` 时不附）。
  - `new(modifiers, vk) -> Result<Self, HotkeyError>`：未知修饰位或无法命名的 `vk` 拒绝。
  - `parse(s)` 对应旧 `parse_hotkey` 默认行为（必须至少一个修饰键）；`parse_allow_no_modifier(s)` 对应 `allow_no_modifier=True`；`parse_persistent(s)` 对应持久化热键校验。主键解析另公开 `parse_primary_key(token) -> Option<u16>` 与旧版同名函数对拍。
  - 格式化：`to_config_string()` 给出全量规范字符串（修饰顺序固定 `Ctrl, Alt, Shift, Win`）；`format_75_safe() -> Option<String>` 精确复刻旧 `format_combo` 语义（无修饰或非 75% 安全主键返回 `None`），供后续替代组合建议迁移；`is_compact_75_safe()` 复刻旧谓词；`is_persistent()` 判断是否含 `Ctrl|Alt|Win`。
- `DEFAULT_BINDINGS: &[(&str, &str)]` 与 `default_bindings() -> BindingTable`：十个默认动作与旧 `DEFAULT_HOTKEYS` 一字不差。

### 冲突检测

- `BindingTable = BTreeMap<String, HotkeyCombo>`（动作名 → 组合）。用有序映射让输出顺序确定、可对拍。
- `find_conflicts(bindings, reserved) -> ConflictReport`：`ConflictReport { internal_duplicates: Vec<DuplicateGroup>, reserved: Vec<ReservedConflict> }`，`DuplicateGroup { combo, actions }` 为规范化后同键的全部动作（已排序），`ReservedConflict { action, combo }` 为命中保留组合的动作。
- `find_conflict(combo, bindings, ignore) -> Option<String>`：查单个组合是否被表内其他动作占用（规范化比较，类型化输入无需再解析字符串），对应旧 `find_internal_conflict` 的核心判定；草稿/暂挂的合并由调用方先合成一张表再传入（见差异说明）。
- `RESERVED_COMBOS`：只含 `Win+L`。理由：旧版没有显式保留表，唯一被点名的系统保留组合是候选生成刻意避开的 `Win+L` 锁屏；其余外部占用由平台层试探注册后以 1409 发现，纯逻辑不臆造系统表。

### 批量重绑计划

- `RebindStep::Unregister { action, combo }` / `RebindStep::Register { action, combo }`：纯数据步骤，执行留给平台层。
- `plan_rebind(current, target, reserved) -> Result<RebindPlan, RebindError>`：
  - 先校验目标全表：规范化重复 → `RebindError::TargetDuplicates(...)`，命中保留组合 → `RebindError::TargetReserved(...)`，拒绝并给出冲突组/动作，绝不产出半截计划。
  - 步骤分两阶段：先按动作名序注销所有变更动作（含被删除动作）的旧键，再逐个注册新键。未变更动作不产出步骤。互换、循环换位均由此顺序保证不互相占坑。
  - `RebindPlan::rollback_steps(completed)`：给定已成功执行的前缀长度（注册阶段某步失败时），输出恢复步骤——先注销已换上新键的动作，再按序重新注册其原键；新增动作回滚为注销、被删动作回滚为重新注册。恢复步骤仍是两阶段（先注销后注册），不与正向计划争夺同一组合键。
- `reset_target(current, names)`：由当前表生成“把指定（或全部已知默认）动作重置为默认值”的目标表，供上层喂给 `plan_rebind`。旧版对暂挂（suspended）条目的就地改写是平台运行态，本纯逻辑不建模；平台层不得把暂挂条目混入 `current` 后指望计划处理它。

## 错误约定

- 解析与校验统一返回 `Result<_, HotkeyError>`，不返回 `Option` 吞掉原因：
  `Empty`（空输入）、`EmptyToken`（`Ctrl++F` 的空项）、`DuplicateModifier`（含折叠左右键后的重复）、`UnsupportedKey`（未知主键）、`MultiplePrimaryKeys`（多主键）、`MissingPrimaryKey`、`MissingModifier`（无修饰且未放宽）、`NotPersistent`（能解析但不含 `Ctrl|Alt|Win`，如仅 `Shift`）、`UnknownModifierBits`、`UnsupportedVirtualKey`。每项携带定位用的输入或令牌。
- 计划层错误为 `RebindError::{TargetDuplicates, TargetReserved}`，携带结构化冲突明细。
- `rollback_steps(completed)` 对越界传入按计划长度截断，不 panic；执行层仍须逐项报告成败，恢复再失败属平台运行期事实，由执行层上报，不在纯逻辑内发明第三套状态。

## 不变量

1. `HotkeyCombo` 只存四种修饰位，永不包含 `MOD_NOREPEAT`；`vk` 必为可命名主键（字母/数字、`F1`–`F24`、旧版命名键与标点）。
2. 相等与哈希只看 `(modifiers, vk)`：`"Alt+Ctrl+f"`、`"Control+Alt+F"`、`"LCtrl+RAlt+F"` 与 `"Ctrl+Alt+F"` 为同一组合，冲突检测与计划比较自动规范化。
3. 任意合法组合满足 `parse(to_config_string(c)) == c`（允许无修饰生成的组合须用 `parse_allow_no_modifier` 回读）。
4. 计划步骤恒为“全部注销在前、全部注册在后”，且同阶段内按动作名排序；输入表不被修改。
5. 目标校验针对全表而非仅变更项：未变更动作之间预存的重复同样拒绝，避免把脏表“洗”进系统。

## 与旧版的行为差异及理由

1. **类型化组合取代 `(modifiers, vk)` 元组与散落字符串比较。** 直接消灭第 1 类字符串误判；代价是调用方先解析再比较，平台层接入时一次性转换即可。
2. **左右修饰键别名折叠为通用修饰。** 接受 `LCtrl/RControl/LMenu/LShift/LWin` 等别名并折叠到通用位（Win32 `RegisterHotKey` 的修饰本就无左右之分，录制控件也可能给出带侧别的名称）；旧版解析器直接拒绝这些写法。折叠后重复（如 `Ctrl+LCtrl+F`）仍报错。对拍样例只覆盖新旧共有写法，折叠行为用独立 Rust 用例锁定。
3. **全量规范格式化取代旧 `format_combo` 的 `None`。** 旧函数对非 75% 安全主键（如 `Ctrl+F1`、`Ctrl+Space`）和无修饰组合返回 `None`，无法往返；新 `to_config_string` 总能给出规范名，`format_75_safe` 保留旧语义供建议逻辑使用。
4. **`parse_persistent` 用 `NotPersistent` 区分于格式错误。** 旧版同返 `None` 的两个失败现在可分别提示。
5. **冲突报告结构化，草稿/暂挂合并移交调用方。** 旧 `find_internal_conflict` 在布尔判定里内嵌草稿优先规则；新版只对一张类型化表判定，录制期的暂挂与草稿由平台/设置层合表后传入，判定函数保持最小。
6. **批量重绑先出纯数据计划与恢复步骤，不再边算边执行。** 顺序不变量与回滚路径可在无 Win32 环境完整测试（互换、循环换位、中途失败、增删动作）；旧版 `_restore_snapshot` 按对象相等推断变更集的脆弱性随之消除。
7. **保留组合只收旧版点名的 `Win+L`。** 不把“猜测的系统快捷键表”写进纯逻辑；广泛的外部占用仍由平台试探发现。

## 对拍与回归

- 按 `tests/test_frame_geometry_parity.py`、`tests/test_undo_history_parity.py` 的做法：`tests/test_hotkey_parity.py` 从旧 `parse_hotkey`/`parse_persistent_hotkey`/`format_combo` 与旧测试输入导出共享 JSON 到 `app/src-tauri/crates/wm-core/tests/fixtures/hotkey.json`，Python 与 Rust 读同一份样例。样例含条目计数，任一侧删除条目即失败；文件内含负例（截断样例被拒绝）。
- 覆盖范围：默认组合、合法解析全表、非法输入分类、无修饰放宽、持久化判定、旧 `format_combo` 输出（含 `None` 情形）。
- Rust 独立用例（平台无关、无需在样例内）：两动作互换键位、三动作循环换位、目标表内部重复（含规范化后才相同者）拒绝、注册中途失败后按恢复步骤回到原状态、新增/删除动作的计划与回滚、左右修饰折叠、`Win+L` 保留冲突、重置目标生成。

## 验收

- 仓库根目录：`uv run --locked pytest tests/test_hotkey_parity.py tests/test_hotkey.py`（及热键相关的 `tests/test_settings.py tests/test_app_panel.py tests/test_app.py` 定向确认旧行为未被误改）；`uv run ruff format --check .` 与 `uv run ruff check .`。
- `app/src-tauri/`：`cargo fmt --all -- --check`、`cargo clippy --workspace --all-targets --locked -- -D warnings`、`cargo test --workspace --locked`。各命令退出码与防截断负例输出记入交付说明，数字以命令原始输出为准。
- 本任务不操作真实窗口、不注册真实热键；后续 Win32 注册任务接入时，以计划数据驱动 `RegisterHotKey`，并按旧版 `HotkeyManager` 的逐动作日志约定记录每步结果。
