$ErrorActionPreference = 'Stop'

# 只读确认 #240 所需的真实交互桌面、同会话任务栏与 WebView2。
function Test-HostedDesktop {
    if ($env:RUNNER_ENVIRONMENT -cne 'github-hosted' -or $env:GITHUB_EVENT_NAME -cne 'push' -or
        $env:GITHUB_REPOSITORY -cne 'Sprink1eT/adaptive-window-manager' -or
        $env:GITHUB_SHA -cnotmatch '^[0-9a-f]{40}$' -or
        $env:GITHUB_REF -cne "refs/heads/test/227-exit-vm/$env:GITHUB_SHA" -or
        -not [Environment]::UserInteractive) { return $false }
    $session = [Diagnostics.Process]::GetCurrentProcess().SessionId
    if ($session -eq 0 -or -not (Get-Process explorer -ErrorAction SilentlyContinue | Where-Object SessionId -eq $session)) { return $false }
    Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
using System.Text;
public static class Exit227Desktop {
    [DllImport("user32.dll")] public static extern IntPtr OpenInputDesktop(uint flags, bool inherit, uint access);
    [DllImport("user32.dll")] public static extern bool CloseDesktop(IntPtr desk);
    [DllImport("user32.dll")] public static extern IntPtr GetProcessWindowStation();
    [DllImport("user32.dll")] public static extern IntPtr GetThreadDesktop(uint tid);
    [DllImport("kernel32.dll")] public static extern uint GetCurrentThreadId();
    [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern IntPtr FindWindow(string cls, string title);
    [DllImport("user32.dll", CharSet=CharSet.Unicode)] private static extern bool GetUserObjectInformation(
        IntPtr item, int index, StringBuilder name, int bytes, out uint length);
    public static string Name(IntPtr item) {
        var name = new StringBuilder(128);
        uint length;
        return GetUserObjectInformation(item, 2, name, 256, out length) ? name.ToString() : "";
    }
}
'@
    $desktop = [Exit227Desktop]::OpenInputDesktop(0, $false, 1)
    if ($desktop -eq [IntPtr]::Zero) { return $false }
    try {
        $thread = [Exit227Desktop]::GetThreadDesktop([Exit227Desktop]::GetCurrentThreadId())
        return [Exit227Desktop]::Name([Exit227Desktop]::GetProcessWindowStation()) -ceq 'WinSta0' -and
            [Exit227Desktop]::Name($thread) -ceq 'Default' -and [Exit227Desktop]::Name($desktop) -ceq 'Default' -and
            [Exit227Desktop]::FindWindow('Shell_TrayWnd', $null) -ne [IntPtr]::Zero -and
            (Test-Path -Path "${env:ProgramFiles(x86)}\Microsoft\EdgeWebView\Application\*\msedgewebview2.exe")
    } finally {
        $null = [Exit227Desktop]::CloseDesktop($desktop)
    }
}

# 重新构造公开回执。忽略所有原始输出、私有管道数据、标题和身份。
function Read-Receipt([string] $output, [string] $mode) {
    $matches227 = @([regex]::Matches($output, '(?m)AWM227_RESULT (\{[^\r\n{}]+\})\s*$'))
    if ($matches227.Count -ne 1 -or $output -notmatch '(?m)^running 1 test\s*$') { throw 'exact_receipt' }
    $row = ConvertFrom-Json -AsHashtable -InputObject $matches227[0].Groups[1].Value
    if ($row.mode -cne $mode) { throw 'mode' }
    if ($row.shell_icon -cnotin @('verified', 'unverified')) { throw 'shell_evidence' }
    if ($mode -ceq 'normal') {
        if ($row.deadline_ms -isnot [long] -and $row.deadline_ms -isnot [int]) { throw 'deadline_type' }
        if ($row.repeated_quit_ms -isnot [long] -and $row.repeated_quit_ms -isnot [int]) { throw 'repeat_type' }
        if ($row.repeated_quit_ms -lt 2000 -or $row.repeated_quit_ms -ge 5000 -or
            $row.deadline_ms -ge ($row.repeated_quit_ms + 5000)) { throw 'repeat_timing' }
        if ($row.deadline_ms -lt 5000 -or $row.deadline_ms -gt 6800 -or
            $row.fit_calls -ne 1 -or $row.restore_calls -ne 1 -or $row.new_calls_after_exit -ne 0) { throw 'window_boundary' }
        foreach ($key in @('late_event_reached_sink', 'late_observation_gate_rejected', 'late_window_unchanged', 'frames_and_show_cmd', 'fixture_tray_detached', 'observer_thread_exited', 'target_process_exited')) {
            if ($row[$key] -isnot [bool] -or -not $row[$key]) { throw 'normal_evidence' }
        }
        return [ordered]@{
            deadline_ms = [int] $row.deadline_ms
            repeated_quit_ms = [int] $row.repeated_quit_ms
            fit_calls = 1
            restore_calls = 1
            new_calls_after_exit = 0
            late_event_reached_sink = $true
            late_observation_gate_rejected = $true
            late_window_unchanged = $true
            frames_and_show_cmd = $true
            fixture_tray_detached = $true
            shell_icon = $row.shell_icon
            observer_thread_exited = $true
            target_process_exited = $true
            test_process_exited = $true
        }
    }
    if ($row.startup_hotkey_count -ne 1) { throw 'startup_hotkey_count' }
    foreach ($key in @('hotkey_thread_exited', 'hotkey_available', 'fixture_tray_detached')) {
        if ($row[$key] -isnot [bool] -or -not $row[$key]) { throw 'demo_evidence' }
    }
    return [ordered]@{
        startup_hotkey_count = 1
        hotkey_thread_exited = $true
        hotkey_available = $true
        fixture_tray_detached = $true
        shell_icon = $row.shell_icon
        test_process_exited = $true
    }
}

function Time-Left([Diagnostics.Stopwatch] $clock) {
    return [Math]::Max(0, [int] (120000 - [Math]::Ceiling($clock.Elapsed.TotalMilliseconds)))
}

function Invoke-ExitCase([string] $mode, [string] $data, [Diagnostics.Stopwatch] $clock) {
    $remaining = Time-Left $clock
    if ($remaining -eq 0) { throw 'scene_deadline' }
    $start = [Diagnostics.ProcessStartInfo]::new($env:AWM227_EXE)
    $start.UseShellExecute = $false
    $start.CreateNoWindow = $true
    $start.RedirectStandardOutput = $true
    $start.RedirectStandardError = $true
    $start.Environment['LOCALAPPDATA'] = $data
    $start.Environment['WEBVIEW2_USER_DATA_FOLDER'] = [IO.Path]::Combine($data, 'webview')
    $start.Environment['AWM227_PREFLIGHT'] = 'passed'
    $null = $start.Environment.Remove('AWM227_CHILD')
    foreach ($arg in @("runtime::tests::vm_227::vm_exit_$mode", '--ignored', '--exact', '--test-threads=1', '--nocapture')) {
        $start.ArgumentList.Add($arg)
    }
    $process = [Diagnostics.Process]::Start($start)
    try {
        $stdout = $process.StandardOutput.ReadToEndAsync()
        $stderr = $process.StandardError.ReadToEndAsync()
        if (-not $process.WaitForExit((Time-Left $clock))) {
            # 没有自然退出回执即失败。保留现场给 VM 回收，强制结束不能成为验收证据。
            $script:processUnconfirmed = $true
            throw 'process_exit_unconfirmed'
        }
        if (-not [Threading.Tasks.Task]::WaitAll([Threading.Tasks.Task[]] @($stdout, $stderr), (Time-Left $clock))) {
            $script:processUnconfirmed = $true
            throw 'pipe_exit_unconfirmed'
        }
        if ($process.ExitCode -ne 0 -or (Time-Left $clock) -eq 0) { throw 'fixture_result' }
        return Read-Receipt ($stdout.GetAwaiter().GetResult()) $mode
    } finally {
        $process.Dispose()
    }
}

$temp = (Resolve-Path -LiteralPath $env:RUNNER_TEMP).Path
$receiptPath = Join-Path $temp 'awm-227-receipt.json'
$runRoot = [IO.Path]::GetFullPath((Join-Path $temp ('awm-227-' + [Guid]::NewGuid().ToString('N'))))
$lockPath = Join-Path $temp 'awm-spike-measure.lock'
$receipt = [ordered]@{
    product_sha = $env:AWM227_PRODUCT_SHA
    fixture_sha = $env:GITHUB_SHA
    runner = 'windows-2025'
    image = $env:ImageVersion
    result = 'preflight'
    normal = $null
    demo = $null
    local_data_and_lock_cleaned = $false
}
$script:processUnconfirmed = $false
$createdRoot = $false
$lock = $null
try {
    if (-not (Test-HostedDesktop) -or $env:AWM227_PRODUCT_SHA -cne '20c2ad5319c7757735c08d6c9a6cc7789e5c9f48') { throw 'preflight' }
    if (-not (Test-Path -LiteralPath $env:AWM227_EXE -PathType Leaf)) { throw 'fixture_exe' }
    if ([IO.Path]::GetDirectoryName($runRoot) -cne $temp -or (Test-Path -LiteralPath $runRoot)) { throw 'root_scope' }
    $receipt.result = 'setup'
    $lock = [IO.File]::Open($lockPath, [IO.FileMode]::CreateNew, [IO.FileAccess]::ReadWrite, [IO.FileShare]::None)
    $null = New-Item -ItemType Directory -Path $runRoot
    $createdRoot = $true
    $normalRoot = Join-Path $runRoot 'normal'
    $demoRoot = Join-Path $runRoot 'demo'
    $null = New-Item -ItemType Directory -Path $normalRoot, $demoRoot
    $clock = [Diagnostics.Stopwatch]::StartNew()
    $receipt.result = 'normal'
    $receipt.normal = Invoke-ExitCase 'normal' $normalRoot $clock
    $receipt.result = 'demo'
    $receipt.demo = Invoke-ExitCase 'demo' $demoRoot $clock
    if ((Time-Left $clock) -eq 0) { throw 'scene_deadline' }
    $receipt.result = 'passed'
} catch {
    if ($script:processUnconfirmed) { $receipt.result = 'process_exit_unconfirmed' }
} finally {
    $cleanup = -not $script:processUnconfirmed
    if ($createdRoot -and $cleanup) {
        try {
            $item = Get-Item -LiteralPath $runRoot
            $isLink = ($item.Attributes -band [IO.FileAttributes]::ReparsePoint) -ne 0
            if ($isLink -or $item.FullName -cne $runRoot -or [IO.Path]::GetDirectoryName($item.FullName) -cne $temp) { throw 'root_scope' }
            Remove-Item -LiteralPath $runRoot -Recurse -Force
            $cleanup = -not (Test-Path -LiteralPath $runRoot)
        } catch { $cleanup = $false }
    }
    if ($null -ne $lock) {
        $lock.Dispose()
        try {
            Remove-Item -LiteralPath $lockPath -Force
            $cleanup = $cleanup -and -not (Test-Path -LiteralPath $lockPath)
        } catch { $cleanup = $false }
    }
    $receipt.local_data_and_lock_cleaned = $createdRoot -and $cleanup
    if ($receipt.result -ceq 'passed' -and -not $receipt.local_data_and_lock_cleaned) { $receipt.result = 'cleanup' }
    $receipt | ConvertTo-Json -Depth 4 | Set-Content -LiteralPath $receiptPath -Encoding utf8
}
Write-Host "Windows exit fixture result: $($receipt.result)"
if ($receipt.result -cne 'passed') { exit 1 }
