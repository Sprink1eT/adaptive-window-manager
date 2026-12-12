# 自动化测量 M1–M7。用法：powershell -File measure.ps1 [-Only M1,M2,...] [-Out 结果.json]
# 正式测量前独占 G:\Temp\awm-spike-measure.lock（被占用就等，最长 90 分钟）；测完在 finally 里删除。
param([string[]]$Only = @('M1','M2','M3','M5','M7','M7cold'), [string]$Out = (Join-Path $env:TEMP 'awm-tauri-measure.json'), [double]$Hz = 164.96,
      [string]$Renderer = 'canvas', [string[]]$Modes = @('warm', 'warm-low', 'ondemand'))
$Only = $Only | ForEach-Object { $_ -split ',' }
$Modes = $Modes | ForEach-Object { $_ -split ',' }   # -File 传参时逗号列表会变成单个字符串
. "$PSScriptRoot\common.ps1"
$exe = Join-Path $PSScriptRoot '..\src-tauri\target\release\awm-tauri-spike.exe'
$metrics = "$env:TEMP\awm-tauri-metrics.jsonl"
$result = [ordered]@{ date = (Get-Date -Format o); renderer = $Renderer }

function Start-App([string[]]$appArgs) {
    Remove-Item $metrics -ErrorAction SilentlyContinue
    $t = [DateTimeOffset]::UtcNow.ToUnixTimeMilliseconds()
    $p = Start-Process $exe -ArgumentList (@('--metrics', $metrics, '--renderer', $Renderer) + $appArgs) -PassThru
    return [pscustomobject]@{ Proc = $p; StartMs = $t }
}
function Wait-Metric($kind, $count = 1, $timeoutS = 15) {
    $end = (Get-Date).AddSeconds($timeoutS)
    while ((Get-Date) -lt $end) { $m = Read-Metrics $metrics $kind; if ($m.Count -ge $count) { return $m }; Start-Sleep -Milliseconds 100 }
    return @(Read-Metrics $metrics $kind)
}
function Invoke-Cycle($target) {
    # 一次“排布→动画→撤销”；前台必须是靶窗口，否则立刻中止，绝不对别的窗口发热键
    if (-not (Set-TargetForeground $target)) { throw '靶窗口没拿到前台，中止' }
    if ([Win]::GetForegroundWindow() -ne $target.Hwnd) { throw '前台 hwnd 与靶窗口不一致，中止' }
    [Win]::Chord($VK.Arrange)
}
function Undo-Cycle { [Win]::Chord($VK.Undo); Start-Sleep -Milliseconds 300 }

function Measure-M1 {
    $vals = 1..5 | ForEach-Object {
        $a = Start-App @(); $m = Wait-Metric 'tray_ready'
        $ms = $m[0].epoch_ms - $a.StartMs; Stop-App $a.Proc; Start-Sleep 2; [math]::Round($ms, 1)
    }
    $result.M1 = [ordered]@{ samples_ms = $vals; median_ms = (Get-Percentile $vals 0.5) }
}

function Measure-M2 {
    $result.M2 = [ordered]@{}
    foreach ($mode in $Modes) {
        $a = Start-App @('--stage-mode', $mode); Start-Sleep 30
        $mem = Get-TreeMemory $a.Proc.Id
        $result.M2[$mode] = [ordered]@{ total_mb = $mem.TotalMB; private_bytes_mb = $mem.PrivateBytesMB; detail = @($mem.Detail | ForEach-Object { "$($_.Name)#$($_.Pid)=ws$($_.PrivateWsMB)/pb$($_.PrivateBytesMB)" }) }
        Stop-App $a.Proc; Start-Sleep 2
    }
}

function Get-CpuOf($ids) {
    $t = 0.0; foreach ($i in $ids) { $p = Get-Process -Id $i -ErrorAction SilentlyContinue; if ($p) { $t += $p.TotalProcessorTime.TotalSeconds } }; return $t
}

