from __future__ import annotations

import subprocess
import sys


def test_package_imports() -> None:
    import wm

    assert wm.__version__


def test_startup_imports_defer_heavy_modules() -> None:
    """托盘核心启动路径不应在冷启动时提前导入图像、求解器、VLM 与二级界面重模块。"""
    heavy = (
        "numpy",
        "cv2",
        "openai",
        "wm.prober",
        "wm.scorer",
        "wm.tier_probe",
        "wm.envelope",
        "wm.arrange.search",
        "wm.ui.settings_window",
        "wm.ui.overlay",
        "wm.ui.toast",
        "wm.ui.stack_dock",
        "wm.ui.stack_preview",
        "wm.ui.stack_transition",
        "wm.ui.ghost",
        "wm.observe.service",
    )
    stub_win = "ctypes.WINFUNCTYPE = ctypes.CFUNCTYPE; " if sys.platform != "win32" else ""
    code = (
        "import ctypes, sys; "
        f"{stub_win}"
        "import wm.app; "
        f"loaded = [m for m in {heavy!r} if m in sys.modules]; "
        "assert not loaded, f'冷启动提前导入了重模块: {loaded}'; "
        "import wm.envelope, wm.ui.stack_transition; "
        "assert not {'numpy', 'cv2', 'windows_capture'} & sys.modules.keys()"
    )
    proc = subprocess.run(
        [sys.executable, "-c", code],
        capture_output=True,
        text=True,
        check=False,
    )
    assert proc.returncode == 0, proc.stderr or proc.stdout
