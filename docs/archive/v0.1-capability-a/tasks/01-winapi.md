# 任务 01：`wm.winapi` 窗口控制

- **分支：** `feat/01-winapi`
- **依赖：** 00　**可并行：** 02、03

## 目标

实现 `wm/winapi.py` 中全部接口，让程序能可靠地读取和设置任意顶层窗口的可见边框尺寸。

## 要点

- `enable_dpi_awareness()`：调用 `SetProcessDpiAwarenessContext(-4)`（Per-Monitor V2），失败时回退 `SetProcessDpiAwareness(2)`。
- 可见边框：`DwmGetWindowAttribute(hwnd, DWMWA_EXTENDED_FRAME_BOUNDS=9)`。`set_window_rect` 需要先算出 `GetWindowRect` 与可见边框的差（隐形阴影边），再调用 `SetWindowPos(..., SWP_NOZORDER | SWP_NOACTIVATE)`。
- 窗口处于最大化 / 最小化时，先 `ShowWindow(SW_RESTORE)` 再设置。
- `min_size`：跨进程拿不到可靠的最小尺寸（`WM_GETMINMAXINFO` 只在窗口自己的消息循环里有效），本任务先返回 `None`；由 prober 在探测时发现下限：设置后读回的实际尺寸大于请求值，就说明碰到了应用自己的下限。
- `list_visible_windows()` 过滤掉：不可见、被 cloak（`DWMWA_CLOAKED`）、工具窗口、无标题、本程序自己的窗口。
- `process_name` 通过 `GetWindowThreadProcessId` + `QueryFullProcessImageNameW` 获得，只保留文件名并小写。
- `UndoStack`：内存撤销栈，最多 20 步，记录 `rect` 和 `showCmd`（最大化 / 普通），还原时先恢复尺寸再恢复最大化状态。
- 命令行自测：`uv run python -m wm.winapi --list` 打印所有可见窗口的进程名、类名、可见边框和隐形边距；`--dry-run --set <hwnd> 1200x800` 只打印将要设置的矩形不实际移动。
- 提权窗口（管理员运行的程序）设置失败时抛出自定义异常 `WindowAccessDenied`，不要崩溃。

## 手动测试清单（PR 中勾选）

在 2560×1440 屏上，分别把系统缩放设为 100%、125%、150%，对以下窗口执行“读取 → 设置为 1200×800 → 再读取”，误差 ≤ 1 px：

- [ ] Edge
- [ ] 微信
- [ ] Antigravity
- [ ] Windows Terminal（Claude Code / Codex 运行处）
- [ ] 资源管理器
- [ ] 最大化状态下的 Edge 能被正确还原后再设置
- [ ] 连续设置 3 次后撤销 3 次，窗口回到最初状态（含最大化状态）

## 验收标准

- [ ] 上述清单全部通过
- [ ] 无 UIA/截图依赖，模块导入耗时 < 50 ms
