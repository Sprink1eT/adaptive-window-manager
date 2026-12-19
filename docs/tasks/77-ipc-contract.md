# 77 · 前后端 IPC 契约 v1 与前端模拟适配层

基线 `f354368`（#116、#117、#118 已合入），分支 `feat/77-ipc-contract`，PR 目标 `main`。先单独提交本任务书，再提交实现。读过 `AGENTS.md`、`docs/current/plan-v0.4-tauri.md`、主管交接“从需求到合并”一节、[75](75-window-snapshot.md)、[76](76-undo-history.md)。任务 78（热键纯逻辑，#119）已合入，本任务热键章节按其公共类型对齐，只读引用、不改 `wm-core`；因 78 落在本分支基线之后，接入任务 rebase 到含 78 的 main 后再做类型映射，本任务不提前编译依赖它。

> **2026-12-13 修订（对齐 78）：** 热键由单绑改为整表批量设置；新增稳定的热键错误码枚举与 78 的 `HotkeyError`/`RebindError` 对照表；保留组合只认 `Win+L` 且不编造冲突动作；绑定修改结果表达“目标表内部重复被拒绝 / 命中保留组合 / 注册失败已回滚”三种情形（详见“热键”小节）。

> **2026-12-13 修订（独立审查修复轮）：** 撤销补 `retry_undo`/`abandon_undo` 出口与 `failedCount`；样例新增 `enums` 段锁定每个枚举全部取值；请求参数改在命令体内反序列化，形状错误统一为 `invalid_argument`；事件权限收窄为只 listen/unlisten；隐私标题在 Rust 类型层强制（私有字段 + 构造校验 + 序列化兜底），稳定码格式两端校验；删除无定义的 `enabled` 字段；条件必填不变量两端校验；事件版本/形状违规改走 `onContractViolation` 回调明确报告。

> **2026-12-16 修订（#209，risk:L2）** 按 ADR 0013 以选择模式和授权组列表取代历史单组语义。仅新增共享样例，旧测试不会自动读取。

> **2026-12-15 修订（历史 #153 M2 增补，risk:L2）：** 新增“M2 临时组与加选提示”一节与共享样例 `app/ui/src/ipc/fixtures/m2-group-v1.json`，定义加选/确认/取消、组顺序与当前项、移出/解散、主动激活的消费者、权限、寿命与重连撤回语义。`CONTRACT_VERSION` 保持 `1.0.0`、既有 v1 命令/事件/错误不变；本增补只锁定契约形状与双端测试内参考状态机，**不注册新命令/事件、不改运行时权限、不建窗口、不注册热键**，生产接线留待契约合入后的实施单。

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

## M2 临时组与加选提示（#209 现行契约，尚未注册接线）

依据 [ADR 0013](../decisions/0013-selection-mode.md) 修订 0004 的标签数量和 0005 的加选手势，保留其余身份、主动切换与隐私约束。#209 是 L2 契约增补，供 #143 后续实施。新样例 [m2-group-list-v1.json](../../app/ui/src/ipc/fixtures/m2-group-list-v1.json) 尚无双端测试读取，未改权限、运行时、窗口或产品版本。

### 历史 v1 与迁移

#153 的 `m2-group-v1.json`、双端镜像测试及 [#152](../spikes/2026-12-14-m2-narrow-validation.md) / [#156](../spikes/2026-12-14-m2-reconnect-stale-pull-validation.md) 只作历史回归。原 `get_group_state({}) → {group}`（单组、墓碑或 null）、`ipc://group-state-changed`（裸 GroupSnapshot）、`remove_group_member` 和 `activate_group_member`（单组结果）不扩形、不接入多组权限、不为多组端注册别名。原单标签、换组覆盖、逐窗按键规则止于历史版本。选态命令与事件原形复用。新旧端只凭握手无法判定支持，须按下文独立探测。禁止从 `list_windows`、`ipc://windows-changed` 猜测分组。

选态沿用 `get_selection_state` 与 `ipc://selection-state-changed` 的名称、请求、回包和裸快照，不加权限字段。#153 的 group-tab 兼具提示权限仅适用于历史测试。迁移时先撤旧监听、队列及能力，废止旧实例，再由后端为独立提示实例授权。历史标签和新组标签对选态一律拒绝调用、零投递，不能把旧标签名称当作新凭据。旧端缺少提示权限时隐藏并停用该路径，原生提示负责兜底。 例如旧样例的 cancelled、selectedCount=3、canConfirm=false 必须仍能解析并隐藏。

### 路径、消费者、权限与寿命

后端持有全部组和唯一选择轮次。原生目录在进程内用完整列表管理入口，绝不把全局目录授权给 WebView。每组各一独立 `group-tab` 实例，后端把真实调用实例、唯一且不复用的投递地址、授权代次与一个目标组绑定。组创建时原生建立绑定并通知，监听尚未就绪靠首次拉取恢复。已绑定的本组解散后可读空表至撤销绑定，不能改绑下一组。每个标签的**整表**就是该域全部活动组（0 或 1）。选择提示由原生保证可见，若用独立低权提示实例辅助显示，仅该实例能读选态，组标签不读选态。主窗、其他标签、未知或缺少可信凭据者均无权。

1. 框架能力按角色只给必要监听、退订和对应命令，核实实际 Tauri 权限。认证只取框架调用上下文与后端存活绑定，禁止用前端自报标签、组号、令牌或可复用窗口名证明身份。
2. 定向通知只给当前授权的实例，禁止广播后过滤。生成、入队及最终投递均核验，撤权与发送串行，撤销时断开目标、销毁旧上下文、清队列并撤回展示，地址不得被重挂实例继承。无权不发事件，连空包都不发。
3. 每次读状态前先验角色、授权代次及请求目标与绑定会话和组是否一致，提交副作用前及交付响应前复核，期间失权停止后续操作并丢弃排队数据。缺凭据、无权、跨组（存在或不存在）、错会话、已撤权一律同形拒绝（能回错时只回 `errors[0]`，即 `invalid_argument`、`field=caller`、`reason=unauthorized_caller`）。不回显请求、组、身份、数量或水位，不查询其他组来区分错误。未经授权不得靠参数校验探测目标。授权域外的组变化不触发该标签的版本推进或通知。标识用不透明值，不编码全局序号。

### 线缆形状（共享样例为字段真源）

选择与组是两个独立聚合，各自带版本：选态版本只在 `(sessionId, selectionRoundId)` 内单调，组版本只在 `(sessionId, groupId)` 内单调，成员 `privacyVersion` 只在该成员窗口于本会话内单调。`changedAtMs` 只用于诊断，任何端不得用它判序。`sessionId` 在后端重启后必变；跨会话的版本号不可比。

`SelectionSnapshot`（加选提示的全部跨端信息，只有计数、没有成员身份）：

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `contractVersion`、`sessionId`、`selectionRoundId` | string | 轮次标识同会话不复用；旧轮不得确认新选择 |
| `stateVersion` | number（≥1） | 轮内单调版本 |
| `changedAtMs` | number | 仅诊断 |
| `phase` | `"collecting" \| "confirmed" \| "cancelled"` | `confirmed`/`cancelled` 为终态 |
| `selectedCount` | 非负安全整数 | collecting ≥1，confirmed ≥2。cancelled 在 v1 可为零或非零，接收端均隐藏并退役该轮，不恢复成员。新生产者取消时清零只是发送行为 |
| `canConfirm` | boolean | 恰在 collecting 且计数 ≥2 时为 true，终态恒 false。#153 校验器锁定旧形状，#209 另列兼容与拒绝样例 |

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
### 整表、命令和事件

`GroupList = {sessionId, listVersion, groups: GroupSnapshot[]}`。后端在同一提交点截取完整投影，按创建顺序列活动组（不超过当前上限，非空表版本 ≥1），每组会话一致、组号唯一、成员跨组互斥。空表为 `groups: []`，仍有会话和版本，不是单组墓碑。列表版本在同一会话、同一授权域从空表 0 开始，每次可见创建、更新或解散提交 +1，拉取、重复、无变化失败和回收不推进。新标签从本组创建算起，重订阅不重置。原生目录独立计序。所有序号为安全非负整数，禁止回绕。

**唯一前台。** 同一提交以一次系统前台身份回读投影所有组，整表最多一项 currentWindowId 非空。前台从 A 到 B，原子清 A 并更新 B，两组各自 +1，原生目录只 +1，各自标签只收到本域更新。离开所有组则全部为空。同一提交影响多组时，按组分别产生事件，原生目录的这些事件共用同一版完整表。组间切换只因真实回读更新其他组当前项，不改其成员和顺序。各标签异步到达不保证同时绘制，不为同步显示暴露他组状态。

**加法与隐私。** 按 v1 忽略普通未知字段，比较内容前只重组已知字段。所有 #209 请求、响应和事件（含嵌套数组、未知子树）先递归拒绝 `forbidden_fields` 的键名，再验必填、类型及业务约束。仅在规定位置允许 windowId、groupId、members、groups、currentWindowId、confirmedForegroundWindowId、listVersion、privacyVersion、isPrivate 和 iconRef，选态任何深度均不得出现这些键。禁止全局总数、他组水位、身份旁路、前台轨迹和自报授权。错误对象沿用原错误形状，field 的值 caller 并非同名键。此规则不改变旧信封。

| 命令 | 请求 | 成功回包 |
| --- | --- | --- |
| `get_group_list` | `{}` | 直接返回 GroupList |
| `remove_list_member` | `{sessionId, groupId, expectedStateVersion, windowId}` | `{result, group, list}` |
| `activate_list_member` | 同上 | `{result, group, list, confirmedForegroundWindowId}` |
| `get_selection_state` | `{}` | `{selection: SelectionSnapshot 或 null}`，无收集轮时为 null |

写请求标识非空，期望组版本 ≥1。验权后仅在目标组内依次检查存活、版本、成员、当前身份、隐私和权限。组已消失或版本不合返回 `stale_state`，成员缺失返回 `member_not_found`，均不执行意图。不得查找成员现在属于哪个组。身份失效按下文剔除，移出遇竞态返回 stale_state，激活无法核验或权限受限返回 `identity_unverifiable`。移出成功 `removed`，不足两人 `dissolved`，不自动激活。激活仅在回读命中时 `activated` 且确认 ID 和当前项都为请求目标，未命中为 `foreground_mismatch`，除成功外确认 ID 均为 null。结果不新增错误码。

