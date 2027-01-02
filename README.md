# 适窗 · Adaptive Window Manager

适窗是 Windows 托盘工具。公开版中，按 `Ctrl+Alt+F` 可以按内容调整当前窗口大小，并按应用记住尺寸。

- **想使用适窗？** 下载 [Python 版 v0.3.0](https://github.com/Sprink1eT/adaptive-window-manager/releases/tag/v0.3.0)。不需要安装 Python。
- **想参与开发？** `main` 的主工程在 [app/](app/README.md)，采用 Tauri 2、Rust 和 React。工程版本号 0.4.0 不代表已发布。新版尚未获准安装或日常试用。

从[协作地图](CONTRIBUTING.md)选择方向，查看[当前进度与待验证问题](https://github.com/Sprink1eT/adaptive-window-manager/issues/237)。

## 下载与使用（Windows 公开版）

在 [Releases](https://github.com/Sprink1eT/adaptive-window-manager/releases) 核对版本、通道和来源，再从对应版本的 Assets 选择：

- `AdaptiveWM-Setup-*.exe`：安装到用户目录，无需管理员权限，可在“设置 → 应用”卸载。
- `AdaptiveWM.exe`：单文件便携版，免安装。

公开版未做代码签名。若 SmartScreen 警告，请先停止运行，核实来源和文件；无法确认时不要继续。不要关闭系统防护。

双击托盘图标打开设置面板，可在“选项”页开启登录自启。部分键盘布局用 AltGr 输入字符时会触发 Ctrl+Alt 组合键，请留意热键冲突。

旧的 `beta-latest` 页面不再自动更新。普通合并不会发布 Beta；[发布工作流](.github/workflows/release.yml)需要单独授权并指定提交。CI 构建成功不代表通过体验验收或可以发布。

## 反馈问题

请说明版本和下载渠道、Windows 版本、复现步骤、期望和实际结果。若需日志，只贴故障时段必要的几行，先去掉用户名、路径、应用名、窗口标题、内容和密钥。不要上传整个数据目录、配置、数据库或截图。

本机数据位于 `%LOCALAPPDATA%\AdaptiveWM`。旧版日志是 `awm.log`，新版日志在 `logs\`，新版数据库是 `adaptive-wm.db`。

## 参与开发

[产品路线](docs/current/product.md) · [新版使用说明](app/README.md) · [工作约定](AGENTS.md) · [交付流程](docs/process/workflow.md) · [文档索引](docs/README.md)

旧版 `src/wm/` 仅维护严重问题。使用 Python 3.12 和 uv，在仓库根目录按 [Python CI](.github/workflows/ci.yml) 检查[项目清单](pyproject.toml)对应的环境和代码：

```powershell
uv sync --locked
uv run ruff format --check .
uv run ruff check .
```

本地只用 `uv run pytest` 加明确且已确认不触窗的测试路径。全量测试留给隔离 CI。旧版打包另见[打包说明](docs/archive/v0.3-python/packaging.md)。
