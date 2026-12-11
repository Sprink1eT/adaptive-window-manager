param([string]$Jit, [string]$Aot, [switch]$Smoke)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Windows.Forms,System.Drawing
Add-Type -TypeDefinition (Get-Content -Raw "$PSScriptRoot/MeasureNative.cs.txt")
[void][MeasureNative]::SetThreadDpiAwarenessContext([IntPtr](-4))

$debugDir = Join-Path $env:LOCALAPPDATA 'AdaptiveWM/debug/winui-stage'
New-Item -ItemType Directory -Path $debugDir -Force | Out-Null
$resultPath = Join-Path $debugDir "measure-$(Get-Date -Format 'yyyyMMdd-HHmmss').json"
$oldFocus = [MeasureNative]::GetForegroundWindow()
$oldCursor = [MeasureNative+Point]::new()
[void][MeasureNative]::GetCursorPos([ref]$oldCursor)
$script:app = $null
$script:hostWindow = [IntPtr]::Zero
$fixtureWindow = [IntPtr]::Zero
$fixtureProcess = $null
$fixtureState = "$resultPath.fixture"
$hz = [double][MeasureNative]::RefreshRate()
if ($hz -le 1) { throw '无法读取显示器刷新率' }

function Pump([int]$Milliseconds) {

    Start-Sleep -Milliseconds $Milliseconds
}

function Rows([string]$Event, [string]$Path = $script:logPath) {
    if (Test-Path -LiteralPath $Path) {
        Get-Content -LiteralPath $Path -Encoding UTF8 |
            ForEach-Object { $parts = $_.Split([char]9); if ($parts[1] -eq $Event) { ,$parts } }
    }
}

function Wait-Row([string]$Event, [int]$Count, [int]$Timeout = 12, [string]$Path = $script:logPath) {
    $clock = [Diagnostics.Stopwatch]::StartNew()
    do {
        $rows = @(Rows $Event $Path)
        if ($rows.Count -ge $Count) { return ,$rows[$Count - 1] }
        $script:app.Refresh()
        if ($script:app.HasExited) { throw "Demo 退出 $($script:app.ExitCode) · $script:logPath" }
        Pump 25
    } while ($clock.Elapsed.TotalSeconds -lt $Timeout)
    throw "等待 $Event 第 $Count 条超时 · $Path"
}

function Signal([uint32]$Message, [int]$Value = 0) {
    if (![MeasureNative]::PostMessage($script:hostWindow, $Message, [UIntPtr]::new([uint64]$Value), [IntPtr]::Zero)) {
        throw "消息 $Message 投递失败"
    }
}

function Launch-Process([string]$Executable, [string[]]$Arguments) {
    $info = [Diagnostics.ProcessStartInfo]::new($Executable)
    $info.UseShellExecute = $false
    $info.CreateNoWindow = $true
    $info.WorkingDirectory = Split-Path -Parent $Executable
    foreach ($arg in $Arguments) { $info.ArgumentList.Add($arg) }
    [Diagnostics.Process]::Start($info)
}

function Start-Demo([string]$Exe, [string[]]$Flags = @()) {
    $argsForDemo = @('--fixture-pid', "$($fixtureProcess.Id)") + $Flags
    $start = [Diagnostics.Stopwatch]::GetTimestamp()
    $script:app = Launch-Process (Resolve-Path -LiteralPath $Exe).Path $argsForDemo
    $script:logPath = Join-Path $debugDir "run-$($script:app.Id).tsv"
    $tray = Wait-Row tray 1
    $script:hostWindow = [IntPtr]::new([long]$tray[2])
    [void](Wait-Row ready 1)
    return (Elapsed $start $tray[0])
}

function Stop-Demo {
    if (!$script:app) { return }
    try {
        if (!$script:app.HasExited -and $script:hostWindow -ne [IntPtr]::Zero) { Signal 0x8003 }
        if (!$script:app.WaitForExit(5000)) { throw '退出超时' }
        if ($script:app.ExitCode -ne 0) { throw "退出码 $($script:app.ExitCode)" }
    } finally {
        if (!$script:app.HasExited) { Stop-Process -Id $script:app.Id }
        $script:app.Dispose()
        $script:app = $null
        $script:hostWindow = [IntPtr]::Zero
    }
}