`list` 是本次裁决后的同点整表。活动目标的 `group` 必须逐字段等于对应列表项，解散成功为目标墓碑，已不存在且无可用快照只允许 stale_state 配 null。不得回带其他目标。激活失败时若目标同时消失且已无快照则返回 stale_state。响应必须与原意图关联，绝不拆出裸组单独应用。

- `ipc://group-list-changed` 负载 `{change, group, list}`。created 为新组版本 1，updated 为更新后的完整活动组，两者必须与表项相同。dissolved 带最终墓碑且表中不得有此组。每次可见提交发对应通知，跳版可直接用完整投影对账。通知丢失或投递异常后原生遮蔽受影响标签并触发重拉，不能依赖下一次变更。
- `ipc://selection-state-changed` 仍为裸 SelectionSnapshot。只传轮次元数据。两个事件都不承载原生输入。

### 选择轮次与后端义务

1. 模式外按一次成组键，以当前前台为首窗。先核验不同身份、保护状态、权限、归属、提示能力和容量。提权、未知、不合资格、已入组或已满（暂定最多 4 组）均只给原生脱敏短提示，不占模式键、无轮次、无快照。已核实受保护窗遵守 0005，可主动入组，禁止读标题、内容、UIA、截图或预览。最大化照常，真全屏须能持续显示不激活提示。
2. 后端建立不抢焦点的持续计数和取消说明，专用注册 Backspace、Enter、Esc，全部成功才进入并立即通知 collecting 版本 1、计数 1。任何部分失败释放已注册键、撤除提示并释放资源，不建轮。仅一轮，模式内再按成组键无效。不装键盘钩子、不读输入、不监听全局鼠标、不拦 Alt/Tab。
3. 模式内任一合资格前台变化自动加选，包括点击、Alt+Tab 完成后的目标和意外抢前台。按身份保持加入顺序。桌面、任务栏、开始菜单、Alt+Tab 界面、通知中心、适窗全部窗口（含提示）、身份不明或无权限者跳过。重复不重排。已有归属跳过并原生提示“已在其他组”。这些操作均不改变轮次、计数、撤回栈或版本，不确认、不取消、不续时。前台变成无法持续提示的真全屏则取消。
4. Backspace 撤最后一人，撤回者仍在前台时抑制回选，实际离开（包括经过排除项）再返回才可加入。关闭或身份失效独立剔除。成员变化更新计数和版本，撤回或剔除至零直接 cancelled，不发零人 collecting。
5. Enter 在后端同一串行提交区重验去重、存活、身份、权限、保护、归属和容量，剔除不合格者。零人取消，剩一人留在 collecting 并刷新计数、canConfirm=false。仍有至少两人但满额则留在模式、原生提示，不续时，canConfirm 仍按计数派生。否则与最终校验原子地占用成员和名额、按剩余顺序建独立组，初版 1，当前项按前台回读或 null。通知 confirmed 和新组创建，二者独立收敛，不覆盖、合并或撤销其他组。失败不改变既有组和布局。
6. 后端同一单调时钟串行裁决，进入起 30000 ms，仅新增和有效 Backspace 从裁决时续满 30000 ms。先验轮次和回调所绑定的当前期限，旧定时器作废。即使截止前到达，裁决时 ≥ 截止也先取消；不足人数 Enter、失效、重复、排除、已有归属、满额均不续时。终态后同轮按键、前台和计时全部丢弃。
7. Esc、超时、归零、提示中断、不能持续提示的真全屏与可处理异常统一 cancelled（计数 0），保留布局与既有组。任何退出含成功均立即清计时、释放模式键、撤提示并释放资源。终态通知失败仍原生隐藏，在线可用 get_selection_state 恢复，断线或退出销毁会话资源，不新增错误事件。瞬时原因只在原生本地显示，无轮次也能提示，不发送身份或数量详情。

组状态机：确认建组后只有后端能改组——成员关闭/身份失效/句柄复用迹象 → 剔除成员（新窗口身份永不继承旧成员资格）；移出走上表命令；任一路径使成员不足 2 即解散为墓碑并撤标签。普通成员转受保护：先 +版本撤回旧显示与图标引用、换斜线纹（前端绘制），`privacyVersion` 与 `stateVersion` 同步推进；保护解除须重新核实，本轮新快照到达前保持撤回，且不得恢复旧图标缓存、不得自动切换。无法确认保护状态时成员保持遮蔽并暂停激活。

每组独立切换、移出、撤回和解散，既有标签在选择期间仍可用。按 ADR 0010/0011 保持每组独立可达、贴边和悬停锁定，真全屏隐藏标签，不移动用户窗口、不随前台跳位。

### 消费端同步与回收

以下规则也用于原生目录的多组对账。订阅代次、实例绑定、请求令牌、缓存、遮蔽和意图均本地持有，不上线。

1. 先监听后拉取。重连或重订阅立即遮蔽、暂停交互、撤缓存和意图，保留版本与退役记录作比较。并发监听仅最新开始者可落定，旧句柄无论先后返回均立即退订。入口先验存活绑定与代次，再验响应捕获的唯一请求令牌和目标。旧回调不得清新令牌。撤权优先，永久封死该绑定并清空所有状态，不能靠重连、拉取或迟到回包复权。重授创建全新隔离上下文，重新验权并冷启动。
2. 每次拉取遮蔽并取代上一令牌。仅最新可信拉取可初建会话或切至原生重新认证的会话。换会话清除旧意图、缓存、监听和组水位，旧会话永久退役，允许新会话低版本。已退役会话的推送和任何跨会话写响应直接丢弃，不动令牌。已验证重启时立即作废旧令牌。无基线或遇未退役陌生会话的合法定向推送时，立即遮蔽并作废在途拉取，按候选会话暂存最高列表版本与投影，通知原生核实，绝不靠推送切换会话。核实期间暂停应用原会话消息。核实失败仍遮蔽并重连，原生排除错误来源后方可清该候选。核实成功后重新可信拉取，须会话匹配、追平候选水位且通过下条双序检查才可恢复。重拉前的旧令牌即使返回正确会话也无效。期间再有该候选推送重复上述规则。
3. 校验来源、形状、作用域、结果和整表一致性后，按 **listVersion 与逐组 stateVersion 双序** 原子归并。低列表版本整包丢弃，即使局部更高。等版必须全表同内容，仅可信拉取可据此解遮蔽。高版逐组检查，存续组不得回退或同版异文，墓碑必须高于已知活动版，已退役 ID 不得再活动。按会话和窗口保留隐私水位，跨组或移出后再见也不可降，同版不得改变保护位。任何一处违反整包不应用，绝不先按缺席删除。组序不跨组比较，时间戳不判序。写响应和事件走同一道门，均不能解除遮蔽；已验证更新在拉取中也立即推进并撤回旧展示。匹配拉取消费自身令牌，若落后或冲突保持遮蔽重新拉取，直至等版同文或更高合法整表。

   有效整表允许跳版，未见过的组可从高于 1 的快照开始。低列表版本、重复、旧代次和域外注入丢弃，不靠它们触发重拉。当前授权来源发生形状错误、同版异文、高列表版却组版或隐私回退、退役组复活时，保持已接受的比较基线，立即遮蔽、暂停意图并作废在途拉取，重新发起可信拉取。拒绝包的版本不能成为新水位。拉取本身被拒只消费匹配令牌，保持遮蔽等待重拉。首次不支持按安全降级处理。
4. 完整新表缺席即在本域退役该组，原子撤成员、当前项、意图和引用，其他表项各按自己的版本更新。空表同理，只清本域。显式墓碑即使未见创建也登记退役。墓碑送达或断线清队后可回收详情，后端和消费端保留轻量退役 ID、最后已知组版本和列表高水位至会话结束，组 ID 永不复用。遗漏创建和解散时靠整表水位挡住旧消息。组内已移出身份不得重新出现，句柄再用须新身份；同一有效窗口可另建新组。订阅重建不得丢比较水位，进程重启靠新会话隔离，防止 ABA。
5. **隐私版本只进不退**：任一共同成员的 `privacyVersion` 回退 → 整快照丢弃。应用快照时按新成员表重建图标缓存：移出、翻转、解散、换会话都会自动撤回该成员的旧引用；恢复普通只认本轮新快照（其 `iconRef` 为空就画空缺，不复活旧图）。
6. **高亮只认已应用快照的 `currentWindowId`**：点击/滚轮/按键意图本身不改高亮、无乐观更新；激活响应必须属本代次并通过同一快照门（会话/组/版本/隐私版本）后，其组快照的当前项才生效。自己尚未被确认时不得抢先高亮（`foreground_mismatch` 时高亮向回读的实际前台对账）。
7. 选态独立验代次、令牌与会话。只接受同轮更高版本，终态隐藏并墓碑该轮。轮次 ID 不可排序，陌生轮通知触发可信选态重拉，不直接覆盖；轮次切换或可信 null 退役旧轮。拉取在途有新通知则作废旧拉取重拉，迟到 null 不擦新提示。原生始终保证提示与退出清理。

### 主动激活与前台回读

只响应明确意图：标签点击、指针位于标签上时的滚轮（命中区只认标签本体，标签外滚轮与悬停不触发）、现有切换热键的后端语义。隐私变化、图标到达、悬停、推送本身都不得触发激活。激活前按命令表顺序复核调用方、组版本、目标成员当前身份与当前权限（提权等既有限制不因本契约放宽）；激活后回读前台并核对目标身份，成功才产生 `activated`。用户已切走或系统拒绝时以回读快照对账，不模拟全局输入强行激活，不自动改激活相邻成员。激活路径不授权移动/缩放受保护窗口。

### 图标、颜色与隐私

