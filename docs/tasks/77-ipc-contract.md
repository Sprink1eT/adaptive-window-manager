# 77 · 前后端 IPC 契约 v1 与前端模拟适配层

基线 `f354368`（#116、#117、#118 已合入），分支 `feat/77-ipc-contract`，PR 目标 `main`。先单独提交本任务书，再提交实现。读过 `AGENTS.md`、`docs/current/plan-v0.4-tauri.md`、主管交接“从需求到合并”一节、[75](75-window-snapshot.md)、[76](76-undo-history.md)。任务 78（热键纯逻辑，#119）已合入，本任务热键章节按其公共类型对齐，只读引用、不改 `wm-core`；因 78 落在本分支基线之后，接入任务 rebase 到含 78 的 main 后再做类型映射，本任务不提前编译依赖它。

> **2026-12-13 修订（对齐 78）：** 热键由单绑改为整表批量设置；新增稳定的热键错误码枚举与 78 的 `HotkeyError`/`RebindError` 对照表；保留组合只认 `Win+L` 且不编造冲突动作；绑定修改结果表达“目标表内部重复被拒绝 / 命中保留组合 / 注册失败已回滚”三种情形（详见“热键”小节）。

> **2026-12-13 修订（独立审查修复轮）：** 撤销补 `retry_undo`/`abandon_undo` 出口与 `failedCount`；样例新增 `enums` 段锁定每个枚举全部取值；请求参数改在命令体内反序列化，形状错误统一为 `invalid_argument`；事件权限收窄为只 listen/unlisten；隐私标题在 Rust 类型层强制（私有字段 + 构造校验 + 序列化兜底），稳定码格式两端校验；删除无定义的 `enabled` 字段；条件必填不变量两端校验；事件版本/形状违规改走 `onContractViolation` 回调明确报告。

## 决定：不用类型生成工具，手写双端类型 + 共享 JSON 样例对拍

比较过三条路：

| 方案 | 做法 | 代价 | 结论 |
| --- | --- | --- | --- |
| ts-rs / specta 从 Rust 生成 TS 类型 | Rust 类型是唯一真源，前端类型自动生成 | 新增构建期工具与生成产物入仓；事件、错误联合、校验函数仍要手写；生成文件与手写适配层混放容易漂移；工具升级要连带改两端构建 | 不用。契约还在定型期，生成收益小于流程成本；定型后如字段数明显膨胀再单独提案引入 |
| JSON Schema 为真源，两端各自生成/手写 | 语言中立，前端可直接校验 payload | Rust 端用户多为手写 struct，Schema 与 struct 仍需防漂移，等于多一份要同步的真源 | 不用。改用“样例 JSON 为真源”：字段以样例为准，两端类型都从样例反推测试 |
| **手写双端类型 + 一份共享样例往返校验（本任务采用）** | Rust 用 serde 定义契约类型，TS 手写同名类型与运行时校验器；两端测试读同一份 `contract-v1.json` 做反序列化→序列化与校验→逐字段比对 | 两端各写一遍类型，字段改名时靠样例测试兜底（见“一致性检查”负例） | **采用**。和 74–76 的共享 JSON 对拍做法同构，主管与前端团队都只读一份样例即可开发 |

迁移不是照搬旧 Python 界面：旧版 Qt 信号、回调注入不进入 v1。v1 只定 Tauri 命令/事件这两条通道的线缆形状。

## 范围与文件

