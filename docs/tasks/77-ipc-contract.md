# 77 · 前后端 IPC 契约 v1 与前端模拟适配层

基线 `f354368`（#116、#117、#118 已合入），分支 `feat/77-ipc-contract`，PR 目标 `main`。先单独提交本任务书，再提交实现。读过 `AGENTS.md`、`docs/current/plan-v0.4-tauri.md`、主管交接“从需求到合并”一节、[75](75-window-snapshot.md)、[76](76-undo-history.md)。任务 78（热键纯逻辑）并行开发中，本任务只与其对齐接口形状，不等它、不改它的范围。

## 决定：不用类型生成工具，手写双端类型 + 共享 JSON 样例对拍

比较过三条路：

| 方案 | 做法 | 代价 | 结论 |
| --- | --- | --- | --- |
| ts-rs / specta 从 Rust 生成 TS 类型 | Rust 类型是唯一真源，前端类型自动生成 | 新增构建期工具与生成产物入仓；事件、错误联合、校验函数仍要手写；生成文件与手写适配层混放容易漂移；工具升级要连带改两端构建 | 不用。契约还在定型期，生成收益小于流程成本；定型后如字段数明显膨胀再单独提案引入 |
| JSON Schema 为真源，两端各自生成/手写 | 语言中立，前端可直接校验 payload | Rust 端用户多为手写 struct，Schema 与 struct 仍需防漂移，等于多一份要同步的真源 | 不用。改用“样例 JSON 为真源”：字段以样例为准，两端类型都从样例反推测试 |
| **手写双端类型 + 一份共享样例往返校验（本任务采用）** | Rust 用 serde 定义契约类型，TS 手写同名类型与运行时校验器；两端测试读同一份 `contract-v1.json` 做反序列化→序列化与校验→逐字段比对 | 两端各写一遍类型，字段改名时靠样例测试兜底（见“一致性检查”负例） | **采用**。和 74–76 的共享 JSON 对拍做法同构，主管与前端团队都只读一份样例即可开发 |

迁移不是照搬旧 Python 界面：旧版 Qt 信号、回调注入不进入 v1。v1 只定 Tauri 命令/事件这两条通道的线缆形状。

## 范围与文件

- Rust：`app/src-tauri/src/ipc/` 新模块（类型、错误、版本、命令），`main.rs` 只加注册；`app/src-tauri/Cargo.toml` 加 `serde`（derive）为正式依赖、`serde_json` 为仅测试依赖（与 `wm-core`/`wm-win` 现有 `=1.0.157` 锁定一致）。`serde` 1.0.230 已在锁文件中作为传递依赖，新增直接依赖不引入新包，只更新应用包的依赖列表。
- 前端：`app/ui/src/ipc/` 提供类型、统一接口、真实适配器、模拟适配器与选择开关；`app/ui/src/main.tsx` 加最小接线（启动握手，不改界面与视觉）。
- 必要的新依赖：`@tauri-apps/api`（`app/package.json` + 锁文件）。理由：真实适配器必须调用官方 `invoke`/`listen`，无此包前端只能走非官方全局通道，不能靠 Tauri 后端暴露。版本与已锁的 `@tauri-apps/cli` 同为 Tauri 2 主线。如主管不同意，真实适配器应整层退回、只留模拟层，不做替代 hack。
- 必要接线：`app/src-tauri/capabilities/default.json` 增加 `core:event:default` 一条权限。理由：Tauri 2 下前端 `listen` 需要该权限，否则事件订阅在运行时被拒；只授事件收听，不授文件、网络等其他权限。
- 共享样例：`app/ui/src/ipc/fixtures/contract-v1.json`，是字段命名的真源。Rust 测试以相对路径读取同一文件。
- 不改 `crates/wm-core`、`crates/wm-win` 公共接口；不接真实平台调用；不操作真实窗口；不改界面视觉（无颜色/字号字面量）。

## 版本规则

- 契约版本是三段式字符串 `主.次.补丁`，v1 为 `1.0.0`。Rust 常量 `CONTRACT_VERSION` 与 TS 常量 `CONTRACT_VERSION` 必须相同，样例文件头也是同一值，任一端改值样例测试都会失败。
- 兼容判定只有一个纯函数（两端各一份，样例里的 `version_compatibility` 用例集覆盖）：解析成三段整数后，**主版本必须相等**；主版本相等时次/补丁差异一律兼容（次版本只许增字段这类加法变更，解析器必须忽略未知字段）。解析失败或主版本不等 → 不兼容。
- 前端启动必须先调用 `ipc_handshake` 并校验：不兼容时前端明确报错（错误码 `incompatible_contract`）并停止业务调用，不降级猜字段。响应里 `compatible=false` 与直接抛该错误是同一件事的两种表达：后端握手命令返回结构化结果，前端据此抛类型化错误；事件负载里带版本、前端逐条校验版本可兼容，不兼容的事件丢弃并报错。

## 线缆约定