`iconRef` 只是不透明缓存键：形状层只接受 `^[a-z0-9_-]{1,64}$`（拒绝 URL、路径、`data:` 等一切可达资源的形态），不传字节与路径。本轮主线没有被证实符合 ADR 0005 的静态图标通道（来源仅限已核实进程的本地程序文件内嵌资源，禁止窗口/任务栏/文档/网页/通知动态图标；#152/#156 夹具验证的是“空引用 + 斜线纹”与缓存失效，真实提取与受限协议字节边界仍未验），因此**生产者在本阶段必须恒发 `null`**，消费端按成员可见性分开绘制：斜线纹只用于 `isPrivate` 成员；普通成员在 `iconRef` 为 `null` 时画中性占位（如序号）、不画斜线纹，以免“斜线纹 = 私密”的含义失效。非空不透明引用只在未来通道被单独验证并合入后才可发，且显示前须同时命中当前成员身份与 `privacyVersion`。受保护成员恒以斜线纹为底（纹理归前端令牌层），未来静态图标也只能叠加、不能替代保护标记。颜色线索不跨线：线缆无任何颜色字段，成员区分度用图标/占位与前端令牌在前端解决，不从窗口内容采色。

### 热键兼容与安全降级

既有 10 个 HotkeyAction 与 #153 的 `hotkey_compatibility` 不变，`cycle_stack`、`cycle_stack_back` 仅正反切换，禁止借作加选。Backspace、Enter、Esc 是模式内已定手势。成组键组合、新动作名、冲突核对和临时注册机制留实施单。未来扩枚举须兼顾旧表，未知动作按 `invalid_argument`（request/invalid_request_shape）拒绝，保留整表重复、保留键、回滚约束。标签避让算法、视觉呈现、切换热键目标、舞台与拖放均未冻结。

`CONTRACT_VERSION` 仍为 `1.0.0`，核心 10 命令、4 事件、10 错误码与 M3a 不动。旧端不订阅陌生事件。新标签首次可信列表拉取遇未知命令、未实现、形状错误或无权即不可用，清展示停交互，禁止退回旧单组、窗口列表或猜测热键。重新授权挂载才可重新探测。选态拉取成功不证明组列表可用。

### #209 共享样例执行约定

字典键、scope、caller、oldBinding 和步骤元数据仅供离线驱动。负例故意绕过生产者注入，例如 tabIsolation 给 A 投递双组包、responseFirst 的 olderList / olderGroup 分别只推进一条序、equalConflict 同版异文。均应保持原基线。实际发送方必须在出站前拦截越域负载，接收端检查只是第二道防线。每步还要核对已接受快照的完整内容，不能只比版本而漏掉同版偷偷替换成员或当前项。

- `commands` 给请求与响应，`event_names` 对应 `events` 组事件和 `selection_events` 选态事件（两个终态为互斥分支）。`invalid_samples` 按 kind 分别校验整表、组事件、写回包、写请求或选态，均须 reject。字典内形状合法的数据仍可能因上下文被拒。 #153 的旧反例只在旧文件与旧测试生效。新文件的 `compatible_samples` 必须成功解析，按 expect 比对保留字段，含 cancelled 非零计数及普通扩展键。新 `invalid_samples` 单独覆盖选态不变量、敏感键、跨组身份冲突、双前台、超过暂定上限、写回包耦合等，不得拿旧反例替代。
- `authorization` 各行独立。tabA/tabB 仅绑 A/B，hint 仅提示，main、other、unknown、revoked、legacyTab 分别为主窗、其他实例、无凭据、刚撤销的 A 标签、历史标签。默认 A、B 各初版，d 属于 B，X 和 x 不存在。before 指定 A 的 lists 初态，ta4 表示绑定仍有效但墓碑详情已回收。outcome 为 permissionLost 表示激活权限无法核实且成员仍保留，readBackB 表示请求 a 却回读 b，省略为正常。expect 查 lists 或 responses，selection 查选态命令响应，deny 精确等于 errors[0]。以本组 ID 请求 d 或 x 都只返回本组 member_not_found，不能告知实际归属。授权撤销即使版本和成员全对也必须拒绝。 历史 get_group_state 行只检验权限策略拒绝，不要求实际注册旧命令或规定框架未知命令的回包。
- `delivery` 从无组顺序创建 A、B、激活 b、移出 c、撤销 A 授权、解散 A，expect 为全部收件实例到 events 键的映射。另逐条执行 `delivery_scenarios`，从 A=ta3、B=onlyB 且均已授权开始。enqueue 在移出 a 解散 A 后将指定事件或回包入队，revoke 立即撤权并清队，flush 复核收件权限后排空。queued 为剩余条数，delivered 为本步实际收件者到 events 或 responses 键的映射，未列者零投递。
- `state_scenarios` 每条独立冷启动。scope=native 为进程内目录，A 为单组标签。begin(token) 开始拉取，pull(token,list) 返回 lists 字典值，event(event) 和 response(response) 分别送入 events 和 responses 字典值（响应默认已关联原请求）。reconnect 换订阅，gc 回收详情，revoke 撤权。oldBinding=true 模拟重挂前旧实例投递，即便令牌同名也丢弃。expect 每步全比对会话、列表版本（初始均 null）、活动组到版本的 versions、按首次退役顺序的 retired、遮蔽 masked（初始 true）、撤权 revoked（初始 false）、在途拉取 pending（初始 null）。空表可同步完成但无可点击项。除显式异常输入外均视为通过来源门禁。 begin 表示实际发起重拉，遮蔽与发起之间 pending 为 null。tokens 与 restartHigherPush 的陌生推送、coldRace 的首次推送均在下一次 begin 前通过原生核实，暂存水位不计入 expect 的已接受版本。restartHigherPush 中 new1 令牌失效，new2 虽有有效令牌但版本 1 低于候选 2，直至 new3 才恢复。foregroundAndGap 的 focus 跳过一次创建，switchB 用同一提交清 A 并高亮 B。limit 为暂定四组的有效边界。
- `selection_scenarios` 每条从 idle、无组、单调毫秒 0 开始，at 是裁决时刻。start/foreground 的 input 是合成身份或环境，a/b/c、private（已核实保护）、fullscreenOK、maximized 合资格；desktop/taskbar/startMenu/switcher/notifications/self/unknown/elevated 对应排除与权限规则，owned 已有归属，full 表示已有四组，fullscreenBlocked 无法提示，partialKeys 部分注册，hintFailed 提示建立失败。对象输入 id 指身份，arrived 只记到达时刻。enter 输入 invalid/owned 为失效/另有归属集合，groups 为提交时组数，省略沿用原状。lost 指定失效身份，timer 输入绑定截止，backspace/esc 为按键，hintLost、exception、fullscreenBlocked、deliveryFailed 分别为提示丢失、异常、全屏失去提示、Esc 且终态投递失败。终态后的操作仍属旧轮。expect 比对阶段、计数、绝对截止、当步原生短提示类别、当步新组顺序、持有模式键数及持续提示是否存在，null 表示无。所有合成输入和预期均为测试数据，不上线。

## M3a 托盘开关与撤销提示（#169 增补：契约已定义，尚未注册接线）

> **2026-12-17 修订（#244，risk:L2）**　新增非空内容高度报告，专用于收缩或扩展提示宿主。与 #186 空面通知分开。旧版布局仍可用，本次只定义契约和增量样例。

> **2026-12-17 修订（#214，risk:L2）**　按用户裁决改悬停规则：取消每卡 60 秒硬上限，每次连续悬停单独最多暂停 30 秒，离开后按剩余时长继续，不再固定给 2 秒。新增逐卡关闭 `dismiss_auto_fit_toast` 和提示面租约 `renew_toast_surface_lease`，原生兜底改为前端失联后才清理。提示快照新增可选 `hold`、`lifetimeMs`、`dismissed`。增量样例 `m3a-toast-hover-v1.json` 的 `supersedes` 列出作废的旧样例。规则详见[悬停暂停、逐卡关闭与失联清理](#悬停暂停逐卡关闭与失联清理214)。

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
| 非空内容高度 | 提示页测量当前卡片栈 → `report_toast_surface_height` → 原生端复核并在工作区右下定位 | 仅当前 `auto-fit-toast` 文档，不开放窗口控制权限 | 一份已显示内容的布局变化，空面不发送 |
| 空面隐藏通知 | 提示窗已无展示内容（本地隐藏后）→ `report_toast_surface_empty`（携带会话与已观察水位）→ 后端复核后以不激活方式隐藏 `auto-fit-toast` 窗口（已隐藏则幂等）→ 标签按响应处置 | 仅 `auto-fit-toast` 标签，与提示展示同权；不授予前端 `core:window:allow-hide` 一类窗口权限，隐藏动作由后端原生执行 | 单次通知止于响应应用；后端超时兜底独立于本通知始终生效 |

