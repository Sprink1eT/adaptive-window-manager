# Adaptive Window Manager（内容感知自适应窗口管理器）

一个 Windows 托盘小工具：按 `Ctrl+Alt+F`，当前窗口变成“内容刚好装下、面积尽量小”的尺寸，并按应用记住，下次一键恢复。

> 状态：v0.2（能力 A 单窗口 + 能力 B 多窗口排布）已可日常使用。计划见 [docs/current/plan.md](docs/current/plan.md)，全部文档索引见 [docs/README.md](docs/README.md)。

## 开发

需要 Windows 10/11、Python 3.12 和 [uv](https://docs.astral.sh/uv/)。

```powershell
uv sync
uv run pytest
uv run awm        # 带控制台，开发调试用
```

日常使用（无控制台窗口）：在仓库根目录运行 `powershell -ExecutionPolicy Bypass -File scripts\install_shortcuts.ps1`，会在桌面和开始菜单生成快捷方式；双击托盘图标或再次启动程序即可打开设置面板，开机自启在面板“选项”页里开关。

## 界面与设计语言

界面统一采用 **Windows 11 Fluent 2** 设计语言（Mica 材质、分层卡片、系统强调色、跟随系统亮 / 暗）。设计令牌、组件库、样式表约定、“怎么新增一个界面”的清单都写在 [docs/current/design-system.md](docs/current/design-system.md)。

改了界面之后，用图库脚本把所有组件和界面渲染成亮 / 暗两套截图，肉眼检查一致性（Linux 上也能跑）：

```powershell
uv run python scripts/ui_gallery.py --out gallery-out
```

## 给 AI Agent

开始任何任务前先读 [AGENTS.md](AGENTS.md)。

## 路线

1. 手动记忆与一键恢复
2. 自动探测最优尺寸（能力 A）
3. 日常化与 UI 打磨
4. 多窗口排布预研（能力 B，本地视觉模型）