- Rust：`app/src-tauri/src/ipc/` 新模块（类型、错误、版本、命令），`main.rs` 只加注册；`app/src-tauri/Cargo.toml` 加 `serde`（derive）与 `serde_json`（`=1.0.157`，与 `wm-core`/`wm-win` 现有锁定一致）为正式依赖——`serde_json` 自审查修复轮起供命令体内对请求做反序列化（见“请求形状错误”）。`serde` 1.0.230 已在锁文件中作为传递依赖，新增直接依赖不引入新包，只更新应用包的依赖列表。
- 前端：`app/ui/src/ipc/` 提供类型、统一接口、真实适配器、模拟适配器与选择开关；`app/ui/src/main.tsx` 加最小接线（启动握手，不改界面与视觉）。
- 必要的新依赖：`@tauri-apps/api`（`app/package.json` + 锁文件）。理由：真实适配器必须调用官方 `invoke`/`listen`，无此包前端只能走非官方全局通道，不能靠 Tauri 后端暴露。版本与已锁的 `@tauri-apps/cli` 同为 Tauri 2 主线。如主管不同意，真实适配器应整层退回、只留模拟层，不做替代 hack。
- 必要接线：`app/src-tauri/capabilities/default.json` 只授 `core:event:allow-listen` 与 `core:event:allow-unlisten` 两条最小权限。理由：Tauri 2 下前端 `listen`/`unlisten` 需要权限，否则事件订阅在运行时被拒；`core:event:default` 还含 `allow-emit`/`allow-emit-to`，会让前端能伪造事件发给其他 WebView，超出本契约需要，故收窄。
- 共享样例：`app/ui/src/ipc/fixtures/contract-v1.json`，是字段命名的真源。Rust 测试以相对路径读取同一文件。
- 不改 `crates/wm-core`、`crates/wm-win` 公共接口；不接真实平台调用；不操作真实窗口；不改界面视觉（无颜色/字号字面量）。

## 版本规则

- 契约版本是三段式字符串 `主.次.补丁`，v1 为 `1.0.0`。Rust 常量 `CONTRACT_VERSION` 与 TS 常量 `CONTRACT_VERSION` 必须相同，样例文件头也是同一值，任一端改值样例测试都会失败。
- 兼容判定只有一个纯函数（两端各一份，样例里的 `version_compatibility` 用例集覆盖）：解析成三段整数后，**主版本必须相等**；主版本相等时次/补丁差异一律兼容（次版本只许增字段这类加法变更，解析器必须忽略未知字段）。解析失败或主版本不等 → 不兼容。
- 前端启动必须先调用 `ipc_handshake` 并校验：不兼容时前端明确报错（错误码 `incompatible_contract`）并停止业务调用，不降级猜字段。响应里 `compatible=false` 与直接抛该错误是同一件事的两种表达：后端握手命令返回结构化结果，前端据此抛类型化错误；事件负载里带版本、前端逐条校验版本可兼容；不兼容（或形状不合）的事件不进业务回调，改走 `onContractViolation` 回调明确报告（见“事件违规报告”），不静默丢弃。

## 线缆约定

- 字段名驼峰（`windowId`），枚举值蛇形（`mica_alt`、`retry_required`）。Rust 结构体用 `#[serde(rename_all = "camelCase")]`，枚举用 `rename_all = "snake_case"`。
- 矩形一律物理像素、显示器虚拟桌面坐标：`{ x, y, width, height }`，`x/y` 可负（多显示器），`width/height` 为正时才有意义。尺寸以 DWM 可见边框为准（对齐 75），最小化窗口的可见框为 `null`。
- 时间戳只有一种：`capturedAtMs`/`changedAtMs`，Unix 毫秒整数，仅用于排序与诊断，不保证两端时钟一致。
- 所有命令的请求都包在名为 `request` 的参数里（Tauri 按参数名传参），空请求就是 `{}`。响应直接是下表类型，不再套信封；错误统一为下方 `IpcError`。
- 所有事件负载首字段带 `contractVersion`。
- 稳定码格式：后端产生的短码字符串（`UndoFailure.reasonCode`、`Busy.reasonCode`、`detailCode` 等）必须匹配 `^[a-z0-9_]{1,48}$`，两端校验器都拒绝不合格式者；它们是后端枚举映射的短码，不是自由文本。
- 条件必填与跨字段不变量在两端校验器里强制（不是只写注释）：`SetHotkeyBindingsResponse` 的 `applied` 时 `failedAction/failedChord` 必为 `null`、`rolled_back`/`rollback_failed` 时必非 null；`operation-finished` 的 `failed` 时 `error` 必非 null、其余终态必为 null；`UndoState` 的相位不变量见“UndoState”小节；整数范围与 Rust 类型一致（计数与时间戳非负、DPI 为正、`Rect.width/height` 为正、`x/y` 在 i32 范围）。
- 请求形状错误：Tauri 框架层对参数反序列化失败默认以纯字符串拒绝、进不了命令体，故本契约规定命令参数在 Rust 侧收 `serde_json::Value`，命令体内自行反序列化为请求类型，失败统一抛 `IpcError::InvalidArgument { field: "request", reason: "invalid_request_shape" }`（不回显 serde 细节）。语义层错误（弦解析、相位不对等）仍用各自类型化码。

