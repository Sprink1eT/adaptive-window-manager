# M2 收窄复验：无预览、保护撤回与同版本重连（2026-12-14）

**结论：未通过。原六项用例通过，复核发现旧拉取能解除新订阅的遮蔽（见第 6 节）。** 对应 [#152](https://github.com/Sprink1eT/adaptive-window-manager/issues/152)，对照 [ADR 0003](../decisions/0003-validate-before-contract.md)、[ADR 0004](../decisions/0004-m2-switching-scope.md)、[ADR 0005](../decisions/0005-protected-group-members.md) 与 [双端盘点](m2-ipc-gap.md)。本次记录隔离环境的结果，未验证主线产品。关闭验证单只归档结论，[#153](https://github.com/Sprink1eT/adaptive-window-manager/issues/153) 继续暂停。

## 1. 基线、环境与复用说明

- **基线与分支**：基于 `origin/main` 提交 `c98318a`，在本地独立子树分支 `spike/152-m2-narrow-verify`（运行提交 `805f486`，整理提交 `f9745f8`，仅补齐 `dist/` 跟踪并忽略自动生成 `gen/`，未改动运行代码）构建并运行隔离夹具。验证代码只留本地，不合入主线。
- **执行环境**：本地 Windows，单主屏 96 DPI（100% 缩放），未改动用户显示缩放、系统设置、产品代码（`app/`、`app/ui/`、`crates/`）或旧原型 `9c36379`。
- **独占测量锁与隔离**：由 `run_152.py` 独占获取并在结束/中止时释放项目测量锁（`awm-spike-measure.lock`，完整试跑报告耗时 10.29 s）。6 个业务用例分别在全新独立进程与全新临时 `LOCALAPPDATA` / `WEBVIEW2_USER_DATA_FOLDER` 中运行，互不共享进程状态。
- **复用 #140 有效数据**：直接沿用 [#140 报告](2026-12-14-stack-safety-validation.md) 已确认的结论（保护属性/类名跳过 UIA 分析、失效句柄 `WindowIdentity` 判空、`ProcessChanged` 合成身份拒收、稳态十轮 GDI 13→13 / USER 10→10、不激活模拟坞保持前台），本轮未重跑 `#140` 旧夹具，不为重复已有结论再次触窗。

## 2. 证据分层（严格区分实测、模拟与未知）

| 证据类别 | 覆盖范围 | 说明与边界 |
| --- | --- | --- |
| **真实系统（OS / Win32）** | 自建隔离窗、`WndProc` 消息计数、复用主线 `wm-win` 身份/隐私/提权判定、无全局输入兜底的 `SetForegroundWindow`、真实 `GetForegroundWindow()` 与 `WindowFrame` 回读、`DestroyWindow` + `IsWindow == false`、`GetGuiResources`、测量锁与子进程清理 | 仅操作夹具自建窗口，未接触任何外部已有窗口或真实隐私应用。`WndProc` 直接计数 `WM_GETICON`、`WM_GETTEXT`、`WM_GETTEXTLENGTH`、`WM_PRINT`、`WM_PRINTCLIENT`、`WM_GETOBJECT` |
| **真实跨端（隔离 WebView2 ↔ Native）** | 真实 Tauri 2 + Microsoft Edge WebView2 双窗（授权 `group-tab` 与未授权 `other-view`）、真实 `invoke` 与定向 `emit_to("group-tab", "m2://group-state", ...)`、`capabilities/group-tab.json` 能力隔离、CSP `default-src 'self'`、真实 DOM 核查（`imgCount=0`、`data-hatch`、零标题/路径/字节）、同版本 `8` 重复推送与可信拉取、延迟拉取 `8` 与推送 `9` 实测交错、会话重置拉取、组解散切换拒绝与 `other-view` 越权拒绝 | 仅隔离夹具内授权 `group-tab` 监听事件，未扩大任何产品窗口权限 |
| **夹具模拟（非真实系统/外部触发）** | Case 01 中 `w_4` 的 `Unverifiable` 标志；Case 02 中首轮 `iconRef = "opaque_r1"` 及迟到图标回调（后端 `deliver_icon_callback`）；Case 03 中旧订阅闭包 `simulateOldSubDelivery` 投递的 `v=8`；Case 05 中迟到 `s1/v=9` 与 Case 06 中解散后陈旧 `v=1` 快照喂入；Step 0 的注入违规 | 本轮按收窄条件保持可信静态图标为空（未引入真实 `.exe` 静态提取与受限协议字节传输），以上分支明确标为夹具模拟 |
| **静态 / 编译期审计** | 夹具 `Cargo.toml` 不开启 `Win32_UI_Input_KeyboardAndMouse`（编译期消除 `SendInput` / `mouse_event` / `keybd_event`），零 DWM Thumbnail / WGC 截图 / UIA / 预览依赖；零改动主线代码与契约 | 与运行态零消息计数互相印证 |
| **未测与未知范围** | 多屏与高 DPI（125%+）；真实管理员/提权窗口；真实隐私应用（微信等）；Windows 同进程真实 `HWND` 句柄号复用；可信静态 `.exe` 图标提取与 WebView2 受限协议缓存边界；长时（数小时）句柄/内存漂移；主线 `app/` 产品工程实际集成 | 以上项目均标为**未知**，不得据此推定通过 |

## 3. 失败即停与清理预检

1. **前置自检（Step 0，`--self-check-fail-fast`，退出码 0）**：
   - 顺序编排 `meta_01_pass` → `meta_02_injected_violation` → `meta_03_must_not_run`。
   - 在 `meta_02_injected_violation` 注入违规 `injected_wm_geticon_leak` 后立即停机：`executed = ["meta_01_pass", "meta_02_injected_violation"]`，`skipped = ["meta_03_must_not_run"]`，`stopped = true`，且自建窗清理验证 `windowDestroyedIsWindowFalse = true`。
2. **试跑中真实触发失败即停的记录**：
   - 首次执行 `run_152.py` 时，Case 02 夹具初版仅创建 2 窗 `[A, B]`，关闭 `B` 触发了单窗自动解散，导致后续新窗 `E` 入组与旧回调校验返回 `group_dissolved` 而非预期的 `member_missing`。
   - 编排器在 Case 02 立即中止，未运行 `case03`–`case06`，自动销毁窗口、退出子进程并释放项目测量锁（核查 `LOCK_EXISTS=False`、`REMAINING_PROCS=0`）。本单要求失败后只清理和回报，执行者却在首次停机后自行修正并重跑，未按要求等候复核。将 Case 02 初始组修正为 3 窗 `[A, B, C]` 后重新完整执行，全量 6/6 通过。

## 4. 后端主管报告的六项结果

所有用例均在各自新进程中执行，`guiBefore -> guiAfter` 的增量包含同进程内 WebView2 一次性初始化句柄；退出前均验证本例所有自建窗 `IsWindow == false`。

| 用例 | 匿名身份代次 / 隐私代次 | 关键输入与动作 | 预期与实际前台 | 撤回顺序、读取计数与跨端/模拟判定 | 资源与销毁核查 |
| --- | --- | --- | --- | --- | --- |
| **Case 01** 无预览、保护态主动切换与未知身份拒收 | `w_1` (gen 1, normal)<br>`w_2` (gen 2, normal)<br>`w_3` (gen 3, pEpoch 1, `AWMSpike152Protected` + `AWM_PROTECTED`)<br>`w_4` (gen 4, 模拟 `Unverifiable`) | WebView2 加载组（`v=1`）；主动调用 `m2_switch_member(w_3, v=1)`；随后尝试切换未知目标 `w_unknown_999` 与权限不明 `w_4` | 初始前台 `w_1`；切换 `w_3` 后真实前台=`w_3` 且 `WindowFrame` 不变；未知目标返回 `unknown_member`、未核实目标返回 `unverifiable_privacy_or_permission`，两者前后前台不变 | **真实跨端 DOM**：`imgCount=0`，`domText="w_1\nw_2\nw_3\nw_4"`（零标题/路径/字节），全员 `hatch=true`、`iconRef=null`；`w_3` 切换后 `current=true`。<br>**真实 OS `WndProc`**：`w_3` 全程 `wmGeticon=0, wmGettext=0, wmPrint=0, wmGetobject=0`。<br>**夹具模拟**：`w_4` 的 `Unverifiable` 状态 | 销毁 4 窗，`allIsWindowFalse=true`；GUI `gdi 0→13, user 1→33` |
| **Case 02** 保护往返、迟到图标、关闭与新窗入组 | `w_1` (gen 1), `w_2` (gen 2, pEpoch `1→2→3`), `w_3` (gen 3)；销毁 `w_2` 后新窗 `w_4` (gen 4) 入组 | 初始 `w_2` 持有模拟 `iconRef="opaque_r1"`；1) `SetPropW("AWM_PROTECTED", 1)`；2) 投递旧回调 `(w_2, gen 2, pEpoch 1)`；3) `RemovePropW` 恢复普通；4) 再次投递旧回调 `(w_2, gen 2, pEpoch 1)`；5) `DestroyWindow(w_2)` 并尝试激活；6) 新建 `w_4` 入组并再投递 `w_2` 旧回调 | 销毁 `w_2` 后激活被拒（`window_gone`），真实前台保持 `w_1` | **真实跨端 + OS**：转保护 `v=2` 推送先撤回 DOM（`isPrivate=true, iconRef=null, hatch=true`, `lastWithdrawMs=0` [<1 ms]），保护期内 `w_2` `WndProc` 四类计数全 `0`；恢复普通 `v=3` 保持 `iconRef=null, hatch=true`（不自动恢复旧缓存）；终态 `v=5` DOM 仅含 `w_1/w_3/w_4`，`imgCount=0` 且全员 `iconRef=null`。<br>**夹具模拟**：首轮 `opaque_r1` 与三次迟到回调分别被拒（`stale_privacy_epoch` / `stale_privacy_epoch` / `member_missing`）；新窗 `w_4` 匿名 ID 与代次与 `w_2` 完全隔离 | 销毁 4 窗，`allIsWindowFalse=true`；GUI `gdi 0→19, user 1→33` |
| **Case 03** 同版本重连（可信拉取 `8` vs 旧订阅 `8` vs 重复推送 `8`） | `s1` / `g1` / `v=8`，2 窗 `w_1, w_2` | 组推至 `v=8`；重建订阅（进入遮蔽 `masked=true, clicksPaused=true`）；依次到达：1) 旧订阅闭包 `v=8`；2) 真实被动重复推送 `v=8`；3) 带 `syncToken` 的真实 `m2_pull_snapshot` 返回 `v=8` | 全程无切换请求，不触前台 | **夹具模拟**：旧订阅 `subGen=1` 的 `v=8` 被丢弃（`droppedOldSub=1`），保持遮蔽与暂停点击。<br>**真实跨端**：重复推送 `v=8` 被收到（`pushEventsReceived=2`）并丢弃（`droppedDuplicatePush=1`），仍保持遮蔽；仅本轮可信拉取 `v=8` 解除遮蔽并恢复点击（`masked=false, clicksPaused=false, appliedVersion=8`） | 销毁 2 窗，`allIsWindowFalse=true`；GUI `gdi 0→19, user 1→31` |
| **Case 04** 新推送 `9` 先到、旧拉取 `8` 晚到 | `s1` / `g1` / `v=8→9`，2 窗 `w_1, w_2` | 从 `v=8` 重连遮蔽并启动真实延迟拉取 `m2_pull_snapshot(delayMs=220)`（锁定返回 `v=8`）；~40 ms 时后端将 `w_2` 设保护并真实 `emit_to` 推送 `v=9`；~220 ms 时延迟拉取 `v=8` 返回 | 全程无切换请求，不触前台 | **真实跨端**：`v=9` 先到立即撤回 `w_2`（`appliedVersion=9, isPrivate=true, iconRef=null, hatch=true, lastWithdrawMs=0`），期间仍保持遮蔽与暂停点击；~220 ms 后 `v=8` 拉取返回被判过期丢弃（`droppedStalePull=1`），未回滚 `v=9` 且未复活 `w_2`，同步轮次闭环后解除遮蔽（`masked=false, clicksPaused=false`） | 销毁 2 窗，`allIsWindowFalse=true`；GUI `gdi 0→19, user 1→30` |
| **Case 05** 后端会话重置 | `s1 / g1 / v=8` → 重置为 `s2 / g_reset / v=1` | 后端重置会话后前端重建订阅并拉取新快照；随后向前端喂入旧会话迟到载荷 `s1 / v=9` | 全程无切换请求，不触前台 | **真实跨端**：拉取同步切换至 `sessionEpoch="s2", groupId="g_reset", appliedVersion=1, masked=false`。<br>**夹具模拟**：旧会话更高版本 `s1 / v=9` 被拒绝（`droppedWrongSession=1`），状态保持 `s2 / g_reset / v=1` | 销毁 2 窗，`allIsWindowFalse=true`；GUI `gdi 0→13, user 1→30` |
| **Case 06** 组解散后旧请求与未授权窗口越权 | `s1 / g1`（2 窗）解散为 `v=2`；另建未授权 WebView2 窗 `other-view` | 解散组后：1) 真实 `invoke("m2_switch_member")` 发送旧 `g1 / v=1` 切换请求；2) 喂入陈旧 `v=1` 快照；3) `other-view` 尝试监听 `m2://group-state` 并调用 `m2_pull_snapshot` 与 `m2_switch_member` | 解散后旧切换被拒（`group_dissolved_or_mismatch`），真实前台前后一致 | **真实跨端**：解散后 DOM 清空（`dissolved=true, rows=[], domText=""`）；`other-view` 的事件监听被 Tauri 2 capability 拒绝（`listenDenied=true, eventsReceived=0`），两个命令均被后端窗口标签门禁拒绝（`unauthorized_window:other-view`）。<br>**夹具模拟**：陈旧 `v=1` 快照被丢弃（`droppedDissolvedStale=1`），组维持解散态 | 销毁 2 窗，`allIsWindowFalse=true`；GUI `gdi 0→13, user 1→33` |

