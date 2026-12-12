# 第二轮真机测量（报告第 05 节口径的可自动化部分）。每个 Part 是一个 ≤ 2 分钟的持锁批次；
#   Part 1：启动 5 次（原始值）+ 展开 30 次 + 切换 30 次
#   Part 2：连续滚动（慢速 100 步 / 突发 100 步）+ 设置开关 10 轮（句柄/内存）+ 常驻资源 30 秒空闲样本
param([Parameter(Mandatory)][ValidateSet(1, 2, 3)][int]$Part)
$ErrorActionPreference = 'Continue'
$env:PYTHONUTF8 = '1'
$here = Split-Path -Parent $MyInvocation.MyCommand.Path
$exe = (Resolve-Path (Join-Path $here '..\src-tauri\target\release\awm-tauri-spike.exe')).Path
$fx = 'D:\02_工作与项目\窗口管理器-data\spike-fixtures\v1'
$dbg = "$env:LOCALAPPDATA\AdaptiveWM\debug"; $log = "$dbg\tauri-spike.log"
$pyexe = 'C:\Users\yml52\AppData\Roaming\uv\python\cpython-3.12-windows-x86_64-none\python.exe'
$result = [ordered]@{ part = $Part; start = (Get-Date -Format o); exe_bytes = (Get-Item $exe).Length }
Add-Type @'
using System; using System.Runtime.InteropServices;
public static class Inp {
  [DllImport("user32.dll")] public static extern void keybd_event(byte vk, byte scan, uint flags, UIntPtr extra);
  [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
  [DllImport("user32.dll")] public static extern void mouse_event(uint f, int dx, int dy, uint d, UIntPtr e);
}
'@
function Fx($cmd) { cmd /c "`"$pyexe`" -X utf8 `"$fx\targets.py`" $cmd > `"$dbg\ab\fixture-$cmd.txt`" 2>&1" }
function Py { & $pyexe -X utf8 @args 2>&1 }
function Chord($vk) { foreach ($k in 0x11, 0x12, $vk) { [Inp]::keybd_event($k, 0, 0, [UIntPtr]::Zero) }; foreach ($k in $vk, 0x12, 0x11) { [Inp]::keybd_event($k, 0, 2, [UIntPtr]::Zero) } }
function EpochMs { [DateTimeOffset]::UtcNow.ToUnixTimeMilliseconds() }
function Kill-App { Get-Process awm-tauri-spike -ErrorAction SilentlyContinue | Stop-Process -Force; Start-Sleep -Milliseconds 300 }
function Tree($rootPid) {
    $all = Get-CimInstance Win32_Process | Select-Object ProcessId, ParentProcessId, Name
    $ids = [System.Collections.Generic.HashSet[int]]::new(); [void]$ids.Add($rootPid); $grew = $true
    while ($grew) { $grew = $false; foreach ($p in $all) { if ($ids.Contains([int]$p.ParentProcessId) -and $ids.Add([int]$p.ProcessId)) { $grew = $true } } }
    $ids
}
function Sample($label, $rootPid) {
    $ids = Tree $rootPid
    $perf = Get-CimInstance Win32_PerfFormattedData_PerfProc_Process | Where-Object { $ids.Contains([int]$_.IDProcess) }
    $procs = Get-Process -Id ([int[]]$ids) -ErrorAction SilentlyContinue
    [ordered]@{
        label = $label; processes = @($procs).Count
        private_working_set_mib = [math]::Round((($perf | Measure-Object WorkingSetPrivate -Sum).Sum) / 1MB, 1)
        private_bytes_mib = [math]::Round((($procs | Measure-Object PrivateMemorySize64 -Sum).Sum) / 1MB, 1)
        handles = ($procs | Measure-Object HandleCount -Sum).Sum
        detail = @($procs | ForEach-Object { "$($_.ProcessName)=$([math]::Round($_.PrivateMemorySize64/1MB,1))" })
    }
}
function CpuPct($rootPid, $seconds) {
    $ids = Tree $rootPid; $cpu0 = (Get-Process -Id ([int[]]$ids) -ErrorAction SilentlyContinue | Measure-Object { $_.TotalProcessorTime.TotalSeconds } -Sum).Sum
    Start-Sleep -Seconds $seconds
    $cpu1 = (Get-Process -Id ([int[]]$ids) -ErrorAction SilentlyContinue | Measure-Object { $_.TotalProcessorTime.TotalSeconds } -Sum).Sum
    [math]::Round(($cpu1 - $cpu0) / $seconds * 100, 2)   # 一个逻辑核满载 = 100%
}

& "$here\dock-lock.ps1" acquire
if ($LASTEXITCODE -ne 0) { exit 1 }
$sw = [Diagnostics.Stopwatch]::StartNew()
try {
    Fx 'stop'; Fx 'start'
    if ($Part -eq 1) {
        $startups = @()
        1..5 | ForEach-Object {
            Kill-App; $t0 = EpochMs
            $p = Start-Process $exe -ArgumentList '--dock' -PassThru
            $ready = $null; $d = (Get-Date).AddSeconds(8)
            while ((Get-Date) -lt $d -and -not $ready) {
                $line = Get-Content $log -Encoding UTF8 -Tail 6 | Select-String '坞 页面可见 事件=ready' | Select-Object -Last 1
                if ($line) { $ts = [double]($line.Line -split ' ')[0]; if ($ts -gt $t0) { $ready = $ts } }
                Start-Sleep -Milliseconds 20
            }
            $op = (Py "$here\dock_measure.py" firstop | Select-Object -Last 1) | ConvertFrom-Json
            $startups += [ordered]@{ run = $_; to_page_ready_ms = if ($ready) { [math]::Round($ready - $t0, 0) } else { $null }; to_first_op_done_ms = if ($op.done_epoch_ms) { [math]::Round($op.done_epoch_ms - $t0, 0) } else { $null } }
        }
        $result.startup = $startups
        Kill-App; Start-Process $exe -ArgumentList '--dock' | Out-Null; Start-Sleep -Seconds 3
        $result.expand = (Py "$here\dock_measure.py" expand 30 | Select-Object -Last 1) | ConvertFrom-Json
        $result.switch = (Py "$here\dock_measure.py" switch 30 | Select-Object -Last 1) | ConvertFrom-Json
    } elseif ($Part -eq 3) {
        Kill-App; $app = Start-Process $exe -ArgumentList '--dock' -PassThru; Start-Sleep -Seconds 3
        $result.switch = (Py "$here\dock_measure.py" switch 30 | Select-Object -Last 1) | ConvertFrom-Json
        $result.steps_slow = (Py "$here\dock_measure.py" steps slow 100 | Select-Object -Last 1) | ConvertFrom-Json
        $result.steps_burst = (Py "$here\dock_measure.py" steps burst 100 | Select-Object -Last 1) | ConvertFrom-Json
        # 展开 + 悬停 B 行（预览显示）时的资源
        [Inp]::SetCursorPos(2540, 696); Start-Sleep -Milliseconds 500; [Inp]::SetCursorPos(2456, 674); Start-Sleep -Milliseconds 1200
        $result.samples = @(Sample 'expanded-with-preview' $app.Id)
        [Inp]::SetCursorPos(120, 120)
    } else {
        Kill-App; $app = Start-Process $exe -ArgumentList '--dock' -PassThru; Start-Sleep -Seconds 3
        $result.steps_slow = (Py "$here\dock_measure.py" steps slow 100 | Select-Object -Last 1) | ConvertFrom-Json
        $result.steps_burst = (Py "$here\dock_measure.py" steps burst 100 | Select-Object -Last 1) | ConvertFrom-Json
        [Inp]::SetCursorPos(120, 120); Start-Sleep -Seconds 2
        $s = @(); $s += Sample 'collapsed' $app.Id
        $result.idle_cpu_percent_30s = CpuPct $app.Id 30
        $cycles = @()
        1..10 | ForEach-Object {
            Chord 0x7A; Start-Sleep -Milliseconds 1300
            $open = Sample "settings-open-$_" $app.Id
            [Inp]::SetCursorPos(1618, 318); Start-Sleep -Milliseconds 100   # 设置窗关闭钮（居中 720×800 窗口，物理像素）
            [Inp]::mouse_event(2, 0, 0, 0, [UIntPtr]::Zero); [Inp]::mouse_event(4, 0, 0, 0, [UIntPtr]::Zero); Start-Sleep -Milliseconds 900
            $cycles += [ordered]@{ cycle = $_; open = $open; closed_handles = (Sample 'closed' $app.Id).handles }
            if ($sw.Elapsed.TotalSeconds -gt 105) { break }
        }
        $result.settings_cycles = $cycles
        [Inp]::SetCursorPos(120, 120)
        $result.samples = $s + (Sample 'after-settings-cycles' $app.Id)
    }
} finally {
    Kill-App; Fx 'stop'
    & "$here\dock-lock.ps1" release | Out-Null
    $result.lock_held_seconds = [math]::Round($sw.Elapsed.TotalSeconds, 0)
    $file = "$dbg\ab\measure-part$Part-$(Get-Date -Format yyyyMMdd-HHmmss).json"
    $result | ConvertTo-Json -Depth 8 | Set-Content $file -Encoding UTF8
    "持锁 $($result.lock_held_seconds) 秒；结果 $file"
}
