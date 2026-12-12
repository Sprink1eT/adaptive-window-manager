# 第二轮真机用例批：共用夹具 v1.1 的 cases.json + 原型故障注入。输入会真的移动鼠标，必须持测量锁；
# 本脚本自己取锁（等 30 秒，取不到就让出）、单批限时，结束或异常时只释放自己的锁。
# 用法：.\dock-cases.ps1 -Part 1   （基础用例）  /  -Part 2 （滚轮关闭 + 三种故障注入）
param([Parameter(Mandatory)][ValidateSet(1, 2)][int]$Part)
$ErrorActionPreference = 'Continue'
$env:PYTHONUTF8 = '1'   # 夹具 driver 在中文 Windows 上按 GBK 读子进程输出会崩，强制 UTF-8
$here = Split-Path -Parent $MyInvocation.MyCommand.Path
$exe = Join-Path $here '..\src-tauri\target\release\awm-tauri-spike.exe'
$fx = 'D:\02_工作与项目\窗口管理器-data\spike-fixtures\v1'
$dbg = "$env:LOCALAPPDATA\AdaptiveWM\debug"
$log = "$dbg\tauri-spike.log"
$out = "$dbg\ab\cases-part$Part-$(Get-Date -Format yyyyMMdd-HHmmss).jsonl"
New-Item -ItemType Directory -Force "$dbg\ab" | Out-Null

# 直接用 uv 管理的 Python 3.12，省掉每次 uv run 的 1 秒启动
$pyexe = 'C:\Users\yml52\AppData\Roaming\uv\python\cpython-3.12-windows-x86_64-none\python.exe'
function Py { & $pyexe -X utf8 @args 2>&1 }
# targets.py start 会留下子进程继承管道，PowerShell 会一直等 EOF：重定向到文件再返回
function Fx($cmd) { cmd /c "`"$pyexe`" -X utf8 `"$fx\targets.py`" $cmd > `"$dbg\ab\fixture-$cmd.txt`" 2>&1" }
function Record($case, $result, $evidence) {
    $line = @{ case = $case; result = $result; evidence = $evidence; wall = (Get-Date -Format o) } | ConvertTo-Json -Compress
    Add-Content $out $line -Encoding UTF8
    "{0,-34} {1}  {2}" -f $case, $result, $evidence
}
function Start-Fixture { Fx 'stop'; for ($i = 0; $i -lt 2; $i++) { Fx 'start'; if ($LASTEXITCODE -eq 0) { return }; Fx 'stop' } }
function Start-App($argList) { Stop-App; $joined = ($argList -join ' ') -replace '"', '\"'; $script:app = Start-Process $exe -ArgumentList $joined -PassThru; Start-Sleep -Seconds 3 }
function Stop-App { Get-Process awm-tauri-spike -ErrorAction SilentlyContinue | Stop-Process -Force; Start-Sleep -Milliseconds 300 }
function Run-Case($id) {
    if (Over-Budget) { Record $id 'SKIPPED' '超出单次持锁预算，未执行'; return }
    $r = Py "$fx\driver.py" run $id
    $ok = ($r | Select-String "用例 ${id}: 通过") -ne $null
    Record $id ($(if ($ok) { 'PASS' } else { 'FAIL' })) (($r | Select-String '失败:|FAIL' | ForEach-Object { $_.Line.Trim() }) -join ' | ')
}
function LogSince($n) { Get-Content $log -Encoding UTF8 | Select-Object -Skip $n }

& "$here\dock-lock.ps1" acquire
if ($LASTEXITCODE -ne 0) { Record 'lock' 'SKIPPED' '30 秒内未取得测量锁，本批让出'; exit 1 }
$sw = [Diagnostics.Stopwatch]::StartNew()
# 主管规则：单次持锁 ≤ 2 分钟；这里留余量，超过 100 秒的批次内用例直接跳过
function Over-Budget { $sw.Elapsed.TotalSeconds -gt 100 }
try {
    Start-Fixture
    if ($Part -eq 1) {
        Start-App @('--dock', '--uia-diag')
        $n = (Get-Content $log).Count
        foreach ($c in 'initial-order', 'wheel-accumulate', 'click-d-protected', 'rapid-leave-reenter') { Run-Case $c }
        Run-Case 'close-before-activate'
        $logs = LogSince $n
        Record 'log-activation-after-close' 'INFO' (($logs | Select-String '成员#2' | ForEach-Object { $_.Line }) -join ' | ')
        Copy-Item "$dbg\dock-counters.json" "$dbg\ab\counters-part1.json" -Force
    } else {
        Start-App @('--dock', '--settings', '{"wheel_switch":false}'); Run-Case 'wheel-disabled'
        Start-Fixture
        Start-App @('--dock', '--fault', 'preview-fail'); $n = (Get-Content $log).Count
        Py "$fx\driver.py" hover-capsule | Out-Null; Start-Sleep -Milliseconds 400; Py "$fx\driver.py" hover-row B | Out-Null; Start-Sleep -Milliseconds 900
        $fg = Py "$fx\driver.py" foreground
        Record 'fault-preview-fail' ($(if ((LogSince $n) -match '图标降级') { 'PASS' } else { 'FAIL' })) "前台不变=$($fg -match 'member=A')"
        Start-App @('--dock', '--fault', 'deny=C'); $n = (Get-Content $log).Count
        Py "$fx\driver.py" hover-capsule | Out-Null; Start-Sleep -Milliseconds 400; Py "$fx\driver.py" click-row C | Out-Null; Start-Sleep -Milliseconds 700
        $fg = Py "$fx\driver.py" foreground
        Record 'fault-activation-denied' ($(if (((LogSince $n) -match '拒绝 原因=注入故障') -and ($fg -match 'member=A')) { 'PASS' } else { 'FAIL' })) "前台仍为A=$($fg -match 'member=A')"
        Start-App @('--dock', '--uia-diag', '--fault', 'uia-hang=900'); $n = (Get-Content $log).Count
        Py "$fx\driver.py" hover-capsule | Out-Null; Start-Sleep -Milliseconds 400; Py "$fx\driver.py" hover-row B | Out-Null; Start-Sleep -Milliseconds 1200
        $l = LogSince $n
        Record 'fault-uia-timeout' ($(if ($l -match 'UIA 成员#2.*未知 原因=超时') { 'PASS' } else { 'FAIL' })) (($l | Select-String 'UIA 成员#2' | ForEach-Object { $_.Line }) -join ' | ')
    }
} finally {
    Stop-App
    Fx 'stop'
    & "$here\dock-lock.ps1" release | Out-Null
    "本批持锁约 {0:N0} 秒，结果 $out" -f $sw.Elapsed.TotalSeconds
}