## 5. 最小复现、命令与清理证据

### 复现命令（本地隔离分支，不合入主线）

```powershell
# 在 spike/152-m2-narrow-verify (f9745f8) 下执行：
Set-Location scripts/spikes/m2-narrow-152
cargo build --offline
python -u run_152.py
```

- `cargo build --offline`：退出码 `0`，0 warnings。
- `python -u run_152.py`：退出码 `0`，总耗时 `10.29 s`，`abortedOn = None`，Step 0 + Case 01–06 全部通过。

### 清理与脱敏核查

- 残留验证进程：`m2-narrow-152` 进程数 = `0`。
- 测量锁：项目测量锁 `awm-spike-measure.lock` 不存在（`LOCK_EXISTS=False`）。
- 临时目录：`%TEMP%\awm_152_*` 剩余数 = `0`（`TEMP_REM=0`）。
- 窗口句柄：Step 0 与 Case 01–06 全部自建窗口在退出前通过 `DestroyWindow` 且断言 `IsWindow == false`。
- 脱敏检查：本报告及 PR 不含任何真实窗口标题、用户路径、原始 `HWND` / `PID`、截图或验证代码。

## 6. 复核反例：新订阅尚未拉取，旧拉取先返回

**边界**：在 Node 中读取本地 `f9745f8` 的 `dist/group-tab.js`，保留原状态、渲染、订阅和拉取函数。用简化 DOM、空退订函数与可手动完成的 Promise 替代浏览器和传输。未修改夹具，未启动窗口。这是消费端逻辑反例，未实测 WebView2 下该交错的发生频率或真实窗口激活。

