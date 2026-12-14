# M2 重连补验：旧拉取不得解除新订阅的遮蔽（2026-12-14）

**结论：通过（仅证明隔离夹具中的跨订阅重连状态机与收窄最小闭环可行，不代表主线 `app/` 已具备产品实现）。** 对应 [#156](https://github.com/Sprink1eT/adaptive-window-manager/issues/156)，承接 [#152 报告第 6 节反例](2026-12-14-m2-narrow-validation.md) 与 [ADR 0003](../decisions/0003-validate-before-contract.md)–[ADR 0006](../decisions/0006-agent-roles.md)。本 PR 仅归档脱敏补验结论，夹具代码不合入主线；关闭本验证单不自动启动 [#153](https://github.com/Sprink1eT/adaptive-window-manager/issues/153)，待用户审合并决定是否进入契约阶段。

## 1. 基线、分工与执行记录（ADR 0006）

- **主线与夹具基线**：主线基线 `origin/main = 0c0dbca`（含 ADR 0006）；夹具基准取自只读本地提交 `f9745f8` 的 `scripts/spikes/m2-narrow-152/`，原工作树只读未改动。
- **角色与实际模型**：
  - **后端主管（组织、核验、隔离真机验收与文档）**：`Gemini Neon High`。未代写任何夹具代码。
  - **夹具阶段唯一写入者**：原生 `opencode` 入口（`opencode v2.5.1`），免费模型 `opencode/muse-ember-1.1-free#max`（启动前核验已安装入口、版本及免费模型列表，启动后核实可见独立对话、配置模型与工作状态；可见实际扣量：未知，免费通道未暴露精确计量）。本地隔离分支 `spike/156-reconnect-stale-pull` 提交链：`4e295a0`（导入 `f9745f8` 基线）→ `38c0326`（锁定旧版无窗口反例）→ `32cb44a`（一轮修复、13 项无窗口单测与 3 例真实跨端增量用例）→ `792e43d`（按独审退回修复全部 1 P1 + 2 P2，单测扩至 15 项）。
  - **独立只读审查**：`Gemini Hydrogen High` 在同一工作树只读复核，未修改任何文件、未运行弹窗程序。一审退回 `32cb44a`（指出 1 条 P1：`subscribeFresh` 并发重入导致监听器泄漏与 `state.unlisten` 覆写；2 条 P2：`case156_02/03` 缺少第二轮拉取开始时 `droppedOldSubPull === 0` 落地顺序断言、已解散组同版本重连拉取卡死遮蔽态）；原作者修复提交 `792e43d` 后二审放行（0 P0 / 0 P1 / 0 P2）。
- **不重复触窗**：原 `#152` 六例结果仅引用 [2026-12-14-m2-narrow-validation.md](2026-12-14-m2-narrow-validation.md)，本轮不重跑无关触窗用例，仅对 `#156` 跨订阅旧拉取增量场景做隔离验证。

## 2. 证据分层（严格区分真实系统、真实跨端、模拟与未测）

| 证据类别 | 覆盖范围 | 说明与边界 |
| --- | --- | --- |
| **旧版反例复现（无窗口模拟）** | `tests/repro_156_baseline.mjs` 直接经 `git show f9745f8:...` 读取未修改的旧 `dist/group-tab.js` | 在 Node 模拟 DOM 与手动 Promise 中复现第 6 节反例：订阅 1 发起拉取并暂扣 → 订阅 2 建立（`subGen=2, masked=true, clicksPaused=true`，旧 `pendingSyncToken` 仍非空）→ 释放订阅 1 的版本 8 响应 → 旧夹具错误将 `appliedVersion` 置为 `8` 且 `masked=false, clicksPaused=false`（`reproducedOldDefect: true`，退出码 0） |
| **候选无窗口单测（模拟）** | `tests/test_156_sync_unit.mjs` 对修复后 `792e43d` 的 `dist/group-tab.js` 执行 15 项受控单测 | 覆盖换订阅到新拉取前（v8/v9）、第 2 轮拉取已开始后乱序先到/晚到、同订阅重叠拉取、跨会话更大/更小 `sessionSeq` 晚到、`subscribeFresh` 并发重入（先后 resolve 两种顺序）、已解散组同版本可信拉取解遮蔽与旧快照拒收、以及重复推送/旧订阅推送/推送 9 先于拉取 8 回归，全部 15/15 通过（退出码 0） |
| **真实系统（OS / Win32）** | 隔离自建靶窗（每例 2 窗）、无全局输入兜底、`DestroyWindow` + `IsWindow == false` 断言、`GetGuiResources`、项目测量锁（`awm-spike-measure.lock`）与每例独立子进程/临时目录 | 全程未触碰任何外部已有窗口或真实隐私应用，未改动系统缩放（单主屏 96 DPI / 100%）。首次违规即停门由 Step 0 `--self-check-fail-fast` 复验通过 |
| **真实跨端（隔离 WebView2 ↔ Native）** | `run_156.py` 在 `792e43d` 首次单次执行 `case156_01`、`case156_02`、`case156_03`（`m2_pull_snapshot` 使用 `spawn_blocking` 并发延迟返回） | 真实 Tauri 2 + Microsoft Edge WebView2 `invoke` 与定向 `emit_to("group-tab")`：实测两个重叠延迟拉取跨订阅/跨会话按序落地，验证入口校验在写任何状态前拒收、不清除第 2 轮 `pendingSyncToken`、且新订阅本轮可信同版本（v8）或重置后（`s2/v=1`）拉取可正常恢复。**单列模拟子步**：`case156_03` 末尾在切至 `s2/v=1` 后再注入的旧会话 `s1/v=9` 拉取与推送属于前端夹具模拟，非真实跨进程事件 |
| **静态 / 编译期审计** | `Cargo.toml` 安全红线、`git diff` 文件边界与 `cargo build --offline` / `cargo check --offline` | `Cargo.toml` 仍未开启 `Win32_UI_Input_KeyboardAndMouse`（编译期无 `SendInput`/`mouse_event`/`keybd_event`），零 DWM Thumbnail / WGC / UIA 依赖；全部变更限于 `scripts/spikes/m2-narrow-152/`，未改 `app/`、`app/ui/`、`crates/` 或契约 |
| **未测与未知范围** | 多屏与高 DPI（125%+）；真实提权窗口；真实隐私应用；Windows 同进程真实 `HWND` 句柄复用；真实静态 `.exe` 图标提取与 WebView2 受限协议字节/缓存边界；长时句柄与内存漂移；主线 `app/` 实际产品集成；免费通道精确扣量 | 以上各项仍标为**未知**，不得据此推定通过 |

## 3. 修复要点与实测结果（候选 `792e43d`）

### 修复机制摘要
1. **换订阅即刻废弃旧拉取**：`subscribeFresh()` 递增 `subGen` 时同步将 `pendingSyncToken` 清空为 `null`，并在 `await listen(...)` 返回后检查 `myGen !== state.subGen`——若已过期则立即调用该次 `unlisten()` 且绝不覆写 `state.unlisten`。
2. **写状态前入口强门禁**：`pullSnapshot()` 发起时捕获 `pullSubGen` 与 `syncToken`；`applyAuthoritativeSnapshot()` 在读取或改写 `sessionEpoch`、`sessionSeq`、`groupId`、`appliedVersion`、`dissolved`、`members`、`currentId`、`masked`、`clicksPaused`、`pendingSyncToken` 任何字段前，先核对 `sourceSubGen === state.subGen && state.pendingSyncToken !== null && syncToken === state.pendingSyncToken`，任一不符立即拒收（仅递增审计计数）且绝不清除当前轮 `pendingSyncToken`。
3. **已解散组同版本重连**：维持“非解散快照、更旧版本与被动推送均不得重建已解散组”，同时允许已解散组重连后的本轮可信拉取在带回同版本 `dissolved: true` 时清空令牌并解除遮蔽（保持 `dissolved: true`、空成员）。

### 隔离真机 / 真实 WebView2 补验明细（单次执行，无失败重跑）

执行环境：本地 Windows 单主屏 96 DPI（100%），`run_156.py` 独占持锁 `7.00 s`，`abortedOn = None`，全程无切换请求、不改前台。

| 步骤 / 用例 | 实测方式 | 关键顺序与断言观察 | DOM 与清理核查 |
| --- | --- | --- | --- |
| **Step 0** `self_check_fail_fast` | 真实自建窗 + 注入违规 | `executed = ["meta_01_pass", "meta_02_injected_violation"]`，`skipped = ["meta_03_must_not_run"]`，`stopped = true`，`firstViolation = "meta_02_injected_violation: injected_wm_geticon_leak"` | `windowDestroyedIsWindowFalse = true` |
| **case156_01** 换订阅到新拉取前，旧拉取晚到 | 真实 WebView2 + 2 自建窗 | 推至 `s1/g1/v=8` → 订阅 1 发起真实延迟拉取（捕获 `s1/v=8`）→ 建立订阅 2（`subGen=2, masked=true, clicksPaused=true, pendingSyncToken=null, droppedOldSubPull=0`）→ 订阅 1 的真实 IPC `v=8` 返回：`droppedOldSubPull=1`，会话/版本/成员/遮蔽/暂停点击全部零变更 → 订阅 2 发起真实可信同版本拉取 `v=8`：`masked=false, clicksPaused=false, appliedVersion=8` | `imgCount=0`，`domText="w_1\nw_2"`；销毁 2 窗，`allIsWindowFalse=true`；GUI `gdi 0→13, user 1→33` |
| **case156_02** 第 2 轮拉取已开始，旧拉取乱序先到 | 真实 WebView2 + 2 自建窗（并发 `spawn_blocking` IPC） | 推至 `s1/g1/v=8` → 订阅 1 延迟拉取 #1（`v=8`）与订阅 2 延迟拉取 #2（`v=8`）重叠在途；`afterSecondPullStarted` 证实 `droppedOldSubPull=0` 且 `pendingSyncToken` 非空 → 拉取 #1 先于 #2 返回：`droppedOldSubPull=1`，`pendingSyncToken` 与开始时完全一致未被清除，仍 `masked=true, clicksPaused=true` → 拉取 #2 返回：`masked=false, clicksPaused=false, appliedVersion=8, pendingSyncToken=null` | `imgCount=0`，`domText="w_1\nw_2"`；销毁 2 窗，`allIsWindowFalse=true`；GUI `gdi 0→13, user 1→33` |
| **case156_03** 跨会话旧拉取晚到与会话重置 | 真实 WebView2 + 2 自建窗（并发 IPC）+ 末尾两项注入模拟 | 订阅 1 发起延迟拉取 #1（后端重置前锁定 `s1/g1/v=8`）→ 后端重置为 `s2/g_reset/v=1`，订阅 2 发起延迟拉取 #2（锁定 `s2/v=1`）；`afterSecondPullStarted` 证实 `droppedOldSubPull=0` 且 `pendingSyncToken` 非空 → 跨会话拉取 #1 先返回：`droppedOldSubPull=1`，未改会话/版本/成员、未清除第 2 轮令牌、保持遮蔽 → 拉取 #2 返回：切至 `s2/g_reset/v=1` 且 `masked=false, clicksPaused=false`。**夹具模拟追加检查**：随后前端注入旧会话 `s1/v=9` 拉取（`droppedOldSubPull=2`）与推送（`droppedOldSub=1`）均被拒收，维持 `s2/g_reset/v=1` | `imgCount=0`，`domText="w_1\nw_2"`；销毁 2 窗，`allIsWindowFalse=true`；GUI `gdi 0→13, user 1→33` |

## 4. 最小复现、命令与清理证据

### 复现命令（本地隔离分支 `spike/156-reconnect-stale-pull` @ `792e43d`，不合入主线）

```powershell
# 1) 旧版 f9745f8 反例复现（无窗口）
node scripts/spikes/m2-narrow-152/tests/repro_156_baseline.mjs

# 2) 新候选 792e43d 无窗口单测（15/15）与语法/离线构建检查
node scripts/spikes/m2-narrow-152/tests/test_156_sync_unit.mjs
python -m py_compile scripts/spikes/m2-narrow-152/run_156.py
Set-Location scripts/spikes/m2-narrow-152
cargo build --offline

# 3) 独立审查放行后，由主管在测量锁下执行隔离真实 WebView2 补验
python -u run_156.py
```

- 上述 5 条命令退出码均为 `0`（`repro_156_baseline.mjs` 输出 `reproducedOldDefect: true`，`test_156_sync_unit.mjs` 输出 `passed: 15, total: 15`，`cargo build --offline` 0 warnings，`run_156.py` 耗时 `7.00 s`、`abortedOn = None`）。

### 清理与脱敏核查
- 残留验证进程：`m2-narrow-152` 进程数 = `0`（`REMAINING_PROCS=0`）。
- 测量锁：项目测量锁 `awm-spike-measure.lock` 与 `.wait` 均不存在（`LOCK_EXISTS=False`, `WAIT_EXISTS=False`）。
- 临时目录：`run_156.py` 退出瞬间因 WebView2 子进程文件句柄释放略慢于 0.15 s 曾短暂剩余 2 个 `%TEMP%\awm_156_*` 目录，主管随后即时清理并复核 `TEMP_156_REM=0`、`TEMP_152_REM=0`。
- 窗口句柄与工作区：3 例自建窗全部断言 `allIsWindowFalse=true`；实施工作树 `git status` 干净，未混入任何文档分支。
- 脱敏检查：本报告及 PR 不含真实窗口标题、本机路径、原始 `HWND`/`PID`、凭据、截图或验证代码。

## 5. 后续门禁与未决约束

1. 结合 [#152 报告](2026-12-14-m2-narrow-validation.md) 原六例与本轮 `#156` 跨订阅旧拉取三例补验，M2 无预览收窄方案的隔离夹具最小闭环已补齐；本 PR 仅归档结论，由用户审核决定是否合并，合入前不启动 [#153](https://github.com/Sprink1eT/adaptive-window-manager/issues/153)。
2. 若用户合入本 PR 并授权进入 `#153` 契约与共享测试样例，须将本轮验证通过的约束写入正式契约与消费端测试：换订阅即清空在途同步令牌并防 `listen` 并发重入泄漏、入口先核对 `(subGen, syncToken)` 再写任何会话/版本/成员/遮蔽状态、以及已解散组同版本可信拉取可解除遮蔽而不重建成员。
3. 真实静态 `.exe` 图标提取与 WebView2 受限协议边界仍未验证；若后续启用真实静态图标，须按 [ADR 0003](../decisions/0003-validate-before-contract.md) 单独补验。
