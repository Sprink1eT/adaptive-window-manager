# 加赛真机批：分组旁吸附（夹具 v1.3）。自带测量锁（单批 ≤ 2 分钟），结束先 targets.py stop 再释放锁。
# 只启停本脚本自己拉起的原型进程；只操作夹具窗口。用法：.\dock-anchor.ps1
$ErrorActionPreference = 'Continue'
$env:PYTHONUTF8 = '1'
$here = Split-Path -Parent $MyInvocation.MyCommand.Path
$exe = Join-Path $here '..\src-tauri\target\release\awm-tauri-spike.exe'
$fx = 'D:\02_工作与项目\窗口管理器-data\spike-fixtures\v1'
$dbg = "$env:LOCALAPPDATA\AdaptiveWM\debug"
$rectsFile = Join-Path $dbg 'dock-rects.json'
$out = Join-Path $dbg ("ab\anchor-" + (Get-Date -Format 'yyyyMMdd-HHmmss') + '.jsonl')
New-Item -ItemType Directory -Force (Join-Path $dbg 'ab') | Out-Null
$pyexe = 'C:\Users\yml52\AppData\Roaming\uv\python\cpython-3.12-windows-x86_64-none\python.exe'
function Py($script, $cmdArgs) { & $pyexe -X utf8 (Join-Path $fx $script) @cmdArgs 2>&1 }
function Fx($cmd) { cmd /c "`"$pyexe`" -X utf8 `"$fx\targets.py`" $cmd > `"$dbg\ab\fixture-$cmd.txt`" 2>&1" }
function Record($step, $result, $evidence) {
    $line = @{ step = $step; result = $result; evidence = $evidence; wall = (Get-Date -Format o) } | ConvertTo-Json -Compress
    Add-Content $out $line -Encoding UTF8
    Write-Host ("STEP {0,-28} {1,-6} {2}" -f $step, $result, $evidence)
}
$script:app = $null
function Start-App($argList) {
    Stop-App
    $script:app = Start-Process $exe -ArgumentList $argList -PassThru
    Start-Sleep -Seconds 3
}
function Stop-App {
    if ($script:app -and -not $script:app.HasExited) { Stop-Process -Id $script:app.Id -Force -ErrorAction SilentlyContinue }
    $script:app = $null
    Start-Sleep -Milliseconds 300
}
function DockRects {
    $r = Py 'driver.py' @('dock-rects')
    $text = ($r | ForEach-Object { "$_" }) -join "`n"
    Record 'dock-rects' 'INFO' ($text -replace "`r?`n", ' ')
    return $text
}
function ReadCapsule {
    try {
        $j = Get-Content $rectsFile -Raw -Encoding UTF8 | ConvertFrom-Json
        return @([int]$j.capsule[0], [int]$j.capsule[1], [int]$j.capsule[2], [int]$j.capsule[3])
    } catch { return $null }
}
# 夹具窗的可见边框与 SetWindowPos 矩形可能差几个像素（阴影/边框），期望用容差带而非等值
function CapsuleNear($left, $top) {
    $c = ReadCapsule
    return ($c -ne $null -and [Math]::Abs($c[0] - $left) -le 16 -and [Math]::Abs($c[1] - $top) -le 16)
}
function WaitCapsule($left, $top, $ms) {
    $sw = [Diagnostics.Stopwatch]::StartNew()
    while ($sw.ElapsedMilliseconds -lt $ms) {
        if (CapsuleNear $left $top) { return $true }
        Start-Sleep -Milliseconds 10
    }
    return $false
}

