# 77 · 前后端 IPC 契约 v1 与前端模拟适配层

基线 `f354368`（#116、#117、#118 已合入），分支 `feat/77-ipc-contract`，PR 目标 `main`。先单独提交本任务书，再提交实现。读过 `AGENTS.md`、`docs/current/plan-v0.4-tauri.md`、主管交接“从需求到合并”一节、[75](75-window-snapshot.md)、[76](76-undo-history.md)。任务 78（热键纯逻辑，#119）已合入，本任务热键章节按其公共类型对齐，只读引用、不改 `wm-core`；因 78 落在本分支基线之后，接入任务 rebase 到含 78 的 main 后再做类型映射，本任务不提前编译依赖它。

> **2026-12-13 修订（对齐 78）：** 热键由单绑改为整表批量设置；新增稳定的热键错误码枚举与 78 的 `HotkeyError`/`RebindError` 对照表；保留组合只认 `Win+L` 且不编造冲突动作；绑定修改结果表达“目标表内部重复被拒绝 / 命中保留组合 / 注册失败已回滚”三种情形（详见“热键”小节）。

> **2026-12-13 修订（独立审查修复轮）：** 撤销补 `retry_undo`/`abandon_undo` 出口与 `failedCount`；样例新增 `enums` 段锁定每个枚举全部取值；请求参数改在命令体内反序列化，形状错误统一为 `invalid_argument`；事件权限收窄为只 listen/unlisten；隐私标题在 Rust 类型层强制（私有字段 + 构造校验 + 序列化兜底），稳定码格式两端校验；删除无定义的 `enabled` 字段；条件必填不变量两端校验；事件版本/形状违规改走 `onContractViolation` 回调明确报告。

> **2026-12-15 修订（#153 M2 增补，risk:L2）：** 新增“M2 临时组与加选提示”一节与共享样例 `app/ui/src/ipc/fixtures/m2-group-v1.json`，定义加选/确认/取消、组顺序与当前项、移出/解散、主动激活的消费者、权限、寿命与重连撤回语义。`CONTRACT_VERSION` 保持 `1.0.0`、既有 v1 命令/事件/错误不变；本增补只锁定契约形状与双端测试内参考状态机，**不注册新命令/事件、不改运行时权限、不建窗口、不注册热键**，生产接线留待契约合入后的实施单。

> **2026-12-15 修订（#169 M3a 增补，risk:L2）：** 新增“M3a 托盘开关与撤销提示”一节与共享样例 `app/ui/src/ipc/fixtures/m3a-auto-fit-v1.json`，定义自动适配开关与运行暂停的区别、不激活提示的消费者与权限、绑定撤销令牌的提示寿命与类型化失效反馈。`CONTRACT_VERSION` 保持 `1.0.0`、既有 v1/M2 命令/事件/样例不变；本增补只锁定契约形状与双端测试内参考状态机，**不注册新命令/事件、不改托盘菜单与运行时权限、不建提示窗、不操作真实窗口**，生产接线留待契约合入后的实施单（前端模拟开发由 #171 依据本样例独立进行）。

> **2026-12-15 修订（#174 M3a 修订，risk:L2）：** 按合并前用户修订收紧 M3a：提示新增可选 `fittedSize` 且严格防旁路递归拒收；新增悬停保活 `set_auto_fit_toast_hold`（2000ms 与 60000ms 硬上限）与最小意图命令 `open_main_for_undo`；撤销响应不再回传完整 `UndoState`，失败改常驻脱敏分类（`failureCategory`）保留态并可经主窗重试/放弃收尾为 `closed`。仍不注册命令/事件、不改生产代码。

> **2026-12-15 修订（#186 M3a 空面隐藏，risk:L2）：** 新增提示窗空面隐藏通知命令 `report_toast_surface_empty`（仅 `auto-fit-toast` 可调）：前端以已观察水位 `(lastToastSeq, lastRevision)` 报告空面，后端按会话与水位复核后以不激活方式隐藏空面；`hidden` 只配 `toast: null` 或终态相位，`still_active` 必配 `shown`/`undo_failed`，不匹配回 `stale_state` 并回带当前快照。授权矩阵由 7×4 扩为 8×4；不授予前端窗口隐藏权限，后端独立超时兜底保留。仍不注册命令/事件、不改生产代码。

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
- 握手“兼容”只说明 v1 核心形状可互通，**不代表 M2 命令/事件已注册**：主版本相同不得被新端用来假定旧端支持未识别的动作或命令。M2 的可用性只能由获准调用方首次可信拉取的结果判定，失败时按“M2 临时组”一节的安全降级处理。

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

## M2 临时组与加选提示（#153 增补：契约已定义，尚未注册接线）