权限落点分三层、缺一不可（沿 M2 先例）：① 独立能力文件只授获准标签最小 `listen`/`unlisten`；② 后端只向获准标签定向投递（`emit_to` 一类），开关事件只到 `main`、提示事件只到 `auto-fit-toast`，互不串扰；③ 每条 M3a 命令在读任何状态前先核验框架调用方标签，未授权直接拒绝且不回带任何快照，复用既有错误形状 `invalid_argument { field: "caller", reason: "unauthorized_caller" }`（样例 `errors` 段锁定，与 M2 同形）。授权矩阵（原样例 8 动作 × 4 标签已由双端测试锁定，#244 增量样例再加 1 动作 × 4 标签，#214 增量样例再加 2 动作 × 4 标签，合计 11 × 4）：`get_auto_fit_state` 与开关事件仅 `main`；`get_auto_fit_toast_state`、`undo_auto_fit_toast`、`set_auto_fit_toast_hold`、`open_main_for_undo`、`report_toast_surface_empty`、`report_toast_surface_height`、`dismiss_auto_fit_toast`、`renew_toast_surface_lease` 与提示事件仅 `auto-fit-toast`；`main` 与 `group-tab` 调用束缚式命令一律拒绝，`other-view` 一律拒绝。**既有全局事件 `ipc://undo-state-changed` 携带完整 `UndoState`（含 `lastFailure.windowId` 与原始 `reasonCode`），绝不得投递或暴露给 `auto-fit-toast` 提示窗**——提示窗只订阅定向投递的脱敏提示事件（`ipc://auto-fit-toast-changed`），开关状态事件亦只到 `main`；该投递隔离的运行时落实（含全局事件不得广播到提示标签的核对）留待 #170 实施单，本契约只冻结边界、不冒充已落实。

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
| `held` | boolean | 鼠标悬停标志（见悬停一节）。双端校验器强制：`held=true` 当且仅当 `phase="shown"` 且带 `hold` 对象（#214） |
| `hold` | `{ startedAtMs, resumeAtMs, remainingMs }`（仅 `held=true` 时出现，#214） | 本次连续悬停的暂停记录，精确键集。`startedAtMs >= issuedAtMs`，`resumeAtMs == startedAtMs + 30000`，`remainingMs >= 1` 为进入时冻结的剩余时长，且 `expiresAtMs == resumeAtMs + remainingMs` |
| `lifetimeMs` | number（可选，正整数，#214） | 签发时的倒计时总长，只供前端画倒计时条。`undo_failed` 时必无。缺省时前端不画条 |
| `dismissed` | `true`（可选，#214） | 用户已关闭本卡展示。只出现 `true`，只允许在 `expired`、`undo_failed`、`closed` 上 |
| `fittedSize` | `{ width, height }`（可选，缺省允许） | 适配后的窗口尺寸，逻辑像素正整数（宽高均 ≥1）。可省略/缺省时快照完全可用；只许在这两个字段内精确出现，禁止位置、应用名或窗口身份旁路（见下方禁用字段） |
| `failureCategory` | `"window_closed" \| "blocked_by_system" \| "moved_by_user" \| "unknown"`（仅失败态） | 撤销失败的最小脱敏分类，只由既有 `lastFailure.reasonCode` 经映射表产生。双端强制：`phase="undo_failed"` 时必有此字段，其余相位必无 |
| `issuedAtMs`、`expiresAtMs` | number / number \| null | 后端时钟签发与截止（Unix 毫秒）。除失败保留态外强制 `issuedAtMs < expiresAtMs`；#214 起不再有 60 秒硬上限。`undo_failed` 时 `expiresAtMs` 恒为 `null`（不自动超时，优先于常规短超时）。有效期数值（时长）是后端策略、不上线缆，前端只读截止时刻、绝不硬编码时长。两字段只供展示到期与诊断，**严禁用于跨提示判序**（原则同 M2 对 `changedAtMs` 的约定），判序一律用 `toastSeq` |
| `affectedCount` | number（≥1） | 本轮适配影响的窗口计数（M3a 单窗适配恒为 1）；没有适配成功的窗口不产生提示 |
| `changedAtMs` | number | 仅诊断 |

禁用字段（样例 `forbidden_fields` 清单锁定，双端校验器在每一解析路径**递归**强制拒绝，命中整快照/整响应拒绝，无任何例外子树）：`title`、`windowTitle`、`appName`、`appId`、`appPath`、`path`、`url`、`hwnd`、`pid`、`processId`、`handle`、`windowId`、`visibleBounds`、`iconUrl`、`iconPath`、`previewRef`、`screenshot`、`screenshotPath`、`uia`、`keyContent`、`contentText`、`x`、`y`、`left`、`top`、`right`、`bottom`、`position`、`origin`、`bounds`、`rect`、`workArea`、`screenSize`、`monitorRect`、`appKey`、`undoState`、`lastFailure`、`reasonCode`。提示与请求都不得携带窗口身份、位置或几何旁路——前端不需要知道是哪个窗口、它在哪里，只需要计数、适配尺寸与令牌。`fittedSize` 内只精确允许 `width`、`height` 两个字段（多了即拒、缺了即拒、非正即拒），这条精确键集检查与递归禁用检查叠加：任何本来会被当作未知字段忽略的旁路键（位置类、身份类、额外尺寸类如 `dpi`）在 `fittedSize` 内一律拒收，在快照顶层则由禁用清单拒收。除 #244 明列的精确键集外，非清单内、非 `fittedSize` 内的未知字段按 v1 加法规则忽略。

拟注册命令（本增补只冻结形状，不注册）：

| 命令 | 请求 | 响应 | 语义要点 |
| --- | --- | --- | --- |
| `get_auto_fit_state` | `{}` | `{ autoFitState: AutoFitSnapshot }` | 仅 `main`；后端以框架调用方标签鉴权后回读当前快照 |
| `get_auto_fit_toast_state` | `{ surfaceEpoch?: string }` | `{ toast: AutoFitToastSnapshot \| null, retainedFailures?: AutoFitToastSnapshot[], surfaceEpoch?: string }` | `null` = 本会话从未签发过提示；签发过则返回最新一轮（含终态墓碑），前端据此对账而非猜测 |
| `undo_auto_fit_toast` | `{ sessionId, toastId, undoToken, expectedRevision }`（期望值） | `{ result, toast }`，形状见下 | 绑定式撤销：只允许撤销该提示绑定的那一组已提交历史；任何不合都不撤销其他操作。响应**不回传完整 `UndoState`**（见下） |
| `set_auto_fit_toast_hold` | `{ sessionId, toastId, undoToken, expectedRevision, action: "hold" \| "release" }` | `{ result, toast }`，见悬停一节 | 仅 `auto-fit-toast`：鼠标进入/离开的悬停暂停 |
| `dismiss_auto_fit_toast` | `{ sessionId, toastId, undoToken, expectedRevision }` | `{ result, toast }`，见 #214 一节 | 仅 `auto-fit-toast`：用户点 × 关闭一张当前卡或失败卡 |
| `renew_toast_surface_lease` | `{ sessionId, surfaceEpoch, lastToastSeq, lastRevision }` | `{ result }`，见 #214 一节 | 仅 `auto-fit-toast`：提示面仍有卡时续租，推迟原生兜底 |
| `open_main_for_undo` | `{ sessionId, toastId, undoToken, expectedRevision }` | `{ result, toast }`，见开主窗一节 | 仅 `auto-fit-toast`：仅当前失败提示可请求原生打开并聚焦主窗撤销处 |
| `report_toast_surface_height` | `{ sessionId, surfaceEpoch, lastToastSeq, lastRevision, layoutSeq, contentHeight }` | `{ result }` | 仅当前提示页报告非空卡片栈高度，不授予窗口控制权 |
| `report_toast_surface_empty` | `{ sessionId, surfaceEpoch, lastToastSeq, lastRevision }`（已观察水位） | `{ result, toast }`，见空面隐藏一节 | 仅 `auto-fit-toast`：提示面已空时通知后端以不激活方式隐藏空面；请求不含任何窗口标签或目标字段 |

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

- `hold`（鼠标进入，#214 改）：仅 `shown` 且未悬停时生效。以后端处理时刻 `t` 冻结剩余 `r = expiresAtMs - t`，置 `held=true`、`hold = { startedAtMs: t, resumeAtMs: t + 30000, remainingMs: r }`、`expiresAtMs = t + 30000 + r`，修订 +1。新截止已含“30 秒后仍停留则继续倒数”，后端不需另设暂停定时器。已悬停再 `hold` → `already_held`（修订不变，即使已过 `resumeAtMs` 也不续期）。`shown` 但后端时钟已达当前截止 → 先推进 `expired`（+修订）回 `expired`。
- `release`（鼠标离开，#214 改）：仅 `shown` 且悬停中时生效，处理时刻 `t`。`t < resumeAtMs` 时新截止 `t + remainingMs`；`t >= resumeAtMs` 时倒数已恢复，截止不变。置 `held=false`、去掉 `hold`、修订 +1。未悬停再 `release` → `already_released`（修订不变）。已达截止 → 先推进 `expired` 回 `expired`。边界 29999 / 30000 / 30001 ms 见增量样例 `hold_cases`。
- 终态（`consumed`/`expired`/`superseded`/`undo_failed`/`closed`）一律不续活：`undo_failed` 的优先保留（`expiresAtMs: null`）不被悬停改变，悬停命令只回精确终态结果。
- 重复进出、旧 `expectedRevision`、伪造 `undoToken`、乱序响应都只回 `stale_state` 或幂等结果，绝不误延长（每次有效变化都必须过当次修订核对）、绝不卡住（无等待原语，处理即回）；并发快速进入/离开由后端单写者串行收敛，最终落点以最后一次有效命令的修订为准。
- 被取代的旧卡不再由后端计时：旧卡的悬停暂停只在前端本地展示（见 #214 一节），对它的 `hold`/`release` 只回 `superseded`。
- 有效变化（`shown` 的 `held` 翻转或截止推进）使修订 +1 并经 `ipc://auto-fit-toast-changed` 向 `auto-fit-toast` 定向发出新快照；幂等重复不发伪变化（修订不变亦可经响应回带同快照）。

前端本地定时隐藏必须绑定 `(toastId, revision, expiresAtMs)` 三元组：定时器回调到达时仅当三元组仍与当前基线逐项相同才可隐藏，任一项已变（已被新修订延长）即视为过期定时器丢弃，绝不得误隐藏已延长提示（参考状态机以 `timerFire` 步建模，含“旧定时器触发不误隐藏”的新修订延长场景）。

### 打开主窗撤销处 `open_main_for_undo`（仅提示窗，最小意图）

请求同撤销的四字段绑定。仅当用户在**当前有效的失败提示**（`phase="undo_failed"` 且 `expectedRevision == revision`，令牌与会话皆合）上主动点击时，后端原生打开并聚焦 `main` 窗口的撤销处置处并回 `opened`（快照不变、修订不变，不触发任何重试/放弃）。结果枚举：`opened`（仅 `undo_failed`）\| `not_failed`（`shown`/`consumed`/`closed` 且期望修订不越过当前修订）\| `expired` \| `superseded` \| `stale_state`（未知轮、错会话、伪造令牌、期望修订不合含失败态旧修订）。已收尾的失败提示（`closed`）回 `not_failed`，不得借旧轮打开主窗。不接受任意导航目标参数（请求无目标字段、后端不透传自由文本跳转），不自动跳转（无点击不发命令、不自动聚焦），不激活提示窗，绝不隐式触发 `retry_undo`。`retry_undo`/`abandon_undo` 仍由 `main` 独占（既有命令权限不变）；设置页常规写入留 M5，本命令只定位撤销处置处。

### 非空提示的实际高度 `report_toast_surface_height`（#244）

[双端共享增量样例](../../app/ui/src/ipc/fixtures/m3a-toast-height-v1.json) 与 `m3a-auto-fit-v1.json` 合用。版本仍为 `1.0.0`。仅约定以下增量，注册、端侧调用、窗口操作和真实验收留到用户合入契约后。

