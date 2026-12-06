# 任务 10：`wm.capture` 单窗口截图

- **分支：** `feat/10-capture`
- **依赖：** 04　**可并行：** 11、12

## 目标

在窗口被部分遮挡时也能拿到它自己的画面，供打分使用。

## 要点

- 首选 Windows Graphics Capture（`windows-capture` 包）抓单个 hwnd；不可用时回退 `PrintWindow(hwnd, PW_RENDERFULLCONTENT=2)`。
- 返回 BGR `np.ndarray`，裁到可见边框区域，尺寸与 `WindowInfo.rect` 一致。
- 关闭黄色捕获边框（Win11 支持 `IsBorderRequired=False`）和光标。
- 提供 `wait_for_stable(hwnd, max_ms=400) -> np.ndarray`：连续两帧差异小于阈值才返回，用于“改尺寸后等重绘完成”。
- 单次截图耗时目标 < 50 ms（2560×1440 下）。

## 测试

- [ ] 手动：Edge 被另一个窗口挡住一半时截图仍完整
- [ ] 手动：Edge、微信、Terminal、Antigravity 截图不是黑屏
- [ ] 单元测试：`wait_for_stable` 的帧差判断逻辑（用合成图片）