## 命令（10 个）

除握手外，本任务命令一律返回类型化错误 `not_implemented`（带命令名），不返回假成功。真实实现由后续任务把 75 的快照、76 的撤销历史、78 的热键逻辑接进来时替换函数体，签名不变。

| 命令 | 请求 | 成功响应 | 本任务行为 |
| --- | --- | --- | --- |
| `ipc_handshake` | `{ requestedContractVersion: string }` | `{ contractVersion: string, compatible: boolean }` | 真实判定：按上节规则比较，返回后端当前版本与是否兼容。请求版本无法解析时 `compatible=false`，不抛错（让前端统一处理） |
| `list_windows` | `{}` | `{ windows: WindowInfo[], capturedAtMs: number }` | `not_implemented` |
| `get_undo_state` | `{}` | `UndoState`（见下） | `not_implemented` |
| `undo_last` | `{}` | `{ undoState: UndoState }`（撤销开始后的状态） | `not_implemented`；真实路径对齐 76：待决/恢复/待重试中返回 `busy`，无历史返回 `undo_empty`（`retry_required` 时须改用下面两条命令，否则状态永不脱离 busy） |
| `retry_undo` | `{}` | `{ undoState: UndoState }`（仅含失败项的新一轮恢复开始后的状态） | `not_implemented`；仅 `phase="retry_required"` 可调（76 的显式重试）；`idle` → `undo_empty`，`pending`/`restoring` → `busy` |
| `abandon_undo` | `{}` | `{ undoState: UndoState, abandonedWindowIds: string[] }`（放弃后的 idle 状态与交还的失败窗口标识） | `not_implemented`；仅 `retry_required` 可调；其余相位错误同 `retry_undo`。放弃只结束本轮失败组，不记成功，后端须按 76 交还项逐窗记日志 |
| `list_hotkey_bindings` | `{}` | `{ bindings: HotkeyBinding[] }` | `not_implemented` |
| `set_hotkey_bindings` | `{ bindings: HotkeyBinding[] }`（整张目标表，`chord=null` 表示该动作解绑） | `SetHotkeyBindingsResponse`（见“热键”） | `not_implemented`；真实路径按 78 的 `plan_rebind` 全表校验两阶段执行：目标重复 → `hotkey_target_duplicates`，命中保留组合 → `hotkey_target_reserved`，弦解析失败 → `hotkey_invalid_chord`，注册中途失败并回滚 → 响应 `outcome="rolled_back"` |
| `get_settings` | `{}` | `{ settings: Settings }` | `not_implemented` |
| `set_settings` | `{ settings: Settings }`（整份替换） | `{ settings: Settings }`（落盘后的回读值） | `not_implemented` |