# 一轮动画：返回 CPU%/GPU% 与帧间隔。runs 次，每次完整 6 s 动画。
function Measure-Animation($appArgs, $runs, $withLoad) {
    $a = Start-App $appArgs; $target = Start-Target; Start-Sleep 12
    $rows = @()
    try {
        for ($r = 0; $r -lt $runs; $r++) {
            $ids = Get-Tree $a.Proc.Id
            $c0 = Get-CpuOf $ids; $sw = [Diagnostics.Stopwatch]::StartNew()
            Invoke-Cycle $target
            $gpu = @(); if ($withLoad) { $s = Get-Counter '\GPU Engine(*)\Utilization Percentage' -SampleInterval 1 -MaxSamples 6 -ErrorAction SilentlyContinue
                foreach ($smp in $s) { $x = 0.0; foreach ($i in $smp.CounterSamples) { if ($i.InstanceName -match '^pid_(\d+)_' -and ($ids -contains [int]$Matches[1])) { $x += $i.CookedValue } }; $gpu += $x } }
            while ($sw.Elapsed.TotalSeconds -lt 6.3) { Start-Sleep -Milliseconds 50 }
            $cpu = ((Get-CpuOf $ids) - $c0) / $sw.Elapsed.TotalSeconds * 100
            $fr = Wait-Metric 'stage_frames' ($r + 1) 5
            # 动画结束后再量 3 s 空闲 CPU，确认渲染循环真的停了
            Start-Sleep 2; $i0 = Get-CpuOf $ids; $sw2 = [Diagnostics.Stopwatch]::StartNew(); Start-Sleep 5
            $idle = ((Get-CpuOf $ids) - $i0) / $sw2.Elapsed.TotalSeconds * 100
            Undo-Cycle
            $rows += [pscustomobject]@{ cpu = [math]::Round($cpu, 1); gpu = ($gpu | Measure-Object -Average).Average; idle_cpu = [math]::Round($idle, 2); frames = $fr[$r].intervals }
            Start-Sleep 1
        }
    } finally { Stop-Process $target.Proc -Force -ErrorAction SilentlyContinue; Stop-App $a.Proc }
    return $rows
}
function Summarize-Frames($rows, [double]$hz) {
    $refresh = 1000.0 / $hz
    $rows | ForEach-Object {
        $g = [double[]]@($_.frames | Where-Object { $_ -gt 0 })
        [ordered]@{ frames = $g.Count; p50 = Get-Percentile $g 0.5; p95 = Get-Percentile $g 0.95; p99 = Get-Percentile $g 0.99
            dropped = @($g | Where-Object { $_ -gt 1.5 * $refresh -and $_ -lt 250 }).Count
            cpu_pct = $_.cpu; gpu_pct = if ($null -ne $_.gpu) { [math]::Round($_.gpu, 1) } else { $null }; idle_cpu_pct = $_.idle_cpu }
    }
}
function Measure-M3 {
    $result.M345 = [ordered]@{}
    foreach ($mode in $Modes) {
        $a = Start-App @('--stage-mode', $mode); $target = Start-Target; Start-Sleep 12
        try {
            1..10 | ForEach-Object { Invoke-Cycle $target; Start-Sleep -Milliseconds 6800; Undo-Cycle; Start-Sleep 1 }
        } finally { Stop-Process $target.Proc -Force -ErrorAction SilentlyContinue; Stop-App $a.Proc }
        $ff = [double[]]@(Read-Metrics $metrics 'stage_first_frame' | ForEach-Object { $_.first_frame_ms })
        $f2 = [double[]]@(Read-Metrics $metrics 'stage_first_frame' | ForEach-Object { $_.second_frame_ms })
        $sp = [double[]]@(Read-Metrics $metrics 'arrange' | ForEach-Object { $_.setpos_ms })
        $result.M345[$mode] = [ordered]@{ first_frame_ms = $ff; first_p50 = Get-Percentile $ff 0.5; first_p95 = Get-Percentile $ff 0.95
            second_p50 = Get-Percentile $f2 0.5; setpos_ms = $sp; setpos_p50 = Get-Percentile $sp 0.5; setpos_p95 = Get-Percentile $sp 0.95 }
    }
}
function Measure-M5 {
    # 刷新率：CIM 的 CurrentRefreshRate 在本机给 240（与 rAF 实测 6.1 ms 不符），用 -Hz（默认 #101 记录的 164.96）
    $result.refresh_hz = $Hz
    $result.M5_default = Summarize-Frames (Measure-Animation @('--stage-mode', 'warm') 3 $true) $Hz
    $result.M5_particles4000 = Summarize-Frames (Measure-Animation @('--stage-mode', 'warm', '--particles', '4000') 3 $true) $Hz
}

