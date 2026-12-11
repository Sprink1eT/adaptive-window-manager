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
    return @{
        delivered = (@(Get-Content -LiteralPath $fixtureState).Count -gt $before)
        point = $point
        during = [MeasureNative]::ScreenPixel($point.X, $point.Y)
    }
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
    $clickProbe = if ($Click) { Test-Click }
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
    if ($Click) {
        [void][MeasureNative]::DwmFlush()
        $clickProbe.after = [MeasureNative]::ScreenPixel($clickProbe.point.X, $clickProbe.point.Y)
    }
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
        cpu = [double]$end[3]; gpu = $gpu.ToArray(); foreground = $foreground; clickThrough = $clickProbe.delivered
        fixturePixelDuring = $clickProbe.during; fixturePixelAfter = $clickProbe.after
        surface = "$($start[3])x$($start[4])"; log = $script:logPath
    }
}

function Stage-Metrics([string]$Exe, [string]$Mode) {
    $result = [ordered]@{}
    $flags = @('--stage', $Mode)
    [void](Start-Demo $Exe $flags)
    $result.warm = @(1..$(if ($Smoke) { 1 } else { 10 }) | ForEach-Object {
        Write-Host "$Mode 预热样本 $_"
        Exercise $_ -SampleGpu:($_ -le 3) -Click:($_ -eq 1)
    })
    $result.firstFrameMs = Stats @($result.warm | ForEach-Object { $_.firstMs })
    Stop-Demo
    [void](Start-Demo $Exe ($flags + @('--particles', '4000')))
    $result.particles = @(1..$(if ($Smoke) { 1 } else { 3 }) | ForEach-Object {
        Write-Host "$Mode 粒子压力样本 $_"
        Exercise $_ -SampleGpu -Click:($_ -eq 1)
    })
    Stop-Demo
    if (!$Smoke) {
        [void](Start-Demo $Exe ($flags + @('--cold-stage')))
        $result.cold = Exercise 1
        Stop-Demo
    }
    $result
}