### `WindowInfo`

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `windowId` | string | 会话内不透明标识，后端按“HWND + 进程/线程身份”（75 的身份令牌思路）生成。稳定性约定：同一窗口生命周期内稳定不变、窗口关闭后不复用、不得由 HWND 数值可逆推导（禁止 `win-<hwnd>` 式编码）。**不暴露裸 HWND 给 UI**：裸句柄可被前端误用去移动窗口、且句柄复用后会指错窗口；UI 只把它当列表键与回调参数，所有写操作必须经后端命令。 |
| `appId` | string | 应用稳定标识（后端归一化，如可执行名小写），不是进程路径，不含用户信息 |
| `appName` | string | 显示名 |
| `iconRef` | string \| null | 不透明图标引用（后端图标缓存的键），不传字节、不传路径 |
| `visibleBounds` | `Rect \| null` | DWM 可见边框、物理像素；最小化时为 `null`（75 语义：最小化没有屏幕可见框） |
| `monitorId` | string \| null | 所在显示器不透明标识；最小化且无宿主显示器时为 `null` |
| `dpi` | number | 该窗口显示器 DPI（物理像素口径，如 144） |
| `windowState` | `"normal" \| "minimized" \| "maximized"` | 由 75 的 `showCmd` 区分，未知值后端不产生此字段、直接报错 |
| `isPrivate` | boolean | 隐私应用标记（微信等） |
| `title` | string \| null | 可选。**`isPrivate=true` 时必须为 `null`**，两端校验器都强制此条（见“隐私约束”） |

### `UndoState`（对齐 76 的单写者状态机）

76 的内部待决组令牌（`Arc` 身份，不可序列化、不可伪造）**不跨 IPC**：前端不驱动 begin/commit，但失败项的出口（重试/放弃）是用户决定，必须有命令（见下方相位表）。字段：

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `canUndo` | boolean | 是否存在可撤销的已提交组。非 `idle` 时必为 `false`（76 语义：此时 `undo()` 返回 Busy）；`idle` 且无历史时亦为 `false` |
| `phase` | `"idle" \| "pending" \| "restoring" \| "retry_required"` | 分别对应 76 的无活跃组、待决组待提交、恢复逐项确认中、一轮失败待显式重试或放弃 |
| `historyDepth` | number | 已提交组数，容量 20（76 默认） |
| `activeItemCount` | number | 当前活跃组未确认的窗口数；`idle`、`retry_required` 时为 0 |
| `failedCount` | number | 当前 `retry_required` 失败集的项数；非该相位恒为 0。界面须据此告诉用户还有几个窗口没恢复，只露最近一项不够 |
| `lastFailure` | `{ windowId: string, reasonCode: string } \| null` | 最近一轮失败项（对齐 76 的 `retry_state` 失败集中的最近项）；`reasonCode` 是稳定码格式的后端码（见“线缆约定”稳定码），不含标题/内容。仅 `retry_required` 相位非 null |

跨字段不变量（两端校验器都强制，样例反例锁定）：`failedCount > 0` 与 `lastFailure != null` 当且仅当 `phase = retry_required`；`idle` 时 `activeItemCount = 0`；`canUndo = true` 蕴含 `phase = idle` 且 `historyDepth > 0`；非 `idle` 时 `canUndo = false`。

各相位下写命令的行为（76 令牌不出后端，命令在后端内部完成轮次凭证校验）：

| 当前相位 | `undo_last` | `retry_undo` | `abandon_undo` |
| --- | --- | --- | --- |
| `idle` 且有历史 | 开始撤销最新组 → `restoring` | `undo_empty` | `undo_empty` |
| `idle` 且无历史 | `undo_empty` | `undo_empty` | `undo_empty` |
| `pending` / `restoring` | `busy` | `busy` | `busy` |
| `retry_required` | `busy` | 只含失败项的新一轮 → `restoring`（`activeItemCount` 为原 `failedCount`，失败集清空） | 结束本轮 → `idle`，响应交还 `abandonedWindowIds`（76 的放弃不是成功） |

### 热键（对齐 78）

78 的纯逻辑以**动作名字符串**为键（`BindingTable = BTreeMap<String, HotkeyCombo>`，键为旧配置动作名），契约用枚举。两者一一对应、字符串一字不差，接入层按此表双向映射；遇到表外动作名按 `invalid_argument` 拒绝，不把未定义字符串透传进契约：

