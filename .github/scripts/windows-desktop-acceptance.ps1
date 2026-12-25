$ErrorActionPreference = 'Stop'

# 沿用 #250 的交互桌面判据，只读窗口站、线程桌面与输入桌面名称。
function Test-InteractiveDesktop {
    if ($env:RUNNER_ENVIRONMENT -cne 'github-hosted' -or -not [Environment]::UserInteractive -or
        [Diagnostics.Process]::GetCurrentProcess().SessionId -eq 0) { return $false }
    Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
using System.Text;
public static class AcceptanceDesktop {
    [DllImport("user32.dll")] public static extern IntPtr OpenInputDesktop(uint flags, bool inherit, uint access);
    [DllImport("user32.dll")] public static extern bool CloseDesktop(IntPtr desktop);
    [DllImport("user32.dll")] public static extern IntPtr GetProcessWindowStation();
    [DllImport("user32.dll")] public static extern IntPtr GetThreadDesktop(uint tid);
    [DllImport("kernel32.dll")] public static extern uint GetCurrentThreadId();
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] private static extern bool GetUserObjectInformation(
        IntPtr obj, int index, StringBuilder value, int len, out uint used);
    public static string Name(IntPtr handle) {
        var text = new StringBuilder(128);
        uint used;
        return GetUserObjectInformation(handle, 2, text, 256, out used) ? text.ToString() : "";
    }
}
'@
    $desktop = [AcceptanceDesktop]::OpenInputDesktop(0, $false, 1)
    if ($desktop -eq [IntPtr]::Zero) { return $false }
    try {
        $threadDesktop = [AcceptanceDesktop]::GetThreadDesktop([AcceptanceDesktop]::GetCurrentThreadId())
        return [AcceptanceDesktop]::Name([AcceptanceDesktop]::GetProcessWindowStation()) -ceq 'WinSta0' -and
            [AcceptanceDesktop]::Name($threadDesktop) -ceq $env:AWM_TEST_DESKTOP -and
            [AcceptanceDesktop]::Name($desktop) -ceq $env:AWM_TEST_DESKTOP
    } finally {
        $null = [AcceptanceDesktop]::CloseDesktop($desktop)
    }
}

# 只从固定标签和布尔值重建回执，保留原始输出和子进程环境在虚拟机。
$stages = @(
    'passed', 'move_exact', 'focus_setup', 'input_idle', 'input_query', 'input_changed',
    'focus_changed', 'control_changed', 'snapshot', 'frame_source', 'wrong_candidate',
    'baseline_changed', 'app_identity', 'observer_disconnected', 'observation_timeout',
    'wrong_outcome', 'outcome', 'outcome_disconnected', 'outcome_timeout', 'enable_probe',
    'monitor', 'monitor_dpi', 'seed_store', 'unstable', 'audit_unreadable', 'unexpected_write',
    'unexpected_restore', 'unexpected_manual_save', 'write_count', 'unexpected_manual_end',
    'multiple_candidates', 'default_off', 'default_off_history', 'enable_move', 'move_readback',
    'move_baseline', 'move_history', 'before_undo_changed', 'undo', 'undo_history',
    'manual_geometry', 'dpi_context', 'cleanup', 'target_binding', 'target_show',
    'write_permit', 'native_write_count', 'observer_shutdown', 'observer_and_window_cleanup'
)

function Invoke-Acceptance([bool] $negative, [int] $budgetMs) {
    $start = [Diagnostics.ProcessStartInfo]::new(
        (Join-Path $env:RUNNER_TEMP 'awm-248-build/debug/examples/auto_fit_check.exe'))
    $start.UseShellExecute = $false
    $start.CreateNoWindow = $true
    $start.RedirectStandardOutput = $true
    $start.RedirectStandardError = $true
    foreach ($arg in @('--auto', '--hosted')) { $start.ArgumentList.Add($arg) }
    if ($negative) { $start.ArgumentList.Add('--reject-offset') }
    $start.Environment['TEMP'] = $dataRoot
    $start.Environment['TMP'] = $dataRoot
    $timer = [Diagnostics.Stopwatch]::StartNew()
    $process = [Diagnostics.Process]::Start($start)
    try {
        $stdout = $process.StandardOutput.ReadToEndAsync()
        $stderr = $process.StandardError.ReadToEndAsync()
        if (-not $process.WaitForExit($budgetMs)) { throw 'fixture_timeout' }
        $remaining = [Math]::Max(0, $budgetMs - [int]$timer.ElapsedMilliseconds)
        if (-not [Threading.Tasks.Task]::WaitAll([Threading.Tasks.Task[]]@($stdout, $stderr), $remaining)) {
            throw 'fixture_output_timeout'
        }
        $lines = @($stdout.Result -split '\r?\n' | Where-Object { $_ -ne '' })
        if ($lines.Count -ne 1 -or $lines[0] -cnotmatch '^VM248 ([a-z_]{1,32}) (true|false) (true|false)$') {
            throw 'fixture_receipt_missing'
        }
        $stage = $Matches[1]
        if ($stage -cnotin $stages) { throw 'fixture_receipt_invalid' }
        $completed = $stage -cin @('passed', 'move_exact')
        $metrics = @()
        foreach ($entry in ($stderr.Result -split '\r?\n')) {
            if ($entry -cmatch '^AWM356 (before -?[0-9]{1,4} [0-9]{1,4}|writes [01] [01]|outcome (no_prepared_monitor|desktop_changed|untrusted_frame_bounds|candidate_expired|no_safe_placement|no_meaningful_gain|identity_unverifiable|stale_observation_source|already_fits|interaction_unknown|non_normal_state|user_interacting|readback_recovery_failed|readback_postcheck_failed|succeeded|other) [0-9]{1,12})$') {
                $metrics += $Matches[1]
            }
        }
        $null = $lines[0] -cmatch '^VM248 ([a-z_]{1,32}) (true|false) (true|false)$'
        return [ordered]@{
            evidence = $metrics
            stage = $stage
            status_code = $process.ExitCode
            fit_position_attempts = if ($completed) { 1 } else { $null }
            undo_position_attempts = if ($completed) { 1 } else { $null }
            other_position_attempts = if ($completed) { 0 } else { $null }
            exact_native_baseline = $completed
            exact_requested_expectation = $stage -ceq 'passed'
            adapt_programmatic_echo = if ($Matches[2] -ceq 'true') { 'observed' } else { 'unverified' }
            undo_programmatic_echo = if ($Matches[3] -ceq 'true') { 'observed' } else { 'unverified' }
        }
    } finally {
        if (-not $process.HasExited) {
            $process.Kill($true)
            if (-not $process.WaitForExit(5000)) { throw 'fixture_stop_timeout' }
        }
        $process.Dispose()
    }
}