- 字段名驼峰（`windowId`），枚举值蛇形（`mica_alt`、`retry_required`）。Rust 结构体用 `#[serde(rename_all = "camelCase")]`，枚举用 `rename_all = "snake_case"`。
- 矩形一律物理像素、显示器虚拟桌面坐标：`{ x, y, width, height }`，`x/y` 可负（多显示器），`width/height` 为正时才有意义。尺寸以 DWM 可见边框为准（对齐 75），最小化窗口的可见框为 `null`。
- 时间戳只有一种：`capturedAtMs`/`changedAtMs`，Unix 毫秒整数，仅用于排序与诊断，不保证两端时钟一致。
- 所有命令的请求都包在名为 `request` 的参数里（Tauri 按参数名传参），空请求就是 `{}`。响应直接是下表类型，不再套信封；错误统一为下方 `IpcError`。
- 所有事件负载首字段带 `contractVersion`。

## 命令（8 个）

除握手外，本任务命令一律返回类型化错误 `not_implemented`（带命令名），不返回假成功。真实实现由后续任务把 75 的快照、76 的撤销历史、78 的热键逻辑接进来时替换函数体，签名不变。

| 命令 | 请求 | 成功响应 | 本任务行为 |
| --- | --- | --- | --- |
| `ipc_handshake` | `{ requestedContractVersion: string }` | `{ contractVersion: string, compatible: boolean }` | 真实判定：按上节规则比较，返回后端当前版本与是否兼容。请求版本无法解析时 `compatible=false`，不抛错（让前端统一处理） |
| `list_windows` | `{}` | `{ windows: WindowInfo[], capturedAtMs: number }` | `not_implemented` |
| `get_undo_state` | `{}` | `UndoState`（见下） | `not_implemented` |
| `undo_last` | `{}` | `{ undoState: UndoState }`（撤销开始后的状态） | `not_implemented`；真实路径对齐 76：待决/恢复中返回 `busy`，无历史返回 `undo_empty` |
| `list_hotkey_bindings` | `{}` | `{ bindings: HotkeyBinding[] }` | `not_implemented` |
| `set_hotkey_binding` | `{ action: HotkeyAction, chord: string \| null }`（`null` = 解绑） | `{ binding: HotkeyBinding }` | `not_implemented`；真实路径：弦合法但被占用 → 错误 `hotkey_conflict`，弦格式非法 → `invalid_argument`。批量互换的解绑顺序（AGENTS 交叉审核项）由 78 的纯逻辑负责，本契约只定单绑形状 |
| `get_settings` | `{}` | `{ settings: Settings }` | `not_implemented` |
| `set_settings` | `{ settings: Settings }`（整份替换） | `{ settings: Settings }`（落盘后的回读值） | `not_implemented` |

### `WindowInfo`

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `windowId` | string | 会话内不透明标识，后端按“HWND + 进程/线程身份”（75 的身份令牌思路）生成，进程内唯一。**不暴露裸 HWND 给 UI**：裸句柄可被前端误用去移动窗口、且句柄复用后会指错窗口；UI 只把它当列表键与回调参数，所有写操作必须经后端命令。 |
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

76 的内部待决组令牌（`Arc` 身份，不可序列化、不可伪造）**不跨 IPC**：前端只观察状态，不驱动 begin/commit/retry。字段：

| 字段 | 类型 | 说明 |
| --- | --- | --- |
| `canUndo` | boolean | 是否存在可撤销的已提交组。待决/恢复中为 `false`（76 语义：此时 `undo()` 返回 Busy） |
| `phase` | `"idle" \| "pending" \| "restoring" \| "retry_required"` | 分别对应 76 的无活跃组、待决组待提交、恢复逐项确认中、一轮失败待显式重试或放弃 |
| `historyDepth` | number | 已提交组数，容量 20（76 默认） |
| `activeItemCount` | number | 当前活跃组未确认的窗口数；`idle` 时为 0 |
| `lastFailure` | `{ windowId: string, reasonCode: string } \| null` | 最近一轮失败项（对齐 76 的 `retry_state` 失败集中的最近项）；`reasonCode` 是后端错误码，不含标题/内容 |

### 热键

`HotkeyAction` 取值对齐旧版默认表（`src/wm/hotkey.py` 的 10 个动作）与 78 的形状预期：`fit`、`reprobe`、`save`、`undo`、`cycle_stack`、`cycle_stack_back`、`arrange`、`video_fit`、`toggle_capsule`、`open_settings`。78 若增删动作，只改两端枚举与样例。

`HotkeyBinding`：`{ action, chord: string | null, enabled: boolean }`。`chord` 是规范化字符串（如 `Ctrl+Alt+F`），规范化规则（大小写、修饰键顺序）由 78 定义，本契约只要求后端返回的已是规范形式、前端原样展示与回传。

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
| `ipc://operation-finished` | `{ contractVersion, operationId: string, outcome: "succeeded" \| "failed" \| "cancelled", error: IpcError \| null, changedAtMs }` | 长操作终态时恰好发一次；`failed` 时 `error` 必填 |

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
| `hotkey_conflict` | `{ action, chord, conflictingAction: HotkeyAction \| null }` | 目标弦被占；`conflictingAction=null` 表示被本应用外进程占用 |
| `internal` | 无 | 其他后端失败；不回传内部错误文本细节 |

