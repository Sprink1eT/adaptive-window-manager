# 任务 38：排布预览浮层与结果卡片

- **分支：** `feat/38-ui-arrange`　**依赖：** #15；**视觉依赖界面重设计（PR #14）合并后的 `wm.ui.tokens` / `widgets`**，请等它合并再开工，以保证同一套设计语言
- **允许修改：** 新增 `src/wm/ui/arrange_preview.py`、`src/wm/ui/arrange_toast.py`、`tests/test_arrange_preview.py`

## 目标

- 预览浮层：桌面压暗约 40%，每个窗口在目标位置画半透明“幽灵框”，写应用名和角色标签；幽灵框用 Qt 动画从当前位置滑到目标（150–200 ms），真实窗口不动。
- 键位：`Tab / Shift+Tab` 切候选，`Enter` 应用，`Esc` 取消，`P` 设为主角，`X` 排除，`L` 锁定，`?` 显示“为什么这样排”（`LayoutCandidate.explanation` 与 `cost_breakdown`）。
- 结果卡片：`已排布 N 个窗口`，按钮「撤销」「保留」「为什么」，8 秒自动保留；沿用 `ResultToast` 的定位与倒计时约定。
- 对未测量应用（`EnvelopeSource.ESTIMATED`）在幽灵框角标提示“未测量”。
- 信号：`accepted(int)`、`cancelled()`、`role_change_requested(int, WindowRole)`、`lock_requested(int)`、`exclude_requested(int)`、`candidate_changed(int)`。
- 只依赖 `ArrangePlan` 与窗口输入数据，用固定 JSON 场景（如 `01_golden_tianzi`）即可演示，不依赖求解器与真实窗口。

## 验收

- [ ] 用 `scripts/preview_ui.py` 的方式提供一个演示入口，加载场景 JSON 显示预览
- [ ] Esc 取消后无残留浮层；亮/暗主题和 125%、150% 缩放下文字与按钮不溢出
- [ ] 单元测试覆盖键位与信号（offscreen）