| 契约 `HotkeyAction`（Rust 变体） | 线缆值 | 旧配置动作名 = 78 `BindingTable` 键 |
| --- | --- | --- |
| `Fit` | `fit` | `fit` |
| `Reprobe` | `reprobe` | `reprobe` |
| `Save` | `save` | `save` |
| `Undo` | `undo` | `undo` |
| `CycleStack` | `cycle_stack` | `cycle_stack` |
| `CycleStackBack` | `cycle_stack_back` | `cycle_stack_back` |
| `Arrange` | `arrange` | `arrange` |
| `VideoFit` | `video_fit` | `video_fit` |
| `ToggleCapsule` | `toggle_capsule` | `toggle_capsule` |
| `OpenSettings` | `open_settings` | `open_settings` |

`HotkeyBinding`：`{ action, chord: string | null }`。`chord = null` 即未绑定（78 的表里就是删掉该键、旧配置是动作缺席，没有单独的启用概念，故不设 `enabled` 冗余字段）。`chord` 是 78 `HotkeyCombo::to_config_string()` 的规范字符串（如 `Ctrl+Alt+F`，修饰定序为 Ctrl、Alt、Shift、Win），前端原样展示与回传，不自行重排。绑定集合顺序不作契约保证（78 的表按动作名排序，旧默认表按定义顺序），前端按 `action` 索引。请求表语义：整表是目标全表，**缺失的动作等于解绑**；同一动作在请求里出现两次按 `invalid_argument`（`field="bindings"`、`reason="duplicate_action"`）在形状层拒绝；每条弦由接入层以 78 的 `parse_persistent` 校验（故须含 Ctrl/Alt/Win，`missing_modifier` 与 `not_persistent` 两码可达）。

**错误码。** 78 的 `HotkeyError` 只有变体、没有线缆码，故契约在这里定义稳定码枚举 `HotkeyErrorCode`，接入层把 78 变体逐项映射过来（映射的是变体类型，不是错误文案字符串）：

| 78 `HotkeyError` 变体 | `HotkeyErrorCode` | 前端提示归类 |
| --- | --- | --- |
| `Empty` | `empty` | 改格式 |
| `EmptyToken` | `empty_token` | 改格式 |
| `DuplicateModifier` | `duplicate_modifier` | 改格式 |
| `UnsupportedKey` | `unsupported_key` | 改格式 |
| `MultiplePrimaryKeys` | `multiple_primary_keys` | 改格式 |
| `MissingPrimaryKey` | `missing_primary_key` | 改格式 |
| `MissingModifier` | `missing_modifier` | 加修饰键 |
| `NotPersistent` | `not_persistent` | 加 Ctrl/Alt/Win（仅 Shift 不可持久化） |
| `UnknownModifierBits` | `unknown_modifier_bits` | 构造器路径专用，字符串解析不产生 |
| `UnsupportedVirtualKey` | `unsupported_virtual_key` | 构造器路径专用，字符串解析不产生 |

后两码只由 `HotkeyCombo::new(修饰位, vk)` 的数值构造路径产生，本契约只收字符串弦，正常解析不会出现；列全是为了映射无遗漏。码集合由样例 `enums.hotkeyErrorCode` 锁定：Rust 端对该枚举做穷尽 match 生成线缆值、TS 端常量表与样例清单比对，任一端增删或改名一码，样例测试即红（其余枚举同理，见“一致性检查”）。

**保留组合。** 只有 `Win+L`（78 的 `RESERVED_COMBOS` 唯一成员，锁屏）。命中它的拒绝错误是 `hotkey_target_reserved`，明细只有 `{ action, chord }`（`chord` 为规范字符串 `Win+L`）——保留组合不是某个动作，契约里没有也不编造 `conflictingAction`。

**整表设置与三种结果。** `set_hotkey_bindings` 收整张目标表，原因是 78 的不变量“目标校验针对全表，未变更项之间的预存重复同样拒绝”，单条修改的局部判定会与计划层语义打架；互换键位时“先注销全部旧键、再注册全部新键”的两阶段顺序由 78 的计划数据固化，契约只消费其结果。结果分三层：