**测量来源**　提示页先订阅并拉取，再在内容布局完成后测量所有当前可见卡片的自然总高。单位为逻辑像素（默认缩放下的 CSS px），包含卡片边框、内边距、卡间距和失败反馈，向上取整。只量内容，排除宿主最小高度、底部对齐空白、阴影和入退场位移。要能从 140 缩回 68，不能用 `100vh` 容器、视口高度或被视口撑大的文档高度。退场期间仍计入占位卡。末卡退出只走原空面通知，不能以高度 0 隐藏。

**文档代次**　支持本扩展的原生端在 `get_auto_fit_toast_state` 成功响应顶层附加 `surfaceEpoch`（32 位小写十六进制不透明字符串）。后端为每个受信提示页文档生成独立值，同一文档重复拉取不变。导航开始、重载、销毁或会话终止立即使旧值和待执行操作失效，新文档不得复用。它只用于拒绝旧文档报告，不能替代框架鉴权，不记录到日志。旧前端按 v1 忽略此字段；旧后端缺该字段时新前端沿用原布局，不发送高度。字段存在但非法按响应校验失败处理。无快照时不报告。

| 请求字段（精确键集） | 规则 |
| --- | --- |
| `sessionId` | 非空字符串，来自受信快照 |
| `surfaceEpoch` | 本次受信拉取所得的文档代次 |
| `lastToastSeq`、`lastRevision` | 当前最新一轮的已观察水位，两项均为正安全整数。即使只剩旧保留卡，也不得改用旧卡水位 |
| `layoutSeq` | 文档内从 1 起严格递增的正安全整数，允许跳号。重渲染、组件重挂载、空面、换轮和重新拉取均不重置，不回绕 |
| `contentHeight` | 实测正整数，1 至 2147483647，先限制后换算，禁止传目标坐标、宽度或 DPI |

正安全整数上限为 9007199254740991，不接受布尔值或数字字符串。请求沿用 M3a 递归禁用清单并拒绝额外键。命令的成功响应仅含 `{ result }`，不回传高度、屏幕信息或提示快照。

| `result` | 含义 |
| --- | --- |
| `applied` | 未受限的高度、宽度和右下定位已核实。原矩形相同则零写入 |
| `limited` | 受逻辑上限或工作区限制，已核实受限矩形。即使原矩形与受限目标相同也回 `limited`，此时零写入。保留内容滚动能力，不裁掉操作 |
| `stale_state` | 会话、文档代次、水位不匹配，或序号重复、倒退、已被更新报告替代。零写入 |
| `inactive` | 身份及时序相符，但宿主不在可见生命周期内（含正在隐藏）。不建窗、不显示、不写入 |

**原生检查顺序**

1. 先核验框架提供的调用 WebView 及其宿主均为当前 `auto-fit-toast`。未授权沿用 `invalid_argument / caller / unauthorized_caller`，不读业务状态。再按 v1 在命令内校验请求，失败为 `invalid_argument / request / invalid_request_shape`。
2. 在同一串行决策中核对会话、文档代次、后台最新水位，再比较该文档已接收的最大 `layoutSeq`。不合返回 `stale_state`，不推进序号。符合即占用序号，即使本次无写入或操作失败也不回退。核对可见生命周期，记住本次显示代次。不能只按最新快照相位拒绝，最新轮终态时旧失败卡仍可常驻。
3. 在主线程实际写前重核上述身份、水位、最大序号、宿主实例和显示代次。期间关窗或开始隐藏返回 `inactive`，换代、换轮或更新报告抢先则返回 `stale_state`。原空面隐藏及超时兜底优先，隐藏后旧操作不得复显。检查到写入之间不得穿插状态切换。
4. 仅可调整自有提示窗。正常宽 320，内容高上限 256，距主屏工作区右、下各 12 逻辑像素。以当前有效缩放换算，宽和边距四舍五入，高向上取整。每轴尺寸至多为该轴工作区减去对应边距，位置为该轴工作区末端减边距再减实际尺寸。高度变化同时重算纵坐标，原子更新且不激活、不改变层级。缩放或工作区变化由宿主按最后有效逻辑高度重新计算。工作区、缩放无效或可用尺寸不足 1 物理像素时不写；调度、原生操作、回读失败或矩形不符均回既有 `internal`，不得报成功。
5. 不改变提示相位、超时、修订、撤销绑定、焦点或其他窗口。不给前端通用尺寸、位置、显示、隐藏或焦点权限。未测得高度前沿用既有受限初始布局，不等待报告才展示。

**首报与显示交错**　原生端先完成不激活显示，再按既有路径向当前提示页定向投递最新提示快照。若页面已通过拉取先行布局，首次报告可能在显示前返回 `inactive`。显示完成后的定向快照必须触发一次重测，即使该快照和先行拉取的水位与高度完全相同也用新序号报告。此例只唤醒测量，原有重复快照丢弃规则仍适用于业务状态、计时和撤销。若页面尚未订阅，则由订阅后的首次拉取触发。不能等待首报响应才处理显示后的快照，迟到的 `inactive` 不得覆盖新结果。不得由 `inactive` 自行触发显示或轮询。见样例 `displayRace`，两步共用同一文档及水位。

**前端收敛**　同一帧合并为最后一次测量。水位、文档或实际高度变化后重报，空面后新内容即使同高也重报。每次发送捕获身份、水位和序号，仅仍匹配的最新响应可处理。旧响应丢弃；`limited` 不按回读循环重发，`inactive` 不主动唤起，`stale_state` 最多重新拉取并按新基线重测一次。错误时保留可滚动布局，不重试旧序号，不影响空面报告。新命令未注册、鉴权被拒或响应形状错误时，停用本次文档的高度扩展，保留撤销、滚动、空面及兜底。实现时双端共读增量样例，分别核对形状、授权与乱序，再用隔离自建窗验证卡内操作、卡外命中和无抢焦点。

**样例读法**　每个反例请求和状态场景都从增量样例的命令正例浅拷贝，覆盖 `requestOverride`，再删除 `omit` 中的键。各场独立从 `state_baseline` 开始，场景的同名状态字段覆盖基线，`beforeWrite` 表示接收后到写入前的变化。`acceptedLayoutSeq` 为结束时已占用的最大序号，`write` 只计该报告是否调用原生改窗。几何样例的两个数组按物理像素的左、上、宽、高排列，仅作本地预期，不上线缆。

### 提示窗空面隐藏通知 `report_toast_surface_empty`（仅提示窗）

提示窗是后端创建的不激活窗口：前端本地判定已无展示内容并隐藏自身视图后，若缺少后端确认，空白提示窗会滞留桌面。本命令让提示窗在视图变空时向后端报一次已观察水位，由后端复核后以不激活方式隐藏空面；前端不因此获得任何窗口隐藏权限（不授予 `core:window:allow-hide` 一类权限，请求也不含任何窗口标签或目标字段），隐藏动作始终由后端原生执行。ADR 0011 的提示叠放（最多两条、旧条跑完剩余时间、`undo_failed` 不被挤掉）上线后，隐藏时机必须与前端显示状态一致，故空面报告只能在水位与后端当前最新提示精确对齐时才可隐藏，绝不凭旧空面藏掉新提示。

请求 `{ sessionId, lastToastSeq, lastRevision }`：`sessionId` 为前端已同步的会话标识（非空字符串）；`lastToastSeq`、`lastRevision` 为非负整数，代表前端已观察到的最高水位，须满足不变量 `(lastToastSeq == 0) == (lastRevision == 0)`——全 0 表示本会话仅见过 `toast: null` 初始空态，二者皆 ≥1 表示已观察到对应轮次与修订。两端校验器都强制此不变量与禁用字段递归拒绝（样例反例锁定水位 `(0,1)`/`(1,0)`、空会话、负数与禁用字段）。

响应 `{ result, toast }`，`result ∈ hidden | still_active | stale_state`，`toast` 为后端当前最新提示快照（沿用既有禁用字段递归拦截，双端校验器强制下表耦合）：

| `result` | `toast` | 语义 |
| --- | --- | --- |
| `hidden` | `null`，或相位为 `consumed` / `expired` / `superseded` / `closed`，或带 `dismissed: true` 的 `undo_failed`（#214） | 后端确认当前已无须展示：以不激活方式隐藏 `auto-fit-toast`（已隐藏则幂等）。`shown` 且后端时钟已达截止时，先同步推进为 `expired`（修订 +1）再回此结果 |
| `still_active` | 必非 `null`，相位为 `shown`，或未关闭的 `undo_failed` | 水位匹配，但后端当前最新提示仍须展示（未关闭的 `undo_failed` 常驻，或 `shown` 未到期），拒绝隐藏 |
| `stale_state` | `null` 或任意相位快照 | 会话不合（`toast: null`），或水位与后端当前最新水位不符（新轮已签发、或迟到 `hold` 已推进修订），或最新提示已可隐藏但仍有在途恢复或旧失败卡占用，暂缓隐藏并回带当前快照供对账 |

**后端检查顺序（契约义务，实施单不得重排）：** ① 框架调用方标签鉴权（未授权 → `unauthorized_caller`，不回带快照）→ ② 请求形状（参数收 `serde_json::Value`、体内反序列化，失败按 v1 约定 `invalid_argument`/`invalid_request_shape`；含 `(0,0)` 水位不变量与禁用字段校验）→ ③ `sessionId` 核对（不合 → `stale_state` + `toast: null`）→ ④ 当前最新水位对比（无提示时 `(0,0)` 匹配；有提示时仅 `(toastSeq, revision)` 相等匹配，不合 → `stale_state` + 当前快照）→ ⑤ `shown` 到期检查（后端时钟 `now >= expiresAtMs` 时，先推进为 `expired` 并修订 +1；悬停中的截止已含暂停）→ ⑥ 相位判定（`shown` 或未关闭的 `undo_failed` → `still_active`；其余终态、已关闭的 `undo_failed` 或无提示 → 无占用时以不激活方式隐藏 `auto-fit-toast` 并回 `hidden`；仍有占用时暂存一条已对齐的空面报告并回 `stale_state`）。

