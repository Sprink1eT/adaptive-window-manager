# 75 · M1 只读窗口身份与边框快照

基线 `7abb25fc056acdb4b54a5ca330dda37a09e7dada`，分支 `feat/75-window-snapshot`。依赖[任务 74](74-frame-geometry.md)的 `Rect`、`invisible_margins` 和[迁移计划](../current/plan-v0.4-tauri.md) M1。先提交任务书，再提交测试与实现。

## 范围与选型

- 只写本任务书、`app/src-tauri/crates/wm-win/`、必要的 `app/src-tauri/Cargo.lock` 和 `tests/test_window_snapshot_parity.py`。只用已锁定依赖，`serde_json` 仅作测试解析。生产采集仅限明确传入的 HWND，不枚举、不查标题、类名、进程路径或内容，不写窗口、不激活、不改 DPI 设置，不接入口、前端或 CI。测试只使用 fake 或显式创建的隔离窗口。
- 旧 `_winapi_query.py` 将可见框与进程名、标题等拼为 `WindowInfo`，`winapi.py` 独立查询 placement，`_winapi_undo.py` 将调用方给的矩形与另读的 placement 配对，恢复时主要检查 HWND 仍有效。保留 DWM 优先、可用外框回退及零边距、最小化与最大化区分、原始 placement 位置字段。将身份与几何绑定，读取失败显式返回，最小化坐标单独存放，placement 坐标不混入屏幕可见框。
- 只核查 HWND 或 HWND/PID/TID 可省两次进程查询，但前者会接受有效的替代窗口，后者缺少 PID/TID 同值时的进程代际证据。选 HWND/PID/TID 加进程创建 FILETIME，读取前后各查询一遍，每次以 HWND 所属 PID/TID 核对包住进程时间查询。代价是额外调用和有限进程查询权限；句柄及时 RAII 关闭，无缓存或常驻监控。用旧版只看有效 HWND 的替换反例、同数值不同进程创建时间反例和权限故障证明改进。线程启动时间额外要求打开线程，对同一线程重建窗口仍无帮助，本任务不引入。
- 各 API 无法提供原子快照。相同进程同线程复用 HWND 等情况仍可能无法识别，复核成功后也可能马上发生变化。未来枚举可在筛选后调用快照，撤销或写操作可在使用前即时复核并独立处理写入和回读，两者由后续任务接入。

## 接口与失败语义

- Windows 公开 `wm_win::window_snapshot::{read_window_snapshot(hwnd), verify_window_identity(hwnd, &identity)}`，分别返回 `Result<WindowSnapshot, SnapshotError>` 与 `Result<(), SnapshotError>`。身份令牌由快照取得，内部仅保存数值，不持有窗口或进程句柄。快照前后比较完整身份，读取出错也执行尾部复核，已经确认的身份失败优先于几何读取失败。候选 HWND 不匹配立即拒绝。
- 快照要求调用线程为 Per Monitor V2，避免虚拟化的 `GetWindowRect` 和物理 DWM 坐标混算。placement 的 `flags`、`showCmd`、`ptMinPosition`、`ptMaxPosition`、`rcNormalPosition` 按原值保存。保留 Win32 placement 坐标约定，普通顶层窗使用工作区坐标，工具窗等依 Win32 规则使用屏幕坐标。几何读取前后比较 placement，发现变化则丢弃此次采样。依据 [GetWindowRect](https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-getwindowrect)、[GetWindowPlacement](https://learn.microsoft.com/en-us/windows/desktop/api/winuser/nf-winuser-getwindowplacement)、[WINDOWPLACEMENT](https://learn.microsoft.com/en-us/windows/win32/api/winuser/ns-winuser-windowplacement)。
- 显示状态根据成功读到的原始 `showCmd` 区分普通、最小化、最大化。未知值显式失败。普通和最大化保存物理外框、DWM 可见框及有符号边距。DWM 一般不可用时回退为已读外框、零边距并附来源与 HRESULT，明确拒绝或消失则失败。DWM 成功但几何不合法、外框不合法或几何溢出均显式失败。最小化仅保留原始物理外框边坐标作为观测值，无可见框或边距。最大化观测框也只能描述当前状态。
- 区分窗口消失、权限拒绝、一般 API 失败、身份不一致、采样期间 placement 变化、错误 DPI 上下文、未知状态和无效几何。读取不到进程创建时间即无法复核。复核也不能判断是否具备写入权限。

## 检查

从旧 `tests/test_winapi.py` 的普通阴影、高 DPI 非对称、DWM 回退、最大化撤销和最小化撤销场景采集 fake 输入，待原断言通过后导出共享 JSON。Python 重放原 fake 查询，Rust 重放同一输入，双方验证完整组名并拒绝空、漏、重复组。旧版最小化占位框、读取失败时状态布尔值、HWND 替换等有意差异以独立反例证明。

- 仓库根目录执行 `uv run python tests/test_window_snapshot_parity.py --export`，重导应无差异。执行 `uv run pytest tests/test_winapi.py tests/test_frame_geometry_parity.py tests/test_window_snapshot_parity.py`、`uv run ruff format --check .` 和 `uv run ruff check .`。全量 pytest 由主管串行执行。
- `app/` 依次执行 `npm ci`、`npm run lint`、`npm test`、`npm run build`。`app/src-tauri/` 依次执行 `cargo fmt --all -- --check`、`cargo clippy --workspace --all-targets --locked -- -D warnings`、`cargo test --workspace --locked`，最后回 `app/` 执行 `npm run tauri -- build --bundles nsis`，只构建。

## 主管 Windows 真机清单

执行者仅在 `app/src-tauri/` 编译 `cargo build -p wm-win --example window_snapshot_check --locked`。主管在同目录显式执行 `cargo run -p wm-win --example window_snapshot_check --locked`。工具在首个 HWND 前设置 PMv2，全部目标由该进程自建，禁止激活及操作其他窗口。输出只包含场景名和结果。

- [ ] 隔离窗读取成功，普通态 placement、外框及可见框来源可读，原身份可复核。关闭后读取与复核均返回已消失。
- [ ] 两个隔离窗同时存活时，用另一窗口的身份令牌复核应失败。
- [ ] 重复查询后无进程句柄净增，关闭两个隔离窗并检查已销毁，工具退出码为 0。最小化占位、最大化、竞争、拒绝与 DWM 回退以 fake 用例作确定性验证。
