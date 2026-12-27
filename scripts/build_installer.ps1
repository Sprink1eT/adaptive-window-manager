<#
.SYNOPSIS
    生成安装包 dist\AdaptiveWM-Setup-<版本>.exe。
.DESCRIPTION
    在仓库根目录运行：  powershell -ExecutionPolicy Bypass -File scripts\build_installer.ps1
    默认先用 PyInstaller 打包 dist\AdaptiveWM.exe；加 -SkipExe 则复用已有的 exe。
    本机可使用已安装的相同版本 Inno Setup。CI 加 -PortableInno，校验官方发行包后临时安装。
#>
param(
    [switch]$SkipExe,
    [switch]$PortableInno
)

$ErrorActionPreference = 'Stop'
$repo = Split-Path -Parent $PSScriptRoot
Set-Location $repo

if (-not $SkipExe) {
    uv sync --locked --group installer
    if ($LASTEXITCODE -ne 0) { throw 'uv 同步依赖失败。' }
    uv run --locked --group installer python -m PyInstaller --clean --noconfirm scripts/AdaptiveWM.spec
    if ($LASTEXITCODE -ne 0) { throw 'PyInstaller 打包失败。' }
}
if (-not (Test-Path -LiteralPath 'dist\AdaptiveWM.exe' -PathType Leaf)) {
    throw '找不到 dist\AdaptiveWM.exe，请先打包（不要加 -SkipExe）。'
}

# 应用版本号以 pyproject.toml 为唯一来源
$version = (Select-String -Path 'pyproject.toml' -Pattern '^version\s*=\s*"([^"]+)"').Matches[0].Groups[1].Value
$innoVersion = '6.7.4'
$innoSha256 = 'a549929319f9120716677c685535ca4671e4b937b5fdc87e2585f32d8eb30e8c'

function Install-PortableInno($temp) {
    # 不复用运行器预装的编译器，按官方 Release 的 SHA-256 校验后再执行。
    $tag = 'is-' + $innoVersion.Replace('.', '_')
    $url = "https://github.com/jrsoftware/issrc/releases/download/$tag/innosetup-$innoVersion.exe"
    $setup = Join-Path $temp 'setup.exe'
    $dir = Join-Path $temp 'compiler'
    Invoke-WebRequest -UseBasicParsing -Uri $url -OutFile $setup
    if ((Get-FileHash -LiteralPath $setup -Algorithm SHA256).Hash -ne $innoSha256) {
        throw 'Inno Setup 安装包校验失败。'
    }
    $options = @(
        '/CURRENTUSER', '/PORTABLE=1', '/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART',
        ('/DIR="{0}"' -f $dir)
    )
    $process = Start-Process -FilePath $setup -ArgumentList $options -Wait -PassThru
    if ($process.ExitCode -ne 0) { throw "Inno Setup 安装失败：$($process.ExitCode)" }
    return Join-Path $dir 'ISCC.exe'
}

$innoTemp = $null
try {
    if ($PortableInno) {
        $path = Join-Path ([IO.Path]::GetTempPath()) ("awm-inno-" + [guid]::NewGuid())
        $innoTemp = New-Item -ItemType Directory -Path $path
        $iscc = Install-PortableInno $innoTemp.FullName
    } else {
        # 本地沿用原有查找顺序，installer.iss 检查实际编译器版本。
        $candidates = @(
            (Join-Path $env:LOCALAPPDATA 'Programs\Inno Setup 6\ISCC.exe'),
            (Join-Path ${env:ProgramFiles(x86)} 'Inno Setup 6\ISCC.exe'),
            (Join-Path $env:ProgramFiles 'Inno Setup 6\ISCC.exe')
        )
        $iscc = $candidates | Where-Object { Test-Path -LiteralPath $_ -PathType Leaf } | Select-Object -First 1
        if (-not $iscc) { $iscc = (Get-Command ISCC.exe -CommandType Application -ErrorAction SilentlyContinue).Source }
        if (-not $iscc) { throw "找不到 Inno Setup $innoVersion，请加 -PortableInno。" }
    }

    & $iscc "/DMyAppVersion=$version" "/DRequiredInnoVersion=$innoVersion" 'scripts\installer.iss'
    if ($LASTEXITCODE -ne 0) { throw 'Inno Setup 编译失败。' }
    Write-Host "已生成：dist\AdaptiveWM-Setup-$version.exe"
} finally {
    if ($innoTemp) { Remove-Item -LiteralPath $innoTemp.FullName -Recurse -Force }
}