**兼容与后端超时兜底：** `CONTRACT_VERSION` 仍为 `1.0.0`，本命令是并列的新形状而非替换既有命令。旧后端未注册该命令时，前端安全降级：首次调用失败（未知命令、`not_implemented`、未授权或形状不合）即标记空面通知不可用，不重试假定支持，改依赖后端兜底。后端始终保留独立超时同步失败兜底（前端同步失败或异常时按后端时钟清理滞留的空白提示窗），本命令只是让正常路径的隐藏时机与前端显示状态对齐，不得用它替代兜底，也不得因空面报告而延长或跳过兜底清理。#214 起兜底只能由提示面租约推迟，前端停止续租即按原规则清理，见 #214 一节。运行时隐藏的原生落实（不激活隐藏方式与幂等）留待实施单，本增补只冻结形状与检查顺序、不冒充已落实。

### 悬停暂停、逐卡关闭与失联清理（#214）

依据 #214 用户裁决与 [ADR 0015](../decisions/0015-toast-hover-and-close.md)。[增量样例](../../app/ui/src/ipc/fixtures/m3a-toast-hover-v1.json)与 `m3a-auto-fit-v1.json`、`m3a-toast-height-v1.json` 合用，版本仍为 `1.0.0`。样例的 `supersedes` 段列出按旧 60 秒硬上限写成的旧样例，接线新规则后两端跳过它们。

快照可选字段 `hold`、`lifetimeMs`、`dismissed` 可缺省，显式 `null` 拒收。

**计时归属**　当前卡（最新一轮 `shown`）的截止由后端裁决，悬停走 `set_auto_fit_toast_hold`，规则见上方悬停一节。被取代的旧卡和失败卡不由后端计时：旧卡由前端从它最后一份 `shown` 快照接续本地时间线，失败卡没有倒计时。

| 常量（冻结） | 值 | 用途 |
| --- | --- | --- |
| 单次悬停暂停上限 | 30000 ms | 前后端共用。每次连续悬停单独封顶，没有每卡累计上限 |
| 租约宽限 | 15000 ms | 后端：每次有效续租把兜底截止推到至少 `now + 15000` |
| 续租间隔上限 | 10000 ms | 前端：提示面有卡期间至少每 10 秒续租一次 |
| 原兜底下限 | 65000 ms | 后端：兜底首次布防仍按原 `60000 + 5000`，续租只推迟、不提前 |

**前端本地时间线（参考算法，样例 `display_cases` 锁定）**　未悬停时剩余 `max(0, expiresAtMs - now)`。悬停中且 `now < hold.resumeAtMs` 时剩余冻结为 `hold.remainingMs`，倒计时条不动。`now >= hold.resumeAtMs` 后按 `expiresAtMs` 继续倒数。倒计时条比例为剩余除以 `lifetimeMs`，夹在 0 到 1；缺 `lifetimeMs` 时不画条。本地时钟只用来画和隐藏，不推进相位。

**旧卡的本地暂停**　当前卡被取代时，前端沿用它最后一份 `shown` 快照的截止与 `hold`：取代时仍在悬停的继续暂停，不重置暂停起点和 30 秒上限，也不恢复撤销资格。之后的进入、离开只改本地时间线，算术与后端 `hold_cases` 相同，不发命令。重复进入事件不续期，真正离开再进入才开始新的一次暂停。第三条到来时按 ADR 0011 淘汰最旧的非失败卡。

#### 逐卡关闭 `dismiss_auto_fit_toast`

每张卡都有可聚焦、带可访问名称的 ×，点击或 Enter / Space 关闭本卡，不做划动关闭，不请求焦点。前端立即在本地移除该卡并记下已关闭的 `toastId`，之后同一 `toastId` 的推送、拉取和迟到响应都不能让它重新出现。

| 卡片 | 前端做法 |
| --- | --- |
| 当前 `shown` 卡（含悬停中） | 发 `dismiss_auto_fit_toast` |
| 当前或叠放中的 `undo_failed` 卡 | 发 `dismiss_auto_fit_toast`，用该卡自己的会话、标识、令牌和修订 |
| 被取代的旧普通卡 | 只在本地移除，不发命令 |
| 撤销成功后短暂显示的“已撤销” | 不显示 × |

请求是绑定四字段 `{ sessionId, toastId, undoToken, expectedRevision }`，精确键集并递归拒收禁用字段。响应必须带 `result` 和 `toast` 两键，`result ∈ dismissed | already_dismissed | already_ended | stale_state`，双端校验器强制：

| `result` | `toast` | 语义 |
| --- | --- | --- |
| `dismissed` | 带 `dismissed: true` 的 `expired` 或 `undo_failed` | 本次关闭生效，修订 +1 并定向发出新快照 |
| `already_dismissed` | 带 `dismissed: true` 的 `expired`、`undo_failed` 或 `closed` | 重复关闭，幂等 |
| `already_ended` | 不带 `dismissed` 的 `consumed`、`expired`、`superseded` 或 `closed` | 这张卡已因别的原因结束，前端照样移除 |
| `stale_state` | `null` 或任意快照 | 会话、标识、令牌或期望修订不合，未改变状态 |

**后端检查顺序（不得重排）**　① 框架调用方标签鉴权 → ② 请求形状 → ③ `sessionId`（不合回 `stale_state` + `null`）→ ④ 按 `toastId` 查本会话墓碑（查不到回 `stale_state` + `null`）→ ⑤ `undoToken`（不合回 `stale_state` + 当前快照）→ ⑥ 已带 `dismissed: true` 且 `expectedRevision <= revision` 回 `already_dismissed`，期望修订更大回 `stale_state` → ⑦ `consumed`/`expired`/`superseded`/`closed` 同样按期望修订回 `already_ended` 或 `stale_state` → ⑧ `shown`/`undo_failed` 要求 `expectedRevision == revision`，不合回 `stale_state` + 当前快照 → ⑨ 生效：

- `shown`（不论是否悬停、是否已到期）：推进为 `expired`，加 `dismissed: true`，`held` 置为 `false`（字段保留）并去掉 `hold`，`expiresAtMs = max(now, issuedAtMs + 1)`，修订 +1。绑定组仍留在撤销历史，托盘和热键的无绑定撤销照常可用。
- `undo_failed`：相位不变，加 `dismissed: true`，修订 +1。不重试、不放弃、不清主窗撤销记录，主窗仍可重试或放弃。该卡不再阻止隐藏空面。之后重试再失败仍保持 `dismissed: true`，不会重新弹出；转 `closed` 时保留该标记。

前端收到 `stale_state` 且回带同一 `toastId` 的更新快照、该卡仍是未关闭的 `shown` 或 `undo_failed` 时，按新修订补发一次；同一卡最多发两次，之后只保留本地移除。命令调用失败时保留本地移除，不自动重放该卡的关闭；仅在明确确认后端缺少命令时停用该能力，单次传输或回执校验异常不得永久阻止用户对后续卡片明确发起关闭。未确认关闭的卡重连时按后端确认状态恢复展示。

关闭最后一张卡后，前端照常在退场结束时发 `report_toast_surface_empty`，水位取关闭生效后的最新水位。旧水位的空面报告按原规则回 `stale_state`，不得隐藏新一轮。空面报告若先于关闭生效到达、得到 `still_active`，前端之后收到该卡带 `dismissed: true` 的快照（关闭响应、推送或拉取，先到者为准）且提示面仍空时，按当时最新水位补报一次；每张关闭的卡最多补报一次。上一次报告已得到 `hidden`、或提示面已有新卡时不补报。最新一轮已终态、旧失败卡仍占用时，后端暂存已对齐的空面报告。最后一项占用解除时按同会话和水位复核，原生隐藏前再核对；新一轮改变水位或新失败重新占用时，旧报告不得隐藏提示面。

#### 空面报告的宿主代次（#214）

`report_toast_surface_empty` 请求必须附本宿主同步结果绑定的 `surfaceEpoch`（32 位小写十六进制）。鉴权先于形状校验；缺失或非法代次拒绝且无副作用，旧代次回 `stale_state` 且不得隐藏。旧后端缺代次时前端不报告空面，依原生兜底安全降级。新宿主成功建立时作废旧代暂存报告；对已排队隐藏和普通空面报告，保存决定当时的代次，在主线程同时复核该代次、会话、水位和占用，绝不能用执行时的新代次替换来源。仅当前代的有效空面报告可隐藏，失败创建或查询不换代。

#### 失败卡重连快照（#214）

`get_auto_fit_toast_state` 保留原 `toast` 最新轮语义，并在同一服务锁内可选附当前成功建立且与调用方宿主绑定的 `surfaceEpoch` 和 `retainedFailures` 数组：本会话仍为 `undo_failed` 且未确认 `dismissed:true` 的失败快照，按 `toastSeq` 升序、`toastId` 唯一；使用现有脱敏快照字段，仅提示窗调用方可读。列表可包含与最新 `toast` 相同的失败卡，消费端按会话和标识去重；失败卡不恢复撤销资格，不复活已关闭或失效记录。旧响应缺列表兼容，缺席不代表关闭；迟到同步不得覆盖更新代次或已确认关闭。同步结果不得泄露跨会话记录。

宿主创建时将本代唯一 `surfaceEpoch` 安全地注入本代文档；新文档查询时以可选 `surfaceEpoch` 字段表明自己所属代次。仅匹配当前成功建立宿主代次的查询可返回该代次，缺失、格式非法或不匹配不得获得新代次；兼容旧查询的空请求可回旧形状但不授予续租能力。代次使用固定 32 位小写十六进制字符串，不使用会丢失精度的数字，并且进程内不可复用。匹配和一致快照在同一锁下完成；旧宿主迟到查询不得接管新代。

新宿主成功建立且确有应恢复的失败展示时，原生仅在首次建立时给一次首次同步机会，将既有截止推至 `max(原截止, now + 15000)`；不重置 65 秒。创建失败、重复 show、普通查询和旧代续租均不延长，不自动循环建窗。该 15 秒为主管依据现有心跳与租约选择的实现参数，非新增用户裁决；到期仍复核水位、宿主代次及恢复占用。

#### 提示面租约 `renew_toast_surface_lease`

旧卡和悬停暂停让提示面可能显示超过 65 秒。原生兜底不能再凭固定时长推断前端已空，改为前端失联才清理：

