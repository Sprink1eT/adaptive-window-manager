# 任务 11：`wm.uia` 结构信号

- **分支：** `feat/11-uia`
- **依赖：** 04　**可并行：** 10、12

## 目标

通过 UI Automation 读出“内容是否被裁掉”的结构信号。

## 要点

- 在窗口子树里找带 `ScrollPattern` 的主要内容区（面积最大的那个），读 `HorizontallyScrollable`、`HorizontalViewSize`、`VerticalViewSize`。
- `truncated_text_count`：统计 `Name` 以 “…” 结尾、或文本控件 `BoundingRectangle` 宽度小于其文本测量宽度的元素（先实现前者）。
- 必须有超时（默认 0.5 s），遍历深度上限 12，超时返回已收集的部分并标记。
- UIA 调用放在独立线程并 `CoInitialize`。
- **浏览器限制：** Edge / Chrome 默认不暴露网页内部的完整控件树（除非以 `--force-renderer-accessibility` 启动），所以 Edge 上很可能拿不到网页内容的 ScrollPattern。需要实测并记录；拿不到时 scorer 自动降级为只用视觉信号。不要要求用户改浏览器启动参数。
- Electron 应用（Antigravity、微信新版可能是）需要发送 `WM_GETOBJECT` 唤醒无障碍树，记录哪些应用拿不到信号。

## 测试

- [ ] 手动：把 Edge 窄到出现横向滚动条，`has_h_scrollbar` 为 True
- [ ] 手动：记录 5 个常用软件各自能拿到哪些信号，写进 PR 描述（这张表会决定 scorer 的权重）
