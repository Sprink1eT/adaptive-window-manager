<#
.SYNOPSIS
    生成安装包 dist\AdaptiveWM-Setup-<版本>.exe（需要已装 Inno Setup 6）。
.DESCRIPTION
    在仓库根目录运行：  powershell -ExecutionPolicy Bypass -File scripts\build_installer.ps1
    默认先用 PyInstaller 打包 dist\AdaptiveWM.exe；加 -SkipExe 则复用已有的 exe。
    没装 Inno Setup 时：  winget install JRSoftware.InnoSetup --scope user
#>
param(
    [switch]$SkipExe
)

$ErrorActionPreference = 'Stop'
$repo = Split-Path -Parent $PSScriptRoot
Set-Location $repo

if (-not $SkipExe) {
    uv sync --locked
    uv run --locked --with "pyinstaller==6.22.3" pyinstaller --clean --noconfirm scripts/AdaptiveWM.spec
    if ($LASTEXITCODE -ne 0) { throw 'PyInstaller 打包失败。' }
}
if (-not (Test-Path -LiteralPath 'dist\AdaptiveWM.exe')) {
    throw '找不到 dist\AdaptiveWM.exe，请先打包（不要加 -SkipExe）。'
}

# 版本号以 pyproject.toml 为唯一来源
$version = (Select-String -Path 'pyproject.toml' -Pattern '^version\s*=\s*"([^"]+)"').Matches[0].Groups[1].Value

# 依次找用户级、系统级安装位置，最后看 PATH
$candidates = @(
    (Join-Path $env:LOCALAPPDATA 'Programs\Inno Setup 6\ISCC.exe'),
    (Join-Path ${env:ProgramFiles(x86)} 'Inno Setup 6\ISCC.exe'),
    (Join-Path $env:ProgramFiles 'Inno Setup 6\ISCC.exe')
)
$iscc = $candidates | Where-Object { Test-Path -LiteralPath $_ } | Select-Object -First 1
if (-not $iscc) { $iscc = (Get-Command iscc -ErrorAction SilentlyContinue).Source }
if (-not $iscc) {
    throw '找不到 Inno Setup。请运行：winget install JRSoftware.InnoSetup --scope user'
}

& $iscc "/DMyAppVersion=$version" 'scripts\installer.iss'
if ($LASTEXITCODE -ne 0) { throw 'Inno Setup 编译失败。' }
Write-Host "已生成：dist\AdaptiveWM-Setup-$version.exe"