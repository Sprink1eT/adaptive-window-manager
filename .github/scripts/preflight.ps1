# 只测试外壳启动与真实键位注册，不给应用发送全局键盘事件。
$ErrorActionPreference = 'Stop'
if (![Target458]::Isolated() -or $env:AWM_TEST_ROOT -cne $env:LOCALAPPDATA -or
    $env:AWM_TEST_ROOT -cne $env:APPDATA -or
    [IO.Path]::GetDirectoryName($env:AWM_TEST_ROOT) -ine $env:RUNNER_TEMP) { exit 49 }
function Test-Entry([int]$number,[string]$mode,[string]$extra,[bool]$accept) {
    if (![Target458]::Isolated()) { throw 'not_isolated' }
    # 单层引号下 cmd 对 /C 的处理会剥去外层引号。带 & 的路径使用 Windows 外壳或双层引号。
    $base=if ($mode -eq 'absolute') { '适窗 check ' } else { '适窗 & check ! ' }
    $dir = Join-Path $env:AWM_TEST_ROOT ($base + $number)
    $null = [IO.Directory]::CreateDirectory($dir)
    $entry = Join-Path $dir 'SmartTray.cmd'
    [IO.File]::Copy((Join-Path $env:GITHUB_WORKSPACE 'product/app/SmartTray.cmd'), $entry)
    [IO.File]::Copy($env:AWM_TEST_STUB, (Join-Path $dir 'AdaptiveWM.exe'))
    $quoted = '"' + $entry + '"'
    $start = [Diagnostics.ProcessStartInfo]::new()
    $start.WorkingDirectory = $dir
    if ($mode -eq 'shell') {
        $start.UseShellExecute = $true
        $start.FileName = $entry
        $start.WindowStyle = [Diagnostics.ProcessWindowStyle]::Hidden
        $start.Arguments = $extra
    } else {
        $start.UseShellExecute = $false
        $start.CreateNoWindow = $true
        $start.FileName = Join-Path $env:SystemRoot 'System32/cmd.exe'
        $line = switch ($mode) {
            'absolute' { $quoted }
            'explorer' { '"' + $quoted + ' "' }
            'wrapped'  { '"' + $quoted + '"' }
            'name'     { 'SmartTray.cmd' }
            'relative' { '.\SmartTray.cmd' }
            default { throw 'mode' }
        }
        $start.Arguments = '/d /C ' + $line + $extra
    }
    $p = [Diagnostics.Process]::Start($start)
    if ($null -eq $p) { return 2 }
    try {
        if (!$p.WaitForExit(5000)) { $p.Kill($true); $null=$p.WaitForExit(3000); return 3 }
        if ($p.ExitCode -ne [int](!$accept)) { return 4 }
    } finally { $p.Dispose() }
    $marker = Join-Path $dir 'started'
    $timer = [Diagnostics.Stopwatch]::StartNew()
    while ($accept -and ![IO.File]::Exists($marker) -and $timer.ElapsedMilliseconds -lt 3000) {
        [Threading.Thread]::Sleep(20)
    }
    if ([IO.File]::Exists($marker) -ne $accept) { return 5 }
    return 0
}
try {
    $cases = @(
        @('explorer','',$true),@('wrapped','',$true),@('absolute','',$true),
        @('name','',$true),@('relative','',$true),@('shell','',$true),
        @('name',' example',$false),@('name',' ""',$false),@('name',' "" x',$false),
        @('name',' "a & b"',$false),@('relative',' "普通文本"',$false),
        @('shell','example',$false),@('shell','""',$false)
    )
    $bad = 0
    $accepted = 0
    for ($i=0;$i -lt $cases.Count;$i++) {
        $stage=600 + 10*$i
        $item=$cases[$i]
        $errorCode=Test-Entry $i $item[0] $item[1] $item[2]
        if ($errorCode -ne 0) {
            if (!$bad) { $bad=$stage+$errorCode }
            [IO.File]::AppendAllText((Join-Path $env:AWM_TEST_ROOT 'codes'), "$($stage+$errorCode) ")
        }
        if ($item[2]) { $accepted++ }
    }
    $stage=70
    $start = [Diagnostics.ProcessStartInfo]::new($env:AWM_TEST_GROUPS)
    $start.UseShellExecute = $false
    $start.CreateNoWindow = $true
    $start.RedirectStandardOutput = $start.RedirectStandardError = $true
    $proc = [Diagnostics.Process]::Start($start)
    try {
        if (!$proc.WaitForExit(20000)) { $proc.Kill($true); $null=$proc.WaitForExit(3000); exit 71 }
        $result=$proc.StandardOutput.ReadToEnd().Trim()
        if ($proc.ExitCode -ne 0 -or $result -cne 'PASS 5') {
            if ($result -cmatch '\AFAIL ([1-5])\z') { exit (80+[int]$Matches[1]) }
            exit 72
        }
    } finally { $proc.Dispose() }
    if ($bad) { exit $bad }
    $stage=73
    if (@([IO.Directory]::GetFiles($env:AWM_TEST_ROOT,'started',[IO.SearchOption]::AllDirectories)).Count -ne $accepted -or
        @([IO.Directory]::GetFiles($env:AWM_TEST_ROOT,'invalid',[IO.SearchOption]::AllDirectories)).Count -ne 0) { exit 74 }
    if (![Target458]::Isolated()) { exit 75 }
    exit 0
} catch { exit $stage }