- 前端：提示面有任一张卡，且已同步、见过提示时，至少每 10000 ms 发一次 `{ sessionId, surfaceEpoch, lastToastSeq, lastRevision }`，`surfaceEpoch` 为绑定当前宿主的 32 位小写十六进制不透明字符串；旧快照缺代次时不发续租，不推测或补默认值，水位规则同空面报告，两项都必须 ≥1，精确键集。提示面变空后停止续租，改发空面报告。首次调用失败即标记租约不可用，不重试，此时旧卡可能被原兜底提前收走，属于可接受的降级。
- 后端：鉴权和形状校验后核对调用方宿主代次、会话与最新水位，不合回 `stale_state`；缺失或非法代次按形状校验拒绝并无副作用，旧代不得通过迟到查询获得新代的代次。兜底已布防时把截止改为 `max(原截止, now + 15000)` 并回 `renewed`；未布防（最新一轮仍 `shown` 且无其他已布防的失联兜底）回 `not_needed`。未关闭的失败卡从进入失败态起布防 65 秒，续租同样按上述规则延长。响应只有 `{ result }`，`result ∈ renewed | not_needed | stale_state`，不回带快照或时刻。
- 前端崩溃、卡死或停止续租后，兜底在最后一次有效续租的 15 秒内（或原 65 秒截止，取较晚者）照常不激活地隐藏空白提示窗。续租不改变提示相位、撤销资格或空面判定。恢复操作进行中禁止隐藏；看护到期只隐藏失联提示面，不修改失败记录及主窗重试权，隐藏前复核同会话、水位与窗口代次。重连同步仅恢复后端确认仍应展示且未确认关闭的卡，不激活提示窗。

#### 兼容与降级

旧后端没有这两条命令、也不发 `hold`、`lifetimeMs`、`dismissed` 时：前端首次调用失败即停用对应能力。没有关闭命令时 × 仍在本地移除卡片，原生窗等当前卡到期或兜底后收起。旧后端的悬停快照带 `held: true` 却没有 `hold`，新校验器按形状违规拒收，所以后端实施 PR 合入前，真实应用里的悬停暂停不可用，前后端须同版发布。新后端不得再按旧规则把截止设为 `issuedAtMs + 60000`。

### 提示相位机与生命周期（后端义务）

- 签发：一次自动适配写窗成功且回读确认后，后端才为该已提交组签发提示（`shown`、修订 1、`toastSeq` 为本会话下一序号、`affectedCount` 为实际影响数、截止时刻按后端策略）。未提交/未影响的适配不产生提示。
- `shown → consumed`：绑定撤销被接受（第 ⑪ 步），或绑定组被其他路径（托盘/热键的无绑定 `undo_last`）实际消费时，后端必须同步把该提示推进为 `consumed` 并发事件——其他路径的消费不得让旧提示还停在可点状态。
- `consumed → undo_failed`：恢复路径上的允许推进。绑定撤销的恢复整轮结束于待重试时修订 +1 并发事件，`expiresAtMs` 置 `null` 并带 `failureCategory`（映射见上）——失败态优先于常规短超时、不自动消失（用户点 × 只关闭展示，见 #214 一节），拉取（`get_auto_fit_toast_state` 返回该墓碑）与重连恢复都必须恢复这一常驻展示；成功则保持 `consumed`。`undo_failed` 之后不经提示重试、不经提示再次撤销（点击只回 `already_consumed`），重试/放弃走 `main` 的既有命令。
- 已接受的悬停在转旧前尚未送达前端时，确认按请求绑定、同代同卡校验后仅用于保留该旧卡原暂停起点、余量和上限，不推进最新水位或恢复旧卡撤销资格；迟到确认不得复活已关闭、淘汰或换代的卡。
- `undo_failed → closed`：失败提示的收尾终态。仅重试再次失败时保留 `undo_failed`（修订 +1、按最新失败刷新 `failureCategory`）；`main` 侧重试成功或放弃（`abandon_undo`）则转 `closed`。转 `closed` 时去 `failureCategory`、恢复数值截止（大于 `issuedAtMs`）、修订 +1 并发事件，`dismissed` 若已为 `true` 则保留，前端据此关闭失败提示；`closed` 之后悬停/撤销/开主窗一律只回精确终态结果，绝不复活。
- `shown → expired`：后端时钟到达截止时刻，或用户点 × 关闭当前卡（#214，带 `dismissed: true`）。前端本地计时只负责隐藏（本地时钟判定 `now >= expiresAtMs`），不自行推进相位；点击一律以后端判定为准（第 ⑧ 步）。
- `shown → superseded`：更新的自动适配提交使绑定组不再是最新可撤销组时（包括新一轮提示签发、或非提示路径提交了新的撤销组）。旧提示的撤销按钮此后只会得到 `superseded`。
- 终态墓碑：`consumed`/`expired`/`superseded`/`closed` 为终态，`undo_failed` 为可收尾的保留态（只可经上条转 `closed`）；恢复路径上的 `consumed → undo_failed` 除外。后端在同会话内维护一份按 `toastId` 索引的墓碑表，保留本会话每一轮提示的终态快照至会话结束（轮数与桌面适配次数同量级）；新 `toast-2` 取代 `toast-1` 时明确把 `toast-1` 记为 `superseded` 墓碑入表，迟到请求按检查顺序第 ④ 步查到墓碑即可精确回 `superseded`/`expired`/`already_consumed`。`get_auto_fit_toast_state` 的 `toast` 保留最新一轮供展示对账，重连时另附可选 `retainedFailures`（见 #214 重连快照），不承担任意标识查找。真正从未在本会话签发过的 `toastId`（含跨会话标识）才回 `stale_state` + `toast: null`。开关关闭、暂停、窗口关闭都不直接改变提示相位：开关/暂停只影响未来资格，绑定组失效/被消费才按上述规则推进。
- 并发：同一提示的重复点击靠后端单写者检查顺序收敛（先到者消费、后到者 `already_consumed`）；前端本地防抖只是体验优化，不作正确性依据。

### 消费端同步语义：本地代次/时钟不跨线，跨端版本才跨线

原有业务判序使用 `sessionId`/`toastId`/`toastSeq`/`undoToken`、`stateVersion` 与 `revision`。#244 另允许传递高度报告所需的 `surfaceEpoch`、`layoutSeq` 和测量值，文档代次与本地订阅代次相互独立。纯本地字段禁止发送、禁止后端依赖：订阅代次、拉取同步令牌、本地时钟时刻、待发意图、提示展示态、监听句柄。参考状态机活在双端测试里（不是产品代码），规则如下（场景见样例 `state_scenarios`，双端逐步对拍）：

1. **换订阅即重同步，且监听不得泄漏**：建立新订阅代次时清空两聚合基线、待发撤销意图与在途拉取令牌、显示回未知；高水位只保留作跨代次比较，旧代次推送与旧响应一律丢弃且不触碰新代次状态。并发重订阅须建模为开始（`beginSubscribe`）/完成（`completeSubscribe`）/迟到监听落定（`resolveStaleListen`）：只有最新开始的那一代次完成时才落定当前句柄，较早代次的完成或迟到返回一律立即退订、计入审计且绝不覆写当前句柄；两种返回顺序（旧先、新先）都不得泄漏监听。
2. **推送不能重置会话**：同会话本代次推送按 `(sessionId, toastSeq, revision)` 字典序应用——`toastSeq` 更大即新一轮取代，不以任何毫秒时间戳判序；同轮内修订更高才推进、同修订按重复丢弃、更低按过期丢弃；跨会话推送一律丢弃。只有本代次可信拉取能切换会话基线（接受新会话的低版本）；开关拉取切换到新会话时必须同步清空旧会话的提示高水位与基线（已知当前会话之后，旧会话提示推送按错会话拒绝，绝不复活）。拉取入口先验代次与捕获的拉取令牌，不合只计丢弃、不动任何基线。
3. **提示取代、墓碑与 null 不误擦**：终态提示面前同轮 `shown` 复活一律丢弃（`consumed → undo_failed` 的同轮推进除外）。撤销/悬停/开主窗响应携带的提示快照若不比当前基线新（迟到的取代/重复响应），只记录结果，不回滚当前提示（提示窗没有也拿不到完整 `UndoState`，失败可见信息只有脱敏 `failureCategory`）。`toast: null` 的响应（`stale_state`）绝不擦除当前展示：仅当当前基线正是本次意图的目标轮（`toastId` 与 `toastSeq` 皆同）时才可清空，已被更新轮次取代时必须保留新提示。拉取期间已应用本代次推送（推送在拉取同步期间推进基线）时，迟到的 `pullToast(null)` 不得清空该提示，按过期拉取丢弃；无此推进时可信 `null` 才清除展示基线。
4. **本地时钟只隐藏、不裁决，且定时器绑定三元组**：本地隐藏定时器必须绑定 `(toastId, revision, expiresAtMs)`，回调时三元组与当前基线不一致即为过期定时器、丢弃计数（绝不误隐藏已延长提示）；一致时才隐藏。本地时刻达到 `expiresAtMs` 同样只隐藏、点击本地拦截；后端仍以其时钟裁决，前端不得用本地判定冒充相位推进。`undo_failed` 无本地截止、不设自动隐藏定时器。
5. **点击与悬停意图单发**：撤销点击仅当前基线为 `shown` 且未到期且无在途撤销意图时记本地待发意图（含目标 `toastSeq` 与修订）；鼠标进入记悬停 `hold` 意图、离开记 `release` 意图（快速进出以最后一次本地意图为准，在途响应按基线判序收敛、绝不卡住）；开主窗仅当前基线为 `undo_failed` 时记意图。其余本地意图计忽略。响应只认本代次：过期代次响应丢弃且不清新代次意图。`busy` 响应不清提示（仍可再点）；其余结果以响应快照为准更新展示（按第 3 条的 null 规则）。
6. **开关展示派生**：只读派生 `unknown`（无基线）/`unavailable`（M3a 不可用）/`off`（`switchEnabled=false`）/`paused`（开关开但暂停）/`on`（有效开启），不回写任何状态。

### 兼容与安全降级

`CONTRACT_VERSION` 仍为 `1.0.0`，v1 的 10 命令、4 事件、10 错误码与 M2 增补一字不动，M3a 是并列的新样例而非替换。握手 `compatible=true` 只说明 v1 核心形状可互通，**不代表 M3a 命令/事件已注册**。旧端不认识 M3a 事件名即不订阅，旧后端收到 M3a 命令名会被框架拒绝——两者都必须安全降级：新前端首次拉取 M3a 状态失败（未知命令、`not_implemented`、未授权或形状不合）即标记 M3a 不可用，隐藏提示、开关显示为不可用、停用撤销意图，并且不得从 `list_windows`/`get_undo_state` 猜开关态、不得把无绑定的 `undo_last` 当作提示撤销的替代品、不得因握手兼容就重试假定支持。重新订阅（前端重挂载）才允许重新拉取判定。形状不合的事件按 v1 约定走 `onContractViolation` 报告，不进业务回调。

