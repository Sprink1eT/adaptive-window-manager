# Adaptive Window Manager（内容感知自适应窗口管理器）

一个 Windows 托盘小工具：按 `Ctrl+Alt+F`，当前窗口变成“内容刚好装下、面积尽量小”的尺寸，并按应用记住，下次一键恢复。

> 状态：v0.2（能力 A 单窗口 + 能力 B 多窗口排布）已可日常使用。计划见 [docs/current/plan.md](docs/current/plan.md)，全部文档索引见 [docs/README.md](docs/README.md)。

## 下载与试用（Windows 测试版）

Beta 由用户手动按提交 SHA 单独预发布，以下 `beta-latest` 旧页不再自动更新：**<https://github.com/Sprink1eT/adaptive-window-manager/releases/tag/beta-latest>**

- **`AdaptiveWM-Setup-*.exe`（推荐）**：图形化安装向导，免管理员安装到用户目录，卸载项出现在“设置 → 应用”。
- **`AdaptiveWM.exe`**：绿色单文件版，免安装，下载后直接双击运行。

应用暂未做代码签名，首次运行时 Windows SmartScreen 可能提示“Windows 已保护你的电脑”，点击“更多信息”→“仍要运行”即可。

配置文件与日志位于 `%LOCALAPPDATA%\AdaptiveWM`。反馈问题时请附上其中的日志。

本工具面向中文及美式键盘布局；部分欧洲键盘上的 AltGr 等同于 Ctrl+Alt，可能吞掉字符。

## 开发

需要 Windows 10/11、Python 3.12 和 [uv](https://docs.astral.sh/uv/)。

```powershell
uv sync
uv run pytest
uv run awm        # 带控制台，开发调试用
```

## 日常启动和打包

- **从源码启动，无控制台：** 运行 `uv sync` 后，在资源管理器里双击 `.venv\Scripts\awm-gui.exe`。也可以运行 `powershell -ExecutionPolicy Bypass -File scripts\install_shortcuts.ps1`，创建桌面和开始菜单快捷方式。
- **单文件 exe：** 在 Windows 上按[打包说明](docs/current/packaging.md)构建 `dist\AdaptiveWM.exe`。直接双击这个文件即可启动，不需要 Python 或终端。
- **安装包：** 运行 `scripts\build_installer.ps1` 生成 `dist\AdaptiveWM-Setup-<版本>.exe`，免管理员安装到用户目录，卸载项出现在 设置 → 应用，详见打包说明。

双击托盘图标或再次启动程序可打开设置面板。需要登录时自动启动，再到“选项”页开启。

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