function Elapsed([long]$Start, [long]$End) {
    [Math]::Round(($End - $Start) * 1000.0 / [Diagnostics.Stopwatch]::Frequency, 4)
}

function Visible-Rect([IntPtr]$Window) {
    $rect = [MeasureNative+Rect]::new()
    if ([MeasureNative]::DwmGetWindowAttribute($Window, 9, [ref]$rect, 16) -ne 0) { throw 'DWM 可见边框查询失败' }
    $rect
}

function Focus-Fixture {
    for ($attempt = 0; $attempt -lt 5; $attempt++) {
        if ([MeasureNative]::GetForegroundWindow() -eq $fixtureWindow) { return }
        [void][MeasureNative]::Focus($fixtureWindow)
        Pump 40
    }
    # 前台策略拒绝时，只点击属于隔离靶的可见位置。
    $rect = Visible-Rect $fixtureWindow
    $point = [MeasureNative+Point]::new()
    $point.X = $rect.Left + 50
    $point.Y = $rect.Top + 60
    if ([MeasureNative]::WindowFromPoint($point) -eq $fixtureWindow) {
        [void][MeasureNative]::SetCursorPos($point.X, $point.Y)
        [MeasureNative]::Click()
        Pump 80
    }
    if ([MeasureNative]::GetForegroundWindow() -ne $fixtureWindow) { throw '隔离靶未获得前台，停止发送键盘输入' }
}

function Percentile([double[]]$Values, [double]$P) {
    $sorted = @($Values | Sort-Object)
    if (!$sorted.Count) { return $null }
    $index = [Math]::Max(0, [int][Math]::Ceiling($sorted.Count * $P) - 1)
    [Math]::Round($sorted[$index], 4)
}

function Stats([double[]]$Values) {
    @{ p50 = Percentile $Values .50; p95 = Percentile $Values .95; p99 = Percentile $Values .99 }
}

function Read-Tree {
    $rows = @(Get-CimInstance Win32_PerfRawData_PerfProc_Process)
    $queue = [Collections.Generic.Queue[uint32]]::new()
    $seen = [Collections.Generic.HashSet[uint32]]::new()
    $queue.Enqueue($script:app.Id)
    while ($queue.Count) {
        $id = $queue.Dequeue()
        if (!$seen.Add($id)) { continue }
        $rows | Where-Object CreatingProcessID -EQ $id | ForEach-Object { $queue.Enqueue($_.IDProcess) }
        $rows | Where-Object IDProcess -EQ $id
    }
}

function Memory {
    $details = @(Read-Tree | ForEach-Object {
        @{ pid = $_.IDProcess; name = $_.Name; privateWorkingSetBytes = $_.WorkingSetPrivate }
    })
    if (!$details.Count) { throw '私有工作集计数器没有返回主进程' }
    @{ bytes = ($details | ForEach-Object { $_.privateWorkingSetBytes } | Measure-Object -Sum).Sum; processes = $details }
}

function Gpu-Sample([uint32[]]$Ids) {
    $filters = ($Ids | ForEach-Object { "Name LIKE 'pid_$($_)_%'" }) -join ' OR '
    try {
        $samples = @(Get-CimInstance Win32_PerfFormattedData_GPUPerformanceCounters_GPUEngine -Filter $filters)
        if ($samples.Count) { ($samples | Measure-Object UtilizationPercentage -Sum).Sum }
    } catch { Write-Warning "GPU 计数器不可用 · $_" }
}

function Test-Click {
    $r = Visible-Rect $fixtureWindow
    $point = [MeasureNative+Point]::new()
    $point.X = $r.Left + 140
    $point.Y = $r.Top + 180
    $before = @(Get-Content -LiteralPath $fixtureState).Count
    [void][MeasureNative]::SetCursorPos($point.X, $point.Y)
    if ([MeasureNative]::WindowFromPoint($point) -eq $fixtureWindow) { [MeasureNative]::Click() }
    Pump 60
    return (@(Get-Content -LiteralPath $fixtureState).Count -gt $before)
}