1. 校验拒绝（抛 `IpcError`，无任何注册发生）：目标表内部重复 → `hotkey_target_duplicates`，明细为重复组列表 `{ chord, actions: HotkeyAction[] }`（对应 78 的 `RebindError::TargetDuplicates`）；命中保留组合 → `hotkey_target_reserved`（对应 `TargetReserved`）；任一弦解析失败 → `hotkey_invalid_chord { action, chord, reasonCode: HotkeyErrorCode }`（对应 78 的 `HotkeyError`，前端据码区分“改格式”与“不可持久化”）。
2. 执行成功：响应 `{ outcome: "applied", bindings: 目标表回读, failedAction: null, failedChord: null }`。
3. 注册中途失败并回滚：计划已执行前缀失败、恢复步骤把已换键的动作退回原键且全部成功时，响应 `{ outcome: "rolled_back", bindings: 恢复后回读（应为原表）, failedAction, failedChord }`，前端显示“修改未生效，已恢复原设置”并指明失败的那一条（外部占用同样走这条：系统注册试探失败即按计划回滚）。恢复步骤本身再失败时 `outcome: "rollback_failed"`，`bindings` 为当场回读的实际表，前端提示设置可能与实际绑定不一致；这是 78 明示留给执行层上报的运行期事实，契约只如实透传回读结果，不发明第四种状态。

### 设置

`Settings` v1 只有两个字段，后续加字段走次版本加法变更：

- `windowBackground`：`"mica" | "mica_alt" | "acrylic" | "solid"`，对应 Tauri `windowEffects` 的 Mica / Mica Alt(Tabbed) / Acrylic / 纯色降级（见 `docs/research/liquid-glass.md` §2.2）。
- `motionLevel`：`"off" | "reduced" | "full"`。这是抽象档位，不带时长/曲线数值——数值与映射归前端设计规范（令牌层），契约层只传档位，避免后端写死前端美学参数。

## 事件（4 个）

事件名带命名空间前缀，负载均为结构化对象（不是裸数组，便于加字段）：

| 事件 | 负载 | 触发时机 |
| --- | --- | --- |
| `ipc://windows-changed` | `{ contractVersion, windows: WindowInfo[], changedAtMs }` | 窗口集合或任一窗口可见框/状态变化后。后端发**全量快照**而非增量差异：前端无需处理乱序与缺失增量，代价是负载随窗口数线性增长（桌面窗口数量级下可接受） |
| `ipc://undo-state-changed` | `{ contractVersion, undoState: UndoState, changedAtMs }` | 76 状态机每次相位变化（提交、开始恢复、逐项确认、进入待重试）后 |
| `ipc://operation-progress` | `{ contractVersion, operationId: string, phase: "started" \| "running" \| "finishing", detailCode: string \| null, changedAtMs }` | 长操作（探测、排布应用、恢复）的阶段切换时。`detailCode` 是后端定义的稳定码（如 `probing`），不传自由文本 |
| `ipc://operation-finished` | `{ contractVersion, operationId: string, outcome: "succeeded" \| "failed" \| "cancelled", error: IpcError \| null, changedAtMs }` | 长操作终态时恰好发一次；`failed` 时 `error` 必填，其余终态必为 null |

### 事件违规报告

事件负载版本不兼容、或形状不合契约时，前端不进业务回调、也不静默丢弃，而是通知 `IpcClient.onContractViolation` 的订阅者：`{ eventName, field, reasonCode }`，`reasonCode` 为 `incompatible_version`（版本不可解析或主版本不合）或 `invalid_payload`（其余形状问题），`field` 是校验失败的字段路径。违规报告只含事件名与字段路径，不含负载内容（不带标题等用户数据）。模拟适配器同接口但从不触发：它的推送方法在入口就用同一校验器校验并直接抛错给调用方，属开发期编程错误。Rust 侧约定由发射点在发送前对负载做同一校验、把违规以同形状记本机日志，不发明第三种形状。

## 错误 `IpcError`

统一形状 `{ code: string, message: string, ...变体字段 }`，`code` 按蛇形标签判别。`message` 是可直接给用户看的中文泛化文案（不含窗口标题、路径、密钥），前端可直接展示，判别分支一律用 `code` 而不是文案。

