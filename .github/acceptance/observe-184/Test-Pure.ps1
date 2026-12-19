$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
. (Join-Path $PSScriptRoot 'Receipt.ps1')
Add-Type -Path (Join-Path $PSScriptRoot 'ContrastJob.cs')
Add-Type -Path (Join-Path $PSScriptRoot 'Desktop.cs')
# 仅编译 Win32 绑定。运行纯决策与解析，禁止调用桌面、锁、启动或杀进程函数。
$checks = 0
function Assert-Check([bool]$Condition, [string]$Name) {
    if (!$Condition) { throw $Name }
    $script:checks++
}
$ok = @(
    'VM184 contrast_snapshot role=target generation=2 outer=(-100,40,520,360)',
    'VM184 contrast role=target generation=2 elapsed_ms=1 message=Created',
    'VM184 contrast role=target generation=2 elapsed_ms=3 message=Showing',
    'VM184 contrast role=target generation=2 elapsed_ms=4 message=PositionChanged',
    'VM184 contrast role=target generation=2 elapsed_ms=20 message=Destroyed',
    'VM184 contrast_audit disabled=true fit=0 undo=0 history=0'
) -join "`n"
$ok += "`n"
function Parse([string]$Payload, [uint32]$Code = 0, [string]$Errors = '') {
    Convert-ContrastReceipt -Output ([Text.Encoding]::UTF8.GetBytes($Payload)) `
        -ErrorOutput ([Text.Encoding]::UTF8.GetBytes($Errors)) -ExitCode $Code
}
$sample = Parse $ok
Assert-Check ($null -ne $sample -and $sample.events.Count -eq 4 -and $sample.outer[0] -eq -100) 'accept_known_receipt'
Assert-Check ($null -ne (Parse ($ok.Replace("`n", "`r`n")))) 'accept_crlf'
foreach ($field in @('fit', 'undo', 'history')) {
    Assert-Check ($null -eq (Parse ($ok.Replace("$field=0", "$field=1")))) "reject_nonzero_$field"
}
foreach ($pair in @(
    @('disabled=true', 'disabled=false'),
    @('generation=2 elapsed_ms=3', 'generation=3 elapsed_ms=3'),
    @('role=target', 'role=foreign'),
    @('PositionChanged', 'WM_KEYDOWN'),
    @('message=Showing', 'message=Hiding'),
    @('message=Destroyed', 'message=FocusLost'),
    @('elapsed_ms=4', 'elapsed_ms=2'),
    @('elapsed_ms=20', 'elapsed_ms=99999'),
    @('520,360', '0,360'),
    @('VM184 contrast_audit', 'unexpected'),
    @('message=Created', 'message=Created hwnd=44')
)) {
    Assert-Check ($null -eq (Parse ($ok.Replace($pair[0], $pair[1])))) "reject_$($pair[0])"
}
Assert-Check ($null -eq (Parse ($ok + "extra`n"))) 'reject_extra_line'
Assert-Check ($null -eq (Parse $ok 2)) 'reject_exit_2'
Assert-Check ($null -eq (Parse $ok 0 'stderr')) 'reject_stderr'
Assert-Check ($null -eq (Parse ('z' * 16385))) 'reject_oversized'
Assert-Check ([ContrastJob]::Decision($false, 84000, 85000, $false, $true, $true, 1, 2) -eq 0) 'residual_child_not_reclaimed_by_parent_exit'
Assert-Check ([ContrastJob]::Decision($false, 85000, 85000, $false, $true, $true, 1, 2) -eq -1) 'residual_child_at_deadline'
Assert-Check ([ContrastJob]::Decision($false, 85000, 85000, $false, $true, $true, 0, 1) -eq -1) 'exit_at_deadline'
Assert-Check ([ContrastJob]::Decision($true, 1, 85000, $false, $true, $true, 0, 1) -eq -1) 'cancel_after_exit'
Assert-Check ([ContrastJob]::Decision($false, 1, 85000, $false, $false, $true, 0, 1) -eq -1) 'accounting_unproven'
Assert-Check ([ContrastJob]::Decision($false, 1, 85000, $true, $true, $true, 0, 1) -eq -1) 'capture_limit'
Assert-Check ([ContrastJob]::Decision($false, 1, 85000, $false, $true, $true, 0, 0) -eq 0) 'no_process_no_proof'
Assert-Check ([ContrastJob]::Decision($false, 1, 85000, $false, $true, $true, 0, 2) -eq 1) 'natural_recovery'
$completed = [ContrastJob+Result]::new()
$completed.Stage = 'complete'; $completed.ProcessExited = $true; $completed.TreeEmpty = $true
Assert-Check (Test-ContrastCompletion $completed $sample 104999) 'verified_completed_case'
Assert-Check (!(Test-ContrastCompletion $completed $sample 105000)) 'reject_final_deadline'
Assert-Check (!(Test-ContrastCompletion $completed $null 1)) 'reject_missing_cleanup_receipt'
$completed.ForcedStop = $true
Assert-Check (!(Test-ContrastCompletion $completed $sample 1)) 'retain_lock_after_forced_stop'

$repo = 'Sprink1eT/adaptive-window-manager'
$ref = 'refs/heads/test/184-observe-contrast-2aee887-once'
$sha = '1' * 40
$event = @{ repository = @{ full_name = $repo; private = $false }; created = $true; deleted = $false;
            before = ('0' * 40); after = $sha; ref = $ref }
Assert-Check (Test-ContrastEvent $event $repo $ref $sha) 'first_public_push'
Assert-Check (!(Test-ContrastEvent $event $repo 'refs/heads/main' $sha)) 'reject_different_ref'
Assert-Check (!(Test-ContrastEvent $event $repo $ref ('2' * 40))) 'reject_different_sha'
Assert-Check (!(Test-ContrastEvent $event 'fork/adaptive-window-manager' $ref $sha)) 'reject_other_repo'
$event.repository.private = $true
Assert-Check (!(Test-ContrastEvent $event $repo $ref $sha)) 'reject_private_repo'
$event.repository.private = $false
$event.before = $sha
Assert-Check (!(Test-ContrastEvent $event $repo $ref $sha)) 'reject_noncreation_push'
$event.before = '0' * 40
$event.deleted = $true
Assert-Check (!(Test-ContrastEvent $event $repo $ref $sha)) 'reject_deleted_ref'

foreach ($name in @('Invoke-Contrast.ps1','Receipt.ps1')) {
    $tokens = $null
    $errors = $null
    [void][Management.Automation.Language.Parser]::ParseFile(
        (Join-Path $PSScriptRoot $name), [ref]$tokens, [ref]$errors)
    Assert-Check ($errors.Count -eq 0) "syntax_$name"
}
"Passed $checks pure wrapper assertions"
