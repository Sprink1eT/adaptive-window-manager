# 舞台层鼠标穿透 / 不抢焦点实测（只点测量脚本自己的靶窗口）。需持有测量锁。
# 步骤：F11 → 动画中途取前台 hwnd、枚举本进程可见窗口（确认舞台层在显示且带 WS_EX_TRANSPARENT）
#       → WindowFromPoint 在靶窗口中心取点 → SendInput 真实点击 → 读靶窗口的点击记录 → 动画结束后再核对前台。
param([string]$Out = (Join-Path $env:TEMP 'awm-clickthrough.json'), [string]$Renderer = 'canvas')
. (Join-Path $PSScriptRoot 'common.ps1')
$exe = Join-Path $PSScriptRoot '..\src-tauri\target\release\awm-tauri-spike.exe'
$clickLog = Join-Path $env:TEMP 'awm-click.log'; Remove-Item $clickLog -ErrorAction SilentlyContinue
$env:AWM_CLICK_LOG = $clickLog
Enter-MeasureLock
$app = $null; $t = $null
try {
    $app = Start-Process $exe -ArgumentList '--renderer', $Renderer -PassThru; Start-Sleep 5
    $t = Start-Target; Start-Sleep 1
    if (-not (Set-TargetForeground $t)) { throw '靶窗口没拿到前台，中止' }
    $fgBefore = [Win]::GetForegroundWindow()
    [Win]::Chord($VK.Arrange); Start-Sleep -Milliseconds 2000
    $fgDuring = [Win]::GetForegroundWindow()
    $wins = [Win]::VisibleWindowsOf([uint32]$app.Id)
    $vr = New-Object Win+RECT; [Win]::GetWindowRect($t.Hwnd, [ref]$vr) | Out-Null
    $cx = [int](($vr.L + $vr.R) / 2); $cy = [int](($vr.T + $vr.B) / 2)
    $hit = [Win]::RootAt($cx, $cy)
    [Win]::SetCursorPos($cx, $cy) | Out-Null; Start-Sleep -Milliseconds 100
    [Win]::Click(); Start-Sleep -Milliseconds 500
    $clicks = if (Test-Path $clickLog) { @(Get-Content $clickLog | ForEach-Object { "$_" }) } else { @() }
    Start-Sleep 5
    $fgAfter = [Win]::GetForegroundWindow()
    [Win]::Chord($VK.Undo); Start-Sleep -Milliseconds 300
    $res = [ordered]@{ target_hwnd = $t.Hwnd.ToInt64(); point = "$cx,$cy"; stage_windows_visible_during = $wins
        window_from_point_hwnd = $hit.ToInt64(); hit_is_target = ($hit -eq $t.Hwnd)
        fg_before = $fgBefore.ToInt64(); fg_during = $fgDuring.ToInt64(); fg_after = $fgAfter.ToInt64()
        fg_unchanged = (($fgBefore -eq $fgDuring) -and ($fgDuring -eq $fgAfter)); target_clicks = $clicks }
    $res | ConvertTo-Json -Depth 4 | Set-Content $Out -Encoding UTF8; $res | ConvertTo-Json -Depth 4
} finally {
    if ($t) { Stop-Process $t.Proc -Force -ErrorAction SilentlyContinue }
    if ($app) { Stop-App $app }
    Exit-MeasureLock
}
