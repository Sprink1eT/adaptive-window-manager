<#
.SYNOPSIS
    创建（或删除）“自适应窗口管理器”的桌面和开始菜单快捷方式。
.DESCRIPTION
    请在仓库根目录运行：  powershell -ExecutionPolicy Bypass -File scripts\install_shortcuts.ps1
    快捷方式目标为 .venv\Scripts\pythonw.exe -m wm.app（pythonw 不会弹出控制台窗口）。
    加 -Remove 参数则删除已创建的快捷方式。
#>
param(
    [switch]$Remove
)

$ErrorActionPreference = 'Stop'

$name = '自适应窗口管理器'
$repo = (Split-Path -Parent $PSScriptRoot)
$pythonw = Join-Path $repo '.venv\Scripts\pythonw.exe'

# 两个位置：桌面 和 开始菜单“程序”文件夹
$desktop = [Environment]::GetFolderPath('Desktop')
$startMenu = Join-Path ([Environment]::GetFolderPath('Programs')) ''
$links = @(
    (Join-Path $desktop "$name.lnk"),
    (Join-Path $startMenu "$name.lnk")
)

if ($Remove) {
    foreach ($link in $links) {
        if (Test-Path -LiteralPath $link) {
            Remove-Item -LiteralPath $link -Force
            Write-Host "已删除：$link"
        }
    }
    exit 0
}

# 没有虚拟环境时快捷方式会指向不存在的文件，所以先检查并提示
if (-not (Test-Path -LiteralPath $pythonw)) {
    Write-Host "找不到 $pythonw。请先在仓库根目录运行 uv sync，再重新运行本脚本。" -ForegroundColor Red
    exit 1
}

$shell = New-Object -ComObject WScript.Shell
foreach ($link in $links) {
    $shortcut = $shell.CreateShortcut($link)
    $shortcut.TargetPath = $pythonw
    $shortcut.Arguments = '-m wm.app'
    # 工作目录设为仓库根，保证相对路径（配置、数据库）行为一致
    $shortcut.WorkingDirectory = $repo
    $shortcut.WindowStyle = 7  # 最小化
    $shortcut.Description = '内容感知自适应窗口管理器'
    $shortcut.IconLocation = "$pythonw,0"
    $shortcut.Save()
    Write-Host "已创建：$link"
}
