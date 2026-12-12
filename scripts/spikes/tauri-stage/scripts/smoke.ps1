# 冒烟：启动 → 靶窗口 → 发 F11 → 看日志/指标 → F12 撤销
. "$PSScriptRoot\common.ps1"
$exe = "$PSScriptRoot\..\src-tauri\target\release\awm-tauri-spike.exe"
$m = "$env:TEMP\awm-smoke.jsonl"; Remove-Item $m -ErrorAction SilentlyContinue
$app = Start-Process $exe -ArgumentList '--metrics', $m -PassThru
Start-Sleep 4
$t = Start-Target; Start-Sleep 1
$ok = Set-TargetForeground $t; "foreground ok: $ok hwnd=$($t.Hwnd) rect0: $(Get-VisibleRect $t.Hwnd)"; if (-not $ok) { Stop-Process $t.Proc -Force; Stop-App $app; throw "靶窗口没拿到前台，中止（避免动到别的窗口）" }
[Win]::Chord($VK.Arrange); Start-Sleep 1
"after F11: $(Get-VisibleRect $t.Hwnd) fg-same: $([Win]::GetForegroundWindow() -eq $t.Hwnd)"
Start-Sleep 7
[Win]::Chord($VK.Undo); Start-Sleep 1
"after F12: $(Get-VisibleRect $t.Hwnd)"
Get-Content $m | ForEach-Object { if ($_.Length -gt 300) { $_.Substring(0,300) } else { $_ } }
Stop-Process $t.Proc -Force; Stop-App $app