1. 调用 `subscribeFresh()` 完成第 1 次订阅，发起 `pullSnapshot()`，暂扣响应。
2. 再次完成 `subscribeFresh()`，不发起第 2 次拉取。此时 `subGen=2`、`masked=true`、`clicksPaused=true`。
3. 放行第 1 次拉取的合成响应（会话 s1、序号 1、组 g1、版本 8、空成员、未解散）。预期直接丢弃并保持遮蔽。实际版本变为 8，遮蔽和暂停点击均变为 false。观察到违规后停止测试。该输入用于检查令牌判定，未模拟真实组成员数据。

**原因**：`subscribeFresh` 更新订阅代次，旧事件回调会核对该代次，但在途拉取令牌仍有效。`pullSnapshot` 只传回原令牌，下一次拉取开始前它仍等于 `pendingSyncToken`。另外，快照应用函数在检查拉取令牌前就可能修改会话状态。Case 03 拒绝的是旧订阅的推送，Case 04 检查的是同次同步内的高版本推送，均未覆盖此处的旧拉取。

## 7. 后续门禁与未决约束

1. 本 PR 仅归档复验结论。合入不放行契约或产品实施。
2. [#156](https://github.com/Sprink1eT/adaptive-window-manager/issues/156) 补验换订阅时立即废弃旧拉取、任何写状态前先核对订阅与同步轮次、本轮可信同版本同步仍能恢复。待补验通过并由用户合并结论后再评估 #153。
3. 本轮未验证真实静态 `.exe` 图标提取与 WebView2 受限协议字节边界；若后续阶段启用真实静态图标，必须先按 [ADR 0003](../decisions/0003-validate-before-contract.md) 单独补验该边界，不能沿用本轮“无图标/纯斜线纹”的通过结论。