function Measure-M3idle {
    # warm-low 隐藏 5 分钟后再显示：看换页回来是否让首帧变慢。2 轮，每轮重启并空等 5 分钟
    $rows = @()
    foreach ($round in 1..2) {
        $a = Start-App @('--stage-mode', 'warm-low'); $target = Start-Target
        try {
            Start-Sleep 300
            $before = Get-TreeMemory $a.Proc.Id
            Invoke-Cycle $target; Start-Sleep -Milliseconds 6800
            $m = Read-Metrics $metrics 'stage_first_frame'
            $after = Get-TreeMemory $a.Proc.Id; Undo-Cycle
            $rows += [ordered]@{ first_frame_ms = [math]::Round($m[0].first_frame_ms, 1); second_frame_ms = [math]::Round($m[0].second_frame_ms, 1)
                before_ws_mb = $before.TotalMB; before_pb_mb = $before.PrivateBytesMB; after_ws_mb = $after.TotalMB; after_pb_mb = $after.PrivateBytesMB }
        } finally { Stop-Process $target.Proc -Force -ErrorAction SilentlyContinue; Stop-App $a.Proc }
    }
    $result.M3idle = $rows
}
function Measure-M7cold {
    # 按需创建策略下进程里没有任何 WebView2：设置窗口是整条链路的冷启动
    $a = Start-App @('--stage-mode', 'ondemand'); Start-Sleep 5
    [Win]::Chord($VK.Settings); $m = Wait-Metric 'settings_open' 1 15; Start-Sleep 3
    $result.M7cold = [ordered]@{ visible_ms = [math]::Round($m[0].visible_ms, 1); open_mb = (Get-TreeMemory $a.Proc.Id).TotalMB }
    $a.Proc.Refresh(); [Win]::PostMessage($a.Proc.MainWindowHandle, 0x10, [IntPtr]::Zero, [IntPtr]::Zero) | Out-Null
    Start-Sleep 10; $result.M7cold.closed_10s_mb = (Get-TreeMemory $a.Proc.Id).TotalMB; Stop-App $a.Proc
}
function Measure-M7 {
    $a = Start-App @(); Start-Sleep 30
    $res = [ordered]@{ idle_mb = (Get-TreeMemory $a.Proc.Id).TotalMB; opens = @() }
    $a.Proc.Refresh()
    for ($i = 0; $i -lt 3; $i++) {
        [Win]::Chord($VK.Settings); $m = Wait-Metric 'settings_open' ($i + 1) 10; Start-Sleep 3
        $open = [ordered]@{ raf_ms = [math]::Round($m[$i].raf_ms, 1); visible_ms = [math]::Round($m[$i].visible_ms, 1); open_mb = (Get-TreeMemory $a.Proc.Id).TotalMB }
        $a.Proc.Refresh(); [Win]::PostMessage($a.Proc.MainWindowHandle, 0x10, [IntPtr]::Zero, [IntPtr]::Zero) | Out-Null
        Start-Sleep 10; $open.closed_10s_mb = (Get-TreeMemory $a.Proc.Id).TotalMB
        $res.opens += $open
    }
    Stop-App $a.Proc; $result.M7 = $res
}

Enter-MeasureLock
try {
    if ($Only -contains 'M1') { Measure-M1 }
    if ($Only -contains 'M2') { Measure-M2 }
    if ($Only -contains 'M3') { Measure-M3 }
    if ($Only -contains 'M3idle') { Measure-M3idle }
    if ($Only -contains 'M5') { Measure-M5 }
    if ($Only -contains 'M7') { Measure-M7 }
    if ($Only -contains 'M7cold') { Measure-M7cold }
} finally { Exit-MeasureLock; $result | ConvertTo-Json -Depth 8 | Set-Content $Out -Encoding UTF8 }
$result | ConvertTo-Json -Depth 8
