# 设置页 / 坞外观 / 干净退出的真机验证（一个持锁批次 ≤ 2 分钟）。
# 只点自己的设置窗口；按键仅在前台已核实为夹具成员时发送，且是 Ctrl+Alt+F11/F12 全局热键（被系统截获，不送入任何窗口）。
# 用法：.\dock-ui.ps1 -Clicks '1490,540,tag1;1250,300,tag2'   每项 x,y,截图名（屏幕物理像素）
param([string]$Clicks = '', [string]$AppArgs = '--dock')
$ErrorActionPreference = 'Continue'
$env:PYTHONUTF8 = '1'
$here = Split-Path -Parent $MyInvocation.MyCommand.Path
$exe = Join-Path $here '..\src-tauri\target\release\awm-tauri-spike.exe'
$fx = 'D:\02_工作与项目\窗口管理器-data\spike-fixtures\v1'
$dbg = "$env:LOCALAPPDATA\AdaptiveWM\debug"
$log = "$dbg\tauri-spike.log"
$ff = 'C:\Users\yml52\tools\ffmpeg\bin\ffmpeg.exe'
$pyexe = 'C:\Users\yml52\AppData\Roaming\uv\python\cpython-3.12-windows-x86_64-none\python.exe'
Add-Type @'
using System; using System.Runtime.InteropServices;
public static class Inp {
  [DllImport("user32.dll")] public static extern void keybd_event(byte vk, byte scan, uint flags, UIntPtr extra);
  [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
  [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
  [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
  [DllImport("user32.dll")] public static extern void mouse_event(uint f, int dx, int dy, uint d, UIntPtr e);
}
'@
New-Item -ItemType Directory -Force "$dbg\ab" | Out-Null
function Fx($cmd) { cmd /c "`"$pyexe`" -X utf8 `"$fx\targets.py`" $cmd > `"$dbg\ab\fixture-$cmd.txt`" 2>&1" }
function Chord($vk) { foreach ($k in 0x11, 0x12, $vk) { [Inp]::keybd_event($k, 0, 0, [UIntPtr]::Zero) }; foreach ($k in $vk, 0x12, 0x11) { [Inp]::keybd_event($k, 0, 2, [UIntPtr]::Zero) } }
function Shot($n, $x = 900, $y = 200, $w = 760, $h = 900) { & $ff -y -loglevel error -f gdigrab -offset_x $x -offset_y $y -video_size ${w}x$h -i desktop -frames:v 1 -update 1 "$dbg\ab\ui-$n.png" }
function FgIsOwn { $p = 0; [void][Inp]::GetWindowThreadProcessId([Inp]::GetForegroundWindow(), [ref]$p); $p -eq $app.Id }
function FgIsFixture { (& $pyexe -X utf8 "$fx\driver.py" foreground) -match 'member=[A-D] ' }

& "$here\dock-lock.ps1" acquire
if ($LASTEXITCODE -ne 0) { exit 1 }
$sw = [Diagnostics.Stopwatch]::StartNew()
try {
    Fx 'stop'; Fx 'start'
    Get-Process awm-tauri-spike -ErrorAction SilentlyContinue | Stop-Process -Force
    $app = Start-Process $exe -ArgumentList ($AppArgs -split ' ') -PassThru; Start-Sleep -Seconds 3
    if (-not (FgIsFixture)) { '前台不是夹具窗口，拒绝发送热键'; return }
    Chord 0x7A; Start-Sleep -Milliseconds 1800; Shot 'open'
    foreach ($c in ($Clicks -split ';' | Where-Object { $_ })) {
        if ($sw.Elapsed.TotalSeconds -gt 95) { '超预算，停止后续点击'; break }
        $x, $y, $name = $c -split ','
        [Inp]::SetCursorPos([int]$x, [int]$y); Start-Sleep -Milliseconds 150
        # 名字以 dock 开头的步骤只悬停（让坞展开）不点击，避免真的切走前台
        if ($name -notlike 'dock*') { [Inp]::mouse_event(2, 0, 0, 0, [UIntPtr]::Zero); [Inp]::mouse_event(4, 0, 0, 0, [UIntPtr]::Zero) }
        Start-Sleep -Milliseconds 900
        if ($name -like 'dock*') { Shot $name 1900 560 660 260 } else { Shot $name }
    }
    # 干净退出：F12 热键 → 进程应自己退出并写“坞 退出”
    if ((FgIsFixture) -or (FgIsOwn)) {
        Chord 0x7B; Start-Sleep -Milliseconds 1200
        "干净退出：进程已退出=$($app.HasExited) 退出码=$($app.ExitCode)"
        (Get-Content $log -Encoding UTF8 | Select-String '坞 退出' | Select-Object -Last 1).Line
    } else { '前台不是夹具窗口，跳过干净退出验证' }
} finally {
    Get-Process awm-tauri-spike -ErrorAction SilentlyContinue | Stop-Process -Force
    Fx 'stop'
    & "$here\dock-lock.ps1" release | Out-Null
    "本批持锁约 {0:N0} 秒" -f $sw.Elapsed.TotalSeconds
}