function Exercise([int]$Index, [switch]$SampleGpu, [switch]$Click) {
    Focus-Fixture
    $before = Visible-Rect $fixtureWindow
    [MeasureNative]::Hotkey(0x78)
    $move = Wait-Row arrange $Index
    if ($move[6] -ne 'ok' -or $move[2] -ne $fixtureWindow.ToInt64() -or
        (Visible-Rect $fixtureWindow).ToString() -ne $move[5]) { throw "隔离靶排布失败 · $move" }
    $first = Wait-Row stage-first $Index
    $start = Wait-Row stage-start $Index
    $foreground = [MeasureNative]::GetForegroundWindow() -eq $fixtureWindow
    $passedClick = if ($Click) { Test-Click }
    $gpu = [Collections.Generic.List[double]]::new()
    if ($SampleGpu) {
        $ids = @(Read-Tree | ForEach-Object IDProcess)
        for ($i = 0; $i -lt 5; $i++) {
            if (@(Rows stage-end).Count -ge $Index) { break }
            $pct = Gpu-Sample $ids
            if ($null -ne $pct) { $gpu.Add($pct) }
            Pump 750
        }
    }
    $end = Wait-Row stage-end $Index
    if ($end[2] -ne 'True' -or [MeasureNative]::IsWindowVisible([IntPtr]::new([long]$first[3]))) {
        throw "舞台未正常结束 · $end"
    }
    $foreground = $foreground -and $end[5] -eq $fixtureWindow.ToInt64()
    Focus-Fixture
    [MeasureNative]::Hotkey(0x79)
    $undo = Wait-Row undo $Index
    if ($undo[6] -ne 'ok' -or (Visible-Rect $fixtureWindow).ToString() -ne $before.ToString()) {
        throw "隔离靶撤销失败 · $undo"
    }
    $allGaps = [double[]]$end[4].Split(',')
    $frames = @($allGaps | Where-Object { $_ -le 250 })
    $frameCount = $allGaps.Count + 1
    @{
        firstMs = Elapsed $first[2] $first[0]; moveMs = Elapsed $move[8] $move[9]
        frame = Stats $frames; frames = $frameCount
        fps = $frameCount / ((Elapsed $start[0] $end[0]) / 1000)
        dropped = @($frames | Where-Object { $_ -gt 1500 / $hz }).Count
        idleGaps = $allGaps.Count - $frames.Count
        over60FpsBudget = @($frames | Where-Object { $_ -gt 25 }).Count
        cpu = [double]$end[3]; gpu = $gpu.ToArray(); foreground = $foreground; clickThrough = $passedClick
        surface = "$($start[3])x$($start[4])"; log = $script:logPath
    }
}

function Capture-Settings([IntPtr]$Settings, [string]$Material) {
    if ([MeasureNative]::GetForegroundWindow() -ne $Settings) { throw '设置窗口未在前台' }
    $r = Visible-Rect $Settings
    $bitmap = [Drawing.Bitmap]::new($r.Right - $r.Left, $r.Bottom - $r.Top)
    $image = [Drawing.Graphics]::FromImage($bitmap)
    try {
        $image.CopyFromScreen($r.Left, $r.Top, 0, 0, $bitmap.Size)
        $bitmap.Save((Join-Path $debugDir "$Material-$($script:app.Id).png"))
    } finally { $image.Dispose(); $bitmap.Dispose() }
}