if ($env:GITHUB_SHA -cnotmatch '^[a-f0-9]{40}$') { throw 'Invalid source SHA' }
$receiptPath = Join-Path $env:RUNNER_TEMP 'awm-248-receipt.json'
$lockPath = Join-Path $env:RUNNER_TEMP 'awm-spike-measure.lock'
$receipt = [ordered]@{
    schema = 1
    source_sha = $env:GITHUB_SHA
    trigger = 'workflow_dispatch'
    runner = 'windows-2025'
    image_version = if ($env:ImageVersion -match '^[0-9]+(\.[0-9]+){1,3}$') { $env:ImageVersion } else { 'unverified' }
    desktop_verified = $false
    negative = $null
    positive = $null
    cleanup_verified = $false
    result = 'failed'
}
$lock = $null
$dataRoot = $null
$stage = 'desktop_preflight'
try {
    if ($env:GITHUB_EVENT_NAME -cne 'workflow_dispatch' -or -not (Test-InteractiveDesktop)) { throw 'desktop' }
    $receipt.desktop_verified = $true
    $stage = 'image_unverified'
    if ($receipt.image_version -ceq 'unverified') { throw 'image version missing' }
    $stage = 'measurement_lock'
    $lock = [IO.File]::Open($lockPath, [IO.FileMode]::CreateNew, [IO.FileAccess]::ReadWrite, [IO.FileShare]::None)
    $timer = [Diagnostics.Stopwatch]::StartNew()
    $dataRoot = [IO.Directory]::CreateTempSubdirectory('awm-248-').FullName
    $stage = 'negative_check'
    $receipt.negative = Invoke-Acceptance $true 55000
    if ($receipt.negative.status_code -ne 23 -or $receipt.negative.stage -cne 'move_exact') {
        throw 'negative case did not reach the intended assertion'
    }
    $stage = 'positive_check'
    $budget = [Math]::Min(55000, 110000 - [int]$timer.ElapsedMilliseconds)
    if ($budget -le 0) { throw 'measurement timeout' }
    $receipt.positive = Invoke-Acceptance $false $budget
    if ($receipt.positive.status_code -ne 0 -or $receipt.positive.stage -cne 'passed') {
        throw 'positive case failed'
    }
    $receipt.result = 'passed'
} catch {
    # 只记录本脚本的阶段码，避免回显任意异常和原始标准错误。
    $receipt.result = $stage
} finally {
    try {
        if ($null -ne $dataRoot) {
            $receipt.cleanup_verified = @(Get-ChildItem -LiteralPath $dataRoot -Force).Count -eq 0
            # 仅删除 CreateTempSubdirectory 返回的、自有的临时根。
            [IO.Directory]::Delete($dataRoot, $true)
            $receipt.cleanup_verified = $receipt.cleanup_verified -and -not [IO.Directory]::Exists($dataRoot)
        }
    } catch {
        $receipt.cleanup_verified = $false
    } finally {
        if ($null -ne $lock) {
            $lock.Dispose()
            try {
                [IO.File]::Delete($lockPath)
                $receipt.cleanup_verified = $receipt.cleanup_verified -and -not [IO.File]::Exists($lockPath)
            } catch {
                $receipt.cleanup_verified = $false
            }
        }
    }
    if (-not $receipt.cleanup_verified -and $receipt.result -ceq 'passed') { $receipt.result = 'cleanup' }
    $receipt | ConvertTo-Json -Depth 4 | Set-Content -LiteralPath $receiptPath -Encoding utf8
}
Write-Host "Hosted acceptance result: $($receipt.result)"
if ($receipt.result -cne 'passed') { exit 1 }
