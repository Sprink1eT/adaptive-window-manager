# Windows 启动与单文件打包

## 从源码启动，不打开控制台

在 Windows 10/11 上，使用 Python 3.12 和 uv：

1. 在仓库根目录运行 `uv sync`。
2. 在资源管理器双击 `.venv\Scripts\awm-gui.exe`。这个 GUI 入口和开发用的 `uv run awm` 调用的是同一个 `wm.app:main`。
3. 如果需要桌面和开始菜单快捷方式，从仓库根目录执行 `powershell -ExecutionPolicy Bypass -File scripts\install_shortcuts.ps1`。快捷方式通过 `pythonw.exe` 启动；加 `-Remove` 删除快捷方式。

## 在 Windows 生成一个 exe

从仓库根目录在 Windows PowerShell 执行：

```powershell
uv sync --locked
uv run --locked --with "pyinstaller==6.22.3" pyinstaller --clean --noconfirm scripts/AdaptiveWM.spec
```

产物只有 `dist\AdaptiveWM.exe` 需要保留。PyInstaller 只在构建命令里安装，不是程序运行依赖；不支持从 Linux 跨平台构建 Windows 版。构建目录和产物不要提交到 Git。

把 exe 放到今后长期使用的位置，双击即可运行，不用安装 Python、不用管理员权限。单文件首次启动需解包到临时目录，可能比源码启动慢。设置、缓存和日志仍存放在 `%LOCALAPPDATA%\AdaptiveWM`，不会打包进 exe。开发时排查启动问题仍可用 `uv run awm` 查看控制台日志。

如需要随当前用户登录启动，打开托盘设置 → **选项** → **开机自启**。该选项不会因打包或启动自动开启。若之前为源码版打开过开机自启，或移动了 exe，可用新的 exe 关闭再重新打开该选项，让自启目标指向新位置。

## 生成安装包（Inno Setup）

安装包把 `AdaptiveWM.exe` 装进当前用户目录 `%LOCALAPPDATA%\Programs\AdaptiveWM`，不需要管理员权限；会创建开始菜单项，安装时可勾选“桌面快捷方式”和“开机自启”，卸载项出现在 设置 → 应用。覆盖安装和卸载前会先执行 `AdaptiveWM.exe --quit`，让运行中的程序走正常退出流程（取消探测并还原窗口），最多等 10 秒，超时才强制结束进程；`--quit` 只通知已运行的实例，没有实例时什么也不做。卸载一定会删除开机自启项（即使安装时没勾选、事后才在程序里开启），但保留 `%LOCALAPPDATA%\AdaptiveWM` 下的设置和缓存。

```powershell
winget install JRSoftware.InnoSetup --scope user   # 只需一次
powershell -ExecutionPolicy Bypass -File scripts\build_installer.ps1
```

脚本会先按上一节打包 exe（已有 `dist\AdaptiveWM.exe` 想复用时加 `-SkipExe`），再用 `scripts\installer.iss` 生成 `dist\AdaptiveWM-Setup-<版本>.exe`，版本号取自 `pyproject.toml`。安装向导沿用 Inno Setup 自带的英文界面，应用相关选项为中文。安装包同样不要提交到 Git。
exe 和安装包的图标是 `scripts/assets/app.ico`，由 `wm.ui.app_icon` 的同一套图形生成（16/20/24 用托盘简化稿）。改了图标后运行 `uv run python scripts/make_app_ico.py` 重新生成并提交；Windows 会缓存图标，验收时若仍显示旧图标，请重启资源管理器。

## Windows 验收清单

- 在没有运行旧版的情况下，从资源管理器双击 `awm-gui.exe`、开始菜单快捷方式和单文件 `AdaptiveWM.exe`，启动不闪控制台，托盘图标可见。
- 仅复制一个 exe 到另一个有空格的目录，在未安装 Python 的同架构 Windows 上运行；设置面板可打开，窗口探测和布局预览能用。
- 启用开机自启后重新登录，确认启动的是 exe；验完可关闭该选项，取消自启。
- 在非隐私窗口开始探测，同时运行安装包覆盖安装或卸载，确认程序正常退出、目标窗口已还原。
- 安装时不勾选“开机自启”，安装后在程序“选项”里开启，再卸载，确认 `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` 下已没有 `AdaptiveWM`。