| `code` | 附加字段 | 含义 |
| --- | --- | --- |
| `not_implemented` | `{ command: string }` | 本任务阶段未接真实实现 |
| `incompatible_contract` | `{ expected: string, actual: string }` | 契约版本不兼容（前端把握手失败转成此错误） |
| `invalid_argument` | `{ field: string, reason: string }` | 请求字段不合契约（格式、枚举值、隐私窗带标题等） |
| `window_not_found` | `{ windowId: string }` | 会话标识已失效（窗口已关闭或会话重启） |
| `busy` | `{ reasonCode: string }` | 有未完成操作（对齐 76 的 Busy：待决或恢复中） |
| `undo_empty` | 无 | 没有可撤销的已提交组（对齐 76 的 Empty） |
| `hotkey_invalid_chord` | `{ action: HotkeyAction, chord: string, reasonCode: HotkeyErrorCode }` | 某条弦解析失败（78 的 `HotkeyError` 映射后） |
| `hotkey_target_duplicates` | `{ groups: [{ chord: string, actions: HotkeyAction[] }] }` | 整张目标表存在规范化后同键的多个动作（78 的 `TargetDuplicates`） |
| `hotkey_target_reserved` | `{ hits: [{ action: HotkeyAction, chord: string }] }` | 命中保留组合（当前只有 `Win+L`，78 的 `TargetReserved`）；明细不含冲突动作，保留组合不是动作 |
| `internal` | 无 | 其他后端失败；不回传内部错误文本细节 |

## 隐私约束（对所有命令/事件/日志生效）

- 隐私窗口（`isPrivate=true`）：`title` 必须为 `null`。后端不靠“记得调校验函数”：Rust 侧 `WindowInfo` 字段私有、只能经校验构造器产生；反序列化入站时同步抹掉隐私窗标题，`title()` 访问器对隐私窗恒返回 `None`，序列化层再强制输出 `title: null` 兜底，前端校验器最后拒收整批带标题的隐私窗。图标引用、应用标识在隐私窗上同样不得携带能反推出聊天内容的信息（`iconRef` 只是应用级图标键）。
- 日志层：所有窗口的标题都不得进日志（非隐私窗同样）。Rust `WindowInfo` 手写 `Debug`，标题一律输出 `"<redacted>"` 占位，任何 `{:?}` 打印都不会带出标题原文。
- 任何错误、事件、进度负载不得包含窗口标题、窗口内容、截图路径、进程完整路径或密钥。`message` 只写泛化文案。
- 标题本身（非隐私窗）在 UI 列表里可显示，但禁止写入日志。样例中的标题全部是虚构文本，只用于对拍形状。

## 前端模拟适配层

- 统一接口 `IpcClient`（`app/ui/src/ipc/client.ts`）：10 个命令各一个方法（驼峰名）+ 4 个 `on<Event>` 订阅方法 + `onContractViolation` 违规订阅，返回取消订阅函数。所有方法返回 `Promise`，失败一律抛 `IpcError` 形状的对象。
- 真实适配器 `TauriIpcClient`：直调 `@tauri-apps/api` 的 `invoke`/`listen`，结果过 TS 运行时校验器后才交给业务层；校验失败转 `invalid_argument` 抛错，不把脏形状放行给组件。`createIpcClient` 的默认接线自带一个违规订阅方：事件版本/形状违规时以 `console.warn` 记录 `{eventName, field, reasonCode}`（不带负载内容），保证应用内违规不静默；业务层可另行订阅 `onContractViolation` 做界面提示。
- 模拟适配器 `MockIpcClient`：默认数据与样例文件一致（会话内可改设置、可设热键、可模拟延迟与逐命令故障注入）；自带事件推送方法（`pushWindowsChanged` 等）供前端开发与测试手动触发。`set_hotkey_bindings` 在模拟层内复刻契约语义：整表重复 → `hotkey_target_duplicates`、命中 `Win+L` → `hotkey_target_reserved`，并可用选项模拟某动作注册失败后回滚（`outcome="rolled_back"`）。
- 选择开关：`createIpcClient(mode?)`。显式传 `"real"` / `"mock"` 优先；未传时用 `VITE_IPC_ADAPTER` 环境变量；仍未定则测试环境（`MODE=test`）用模拟，Tauri WebView 运行时内（检测 `window.__TAURI_INTERNALS__`，含 `tauri dev`）用真实，纯浏览器开发（`DEV` 且无运行时）用模拟，其余用真实。单测默认模拟由此保证，不依赖各测试文件自觉。
- `main.tsx` 接线：启动时 `createIpcClient()` 后调用握手，版本不兼容只写控制台错误（不改布局与文案），业务页面在 M5 再接。

