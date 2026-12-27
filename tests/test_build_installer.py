"""隔离外部命令，验证失败时不会继续打包或启动下载的安装程序。"""

import shutil
import subprocess
from pathlib import Path

import pytest


@pytest.mark.skipif(not shutil.which("pwsh"), reason="需要 PowerShell 7")
@pytest.mark.parametrize(("case", "expected"), [("sync", "sync"), ("hash", "download")])
def test_build_stops_on_failure(tmp_path: Path, case: str, expected: str) -> None:
    scripts = tmp_path / "scripts"
    scripts.mkdir()
    build = Path(__file__).parents[1] / "scripts/build_installer.ps1"
    shutil.copyfile(build, scripts / build.name)
    (tmp_path / "dist").mkdir()
    (tmp_path / "dist/AdaptiveWM.exe").touch()
    (tmp_path / "pyproject.toml").write_text('version = "1.0.0"', encoding="utf-8")
    check = tmp_path / "check.ps1"
    check.write_text(
        """
$env:PATH = ''
function uv {
    Write-Host $args[0]
    $global:LASTEXITCODE = 31
}
function Invoke-WebRequest {
    param([switch]$UseBasicParsing, $Uri, $OutFile)
    Write-Host 'download'
    Set-Content -LiteralPath $OutFile -Value 'wrong hash'
}
function Start-Process { Write-Host 'install'; throw 'unexpected installer' }
try { & ./scripts/build_installer.ps1 -PortableInno -SkipExe:($args[0] -eq 'hash') }
catch { exit 1 }
""",
        encoding="utf-8",
    )
    result = subprocess.run(
        ["pwsh", "-NoProfile", "-File", str(check), case],
        cwd=tmp_path,
        capture_output=True,
        timeout=20,
    )
    assert result.returncode == 1
    assert result.stdout.decode().splitlines() == [expected]
