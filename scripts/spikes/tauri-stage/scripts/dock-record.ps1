# 录制报告第 03 节“演示顺序”（一个持锁批次 ≤ 2 分钟）。ffmpeg gdigrab 只录坞与靶窗口所在的矩形，不录全屏。
# 录像只存 %LOCALAPPDATA%\AdaptiveWM\debug\ab\，文件名不含技术名称，不进 Git。
param([string]$Name = 'clip-1')
$ErrorActionPreference = 'Continue'
$env:PYTHONUTF8 = '1'
$here = Split-Path -Parent $MyInvocation.MyCommand.Path
$exe = (Resolve-Path (Join-Path $here '..\src-tauri\target\release\awm-tauri-spike.exe')).Path
$fx = 'D:\02_工作与项目\窗口管理器-data\spike-fixtures\v1'
$dbg = "$env:LOCALAPPDATA\AdaptiveWM\debug"
$ff = 'C:\Users\yml52\tools\ffmpeg\bin\ffmpeg.exe'
$pyexe = 'C:\Users\yml52\AppData\Roaming\uv\python\cpython-3.12-windows-x86_64-none\python.exe'
$video = "$dbg\ab\$Name.mp4"
Add-Type @'
using System; using System.Runtime.InteropServices;
public static class Inp {
  [DllImport("user32.dll")] public static extern void keybd_event(byte vk, byte scan, uint flags, UIntPtr extra);
  [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
  [DllImport("user32.dll")] public static extern void mouse_event(uint f, int dx, int dy, uint d, UIntPtr e);
}
'@
function Fx($cmd) { cmd /c "`"$pyexe`" -X utf8 `"$fx\targets.py`" $cmd > `"$dbg\ab\fixture-$cmd.txt`" 2>&1" }
function Drv { & $pyexe -X utf8 "$fx\driver.py" @args 2>&1 | Out-Null }
function Chord($vk) { foreach ($k in 0x11, 0x12, $vk) { [Inp]::keybd_event($k, 0, 0, [UIntPtr]::Zero) }; foreach ($k in $vk, 0x12, 0x11) { [Inp]::keybd_event($k, 0, 2, [UIntPtr]::Zero) } }
function Click($x, $y, $right = $false) { [Inp]::SetCursorPos($x, $y); Start-Sleep -Milliseconds 150
    if ($right) { [Inp]::mouse_event(8, 0, 0, 0, [UIntPtr]::Zero); [Inp]::mouse_event(16, 0, 0, 0, [UIntPtr]::Zero) } else { [Inp]::mouse_event(2, 0, 0, 0, [UIntPtr]::Zero); [Inp]::mouse_event(4, 0, 0, 0, [UIntPtr]::Zero) } }

& "$here\dock-lock.ps1" acquire
if ($LASTEXITCODE -ne 0) { exit 1 }
$sw = [Diagnostics.Stopwatch]::StartNew(); $rec = $null
try {
    Fx 'stop'; Fx 'start'
    Get-Process awm-tauri-spike -ErrorAction SilentlyContinue | Stop-Process -Force
    $app = Start-Process $exe -ArgumentList '--dock' -PassThru
    $rec = Start-Process $ff -ArgumentList @('-y', '-loglevel', 'error', '-f', 'gdigrab', '-framerate', '30', '-offset_x', '0', '-offset_y', '0', '-video_size', '2560x1100', '-i', 'desktop', '-t', '48', '-c:v', 'libx264', '-preset', 'veryfast', '-crf', '24', '-pix_fmt', 'yuv420p', $video) -PassThru -WindowStyle Hidden
    Start-Sleep -Seconds 3.5                       # 收起胶囊 → 闲置 1.5 s 后淡化
    Drv hover-capsule; Start-Sleep -Milliseconds 900  # 悬停展开
    Drv hover-row B; Start-Sleep -Milliseconds 1100   # 悬停预览
    Drv hover-row C; Start-Sleep -Milliseconds 900
    Drv wheel -120; Start-Sleep -Milliseconds 800     # 滚轮到下一项
    Drv wheel -120; Start-Sleep -Milliseconds 800
    Drv wheel 120; Start-Sleep -Milliseconds 800
    Drv click-row A; Start-Sleep -Milliseconds 600
    Drv key 0x41; Start-Sleep -Milliseconds 500       # 键盘输入进入目标窗口（夹具前台守卫）
    Drv leave; Start-Sleep -Milliseconds 1800         # 移出：收起并淡化
    Click 2540 696 $true; Start-Sleep -Milliseconds 1600   # 右键胶囊 → 设置
    Click 1572 680; Start-Sleep -Milliseconds 900     # 玻璃
    [Inp]::SetCursorPos(2540, 696); Start-Sleep -Milliseconds 1300   # 悬停胶囊，看玻璃材质下的坞
    [Inp]::SetCursorPos(1100, 500); Start-Sleep -Milliseconds 700
    Click 1572 728; Start-Sleep -Milliseconds 1000    # 暗色
    Click 1572 776; Start-Sleep -Milliseconds 800     # 华丽
    Click 1618 318; Start-Sleep -Milliseconds 900     # 关闭设置
    Drv hover-capsule; Start-Sleep -Milliseconds 900
    Fx 'close C'; Start-Sleep -Milliseconds 900       # 关闭一个成员 → 行数减少
    Drv hover-capsule; Start-Sleep -Milliseconds 900
    Drv wheel -120; Start-Sleep -Milliseconds 800
    Drv leave; Start-Sleep -Milliseconds 1500
    Chord 0x7B; Start-Sleep -Milliseconds 1200        # 干净退出
    "应用已退出=$($app.HasExited)"
} finally {
    Get-Process awm-tauri-spike -ErrorAction SilentlyContinue | Stop-Process -Force
    Fx 'stop'
    & "$here\dock-lock.ps1" release | Out-Null
    "持锁 {0:N0} 秒" -f $sw.Elapsed.TotalSeconds
}
if ($rec) { $rec.WaitForExit(30000) | Out-Null; if (-not $rec.HasExited) { 'ffmpeg 未在 -t 时限后退出，保留文件但可能不完整' }; "录像 $video  $([math]::Round((Get-Item $video).Length/1MB,1)) MiB" }