& "$here\dock-lock.ps1" acquire
if ($LASTEXITCODE -ne 0) { Record 'lock' 'SKIPPED' '30 秒内未取得测量锁，本批让出'; exit 1 }
$sw = [Diagnostics.Stopwatch]::StartNew()
try {
    Fx 'stop'; Fx 'start'
    if ($LASTEXITCODE -ne 0) { Fx 'stop'; Fx 'start' }

    # 1) 分组旁模式：stack 600 300 900 600 -> 胶囊在目标右外（右缘 1500 + 间隔 8）
    # --settings 的 JSON 必须整串传：数组参数会被 Start-Process 拆坏引号（实测教训）
    Start-App '--dock --settings "{\"dock_anchor\":\"group\"}"'
    Py 'driver.py' @('stack', '600', '300', '900', '600') | Out-Null
    $ok1 = WaitCapsule 1508 568 3000
    $r1 = DockRects
    Record 'stack-right' ($(if ($ok1) { 'PASS' } else { 'FAIL' })) "capsuleNear1508,568=$ok1"

    # click-row B 切换（expect-foreground B），wheel -120 切到下一个（C）
    # 先 hover 展开：收起态实际窗口只有胶囊，面板坐标点位在窗口外（与原有夹具用例同口径）
    Py 'driver.py' @('hover-capsule') | Out-Null
    Start-Sleep -Milliseconds 500
    Py 'driver.py' @('click-row', 'B') | Out-Null
    $fgB = Py 'driver.py' @('expect-foreground', 'B')
    $codeB = $LASTEXITCODE
    Record 'click-row-B' ($(if ($codeB -eq 0) { 'PASS' } else { 'FAIL' })) "expectB-exit=$codeB"
    Py 'driver.py' @('wheel', '-120') | Out-Null
    $fgC = Py 'driver.py' @('expect-foreground', 'C')
    $codeC = $LASTEXITCODE
    Record 'wheel-next' ($(if ($codeC -eq 0) { 'PASS' } else { 'FAIL' })) "expectC-exit=$codeC"

    # 2) stack 1500 300 900 600 -> 右侧放不下（2408+208>2560），翻左侧
    Py 'driver.py' @('stack', '1500', '300', '900', '600') | Out-Null
    $ok2 = WaitCapsule 1452 568 3000
    $r2 = DockRects
    Record 'stack-flip-left' ($(if ($ok2) { 'PASS' } else { 'FAIL' })) "capsuleNear1452,568=$ok2"

    # 3) maximize -> 退回屏幕边缘；restore -> 回左侧
    Py 'driver.py' @('maximize') | Out-Null
    # 工作区高度随任务栏状态变（1392/1440），只认胶囊左缘贴到屏幕边缘位 2520
    $ok3 = $false
    $sw3 = [Diagnostics.Stopwatch]::StartNew()
    while ($sw3.ElapsedMilliseconds -lt 3000) {
        $c3 = ReadCapsule
        if ($c3 -ne $null -and $c3[0] -eq 2520) { $ok3 = $true; break }
        Start-Sleep -Milliseconds 10
    }
    $r3 = DockRects
    Record 'maximize-edge' ($(if ($ok3 -and $r3 -match '2520') { 'PASS' } else { 'FAIL' })) "capsule-left=2520=$ok3"
    Py 'driver.py' @('restore') | Out-Null
    $ok4 = WaitCapsule 1452 568 3000
    $r4 = DockRects
    Record 'restore-left' ($(if ($ok4) { 'PASS' } else { 'FAIL' })) "capsule@1452,568=$ok4"

    # 重启保留：不带 --settings 重启，吸附位置应仍是分组旁
    Stop-App
    Start-App @('--dock')
    $ok5 = WaitCapsule 1452 568 3000
    Record 'restart-anchor-kept' ($(if ($ok5) { 'PASS' } else { 'FAIL' })) "capsule@1452,568=$ok5 （枚举值读 dock-anchor.json）"

    # 4) 跟随延迟：stack 命令返回后到 dock-rects.json 更新为新位置，10 次（600↔700 交替）
    $times = @()
    Py 'driver.py' @('stack', '600', '300', '900', '600') | Out-Null
    [void](WaitCapsule 1508 568 3000)
    for ($i = 0; $i -lt 10; $i++) {
        if ($i % 2 -eq 0) { $tgt = @('700', '400'); $expL = 1608; $expT = 668 } else { $tgt = @('600', '300'); $expL = 1508; $expT = 568 }
        $before = ReadCapsule
        Py 'driver.py' @('stack', $tgt[0], $tgt[1], '900', '600') | Out-Null
        # 任务书字面口径：从命令返回起算；返回时若已更新，记为约 0 并标注
        $already = $false
        $now0 = ReadCapsule
        if ($now0 -ne $null -and (CapsuleNear $expL $expT) -and (($before -join ',') -ne ($now0 -join ','))) { $already = $true }
        $t0 = [Diagnostics.Stopwatch]::StartNew()
        $seen = $already
        while (-not $seen -and $t0.ElapsedMilliseconds -lt 3000) {
            $now = ReadCapsule
            if ($now -ne $null -and (CapsuleNear $expL $expT) -and (($before -join ',') -ne ($now -join ','))) { $seen = $true; break }
            Start-Sleep -Milliseconds 2
        }
        $ms = $t0.Elapsed.TotalMilliseconds
        $times += $ms
        Record "follow-$i" ($(if ($seen) { 'PASS' } else { 'FAIL' })) ("{0:N1} ms alreadyBeforeReturn={1} -> capsuleNear{2},{3}" -f $ms, $already, $expL, $expT)
        Start-Sleep -Milliseconds 200
    }
    $sorted = $times | Sort-Object
    $median = ($sorted[4] + $sorted[5]) / 2
    Record 'follow-summary' 'INFO' ("median={0:N1}ms max={1:N1}ms all=[{2}]" -f $median, $sorted[-1], (($times | ForEach-Object { "{0:N1}" -f $_ }) -join ','))
    "FOLLOW_MEDIAN_MS={0:N1} FOLLOW_MAX_MS={1:N1}" -f $median, $sorted[-1]
} finally {
    Stop-App
    Fx 'stop'
    & "$here\dock-lock.ps1" release | Out-Null
    "本批持锁约 {0:N0} 秒，结果 {1}" -f $sw.Elapsed.TotalSeconds, $out
}
