# 任务 39：集成——热键、托盘、设置与端到端

- **分支：** `feat/39-app-arrange`　**依赖：** #15、37、38（33、34 可选，用延迟导入接入）
- **允许修改：** `src/wm/app.py`、`src/wm/hotkey.py`、`src/wm/settings.py`、`src/wm/tray.py`、新增 `src/wm/arrange/runner.py`、测试

## 目标

`Ctrl+Alt+L`（动作名 `arrange`，需同时加入 `settings.DEFAULT_HOTKEYS` 与 `hotkey.DEFAULT_HOTKEYS` 并保持一致）→ 采集窗口快照 → `ArrangePipeline.plan` → 预览 → 确认后 `apply_plan` → 结果卡片（撤销走 `UndoStack`，一次撤整组）。

- 过滤：最小化、cloaked、全屏、置顶悬浮、本程序自己的窗口 → 不参与；提权窗口作障碍物。
- 工作线程跑采集与求解，Qt 信号回主线程（AGENTS.md 规则 5）。
- 设置项（`Settings`）：`arrange_enabled`、`arrange_slack_strategy`（compact/fill）、`arrange_auto`（默认 False）、`vlm_enabled`、`vlm_allow_cloud`（默认 False）、`local_only_apps`；托盘菜单加“排布当前桌面”。
- 若 `wm.vlm` / `wm.learn` 存在则用，延迟导入；不存在就用 `WindowClassifier` 与 `NullLearner`。
- 用户 30 s 内手动移动过的窗口标 `recently_moved`；Win+方向键吸附过的同样处理。

## 测试

- [ ] 用假窗口列表 + 假后端的端到端测试（热键回调到撤销）
- [ ] 无 VLM/学习模块时仍可用
- [ ] 手动（设备）：写代码、边看边聊、多页调研三个场景各一次；自用一周后统计 M18（接受率）与 M19（撤销率），写进 PR