### 尚未冻结（实施单或决策单决定，不在本增补偷定）

提示窗的窗口形态、位置与生命周期（#244 已规定的高度报告、定位及显示顺序除外）；不激活显示的平台创建方式；常规（未悬停）初始有效期时长数值（#214 冻结单次暂停上限 30000ms、租约宽限 15000ms 与续租间隔不超过 10000ms，原 2000ms 释放与 60000ms 硬上限作废）；托盘开关菜单项的呈现细节（勾选/文案/tooltip，须满足“双维度可辨识”）；主窗撤销处置处的确切定位形态（`open_main_for_undo` 的聚焦目标）；自动适配纳入可暂停功能集合的运行时改造；`has_pauseable_feature` 与 M3a 的接线；重试/放弃入口在 M3a 最小界面的位置（契约只保证其经既有命令可达）。开关在设置首页的可写形态同样未冻结：本增补只给只读回读，若将来前端要直接切换开关，须另行增补契约。

## 一致性检查

共享样例 `contract-v1.json` 含：契约版本、`version_compatibility` 用例集、`enums` 段（每个枚举的全部线缆值，含错误码全集）、10 个命令的请求与成功响应（`set_hotkey_bindings` 另有 `command_variants` 的回滚响应样例）、4 个事件负载、`errors`（10 种错误各一，含三种热键拒绝）、`invalid_samples`（按 `kind` 分类的应拒绝形状：非法稳定码、相位不变量、条件必填、负数计数等；隐私窗带标题为例外——TS 侧整批拒收，Rust 侧入站反序列化直接抹掉标题，两端都保证标题不外泄）。

- Rust 测试（`app/src-tauri/src/ipc/` 内）：把每个样例反序列化进对应类型，再序列化回来与样例逐值比对；每个枚举用穷尽 match 从变体生成线缆值与 `enums` 段比对（加变体时 match 不穷尽、编译即红）；`invalid_samples` 按 kind 断言拒绝；版本用例断言两端同一判定表。
- 前端测试（`app/ui/src/ipc/*.test.ts`）：运行时校验器解析每个样例并逐字段重组后与样例深比对；模拟适配器在默认配置下逐命令产出必须等于样例响应；事件推送给订阅者的负载必须等于样例负载。
- 负例（实现阶段实测，输出随回报附上，不入仓）：把 Rust 与 TS 两端各改一个字段名（如 `windowId` → `window_id`）分别跑测试确认双端都变红，再改回。
- 现行 #209 使用 `m2-group-list-v1.json`。按上文执行约定离线核验，Rust 与 TypeScript 仍须另行接线并补拒绝反例，旧样例通过不代表新契约或真实运行时通过。
- 历史 M2 增补（#153）：共享样例 `m2-group-v1.json` 独立于 `contract-v1.json`，双端测试共读同一份文件，分三层断言、不得混报——**形状层**：测试内镜像校验器逐字段重组/往返正例，`invalid_samples` 按 `kind` 独立断言拒绝（含禁用成员字段、URL/路径/`data:` 形图标引用、悬空当前项、解散/单成员活动组、激活未经回读确认、无组响应的非 stale 结果、请求缺参/空会话/零期望版本/错会话等），枚举与授权矩阵、热键兼容段与两端锁定值比对；**状态语义层**：测试内参考状态机逐步执行 `state_scenarios`/`selection_scenarios` 并断言每步期望（同版本可信拉取解遮蔽、旧订阅推送与旧拉取进不了新轮且不清除新一轮令牌、拉取中收到更新后旧拉取才闭环、跨会话重置与跨会话在途旧拉取、解散不复活且已解散旧组拉取不回滚已推进的新组、隐私翻转撤回与版本回退丢弃、成员移出后旧快照不恢复、并发重订阅两种返回顺序下监听均不泄漏、确认终态墓碑、未回读确认不抢先高亮）；**真实运行时层**：本增补未注册命令/事件、未改权限与窗口，真实调用方鉴权、定向投递、WebView 渲染、Win32 身份/隐私/提权复核与前台回读、静态图标提取均**未测**，留待实施单与主管 Windows 机械验收（ADR 0007），不得拿形状/模拟结果冒充运行时通过。
- M3a 增补（#169/#174/#186）：共享样例 `m3a-auto-fit-v1.json` 独立于前两份样例，双端测试共读同一份文件，同样分三层断言、不得混报——**形状层**：测试内镜像校验器逐字段重组/往返正例，Rust 枚举每个变体经 `serde_json::to_value` 实际序列化并往返与样例 `enums` 比对（禁止手写字符串自圆其说），失败分类映射表双端逐项对拍且未识别一律降级 `unknown`，`invalid_samples` 按 `kind` 独立断言拒绝（含有效开启的组合不变量、禁用隐私字段及位置/身份旁路键在快照/请求/响应各路径的递归拒绝、`fittedSize` 精确键集与正整数、硬上限与悬停不变量、失败态的 `expiresAtMs: null` 与分类有无、`undoState`/`lastFailure`/`reasonCode` 泄漏路径、空面水位 `(0,0)` 不变量与 `hidden`/`still_active` 响应耦合反例），禁用字段清单与授权矩阵（8 动作 × 4 标签全覆盖、按动作收窄）双端锁定比对；**状态语义层**：测试内参考状态机逐步执行 `state_scenarios` 并断言每步期望（正常命中与撤销成功、撤销失败待重试、重复撤销不重撤、提示过期不撤销、被更新适配取代且旧提示响应不回滚新提示、乱序/重复/旧代次推送丢弃、后端会话重置只能由可信拉取完成、旧端不可用时的安全降级、开关与暂停组合派生、忙不消费提示、并发重订阅在旧监听先返回与新监听先返回两种顺序下均不泄漏且不覆写当前句柄、`toast: null` 响应与迟到 null 拉取不误擦更新的提示、开关拉取换会话同步清空旧提示基线、同毫秒提示以 `toastSeq` 判序、悬停进入/离开的常规与硬上限精确边界与夹紧、持续悬停触顶过期、旧本地定时器不误隐藏新修订、快速进出乱序响应不卡住、失败提示常驻拉取与重连恢复及重试收尾、仅失败态开主窗）；两端测试末尾另断言每条审计丢弃计数至少被一个真实场景命中，防假覆盖；**真实运行时层**：本增补未注册命令/事件、未改托盘菜单与权限、未建提示窗，真实调用方鉴权、定向投递、`emit_to`、提示窗不激活保证与原生主窗聚焦、Win32 身份与交互状态复核、缓存命中写窗均**未测**，留待实施单与主管 Windows 机械验收（ADR 0007/0008），不得拿形状/模拟结果冒充运行时通过。

- #214 增补：增量样例 `m3a-toast-hover-v1.json` 与前两份 M3a 样例合用。双端各自接线时读 `supersedes` 跳过作废旧样例，并逐项断言 `hold_cases`、`dismiss_cases`、`lease_cases`（后端算术）与 `display_cases`（前端本地时间线）、新增 `invalid_samples` 拒收、`valid_snapshots`/`valid_responses` 接受、2 动作 × 4 标签授权。前端在实施 PR 接线，后端由后端实施 PR 接线，样例通过不代表真机通过。

## 检查与真机清单

- `app/`：`npm ci`、`npm run lint`、`npm test`、`npm run build`
- `app/src-tauri/`：`cargo fmt --all -- --check`、`cargo clippy --workspace --all-targets --locked -- -D warnings`、`cargo test --workspace --locked`
- 回到 `app/`：`npm run tauri -- build --bundles nsis --ci --no-sign -- --locked`
- 真机：原 v1 任务不操作真实窗口、无平台调用。打包产物由主管在 Windows 上启动空壳冒烟（托盘出现、可退出），前端握手走真实适配器只验证版本判定通路；窗口/撤销/热键/设置的真实数据要到后续接入任务才有。本任务不勾选任何移动窗口类清单项。#153 M2 增补同样不触碰真实窗口、不新注册命令/权限/热键：由主管按 ADR 0007 在 Windows 上运行双端共享样例检查并核对失败路径，实际触窗验收留到实现单用自建隔离窗完成。#169 M3a 增补同样不触碰真实窗口、不新注册命令/权限、不建提示窗：由主管按 ADR 0007 在 Windows 上运行双端共享样例检查并核对失败路径与授权矩阵，提示不激活与托盘开关的实际触窗验收留到实施单用自建隔离窗完成（ADR 0008 过关场景）。
- [#209 验收](https://github.com/Sprink1eT/adaptive-window-manager/issues/209) 由非作者独审、主管 Windows 离线核验新样例的兼容、授权、投递和竞态，并另跑 #153 旧双端回归。新样例未接入仓内测试，离线检查不证明真实权限或窗口行为。契约阶段不触窗，运行时验证归后续实施。

## 已知留白（后续任务处理）

- `list_windows` 的刷新时机与节流、图标引用的产生方式，归 75 接入任务。
- `undo_last` 不自动重试：失败一轮后停在 `retry_required`，由用户经 `retry_undo`/`abandon_undo` 决定（76 的令牌仍不出后端，命令在后端内部验轮次）。
- 事件单调序号（`list_windows`/`get_undo_state` 与事件流的对账）、操作来源 `kind` 与取消命令（M3 的探测/排布长操作才需要）留待后续任务以次版本加法加入；叠放切换的最小契约已由本文件“M2 临时组与加选提示”增补定义（成员、顺序、当前项、激活）但尚未注册接线，窗口形态、热键键位与图标通道仍按该节列明的边界留待实施单。
- 热键弦规范化、冲突检测与批量重绑计划已由 78（#119）实现在 `wm-core`；接入任务 rebase 后把平台注册执行层接到本契约，逐项映射 `HotkeyError`/`RebindError` 与动作名表。外部占用在注册试探时发现，按回滚结果透传。
- 设置的持久化位置与旧库导入归设置存储任务；本契约只定形状。