依据 ADR 0004（组旁标签、切换入口）、ADR 0005（快捷键逐窗加选、受保护成员主动切换与撤回）、[#141 双端盘点](https://github.com/Sprink1eT/adaptive-window-manager/issues/141)、[#152 收窄复验](../spikes/2026-12-14-m2-narrow-validation.md) 与 [#156 跨订阅旧拉取补验](../spikes/2026-12-14-m2-reconnect-stale-pull-validation.md)。本增补是 ADR 0007 的 L2「契约变更」：先合契约与双端共享样例，后派实施。

**状态边界（先读这一段，避免误以为已接线）：**

| 已由本增补锁定 | 明确未做（契约合入后的实施单） |
| --- | --- |
| 共享样例 `app/ui/src/ipc/fixtures/m2-group-v1.json`：4 个拟注册命令、2 个拟注册事件的请求/响应/负载、枚举、授权矩阵、正反例与状态场景。既有 `contract-v1.json` 一字未改 | 不注册这 4 个命令与 2 个事件；不改 `CONTRACT_VERSION`（仍 `1.0.0`）；不改 `capabilities/default.json`；不新建 `group-tab` 窗口、不改 `tauri.conf.json` |
| 双端测试镜像校验器与消费端参考状态机（TS：`m2-group-mirror.ts` + `m2-group-contract.test.ts` + `m2-group-state-machine.test.ts`；Rust：`app/src-tauri/src/ipc/m2_contract_fixture/` 子模块 `shapes`/`shape_tests`/`state_machine`，`ipc/mod.rs` 仅保留一行 `#[cfg(test)]` 声明）：形状校验、正反例独立断言、逐步状态场景 | 真实/模拟适配器不新增 M2 方法；后端不枚举组状态、不发事件、不核验真实窗口；不注册加选/确认/取消热键；不实现产品界面、激活逻辑、拖放、舞台事件、颜色字段或真实图标服务 |

窗口列表（`list_windows` / `ipc://windows-changed` 的 `WindowInfo[]`）只描述单个窗口，**不是组状态**：组存在与否、成员顺序、当前项都不得由它推导。

### 路径、消费者、权限与寿命

| 路径 | 生产者 → 消费者 | 权限（实施单必须落实） | 寿命 |
| --- | --- | --- | --- |
| 加选提示 | 后端原生热键取当时前台并核验身份 → `ipc://selection-state-changed` → `group-tab` WebView 的加选提示 | 只有将来获准的 `group-tab` 标签可订阅；后端定向投递，禁止全局广播 | `selectionRoundId` 首次加选创建，至 `confirmed`/`cancelled` 终态结束；终态后同轮墓碑 |
| 组标签 | 后端组状态 → `ipc://group-state-changed` 事件与 `get_group_state` 拉取 → `group-tab` 组旁标签 | 同上；`main` 与其余标签窗口一律不得收到组/加选事件，也不得调用组命令 | 组自确认建组（`stateVersion=1`）至解散墓碑；解散后同会话保留墓碑供拉取对账，`groupId` 同会话不复用 |
| 主动切换 | 标签点击、仅指针位于标签上时的标签内滚轮、或原生切换热键产生意图 → `activate_group_member`（请求携带 `sessionId`、`groupId`、`expectedStateVersion`，均为期望值）→ 后端依次核对会话、组与版本并回读前台 → 标签按回读快照更新高亮 | 命令调用方必须是获准标签；框架给出的调用方标签是唯一凭据，前端自报的窗口名、`sessionId`、`groupId` 都只是待比对的期望值 | 单次意图止于响应应用或被新订阅代次丢弃；不产生持久授权 |
| 移出成员 | 标签菜单意图 → `remove_group_member` → 后端复核 → 新组快照 | 同切换 | 单次操作；剩余不足 2 窗即解散并撤标签 |

权限落点必须分三层、缺一不可，实施单核实 Tauri 2 的实际权限形态后再定：① `group-tab` 独立能力文件只授最小监听/退订；② 后端只向获准标签定向投递（`emit_to` 一类），不得照搬撤销状态的全局发送；③ 每条组命令在读任何组状态前先核验框架调用方标签，未授权直接拒绝且不回带快照（错误形状见下）。仅检查前端传来的字符串不算授权。

### 线缆形状（共享样例为字段真源）

选择与组是两个独立聚合，各自带版本：选态版本只在 `(sessionId, selectionRoundId)` 内单调，组版本只在 `(sessionId, groupId)` 内单调，成员 `privacyVersion` 只在该成员窗口于本会话内单调。`changedAtMs` 只用于诊断，任何端不得用它判序。`sessionId` 在后端重启后必变；跨会话的版本号不可比。

`SelectionSnapshot`（加选提示的全部跨端信息，只有计数、没有成员身份）：

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `contractVersion`、`sessionId`、`selectionRoundId` | string | 轮次标识同会话不复用；旧轮不得确认新选择 |
| `stateVersion` | number（≥1） | 轮内单调版本 |
| `phase` | `"collecting" \| "confirmed" \| "cancelled"` | `confirmed`/`cancelled` 为终态 |
| `selectedCount` | number | 已选的不同且身份有效的窗口数；`collecting` 时 ≥1 |
| `canConfirm` | boolean | 仅 `collecting && selectedCount >= 2` 时为 `true`，其余必 `false`（两端校验器与样例反例锁定）；`confirmed` 终态计数 ≥2 |

`GroupSnapshot` 与其成员（标签所需的全部跨端信息；不传标题、不传几何）：

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `contractVersion`、`sessionId`、`groupId` | string | 同上；解散墓碑保留三者 |
| `stateVersion` | number（≥1） | 组内单调版本；组创建为 1，每次成员/顺序/当前项/保护/图标撤回/解散变化 +1 |
| `dissolved` | boolean | `true` 时 `members=[]`、`currentWindowId=null`（墓碑） |
| `members` | `GroupMember[]`（有序） | 顺序即叠放顺序；非解散时至少 2 项，`windowId` 不重复 |
| `currentWindowId` | string \| null | 只能来自前台回读；非 null 时必须是成员之一，与组内无成员在前台时为 `null` |
| `changedAtMs` | number | 仅诊断 |

`GroupMember` 只有四个字段：`windowId`（会话内不透明标识，沿用 `WindowInfo` 的不复用约定）、`isPrivate`、`iconRef`（string \| null）、`privacyVersion`（≥0，隐私状态每次翻转 +1）。形状层禁止成员携带 `title`、`appName`、`appId`、`visibleBounds`、`color`、`iconUrl`、`iconPath`、`path`、`hwnd`、`pid`、`previewRef` 等字段（样例反例锁定）：校验器只白名单重组四字段，命中禁用字段整快照拒绝。非禁用清单内的未知字段按 v1 加法规则忽略。

拟注册命令（本增补只冻结形状，不注册）：

| 命令 | 请求 | 响应 | 语义要点 |
| --- | --- | --- | --- |
| `get_group_state` | `{}` | `{ group: GroupSnapshot \| null }` | `null` = 本会话尚无组（前端清除基线、无标签）；解散过的会话返回墓碑。后端以框架调用方标签鉴权后才读状态 |
| `get_selection_state` | `{}` | `{ selection: SelectionSnapshot \| null }` | `null` = 无进行中的轮次（或已终态） |
| `remove_group_member` | `{ sessionId, groupId, expectedStateVersion, windowId }` | `{ result, group: GroupSnapshot \| null }`，`result ∈ removed \| dissolved \| stale_state \| member_not_found` | 先鉴权，再依次核对 `sessionId`、`groupId`、`expectedStateVersion`；任一不合 → `stale_state`（本会话尚无组时 `group: null`，存在活跃组或解散墓碑时回带最新快照，不删成员）；版本合但成员不在 → `member_not_found`；删除即时 +1 版本；剩不足 2 → `dissolved` 墓碑。移出当前项不自动激活他人 |
| `activate_group_member` | `{ sessionId, groupId, expectedStateVersion, windowId }` | `{ result, group: GroupSnapshot \| null, confirmedForegroundWindowId }`，`result ∈ activated \| stale_state \| member_not_found \| dissolved \| identity_unverifiable \| foreground_mismatch` | 拒绝顺序：鉴权 → `sessionId` → 组存在且未解散 → `groupId` 与版本（不合 `stale_state`，无组时 `group: null`）→ 成员与身份复核（失效/句柄复用迹象等不可核实 → `identity_unverifiable`，绝不改激活相邻成员）→ 隐私/权限复核 → 激活 → **回读前台身份**。只有回读命中目标才 `activated` 且 `confirmedForegroundWindowId` 与快照 `currentWindowId` 同为目标；其余结果 `confirmedForegroundWindowId` 必 `null`，前端不得据请求意图高亮。`group` 为 `null` 只允许配 `stale_state`（两端校验器强制） |

未授权拒绝复用既有错误形状：`invalid_argument { field: "caller", reason: "unauthorized_caller" }`（样例锁定），且不带任何组快照——这是 M2 唯一新增的错误样例（成员缺失/失效一律走结果枚举，不用 `window_not_found` 一类错误表达竞态）。被版本/成员竞态挡下的情况一律用结果枚举表达，不抛错，因为它们是正常竞态而非故障；实施时不得再为同一竞态另造错误码覆盖结果枚举。

拟注册事件：`ipc://group-state-changed` 负载即 `GroupSnapshot`；`ipc://selection-state-changed` 负载即 `SelectionSnapshot`。两者只定向投递获准标签。

### 生命周期与后端义务（状态语义，非前端可自行决定）

选态机：① 用户在前台窗口按加选一次：后端取当时前台快照并核验身份（身份不明或无法核实保护状态 → 不加入、轮次不变、不发快照）；仅切前台从不自动加选。② 轮次因首次加选而创建（计数 1、提示出现），同一窗口重复按不计数（去重：计数与版本不变）。③ 已选窗口关闭或身份失效 → 后端剔除并 +1 版本（计数可降）；确认前不足 2 时确认键为无效操作、仍停留在收集态（前端 `canConfirm=false`，后端再验一层）。④ 取消：丢弃选择、轮次终态 `cancelled`，不改变布局与既有组。⑤ 确认：后端重验至少 2 个不同有效身份后才建组，组顺序 = 首次加选顺序，轮次终态 `confirmed`，组 `stateVersion=1`，`currentWindowId` 为建组完成时的前台回读（成员或 `null`）。⑥ 终态是墓碑：同 `selectionRoundId` 的任何迟到收集态都丢弃；新一轮必须用新轮次标识。确认/取消的触发通道（原生按键或未来提示按钮）与具体键位尚未冻结（见“热键兼容”），无论哪条通道，轮次绑定与计数复核都在后端。

组状态机：确认建组后只有后端能改组——成员关闭/身份失效/句柄复用迹象 → 剔除成员（新窗口身份永不继承旧成员资格）；移出走上表命令；任一路径使成员不足 2 即解散为墓碑并撤标签。普通成员转受保护：先 +版本撤回旧显示与图标引用、换斜线纹（前端绘制），`privacyVersion` 与 `stateVersion` 同步推进；保护解除须重新核实，本轮新快照到达前保持撤回，且不得恢复旧图标缓存、不得自动切换。无法确认保护状态时成员保持遮蔽并暂停激活。

### 消费端同步语义：本地代次/令牌不跨线，跨端版本才跨线

上线的只有 `sessionId`/`groupId`/`selectionRoundId` 与各自版本、`privacyVersion`。纯本地的字段禁止发送、也禁止后端依赖：订阅代次、拉取同步令牌、遮蔽/暂停展示态、在途激活意图、图标缓存、监听句柄。参考状态机活在双端测试里（不是产品代码），规则如下（场景见样例 `state_scenarios` / `selection_scenarios`，双端逐步对拍）：

1. **换订阅即冷却**：建立新订阅代次时立刻清空在途拉取令牌、遮蔽并暂停点击、作废在途激活意图；旧基线只保留作版本比较。并发重订阅时，较晚才返回的旧监听必须立即退订且绝不覆写当前退订句柄（监听不泄漏）。
2. **入口门禁先于一切写状态**：推送先验来源代次，拉取/命令响应先验捕获代次与令牌；任一不合只计丢弃计数，绝不修改会话/版本/成员/当前项/遮蔽态，也绝不清当前轮令牌。旧响应在本轮拉取开始前返回同样被拒（这是 #156 的核心反例）。
3. **推送永远不能解除遮蔽**。同会话同组、版本更高的本代次推送可推进基线（内容先撤回不可信成员，如保护翻转），但遮蔽保持到本轮可信拉取闭环；同版本推送按重复丢弃，较旧按过期丢弃。
4. **只有本轮可信拉取能解遮蔽**（须通过第 2 条门禁的令牌）：同会话同组同版本同内容 → 仅同步即可恢复（组未变时等更高版本会永久遮蔽）；更高版本 → 应用后恢复；更低版本 → 内容丢弃，只有当同步期间已应用本代次推送把基线推进到更高版本时才算闭环并恢复，否则保持遮蔽并须重新拉取。后端重启/换组只能由可信拉取重置基线（接受新会话的低版本与新 `groupId`），推送跨会话一律丢弃；活动组收到换组推送 → 丢弃并遮蔽待拉取，墓碑组收到新组推送才可推进。同会话内若基线已在同步期间被本代次推送推进到新组，或来拉取属于已解散的旧组，该拉取按过期丢弃（只闭环同步或保持遮蔽），绝不回滚到旧组。
5. **解散不复活**：墓碑基线面前同 `groupId` 的非解散快照（无论版本高低）一律丢弃；但本轮可信拉取带回同版本解散墓碑时可解遮蔽（保持解散、空成员）。`get_group_state` 的可信 `null` 建立“无组”基线：解遮蔽、无标签、点击派生为暂停。
6. **隐私版本只进不退**：任一共同成员的 `privacyVersion` 回退 → 整快照丢弃。应用快照时按新成员表重建图标缓存：移出、翻转、解散、换会话都会自动撤回该成员的旧引用；恢复普通只认本轮新快照（其 `iconRef` 为空就画空缺，不复活旧图）。
7. **高亮只认已应用快照的 `currentWindowId`**：点击/滚轮/按键意图本身不改高亮、无乐观更新；激活响应必须属本代次并通过同一快照门（会话/组/版本/隐私版本）后，其组快照的当前项才生效。自己尚未被确认时不得抢先高亮（`foreground_mismatch` 时高亮向回读的实际前台对账）。
8. **加选提示是低权展示**：本代次内更新的 `collecting` 快照可直接刷新计数并恢复提示（它无成员身份、无激活能力，确认仍由后端重验）；旧代次推送丢弃，终态隐藏并墓碑同轮，新轮次标识可替代。

### 主动激活与前台回读

只响应明确意图：标签点击、指针位于标签上时的滚轮（命中区只认标签本体，标签外滚轮与悬停不触发）、现有切换热键的后端语义。隐私变化、图标到达、悬停、推送本身都不得触发激活。激活前按命令表顺序复核调用方、组版本、目标成员当前身份与当前权限（提权等既有限制不因本契约放宽）；激活后回读前台并核对目标身份，成功才产生 `activated`。用户已切走或系统拒绝时以回读快照对账，不模拟全局输入强行激活，不自动改激活相邻成员。激活路径不授权移动/缩放受保护窗口。

### 图标、颜色与隐私

`iconRef` 只是不透明缓存键：形状层只接受 `^[a-z0-9_-]{1,64}$`（拒绝 URL、路径、`data:` 等一切可达资源的形态），不传字节与路径。本轮主线没有被证实符合 ADR 0005 的静态图标通道（来源仅限已核实进程的本地程序文件内嵌资源，禁止窗口/任务栏/文档/网页/通知动态图标；#152/#156 夹具验证的是“空引用 + 斜线纹”与缓存失效，真实提取与受限协议字节边界仍未验），因此**生产者在本阶段必须恒发 `null`**，消费端按成员可见性分开绘制：斜线纹只用于 `isPrivate` 成员；普通成员在 `iconRef` 为 `null` 时画中性占位（如序号）、不画斜线纹，以免“斜线纹 = 私密”的含义失效。非空不透明引用只在未来通道被单独验证并合入后才可发，且显示前须同时命中当前成员身份与 `privacyVersion`。受保护成员恒以斜线纹为底（纹理归前端令牌层），未来静态图标也只能叠加、不能替代保护标记。颜色线索不跨线：线缆无任何颜色字段，成员区分度用图标/占位与前端令牌在前端解决，不从窗口内容采色。

### 热键兼容

既有 10 个 `HotkeyAction` 一字不改（样例 `hotkey_compatibility.existingActionsUnchanged` 与两端生产常量对拍锁定）：`cycle_stack`/`cycle_stack_back` 只指既有叠放组的正/反切换，**不是加选**，前端与后端都不得借其名做加选。加选、确认、取消的新动作枚举值与键位尚未冻结（ADR 0005 要求另行核对冲突，本增补不注册、不占用任何组合），样例中 `newActions` 为空并锁住这一点。未来新增动作须先扩枚举并明确旧绑定表的处理：旧端收到表外动作按既有命令体反序列化规则以 `invalid_argument`（`request`/`invalid_request_shape`）拒绝，绝不静默映射为 `cycle_stack`；新增后整表设置的重复/保留/回滚不变量（见“热键”一节）同样适用。

### 兼容与安全降级

`CONTRACT_VERSION` 仍为 `1.0.0`（两端常量、两个样例文件头一致），v1 的 10 命令、4 事件、10 错误码不动，M2 是并列的新样例而非替换。旧前端不认识两个新事件名即不订阅，旧后端收到新命令名会被框架拒绝——两者都必须安全降级：新前端首次调用 M2 命令失败（未知命令、未实现或未授权）即标记 M2 不可用，隐藏标签与加选提示、停用切换/移出意图，并且**不得**从 `list_windows` 猜组状态、不得改走 `cycle_stack` 猜测激活、不得因握手 `compatible=true` 就重试假定支持。形状合规但语义被拒的快照（旧推送、跨会话、复活、隐私回退）按消费端规则丢弃并保持遮蔽，直到可信拉取。

### 尚未冻结（实施单或决策单决定，不在本增补偷定）

加选确认/取消的触发通道与键位、新热键动作枚举名、`group-tab` 窗口本身的形态/位置/生命周期、受信静态图标通道、舞台事件与拖放。提示按钮若未来出现，只能提交绑定轮次与期望版本的意图，由后端按选态机复核——该通道本身没被本契约冻结。加选手势本身也可能改为“编组模式内点选窗口”（原型试验中，如采纳将修订 ADR 0005），届时窗口上的选中序号需由后端原生绘制或另行增补契约，因为现有 `SelectionSnapshot` 只含计数。

## M3a 托盘开关与撤销提示（#169 增补：契约已定义，尚未注册接线）

依据 ADR 0008（M3a 先行交付、托盘开关控制自动适配、提示提供撤销、关闭再重开不追溯、提示不得抢焦点）、ADR 0007（开发阶段默认关闭，经用户审合正式开放后沿用 ADR 0004 默认开启）、ADR 0004（设置首页放运行状态、自动适配开关与暂停；正式开放后默认开启）、ADR 0003（先验证影响接口的风险再锁定契约）与 ADR 0006（分工）。本增补是 ADR 0007 的 L2「契约变更」：先合契约与双端共享样例，后派实施。

**盘点结论（为什么必须新增跨端形状，而不是复用既有接口）：** 现有原生托盘（`wm-core::tray` 的 `TrayMenuAction`/`TrayRuntimeInputs`、`tray/mod.rs`、`runtime/tray_bridge.rs`）只有验收模式的「撤销上一步」、暂停/恢复与退出，没有自动适配开关；其暂停仅在验收演示且有活跃热键时才有作用对象。既有 `undo_last` 是**无绑定**命令（空请求、撤销最新已提交组），托盘撤销同样无绑定，提示若直接复用它，过期或被取代的提示会误撤其他操作。76 的内部令牌是不可序列化、不可伪造的 `Arc` 身份，不跨 IPC（见“UndoState”一节），对外 `UndoState` 也没有轮次/令牌字段。因此 M3a 必须新增最小的绑定形状：开关/暂停快照、提示快照（含不透明撤销令牌与修订号）与绑定式撤销命令。

**状态边界（先读这一段，避免误以为已接线）：**

| 已由本增补锁定 | 明确未做（契约合入后的实施单） |
| --- | --- |
| 共享样例 `app/ui/src/ipc/fixtures/m3a-auto-fit-v1.json`：6 个拟注册命令、2 个拟注册事件的请求/响应/负载、枚举、禁用字段清单、授权矩阵、正反例与状态场景。既有 `contract-v1.json` 与 `m2-group-v1.json` 一字未改 | 不注册这 6 个命令与 2 个事件；不改 `CONTRACT_VERSION`（仍 `1.0.0`）；不改 `capabilities/default.json`；不新增托盘菜单项、不建提示窗、不改产品界面与运行时 |
| 双端测试镜像校验器与消费端参考状态机（TS：`m3a-auto-fit-mirror.ts` + `m3a-auto-fit-contract.test.ts` + `m3a-auto-fit-state-machine.test.ts`；Rust：`app/src-tauri/src/ipc/m3a_contract_fixture/` 子模块 `shapes`/`shape_tests`/`state_machine`，`ipc/mod.rs` 仅增一行 `#[cfg(test)]` 声明）：形状校验、正反例独立断言、逐步状态场景 | 真实/模拟适配器不新增 M3a 方法；后端不按本契约枚举开关态、不发事件、不核验真实窗口；提示窗的窗口形态、不激活创建方式与前端界面留待实施单与 #171 |

### 留在原生与必须跨端的边界

| 交互 | 归属 | 理由 |
| --- | --- | --- |
| 托盘菜单项、勾选态、图标与 tooltip、菜单事件分发 | 原生（`wm-core::tray` 纯呈现 + `tray/mod.rs` 主线程接线） | 托盘是系统原生菜单，前端窗口不得冒充；开关的点击意图在原生侧产生 |
| 提示窗的创建、显示与**绝不激活/不抢焦点**保证 | 原生：后端创建的提示窗必须以不激活方式显示（不请求前台、不夺输入焦点）；前端提示视图**绝不得主动 `focus()`、不得以显示提示为由请求窗口激活** | 焦点归属是平台保证，前端调用无法自证；ADR 0008 要求用保持输入的另一窗口核对前台与焦点未被夺走 |
| 开关意图的存储、暂停标志、生效判定（开关 ∧ 未暂停）、新窗适配资格复核 | 原生后端 | 只有后端能判定身份、权限与交互状态；前端快照只是只读回读 |
| 开关/暂停只读状态展示、提示展示（计数与撤销按钮）、撤销结果反馈 | 跨端（本增补形状） | 前端需要据可信快照渲染，且撤销意图必须绑定到具体一轮适配操作 |
| 自动适配开关的**切换命令** | **不设前端命令**（只读拉取 + 事件） | 最小权限：切换是原生托盘的事，前端多一个可写开关命令只会扩大攻击面；设置首页将来若要放开关视觉，也只能展示回读态，切换仍走托盘，直到另行增补契约 |

### 开关、暂停与组合态

`AutoFitSnapshot`（`get_auto_fit_state` 响应与 `ipc://auto-fit-state-changed` 负载，共享样例为字段真源）：

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `contractVersion`、`sessionId` | string | 会话标识后端重启后必变、跨会话不复用；版本号跨会话不可比 |
| `switchEnabled` | boolean | 用户在原生托盘开关上的意图（长期偏好）。开发阶段（ADR 0007 开发开关）默认 `false`；经用户审合正式开放后默认 `true`（ADR 0004/0008）。该默认值是发布进程行为、不上线缆，前端必须渲染快照实际值、绝不硬编码默认 |
| `paused` | boolean | **有效暂停**：后端已按 `TrayRuntimeInputs::effective_paused` 语义折叠（无可暂停功能时恒 `false`，不把无意义的原始标志透传）。暂停是运行期临时停用，不是用户偏好 |
| `effectiveEnabled` | boolean | 是否真正允许新窗自动适配。两端校验器强制 `effectiveEnabled == switchEnabled && !paused` |
| `stateVersion` | number（≥1） | 本会话内单调递增；每次开关切换或暂停变化 +1 |
| `changedAtMs` | number | 仅诊断，任何端不得用它判序 |

组合态（前端展示派生、原生呈现必须同时可辨识两个维度，任一维度不得覆盖另一维度）：

| `switchEnabled` | `paused` | `effectiveEnabled` | 语义 |
| --- | --- | --- | --- |
| `false` | `false` | `false` | 开关关闭：新窗保持原状 |
| `true` | `false` | `true` | 开启且未暂停：仅刚出现、已核实的新窗可适配 |
| `true` | `true` | `false` | 开关仍开启但运行暂停：呈现为「已暂停（开关仍开启）」，不改写开关意图；恢复后立即按开关生效 |
| `false` | `true` | `false` | 两者皆关停：呈现以开关关闭为主、暂停仍可辨识；解除暂停不自动打开开关 |

后端义务：关闭开关期间的新窗不补适配，**重新开启不追溯已有窗口**（ADR 0008）；开关切换与暂停切换都不改变既有撤销栈、不使已展示提示的撤销失效（开关/暂停只管未来适配资格，不管已发生适配的撤销权）；暂停不回滚、不补做任何窗口。实施单须注意现状 `tray_bridge::has_pauseable_feature` 仅在验收演示且有活跃热键时为真，接线 M3a 时须把自动适配纳入可暂停功能集合，否则 `paused` 将恒按有效暂停折叠为 `false`——该运行时扩展不在本增补范围，属未验边界。

### 路径、消费者、权限与寿命

| 路径 | 生产者 → 消费者 | 权限（实施单必须落实） | 寿命 |
| --- | --- | --- | --- |
| 开关状态 | 原生托盘意图/暂停标志 → `ipc://auto-fit-state-changed` 事件与 `get_auto_fit_state` 拉取 → `main` 窗口只读展示 | 只有 `main` 标签可订阅/调用（本增补拟定标签，实施单核实 Tauri 实际形态）；定向投递 `main` | 整个后端会话；会话重启由可信拉取重置基线 |
| 提示展示 | 后端在一次自动适配成功后 → `ipc://auto-fit-toast-changed` 事件与 `get_auto_fit_toast_state` 拉取 → `auto-fit-toast` 提示窗 | 只有将来获准的 `auto-fit-toast` 标签可订阅/调用；禁止全局广播，不得照搬撤销状态的全局发送 | 一次适配一轮提示（见下方相位机），至终态墓碑 |
| 绑定撤销 | 提示窗点击 → `undo_auto_fit_toast`（携带期望会话/提示/令牌/修订）→ 后端按检查顺序复核后只撤销绑定组 → 标签按响应快照更新 | 命令调用方必须是获准标签；框架给出的调用方标签是唯一凭据，前端自报标签名不算授权 | 单次意图止于响应应用 |
| 空面隐藏通知 | 提示窗已无展示内容（本地隐藏后）→ `report_toast_surface_empty`（携带会话与已观察水位）→ 后端复核后以不激活方式隐藏 `auto-fit-toast` 窗口（已隐藏则幂等）→ 标签按响应处置 | 仅 `auto-fit-toast` 标签，与提示展示同权；不授予前端 `core:window:allow-hide` 一类窗口权限，隐藏动作由后端原生执行 | 单次通知止于响应应用；后端超时兜底独立于本通知始终生效 |

权限落点分三层、缺一不可（沿 M2 先例）：① 独立能力文件只授获准标签最小 `listen`/`unlisten`；② 后端只向获准标签定向投递（`emit_to` 一类），开关事件只到 `main`、提示事件只到 `auto-fit-toast`，互不串扰；③ 每条 M3a 命令在读任何状态前先核验框架调用方标签，未授权直接拒绝且不回带任何快照，复用既有错误形状 `invalid_argument { field: "caller", reason: "unauthorized_caller" }`（样例 `errors` 段锁定，与 M2 同形）。授权矩阵（样例 `authorization` 段，8 动作 × 4 标签笛卡尔全覆盖）在双端测试中锁定：`get_auto_fit_state` 与开关事件仅 `main`；`get_auto_fit_toast_state`、`undo_auto_fit_toast`、`set_auto_fit_toast_hold`、`open_main_for_undo`、`report_toast_surface_empty` 与提示事件仅 `auto-fit-toast`；`main` 与 `group-tab` 调用束缚式命令一律拒绝，`other-view` 一律拒绝。**既有全局事件 `ipc://undo-state-changed` 携带完整 `UndoState`（含 `lastFailure.windowId` 与原始 `reasonCode`），绝不得投递或暴露给 `auto-fit-toast` 提示窗**——提示窗只订阅定向投递的脱敏提示事件（`ipc://auto-fit-toast-changed`），开关状态事件亦只到 `main`；该投递隔离的运行时落实（含全局事件不得广播到提示标签的核对）留待 #170 实施单，本契约只冻结边界、不冒充已落实。

提示窗的不激活保证由原生端承担：创建方式（不激活显示）、不抢焦点、关闭后不夺回焦点均属实施单的平台职责，本增补只冻结前端禁令——前端提示视图绝不得主动 `focus()` 或以显示为由请求激活，前端代码评审（#171）须核对这一读路径。

### 线缆形状（共享样例为字段真源）

`AutoFitToastSnapshot`（提示展示的全部跨端信息，只有计数与不透明标识，没有窗口身份）：

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `contractVersion`、`sessionId` | string | 同上 |
| `toastId` | string（非空） | 一轮适配提示的标识，同会话不复用 |
| `toastSeq` | number（≥1） | 本会话内单调递增的签发序号：每签发新一轮提示严格 +1（不同提示必不同号，同提示各修订同号）。跨提示判序只用它、与 `revision` 组成 `(sessionId, toastSeq, revision)` 字典序；`issuedAtMs`/`expiresAtMs` 同毫秒或时钟回拨时仍可判序 |
| `undoToken` | string（非空） | 不透明撤销绑定令牌：前端只原样回显、不可伪造，后端只按它查找绑定组；它不是 76 的内部 `Arc` 令牌本体，内部令牌永不跨线 |
| `revision` | number（≥1） | 本提示内单调版本：签发为 1，每次相位变化 +1；与 `AutoFitSnapshot.stateVersion` 是不同聚合、不可互比 |
| `phase` | `"shown" \| "consumed" \| "expired" \| "superseded" \| "undo_failed" \| "closed"` | 见下方相位机。`closed` 是失败提示在主窗侧收尾后的终态（重试成功或放弃），与 `consumed`（直接撤销成功）区分 |
| `held` | boolean | 鼠标悬停保活标志（见悬停一节）。双端校验器强制：`held=true` 当且仅当 `phase="shown"` 且 `expiresAtMs == issuedAtMs + 60000` |
| `fittedSize` | `{ width, height }`（可选，缺省允许） | 适配后的窗口尺寸，逻辑像素正整数（宽高均 ≥1）。可省略/缺省时快照完全可用；只许在这两个字段内精确出现，禁止位置、应用名或窗口身份旁路（见下方禁用字段） |
| `failureCategory` | `"window_closed" \| "blocked_by_system" \| "moved_by_user" \| "unknown"`（仅失败态） | 撤销失败的最小脱敏分类，只由既有 `lastFailure.reasonCode` 经映射表产生。双端强制：`phase="undo_failed"` 时必有此字段，其余相位必无 |
| `issuedAtMs`、`expiresAtMs` | number / number \| null | 后端时钟签发与截止（Unix 毫秒）。除失败保留态外强制 `issuedAtMs < expiresAtMs <= issuedAtMs + 60000`（硬上限）。`undo_failed` 时 `expiresAtMs` 恒为 `null`（不自动超时，优先于常规短超时与硬上限）。有效期数值（时长）是后端策略、不上线缆，前端只读截止时刻、绝不硬编码时长。两字段只供展示到期与诊断，**严禁用于跨提示判序**（原则同 M2 对 `changedAtMs` 的约定），判序一律用 `toastSeq` |
| `affectedCount` | number（≥1） | 本轮适配影响的窗口计数（M3a 单窗适配恒为 1）；没有适配成功的窗口不产生提示 |
| `changedAtMs` | number | 仅诊断 |

禁用字段（样例 `forbidden_fields` 清单锁定，双端校验器在每一解析路径**递归**强制拒绝，命中整快照/整响应拒绝，无任何例外子树）：`title`、`windowTitle`、`appName`、`appId`、`appPath`、`path`、`url`、`hwnd`、`pid`、`processId`、`handle`、`windowId`、`visibleBounds`、`iconUrl`、`iconPath`、`previewRef`、`screenshot`、`screenshotPath`、`uia`、`keyContent`、`contentText`、`x`、`y`、`left`、`top`、`right`、`bottom`、`position`、`origin`、`bounds`、`rect`、`workArea`、`screenSize`、`monitorRect`、`appKey`、`undoState`、`lastFailure`、`reasonCode`。提示与请求都不得携带窗口身份、位置或几何旁路——前端不需要知道是哪个窗口、它在哪里，只需要计数、适配尺寸与令牌。`fittedSize` 内只精确允许 `width`、`height` 两个字段（多了即拒、缺了即拒、非正即拒），这条精确键集检查与递归禁用检查叠加：任何本来会被当作未知字段忽略的旁路键（位置类、身份类、额外尺寸类如 `dpi`）在 `fittedSize` 内一律拒收，在快照顶层则由禁用清单拒收。非清单内、非 `fittedSize` 内的未知字段按 v1 加法规则忽略。

拟注册命令（本增补只冻结形状，不注册）：

| 命令 | 请求 | 响应 | 语义要点 |
| --- | --- | --- | --- |
| `get_auto_fit_state` | `{}` | `{ autoFitState: AutoFitSnapshot }` | 仅 `main`；后端以框架调用方标签鉴权后回读当前快照 |
| `get_auto_fit_toast_state` | `{}` | `{ toast: AutoFitToastSnapshot \| null }` | `null` = 本会话从未签发过提示；签发过则返回最新一轮（含终态墓碑），前端据此对账而非猜测 |
| `undo_auto_fit_toast` | `{ sessionId, toastId, undoToken, expectedRevision }`（期望值） | `{ result, toast }`，形状见下 | 绑定式撤销：只允许撤销该提示绑定的那一组已提交历史；任何不合都不撤销其他操作。响应**不回传完整 `UndoState`**（见下） |
| `set_auto_fit_toast_hold` | `{ sessionId, toastId, undoToken, expectedRevision, action: "hold" \| "release" }` | `{ result, toast }`，见悬停一节 | 仅 `auto-fit-toast`：鼠标进入/离开的悬停保活 |
| `open_main_for_undo` | `{ sessionId, toastId, undoToken, expectedRevision }` | `{ result, toast }`，见开主窗一节 | 仅 `auto-fit-toast`：仅当前失败提示可请求原生打开并聚焦主窗撤销处 |
| `report_toast_surface_empty` | `{ sessionId, lastToastSeq, lastRevision }`（已观察水位） | `{ result, toast }`，见空面隐藏一节 | 仅 `auto-fit-toast`：提示面已空时通知后端以不激活方式隐藏空面；请求不含任何窗口标签或目标字段 |

`undo_auto_fit_toast` 响应：`result ∈ undone \| undo_failed_retry_required \| already_consumed \| expired \| superseded \| stale_state \| busy`；`toast` 为该提示处置后的快照（`null` 只允许配 `stale_state`，即会话不存在或该轮提示在本会话未知时、不泄露跨会话快照）。**响应不携带 `undoState`**：完整 `UndoState`（含 `lastFailure.windowId` 与原始 `reasonCode`）只允许出现在 `main` 的 v1 通道（`get_undo_state`/`undo_last`/`retry_undo`/`abandon_undo` 与 `ipc://undo-state-changed`，既有形状一字不动），该全局事件**绝不得投递或暴露给 `auto-fit-toast` 提示窗**（运行时隔离留 #170 落实，见上文权限隔离），提示窗只收脱敏后的 `toast` 快照——双端校验器对提示快照与束缚式响应递归拒绝 `undoState`/`lastFailure`/`reasonCode`/`windowId`（样例反例锁定）。失败结果以 `toast.failureCategory` 表达（映射见下）。结果与快照相位的耦合由双端校验器强制（样例反例锁定）：

| `result` | `toast.phase` | 语义 |
| --- | --- | --- |
| `undone` | `consumed` | 绑定组已全程恢复成功（与现行 `execute_undo_last` 全程执行、返回终态的运行时行为一致；恢复中间相位与最终 `UndoState` 只发 `main`，不回带提示窗） |
| `undo_failed_retry_required` | `undo_failed` | 绑定组恢复整轮失败；提示转入失败保留态（不自动消失、`expiresAtMs: null`、带脱敏 `failureCategory`）；后续重试/放弃走既有 `retry_undo`/`abandon_undo`（`main` 独占调用），提示不再可点撤销 |
| `already_consumed` | `consumed` \| `undo_failed` \| `closed` | 重复点击/迟到响应：幂等反馈，绝不再次撤销 |
| `expired` | `expired` | 已过截止时刻（后端时钟 `now >= expiresAtMs` 为界）；绑定组可能仍在历史中，过期提示也绝不撤销它 |
| `superseded` | `superseded` | 已被更新的适配操作取代（见相位机） |
| `stale_state` | `null` 或任意相位快照 | 会话/提示/令牌/期望修订不合期望值，未消费提示，并回带当前快照供对账（`toast: null` 时不回带） |
| `busy` | `shown` | 有未完成操作（后端内部 `UndoState` 非待命，前端只见提示未被消费）；提示不消费、修订不变，前端可再次点击 |

**失败分类映射（后端义务，双端参考映射与样例 `failure_category_mapping` 表对拍）：** 后端在绑定撤销整轮结束于待重试时，取既有 `UndoState.lastFailure.reasonCode` 按下表映射为 `failureCategory`，原始码不透传。映射据 `crates/wm-win/src/window_restore.rs` 第 85-94 行 `RestoreFailureReason::code()` 的实发稳定码（`window_gone`、`elevated_window`、`state_mismatch`、`identity_mismatch`、`hidden`、`cloaked`、`api_failure` 及快照/写入透传码）与运行时 `win32_backend` 实发码逐项核对，并含既有权限类码：`window_gone`/`window_not_found`/`process_gone` → `window_closed`；`elevated_window`/`blocked_by_uipi`/`access_denied`/`snapshot_access_denied`/`permission_denied`/`restore_blocked`（系统权限/提权类）→ `blocked_by_system`；专属明确用户移动证据码 `moved_by_user` → `moved_by_user`；`state_mismatch`/`identity_mismatch`/`hidden`/`cloaked`/`api_failure` 在表内显式映射为 `unknown`（它们只证明读回状态、窗口身份或可见性不符，绝不能凭空推断为用户移动）；其余一切缺失/未识别码（含泛型 `restore_failed`）同样降级 `unknown`。样例表与双端测试显式包含并断言：`window_gone → window_closed`、`elevated_window → blocked_by_system`、`moved_by_user → moved_by_user`、`state_mismatch → unknown`、`identity_mismatch → unknown`。表随样例锁定，新增映射须同时改样例表与双端参考映射。

正常竞态（过期、被取代、重复、忙、栈变化）一律走结果枚举表达、不抛错，未授权与纯形状错误才走既有 `IpcError`。实施时不得再为同一竞态另造错误码覆盖结果枚举。

**后端检查顺序（契约义务，实施单不得重排）：** ① 框架调用方标签鉴权（未授权 → `unauthorized_caller`，不回带快照）→ ② 请求形状（参数收 `serde_json::Value`、体内反序列化，失败按 v1 约定 `invalid_argument`/`invalid_request_shape`）→ ③ `sessionId` 核对（不合 → `stale_state` + `toast: null`）→ ④ 按 `toastId` 在本会话墓碑索引中查找（从未存在过的标识 → `stale_state` + `toast: null`；已取代/已过期/已消费的旧轮必须能查到其终态墓碑，见下方保留规则）→ ⑤ `undoToken` 核对（不合 → `stale_state` + 当前快照，不消费；令牌是伪造防线，必须先于一切相位判定）→ ⑥ 相位终态：该提示已是 `consumed`/`undo_failed`/`closed`、`expired`、`superseded` 且 `expectedRevision <= revision` 时，直接回对应精确结果（`already_consumed` / `expired` / `superseded`，终态期望值大于当前修订属伪造未来值 → `stale_state` + 当前快照）——终态判定必须在修订相等核对之前，否则以签发修订发出的迟到请求必然在到达终态分支前先被判 `stale_state`，三种精确反馈永远不可达 → ⑦ 活跃态核对：`expectedRevision == revision` 不合 → `stale_state` + 当前快照，不消费 → ⑧ 到期判定（`shown` 且后端时钟已达截止 → 先推进为 `expired` 并 +修订，再回 `expired`）→ ⑨ 忙判定（`UndoState.phase != idle` → `busy`，不消费）→ ⑩ 绑定组仍是最新可撤销组判定（不是最新且非本提示已消费 → 推进为 `superseded` 并 +修订，回 `superseded`，绝不改撤最新组）→ ⑪ 接受：推进为 `consumed` 并 +修订，只对绑定组执行恢复全程，按终态回 `undone` 或 `undo_failed_retry_required`。

### 悬停保活 `set_auto_fit_toast_hold`（仅提示窗）

请求必带 `sessionId`、`toastId`、`undoToken`、`expectedRevision`（对当前快照的期望修订）与 `action: "hold" | "release"`；无任何前端时间戳字段，时刻一律后端时钟。响应 `{ result, toast }`，`result ∈ held \| already_held \| released \| already_released \| expired \| superseded \| already_consumed \| stale_state`，耦合由双端校验器强制：`held`/`already_held` → `shown` 且 `held=true`；`released`/`already_released` → `shown` 且 `held=false`；`expired`/`superseded`/`already_consumed` → 对应终态相位（`already_consumed` 含 `consumed`/`undo_failed`/`closed`）；`stale_state` → `null` 或任意快照。

后端语义（检查顺序同撤销命令的 ①~⑤，终态精确反馈同 ⑥，活跃态修订核对同 ⑦，之后）：

- `hold`（鼠标进入）：仅 `shown` 且未悬停时生效——置 `held=true`、修订 +1、`expiresAtMs` 置硬上限 `issuedAtMs + 60000`，即暂停常规短超时倒计时，但持续悬停也绝不能越过硬上限。已悬停再 `hold` → `already_held`（修订不变）。`shown` 但后端时钟已达当前截止 → 先推进 `expired`（+修订）回 `expired`。
- `release`（鼠标离开）：仅 `shown` 且悬停中时生效——置 `held=false`、修订 +1、新截止为 `min(后端处理时刻 + 2000, issuedAtMs + 60000)`（处理时刻即 `releaseAtMs`，由后端打戳）。未悬停再 `release` → `already_released`（修订不变）。`releaseAtMs + 2000` 恰等硬上限时不夹紧、超出时精确夹紧到硬上限；悬停中已达硬上限 → 先推进 `expired` 回 `expired`。
- 终态（`consumed`/`expired`/`superseded`/`undo_failed`/`closed`）一律不续活：`undo_failed` 的优先保留（`expiresAtMs: null`）不被悬停改变，悬停命令只回精确终态结果。
- 重复进出、旧 `expectedRevision`、伪造 `undoToken`、乱序响应都只回 `stale_state` 或幂等结果，绝不误延长（每次有效变化都必须过当次修订核对）、绝不卡住（无等待原语，处理即回）；并发快速进入/离开由后端单写者串行收敛，最终落点以最后一次有效命令的修订为准。
- 有效变化（`shown` 的 `held` 翻转或截止推进）使修订 +1 并经 `ipc://auto-fit-toast-changed` 向 `auto-fit-toast` 定向发出新快照；幂等重复不发伪变化（修订不变亦可经响应回带同快照）。

前端本地定时隐藏必须绑定 `(toastId, revision, expiresAtMs)` 三元组：定时器回调到达时仅当三元组仍与当前基线逐项相同才可隐藏，任一项已变（已被新修订延长）即视为过期定时器丢弃，绝不得误隐藏已延长提示（参考状态机以 `timerFire` 步建模，含“旧定时器触发不误隐藏”的新修订延长场景）。

### 打开主窗撤销处 `open_main_for_undo`（仅提示窗，最小意图）

请求同撤销的四字段绑定。仅当用户在**当前有效的失败提示**（`phase="undo_failed"` 且 `expectedRevision == revision`，令牌与会话皆合）上主动点击时，后端原生打开并聚焦 `main` 窗口的撤销处置处并回 `opened`（快照不变、修订不变，不触发任何重试/放弃）。结果枚举：`opened`（仅 `undo_failed`）\| `not_failed`（`shown`/`consumed`/`closed` 且期望修订不越过当前修订）\| `expired` \| `superseded` \| `stale_state`（未知轮、错会话、伪造令牌、期望修订不合含失败态旧修订）。已收尾的失败提示（`closed`）回 `not_failed`，不得借旧轮打开主窗。不接受任意导航目标参数（请求无目标字段、后端不透传自由文本跳转），不自动跳转（无点击不发命令、不自动聚焦），不激活提示窗，绝不隐式触发 `retry_undo`。`retry_undo`/`abandon_undo` 仍由 `main` 独占（既有命令权限不变）；设置页常规写入留 M5，本命令只定位撤销处置处。

### 提示窗空面隐藏通知 `report_toast_surface_empty`（仅提示窗）

提示窗是后端创建的不激活窗口：前端本地判定已无展示内容并隐藏自身视图后，若缺少后端确认，空白提示窗会滞留桌面。本命令让提示窗在视图变空时向后端报一次已观察水位，由后端复核后以不激活方式隐藏空面；前端不因此获得任何窗口隐藏权限（不授予 `core:window:allow-hide` 一类权限，请求也不含任何窗口标签或目标字段），隐藏动作始终由后端原生执行。ADR 0011 的提示叠放（最多两条、旧条跑完剩余时间、`undo_failed` 不被挤掉）上线后，隐藏时机必须与前端显示状态一致，故空面报告只能在水位与后端当前最新提示精确对齐时才可隐藏，绝不凭旧空面藏掉新提示。

请求 `{ sessionId, lastToastSeq, lastRevision }`：`sessionId` 为前端已同步的会话标识（非空字符串）；`lastToastSeq`、`lastRevision` 为非负整数，代表前端已观察到的最高水位，须满足不变量 `(lastToastSeq == 0) == (lastRevision == 0)`——全 0 表示本会话仅见过 `toast: null` 初始空态，二者皆 ≥1 表示已观察到对应轮次与修订。两端校验器都强制此不变量与禁用字段递归拒绝（样例反例锁定水位 `(0,1)`/`(1,0)`、空会话、负数与禁用字段）。

响应 `{ result, toast }`，`result ∈ hidden | still_active | stale_state`，`toast` 为后端当前最新提示快照（沿用既有禁用字段递归拦截，双端校验器强制下表耦合）：

| `result` | `toast` | 语义 |
| --- | --- | --- |
| `hidden` | `null`，或相位为 `consumed` / `expired` / `superseded` / `closed` | 后端确认当前已无须展示：以不激活方式隐藏 `auto-fit-toast`（已隐藏则幂等）。`shown` 且未悬停且后端时钟已达截止时，先同步推进为 `expired`（修订 +1）再回此结果 |
| `still_active` | 必非 `null`，相位为 `shown` 或 `undo_failed` | 水位匹配，但后端当前最新提示仍须展示（`undo_failed` 常驻，或 `shown` 悬停中/未到期），拒绝隐藏 |
| `stale_state` | `null` 或任意相位快照 | 会话不合（`toast: null`），或水位与后端当前最新水位不符（新轮已签发、或迟到 `hold` 已推进修订），拒绝隐藏并回带当前快照供对账 |

**后端检查顺序（契约义务，实施单不得重排）：** ① 框架调用方标签鉴权（未授权 → `unauthorized_caller`，不回带快照）→ ② 请求形状（参数收 `serde_json::Value`、体内反序列化，失败按 v1 约定 `invalid_argument`/`invalid_request_shape`；含 `(0,0)` 水位不变量与禁用字段校验）→ ③ `sessionId` 核对（不合 → `stale_state` + `toast: null`）→ ④ 当前最新水位对比（无提示时 `(0,0)` 匹配；有提示时仅 `(toastSeq, revision)` 相等匹配，不合 → `stale_state` + 当前快照）→ ⑤ `shown` 到期检查（未悬停且后端时钟 `now >= expiresAtMs` 时，先推进为 `expired` 并修订 +1）→ ⑥ 相位判定（`shown`/`undo_failed` → `still_active`；其余终态或无提示 → 不激活隐藏 `auto-fit-toast` 并回 `hidden`）。

**兼容与后端超时兜底：** `CONTRACT_VERSION` 仍为 `1.0.0`，本命令是并列的新形状而非替换既有命令。旧后端未注册该命令时，前端安全降级：首次调用失败（未知命令、`not_implemented`、未授权或形状不合）即标记空面通知不可用，不重试假定支持，改依赖后端兜底。后端始终保留独立超时同步失败兜底（前端同步失败或异常时按后端时钟清理滞留的空白提示窗），本命令只是让正常路径的隐藏时机与前端显示状态对齐，不得用它替代兜底、也不得因前端报告而延长或跳过兜底清理。运行时隐藏的原生落实（不激活隐藏方式与幂等）留待实施单，本增补只冻结形状与检查顺序、不冒充已落实。

### 提示相位机与生命周期（后端义务）

- 签发：一次自动适配写窗成功且回读确认后，后端才为该已提交组签发提示（`shown`、修订 1、`toastSeq` 为本会话下一序号、`affectedCount` 为实际影响数、截止时刻按后端策略）。未提交/未影响的适配不产生提示。
- `shown → consumed`：绑定撤销被接受（第 ⑪ 步），或绑定组被其他路径（托盘/热键的无绑定 `undo_last`）实际消费时，后端必须同步把该提示推进为 `consumed` 并发事件——其他路径的消费不得让旧提示还停在可点状态。
- `consumed → undo_failed`：恢复路径上的允许推进。绑定撤销的恢复整轮结束于待重试时修订 +1 并发事件，`expiresAtMs` 置 `null` 并带 `failureCategory`（映射见上）——失败态优先于常规短超时与 60000ms 硬上限、不自动消失，拉取（`get_auto_fit_toast_state` 返回该墓碑）与重连恢复都必须恢复这一常驻展示；成功则保持 `consumed`。`undo_failed` 之后不经提示重试、不经提示再次撤销（点击只回 `already_consumed`），重试/放弃走 `main` 的既有命令。
- `undo_failed → closed`：失败提示的收尾终态。仅重试再次失败时保留 `undo_failed`（修订 +1、按最新失败刷新 `failureCategory`）；`main` 侧重试成功或放弃（`abandon_undo`）则转 `closed`。转 `closed` 时去 `failureCategory`、恢复数值截止（至多硬上限）、修订 +1 并发事件，前端据此关闭失败提示；`closed` 之后悬停/撤销/开主窗一律只回精确终态结果，绝不复活。
- `shown → expired`：后端时钟到达截止时刻。前端本地计时只负责隐藏（本地时钟判定 `now >= expiresAtMs`），不自行推进相位；点击一律以后端判定为准（第 ⑧ 步）。
- `shown → superseded`：更新的自动适配提交使绑定组不再是最新可撤销组时（包括新一轮提示签发、或非提示路径提交了新的撤销组）。旧提示的撤销按钮此后只会得到 `superseded`。
- 终态墓碑：`consumed`/`expired`/`superseded`/`closed` 为终态，`undo_failed` 为可收尾的保留态（只可经上条转 `closed`）；恢复路径上的 `consumed → undo_failed` 除外。后端在同会话内维护一份按 `toastId` 索引的墓碑表，保留本会话每一轮提示的终态快照至会话结束（轮数与桌面适配次数同量级）；新 `toast-2` 取代 `toast-1` 时明确把 `toast-1` 记为 `superseded` 墓碑入表，迟到请求按检查顺序第 ④ 步查到墓碑即可精确回 `superseded`/`expired`/`already_consumed`。`get_auto_fit_toast_state` 只回最新一轮供展示对账，不承担按标识查找。真正从未在本会话签发过的 `toastId`（含跨会话标识）才回 `stale_state` + `toast: null`。开关关闭、暂停、窗口关闭都不直接改变提示相位：开关/暂停只影响未来资格，绑定组失效/被消费才按上述规则推进。
- 并发：同一提示的重复点击靠后端单写者检查顺序收敛（先到者消费、后到者 `already_consumed`）；前端本地防抖只是体验优化，不作正确性依据。

### 消费端同步语义：本地代次/时钟不跨线，跨端版本才跨线

上线的只有 `sessionId`/`toastId`/`toastSeq`/`undoToken`、`stateVersion` 与 `revision`。纯本地字段禁止发送、禁止后端依赖：订阅代次、拉取同步令牌、本地时钟时刻、待发意图、提示展示态、监听句柄。参考状态机活在双端测试里（不是产品代码），规则如下（场景见样例 `state_scenarios`，双端逐步对拍）：

1. **换订阅即重同步，且监听不得泄漏**：建立新订阅代次时清空两聚合基线、待发撤销意图与在途拉取令牌、显示回未知；高水位只保留作跨代次比较，旧代次推送与旧响应一律丢弃且不触碰新代次状态。并发重订阅须建模为开始（`beginSubscribe`）/完成（`completeSubscribe`）/迟到监听落定（`resolveStaleListen`）：只有最新开始的那一代次完成时才落定当前句柄，较早代次的完成或迟到返回一律立即退订、计入审计且绝不覆写当前句柄；两种返回顺序（旧先、新先）都不得泄漏监听。
2. **推送不能重置会话**：同会话本代次推送按 `(sessionId, toastSeq, revision)` 字典序应用——`toastSeq` 更大即新一轮取代，不以任何毫秒时间戳判序；同轮内修订更高才推进、同修订按重复丢弃、更低按过期丢弃；跨会话推送一律丢弃。只有本代次可信拉取能切换会话基线（接受新会话的低版本）；开关拉取切换到新会话时必须同步清空旧会话的提示高水位与基线（已知当前会话之后，旧会话提示推送按错会话拒绝，绝不复活）。拉取入口先验代次与捕获的拉取令牌，不合只计丢弃、不动任何基线。
3. **提示取代、墓碑与 null 不误擦**：终态提示面前同轮 `shown` 复活一律丢弃（`consumed → undo_failed` 的同轮推进除外）。撤销/悬停/开主窗响应携带的提示快照若不比当前基线新（迟到的取代/重复响应），只记录结果，不回滚当前提示（提示窗没有也拿不到完整 `UndoState`，失败可见信息只有脱敏 `failureCategory`）。`toast: null` 的响应（`stale_state`）绝不擦除当前展示：仅当当前基线正是本次意图的目标轮（`toastId` 与 `toastSeq` 皆同）时才可清空，已被更新轮次取代时必须保留新提示。拉取期间已应用本代次推送（推送在拉取同步期间推进基线）时，迟到的 `pullToast(null)` 不得清空该提示，按过期拉取丢弃；无此推进时可信 `null` 才清除展示基线。
4. **本地时钟只隐藏、不裁决，且定时器绑定三元组**：本地隐藏定时器必须绑定 `(toastId, revision, expiresAtMs)`，回调时三元组与当前基线不一致即为过期定时器、丢弃计数（绝不误隐藏已延长提示）；一致时才隐藏。本地时刻达到 `expiresAtMs` 同样只隐藏、点击本地拦截；后端仍以其时钟裁决，前端不得用本地判定冒充相位推进。`undo_failed` 无本地截止、不设自动隐藏定时器。
5. **点击与悬停意图单发**：撤销点击仅当前基线为 `shown` 且未到期且无在途撤销意图时记本地待发意图（含目标 `toastSeq` 与修订）；鼠标进入记悬停 `hold` 意图、离开记 `release` 意图（快速进出以最后一次本地意图为准，在途响应按基线判序收敛、绝不卡住）；开主窗仅当前基线为 `undo_failed` 时记意图。其余本地意图计忽略。响应只认本代次：过期代次响应丢弃且不清新代次意图。`busy` 响应不清提示（仍可再点）；其余结果以响应快照为准更新展示（按第 3 条的 null 规则）。
6. **开关展示派生**：只读派生 `unknown`（无基线）/`unavailable`（M3a 不可用）/`off`（`switchEnabled=false`）/`paused`（开关开但暂停）/`on`（有效开启），不回写任何状态。

### 兼容与安全降级

`CONTRACT_VERSION` 仍为 `1.0.0`，v1 的 10 命令、4 事件、10 错误码与 M2 增补一字不动，M3a 是并列的新样例而非替换。握手 `compatible=true` 只说明 v1 核心形状可互通，**不代表 M3a 命令/事件已注册**。旧端不认识 M3a 事件名即不订阅，旧后端收到 M3a 命令名会被框架拒绝——两者都必须安全降级：新前端首次拉取 M3a 状态失败（未知命令、`not_implemented`、未授权或形状不合）即标记 M3a 不可用，隐藏提示、开关显示为不可用、停用撤销意图，并且不得从 `list_windows`/`get_undo_state` 猜开关态、不得把无绑定的 `undo_last` 当作提示撤销的替代品、不得因握手兼容就重试假定支持。重新订阅（前端重挂载）才允许重新拉取判定。形状不合的事件按 v1 约定走 `onContractViolation` 报告，不进业务回调。

### 尚未冻结（实施单或决策单决定，不在本增补偷定）

提示窗的窗口形态、位置与生命周期；不激活显示的平台创建方式；常规（未悬停）初始有效期时长数值（`release` 的 2000ms 与 60000ms 硬上限已在本增补冻结）；托盘开关菜单项的呈现细节（勾选/文案/tooltip，须满足“双维度可辨识”）；主窗撤销处置处的确切定位形态（`open_main_for_undo` 的聚焦目标）；自动适配纳入可暂停功能集合的运行时改造；`has_pauseable_feature` 与 M3a 的接线；重试/放弃入口在 M3a 最小界面的位置（契约只保证其经既有命令可达）。开关在设置首页的可写形态同样未冻结：本增补只给只读回读，若将来前端要直接切换开关，须另行增补契约。

## 一致性检查

共享样例 `contract-v1.json` 含：契约版本、`version_compatibility` 用例集、`enums` 段（每个枚举的全部线缆值，含错误码全集）、10 个命令的请求与成功响应（`set_hotkey_bindings` 另有 `command_variants` 的回滚响应样例）、4 个事件负载、`errors`（10 种错误各一，含三种热键拒绝）、`invalid_samples`（按 `kind` 分类的应拒绝形状：非法稳定码、相位不变量、条件必填、负数计数等；隐私窗带标题为例外——TS 侧整批拒收，Rust 侧入站反序列化直接抹掉标题，两端都保证标题不外泄）。

- Rust 测试（`app/src-tauri/src/ipc/` 内）：把每个样例反序列化进对应类型，再序列化回来与样例逐值比对；每个枚举用穷尽 match 从变体生成线缆值与 `enums` 段比对（加变体时 match 不穷尽、编译即红）；`invalid_samples` 按 kind 断言拒绝；版本用例断言两端同一判定表。
- 前端测试（`app/ui/src/ipc/*.test.ts`）：运行时校验器解析每个样例并逐字段重组后与样例深比对；模拟适配器在默认配置下逐命令产出必须等于样例响应；事件推送给订阅者的负载必须等于样例负载。
- 负例（实现阶段实测，输出随回报附上，不入仓）：把 Rust 与 TS 两端各改一个字段名（如 `windowId` → `window_id`）分别跑测试确认双端都变红，再改回。
- M2 增补（#153）：共享样例 `m2-group-v1.json` 独立于 `contract-v1.json`，双端测试共读同一份文件，分三层断言、不得混报——**形状层**：测试内镜像校验器逐字段重组/往返正例，`invalid_samples` 按 `kind` 独立断言拒绝（含禁用成员字段、URL/路径/`data:` 形图标引用、悬空当前项、解散/单成员活动组、激活未经回读确认、无组响应的非 stale 结果、请求缺参/空会话/零期望版本/错会话等），枚举与授权矩阵、热键兼容段与两端锁定值比对；**状态语义层**：测试内参考状态机逐步执行 `state_scenarios`/`selection_scenarios` 并断言每步期望（同版本可信拉取解遮蔽、旧订阅推送与旧拉取进不了新轮且不清除新一轮令牌、拉取中收到更新后旧拉取才闭环、跨会话重置与跨会话在途旧拉取、解散不复活且已解散旧组拉取不回滚已推进的新组、隐私翻转撤回与版本回退丢弃、成员移出后旧快照不恢复、并发重订阅两种返回顺序下监听均不泄漏、确认终态墓碑、未回读确认不抢先高亮）；**真实运行时层**：本增补未注册命令/事件、未改权限与窗口，真实调用方鉴权、定向投递、WebView 渲染、Win32 身份/隐私/提权复核与前台回读、静态图标提取均**未测**，留待实施单与主管 Windows 机械验收（ADR 0007），不得拿形状/模拟结果冒充运行时通过。
- M3a 增补（#169/#174/#186）：共享样例 `m3a-auto-fit-v1.json` 独立于前两份样例，双端测试共读同一份文件，同样分三层断言、不得混报——**形状层**：测试内镜像校验器逐字段重组/往返正例，Rust 枚举每个变体经 `serde_json::to_value` 实际序列化并往返与样例 `enums` 比对（禁止手写字符串自圆其说），失败分类映射表双端逐项对拍且未识别一律降级 `unknown`，`invalid_samples` 按 `kind` 独立断言拒绝（含有效开启的组合不变量、禁用隐私字段及位置/身份旁路键在快照/请求/响应各路径的递归拒绝、`fittedSize` 精确键集与正整数、硬上限与悬停不变量、失败态的 `expiresAtMs: null` 与分类有无、`undoState`/`lastFailure`/`reasonCode` 泄漏路径、空面水位 `(0,0)` 不变量与 `hidden`/`still_active` 响应耦合反例），禁用字段清单与授权矩阵（8 动作 × 4 标签全覆盖、按动作收窄）双端锁定比对；**状态语义层**：测试内参考状态机逐步执行 `state_scenarios` 并断言每步期望（正常命中与撤销成功、撤销失败待重试、重复撤销不重撤、提示过期不撤销、被更新适配取代且旧提示响应不回滚新提示、乱序/重复/旧代次推送丢弃、后端会话重置只能由可信拉取完成、旧端不可用时的安全降级、开关与暂停组合派生、忙不消费提示、并发重订阅在旧监听先返回与新监听先返回两种顺序下均不泄漏且不覆写当前句柄、`toast: null` 响应与迟到 null 拉取不误擦更新的提示、开关拉取换会话同步清空旧提示基线、同毫秒提示以 `toastSeq` 判序、悬停进入/离开的常规与硬上限精确边界与夹紧、持续悬停触顶过期、旧本地定时器不误隐藏新修订、快速进出乱序响应不卡住、失败提示常驻拉取与重连恢复及重试收尾、仅失败态开主窗）；两端测试末尾另断言每条审计丢弃计数至少被一个真实场景命中，防假覆盖；**真实运行时层**：本增补未注册命令/事件、未改托盘菜单与权限、未建提示窗，真实调用方鉴权、定向投递、`emit_to`、提示窗不激活保证与原生主窗聚焦、Win32 身份与交互状态复核、缓存命中写窗均**未测**，留待实施单与主管 Windows 机械验收（ADR 0007/0008），不得拿形状/模拟结果冒充运行时通过。

## 检查与真机清单

- `app/`：`npm ci`、`npm run lint`、`npm test`、`npm run build`
- `app/src-tauri/`：`cargo fmt --all -- --check`、`cargo clippy --workspace --all-targets --locked -- -D warnings`、`cargo test --workspace --locked`
- 回到 `app/`：`npm run tauri -- build --bundles nsis --ci --no-sign -- --locked`
- 真机：原 v1 任务不操作真实窗口、无平台调用。打包产物由主管在 Windows 上启动空壳冒烟（托盘出现、可退出），前端握手走真实适配器只验证版本判定通路；窗口/撤销/热键/设置的真实数据要到后续接入任务才有。本任务不勾选任何移动窗口类清单项。#153 M2 增补同样不触碰真实窗口、不新注册命令/权限/热键：由主管按 ADR 0007 在 Windows 上运行双端共享样例检查并核对失败路径，实际触窗验收留到实现单用自建隔离窗完成。#169 M3a 增补同样不触碰真实窗口、不新注册命令/权限、不建提示窗：由主管按 ADR 0007 在 Windows 上运行双端共享样例检查并核对失败路径与授权矩阵，提示不激活与托盘开关的实际触窗验收留到实施单用自建隔离窗完成（ADR 0008 过关场景）。

## 已知留白（后续任务处理）

- `list_windows` 的刷新时机与节流、图标引用的产生方式，归 75 接入任务。
- `undo_last` 不自动重试：失败一轮后停在 `retry_required`，由用户经 `retry_undo`/`abandon_undo` 决定（76 的令牌仍不出后端，命令在后端内部验轮次）。
- 事件单调序号（`list_windows`/`get_undo_state` 与事件流的对账）、操作来源 `kind` 与取消命令（M3 的探测/排布长操作才需要）留待后续任务以次版本加法加入；叠放切换的最小契约已由本文件“M2 临时组与加选提示”增补定义（成员、顺序、当前项、激活）但尚未注册接线，窗口形态、热键键位与图标通道仍按该节“尚未冻结”留待实施单。
- 热键弦规范化、冲突检测与批量重绑计划已由 78（#119）实现在 `wm-core`；接入任务 rebase 后把平台注册执行层接到本契约，逐项映射 `HotkeyError`/`RebindError` 与动作名表。外部占用在注册试探时发现，按回滚结果透传。
- 设置的持久化位置与旧库导入归设置存储任务；本契约只定形状。