function Drag-Settings([IntPtr]$Settings) {
    $r = Visible-Rect $Settings
    $x = $r.Left + 105
    $y = $r.Top + 20
    [void][MeasureNative]::SetCursorPos($x, $y)
    if ([MeasureNative]::GetForegroundWindow() -ne $Settings) { throw '设置失去前台，停止鼠标输入' }
    [MeasureNative]::MouseButton($true)
    $deltas = try {
        1..24 | ForEach-Object {
            $tick = [Diagnostics.Stopwatch]::GetTimestamp()
            [void][MeasureNative]::SetCursorPos($x + $_ * 3, $y + $_)
            [void][MeasureNative]::DwmFlush()
            Elapsed $tick ([Diagnostics.Stopwatch]::GetTimestamp())
        }
    } finally { [MeasureNative]::MouseButton($false) }
    Pump 200
    $moved = (Visible-Rect $Settings).Left - $r.Left
    [void][MeasureNative]::SetWindowPos($Settings, [IntPtr]::Zero, $r.Left, $r.Top, 0, 0, 0x15)
    @{ movementPx = $moved; compositionFlushMs = Stats $deltas }
}

function Settings-Metrics {
    Focus-Fixture
    [void][MeasureNative]::AllowSetForegroundWindow($script:app.Id)
    Signal 0x8002
    $first = Wait-Row settings-first 1
    $window = [IntPtr]::new([long]$first[3])
    [void][MeasureNative]::SetWindowPos($window, [IntPtr]::Zero, 350, 215, 0, 0, 0x15)
    [void][MeasureNative]::Focus($window)
    Pump 1200
    $mica = $null; $acrylic = $null
    try {
        Capture-Settings $window 'mica'
        $mica = Drag-Settings $window
        Signal 0x8002 2
        [void](Wait-Row material 2)
        Pump 1200
        Capture-Settings $window 'acrylic'
        $acrylic = Drag-Settings $window
    } catch { Write-Warning "材质测试不完整 · $_" }
    $opened = Memory
    Signal 0x8004
    [void](Wait-Row settings-closed 1)
    Pump 60
    if ([MeasureNative]::IsWindow($window)) { throw '第一次关闭后 HWND 仍存在' }
    Pump $(if ($Smoke) { 100 } else { 9940 })
    $closed = Memory
    Focus-Fixture
    [void][MeasureNative]::AllowSetForegroundWindow($script:app.Id)
    Signal 0x8002
    $second = Wait-Row settings-first 2
    Signal 0x8004
    [void](Wait-Row settings-closed 2)
    @{
        firstMs = Elapsed $first[2] $first[0]; secondMs = Elapsed $second[2] $second[0]
        openMemory = $opened; closedMemory = $closed; mica = $mica; acrylic = $acrylic
        pid = $script:app.Id; log = $script:logPath
    }
}

function Split-Panel([int]$Index) {
    Focus-Fixture
    [void][MeasureNative]::AllowSetForegroundWindow($script:app.Id)
    Signal 0x8002
    $child = Wait-Row settings-child $Index
    $path = Join-Path $debugDir "run-$($child[2]).tsv"
    $first = Wait-Row settings-first 1 -Path $path
    @{ pid = [int]$child[2]; first = $first; window = [IntPtr]::new([long]$first[3]); log = $path }
}

function Close-SplitPanel($Panel, [int]$Index) {
    if (![MeasureNative]::PostMessage($Panel.window, 0x10, [UIntPtr]::Zero, [IntPtr]::Zero)) {
        throw '关闭设置子进程的窗口失败'
    }
    [void](Wait-Row settings-closed 1 -Path $Panel.log)
    $exit = Wait-Row settings-child-exit $Index
    if ($exit[3] -ne '0' -or [MeasureNative]::IsWindow($Panel.window)) {
        throw "设置子进程退出失败 · $exit"
    }
}

function Split-SettingsMetrics {
    $before = Memory
    $first = Split-Panel 1
    Pump 1200
    $opened = Memory
    Close-SplitPanel $first 1
    Pump $(if ($Smoke) { 100 } else { 10000 })
    $closed = Memory
    $second = Split-Panel 2
    Close-SplitPanel $second 2
    @{
        firstMs = Elapsed $first.first[2] $first.first[0]; secondMs = Elapsed $second.first[2] $second.first[0]
        beforeMemory = $before; openMemory = $opened; closedMemory = $closed; pid = $script:app.Id
        children = @($first.pid, $second.pid); log = $script:logPath
    }
}

