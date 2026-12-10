# PyInstaller 注入 Analysis、PYZ、EXE 和 SPECPATH。
import struct
import sys
from pathlib import Path

from PyInstaller.utils.hooks import collect_dynamic_libs

if sys.platform != "win32":
    raise SystemExit("请在 Windows 上构建 AdaptiveWM.exe；PyInstaller 不支持跨平台打包。")

src = Path(SPECPATH).resolve().parent / "src"
# uiautomation 用 ctypes 按 Python 位数加载自己的 DLL，并要求原来的 bin 目录。
arch = "X64" if struct.calcsize("P") == 8 else "X86"
uia_binaries = collect_dynamic_libs(
    "uiautomation", search_patterns=[f"UIAutomationClient_VC140_{arch}.dll"]
)
if not uia_binaries:
    raise SystemExit("打包失败：缺少 uiautomation 的原生 DLL。")

analysis = Analysis(
    [str(src / "wm" / "__main__.py")],
    pathex=[str(src)],
    binaries=uia_binaries,
    # 这些依赖由截屏和 UI Automation 在使用时动态导入，静态分析找不到。
    hiddenimports=[
        "windows_capture",
        "uiautomation",
        "uiautomation.uiautomation",
        "comtypes",
    ],
)
archive = PYZ(analysis.pure)
# 把依赖装进同一个 exe，而不是交给 COLLECT 生成目录。
exe = EXE(
    archive,
    analysis.scripts,
    analysis.binaries,
    analysis.datas,
    [],
    name="AdaptiveWM",
    # 品牌图标；由 scripts/make_app_ico.py 生成。
    icon=str(Path(SPECPATH).resolve() / "assets" / "app.ico"),
    console=False,
    upx=False,
)