## 一致性检查

共享样例 `contract-v1.json` 含：契约版本、`version_compatibility` 用例集、`enums` 段（每个枚举的全部线缆值，含错误码全集）、10 个命令的请求与成功响应（`set_hotkey_bindings` 另有 `command_variants` 的回滚响应样例）、4 个事件负载、`errors`（10 种错误各一，含三种热键拒绝）、`invalid_samples`（按 `kind` 分类的应拒绝形状：非法稳定码、相位不变量、条件必填、负数计数等；隐私窗带标题为例外——TS 侧整批拒收，Rust 侧入站反序列化直接抹掉标题，两端都保证标题不外泄）。

- Rust 测试（`app/src-tauri/src/ipc/` 内）：把每个样例反序列化进对应类型，再序列化回来与样例逐值比对；每个枚举用穷尽 match 从变体生成线缆值与 `enums` 段比对（加变体时 match 不穷尽、编译即红）；`invalid_samples` 按 kind 断言拒绝；版本用例断言两端同一判定表。
- 前端测试（`app/ui/src/ipc/*.test.ts`）：运行时校验器解析每个样例并逐字段重组后与样例深比对；模拟适配器在默认配置下逐命令产出必须等于样例响应；事件推送给订阅者的负载必须等于样例负载。
- 负例（实现阶段实测，输出随回报附上，不入仓）：把 Rust 与 TS 两端各改一个字段名（如 `windowId` → `window_id`）分别跑测试确认双端都变红，再改回。

## 检查与真机清单

- `app/`：`npm ci`、`npm run lint`、`npm test`、`npm run build`
- `app/src-tauri/`：`cargo fmt --all -- --check`、`cargo clippy --workspace --all-targets --locked -- -D warnings`、`cargo test --workspace --locked`
- 回到 `app/`：`npm run tauri -- build --bundles nsis --ci --no-sign -- --locked`
- 真机：本任务不操作真实窗口、无平台调用。打包产物由主管在 Windows 上启动空壳冒烟（托盘出现、可退出），前端握手走真实适配器只验证版本判定通路；窗口/撤销/热键/设置的真实数据要到后续接入任务才有。本任务不勾选任何移动窗口类清单项。

## 已知留白（后续任务处理）

- `list_windows` 的刷新时机与节流、图标引用的产生方式，归 75 接入任务。
- `undo_last` 不自动重试：失败一轮后停在 `retry_required`，由用户经 `retry_undo`/`abandon_undo` 决定（76 的令牌仍不出后端，命令在后端内部验轮次）。
- 事件单调序号（`list_windows`/`get_undo_state` 与事件流的对账）、操作来源 `kind` 与取消命令（M3 的探测/排布长操作才需要）留待后续任务以次版本加法加入；叠放切换坞所需契约（组成员、顺序、当前项、激活）另起任务，本批不含。
- 热键弦规范化、冲突检测与批量重绑计划已由 78（#119）实现在 `wm-core`；接入任务 rebase 后把平台注册执行层接到本契约，逐项映射 `HotkeyError`/`RebindError` 与动作名表。外部占用在注册试探时发现，按回滚结果透传。
- 设置的持久化位置与旧库导入归设置存储任务；本契约只定形状。