function Startup-Metrics([string]$Exe) {
    $runs = 1..$(if ($Smoke) { 1 } else { 5 }) | ForEach-Object {
        Write-Host "启动样本 $_ · $Exe"
        Start-Demo $Exe
        if ($_ -eq 1) {
            Pump $(if ($Smoke) { 100 } else { 30000 })
            $script:idle = Memory
        }
        Stop-Demo
    }
    $dir = Split-Path -Parent (Resolve-Path -LiteralPath $Exe)
    $files = @(Get-ChildItem -LiteralPath $dir -File -Recurse)
    @{
        startMs = @($runs); startMedianMs = Percentile $runs .5; idle = $script:idle
        packageBytes = ($files | Where-Object Extension -NE '.pdb' | Measure-Object Length -Sum).Sum
        publishDirectoryBytes = ($files | Measure-Object Length -Sum).Sum
    }
}

$result = [ordered]@{ smoke = [bool]$Smoke; refreshHz = $hz; windows = [Environment]::OSVersion.Version.ToString() }
try {
    $fixtureArgs = @('-NoProfile', '-Sta', '-File', "$PSScriptRoot/Fixture.ps1", '-StateFile', $fixtureState)
    $fixtureProcess = Launch-Process (Get-Command pwsh).Source $fixtureArgs
    $deadline = [DateTime]::UtcNow.AddSeconds(10)
    while (!(Test-Path -LiteralPath $fixtureState)) {
        if ($fixtureProcess.HasExited -or [DateTime]::UtcNow -gt $deadline) { throw '隔离靶启动失败' }
        Pump 25
    }
    $fixtureWindow = [IntPtr]::new([long](Get-Content -LiteralPath $fixtureState -TotalCount 1))
    $result.jit = Startup-Metrics $Jit
    $result | ConvertTo-Json -Depth 12 | Set-Content -LiteralPath $resultPath
    [void](Start-Demo $Jit)
    $result.warm = @(1..$(if ($Smoke) { 1 } else { 10 }) | ForEach-Object {
        Write-Host "预热排布样本 $_"
        Exercise $_ -SampleGpu:($_ -le 3) -Click:($_ -eq 1)
    })
    $result.firstFrameMs = Stats @($result.warm | ForEach-Object { $_.firstMs })
    $result.moveMs = Stats @($result.warm | ForEach-Object { $_.moveMs })
    $result.settings = Settings-Metrics
    Stop-Demo
    [void](Start-Demo $Jit @('--split-settings'))
    $result.splitSettings = Split-SettingsMetrics
    Stop-Demo
    if (!$Smoke) {
        [void](Start-Demo $Jit @('--particles', '4000'))
        $result.particles = @(1..3 | ForEach-Object { Write-Host "粒子压力样本 $_"; Exercise $_ -SampleGpu })
        Stop-Demo
        [void](Start-Demo $Jit @('--cold-stage'))
        $result.cold = Exercise 1
        Stop-Demo
        if (Test-Path -LiteralPath $Aot) { $result.aot = Startup-Metrics $Aot }
    }
} finally {
    try { Stop-Demo } finally {
        if ($fixtureProcess) {
            if ($fixtureWindow -ne [IntPtr]::Zero) {
                [void][MeasureNative]::PostMessage($fixtureWindow, 0x10, [UIntPtr]::Zero, [IntPtr]::Zero)
            }
            if (!$fixtureProcess.WaitForExit(2000)) { Stop-Process -Id $fixtureProcess.Id }
            $fixtureProcess.Dispose()
        }
        if (Test-Path -LiteralPath $fixtureState) { Remove-Item -LiteralPath $fixtureState }
        if ($oldFocus -ne [IntPtr]::Zero -and [MeasureNative]::IsWindow($oldFocus)) {
            [void][MeasureNative]::Focus($oldFocus)
        }
        [void][MeasureNative]::SetCursorPos($oldCursor.X, $oldCursor.Y)
        $result | ConvertTo-Json -Depth 12 | Set-Content -LiteralPath $resultPath
        Write-Output $resultPath
    }
}