## 隐私约束（对所有命令/事件/日志生效）

- 隐私窗口（`isPrivate=true`）：`title` 必须为 `null`，后端产生与前端校验两端都强制；前端收到带标题的隐私窗按 `invalid_argument` 拒收整批数据。图标引用、应用标识在隐私窗上同样不得携带能反推出聊天内容的信息（`iconRef` 只是应用级图标键）。
- 任何错误、事件、进度负载不得包含窗口标题、窗口内容、截图路径、进程完整路径或密钥。`message` 只写泛化文案。
- 标题本身（非隐私窗）在 UI 列表里可显示，但禁止写入日志。样例中的标题全部是虚构文本，只用于对拍形状。

## 前端模拟适配层

- 统一接口 `IpcClient`（`app/ui/src/ipc/client.ts`）：8 个命令各一个方法（驼峰名）+ 4 个 `on<Event>` 订阅方法，返回取消订阅函数。所有方法返回 `Promise`，失败一律抛 `IpcError` 形状的对象。
- 真实适配器 `TauriIpcClient`：直调 `@tauri-apps/api` 的 `invoke`/`listen`，结果过 TS 运行时校验器后才交给业务层；校验失败转 `invalid_argument` 抛错，不把脏形状放行给组件。
- 模拟适配器 `MockIpcClient`：默认数据与样例文件一致（会话内可改设置、可设热键、可模拟延迟与逐命令故障注入）；自带事件推送方法（`pushWindowsChanged` 等）供前端开发与测试手动触发。`set_hotkey_binding` 的冲突判定在模拟层内复刻契约语义（目标弦被其他动作占用 → `hotkey_conflict`）。
- 选择开关：`createIpcClient(mode?)`。显式传 `"real"` / `"mock"` 优先；未传时用 `VITE_IPC_ADAPTER` 环境变量；仍未定则测试环境（`MODE=test`）用模拟，Tauri WebView 运行时内（检测 `window.__TAURI_INTERNALS__`，含 `tauri dev`）用真实，纯浏览器开发（`DEV` 且无运行时）用模拟，其余用真实。单测默认模拟由此保证，不依赖各测试文件自觉。
- `main.tsx` 接线：启动时 `createIpcClient()` 后调用握手，版本不兼容只写控制台错误（不改布局与文案），业务页面在 M5 再接。

## 一致性检查

共享样例 `contract-v1.json` 含：契约版本、`version_compatibility` 用例集、8 个命令的请求与成功响应、4 个事件负载、`errors`（8 种错误各一）、`invalid_samples`（隐私窗带标题等应被两端校验拒绝的形状）。

- Rust 测试（`app/src-tauri/src/ipc/` 内）：把每个样例反序列化进对应类型，再序列化回来与样例逐值比对；`invalid_samples` 断言 `WindowInfo::validate` 拒绝；版本用例断言两端同一判定表。
- 前端测试（`app/ui/src/ipc/*.test.ts`）：运行时校验器解析每个样例并逐字段重组后与样例深比对；模拟适配器在默认配置下逐命令产出必须等于样例响应；事件推送给订阅者的负载必须等于样例负载。
- 负例（实现阶段实测，输出随回报附上，不入仓）：把 Rust 与 TS 两端各改一个字段名（如 `windowId` → `window_id`）分别跑测试确认双端都变红，再改回。

## 检查与真机清单

- `app/`：`npm ci`、`npm run lint`、`npm test`、`npm run build`
- `app/src-tauri/`：`cargo fmt --all -- --check`、`cargo clippy --workspace --all-targets --locked -- -D warnings`、`cargo test --workspace --locked`
- 回到 `app/`：`npm run tauri -- build --bundles nsis --ci --no-sign -- --locked`
- 真机：本任务不操作真实窗口、无平台调用。打包产物由主管在 Windows 上启动空壳冒烟（托盘出现、可退出），前端握手走真实适配器只验证版本判定通路；窗口/撤销/热键/设置的真实数据要到后续接入任务才有。本任务不勾选任何移动窗口类清单项。

## 已知留白（后续任务处理）

- `list_windows` 的刷新时机与节流、图标引用的产生方式，归 75 接入任务。
- `undo_last` 成功后是否自动重试失败项由后端内部策略定（76 的令牌不出后端），前端只看 `retry_required` 相位。
- 热键弦的规范化与外部占用探测归 78；批量重置/互换的解绑顺序按 AGENTS 交叉审核项在 78 内处理。
- 设置的持久化位置与旧库导入归设置存储任务；本契约只定形状。
