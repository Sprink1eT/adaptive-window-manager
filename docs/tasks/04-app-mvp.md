# 任务 04：阶段 1 整合——手动记忆与一键恢复

- **分支：** `feat/04-app-mvp`
- **依赖：** 01、02、03 全部合并

## 目标

得到第一个可以日常使用的版本：手动拖好窗口 → `Ctrl+Alt+S` 记住 → 以后 `Ctrl+Alt+F` 一键恢复。

## 要点

- `wm/app.py` 的 `main()`：`enable_dpi_awareness()` → 建 `QApplication`（`setQuitOnLastWindowClosed(False)`）→ 托盘 → 注册快捷键。
- `Ctrl+Alt+F`：取前台窗口 → `make_key` → `store.get` → 有则 `set_window_rect`；没有则托盘气泡提示“还没有记录，先按 Ctrl+Alt+S 保存”（阶段 2 改为自动探测）。
- `Ctrl+Alt+S`：保存为 MANUAL Profile，托盘气泡提示“已记住 微信 1280×860”。
- `Ctrl+Alt+Z`：`UndoStack.pop_and_restore()`；每次一键适配前先 push。
- 锚点默认 `KEEP`；新尺寸超出工作区时平移回工作区内。
- 单实例：第二次启动时直接退出。
- `pyproject.toml` 增加脚本入口 `awm = "wm.app:main"`，可 `uv run awm` 启动。

## 验收标准（计划书第 1 步）

- [ ] 对 Antigravity、Claude Code（Terminal）、Codex（Terminal）、Edge、微信，按快捷键 100 ms 内恢复到保存尺寸（在日志里打印耗时）
- [ ] 2K 屏 100% / 125% / 150% 缩放下位置都正确
- [ ] 重启程序后记录仍在
- [ ] `Ctrl+Alt+Z` 能撤销最近一次适配
