param([Parameter(Mandatory)][ValidateSet("Build", "Run")][string] $Phase)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
. (Join-Path $PSScriptRoot 'Receipt.ps1')

$branch = 'refs/heads/test/184-observe-contrast-2aee887-once'
$repository = 'Sprink1eT/adaptive-window-manager'
$base = '2aee887de5186d7cbefa988591b38dfe734d235b'
if ($env:GITHUB_ACTIONS -cne 'true' -or $env:RUNNER_ENVIRONMENT -cne 'github-hosted' -or
    $env:RUNNER_OS -cne 'Windows' -or $env:GITHUB_EVENT_NAME -cne 'push' -or
    $env:GITHUB_REPOSITORY -cne $repository -or $env:GITHUB_REF -cne $branch -or
    $env:GITHUB_RUN_ATTEMPT -cne '1' -or $env:GITHUB_RUN_ID -cnotmatch '\A[0-9]+\z' -or
    $env:GITHUB_WORKFLOW_REF -cne "$repository/.github/workflows/observe-184-once.yml@$branch") {
    Write-Output 'AWM184 refused_context'
    exit 2
}
$event = Get-Content -Raw -LiteralPath $env:GITHUB_EVENT_PATH | ConvertFrom-Json
if (!(Test-ContrastEvent $event $repository $branch $env:GITHUB_SHA)) {
    Write-Output 'AWM184 refused_event'
    exit 2
}
$head = $env:GITHUB_SHA
$lineage = git rev-list --parents -n 1 HEAD 2>$null
if ($LASTEXITCODE -ne 0 -or $head -cnotmatch '\A[0-9a-f]{40}\z' -or $lineage -cne "$head $base") {
    Write-Output 'AWM184 refused_revision'
    exit 2
}

$runnerTemp = [IO.Path]::GetFullPath($env:RUNNER_TEMP)
$sessionRoot = Join-Path $runnerTemp "awm-184-observe-$env:GITHUB_RUN_ID"
$receiptPath = Join-Path $runnerTemp "awm-184-observe-$env:GITHUB_RUN_ID.json"
$target = Join-Path $sessionRoot 'cargo'
$root = Join-Path $sessionRoot 'scene'
$fixture = Join-Path $target 'debug/examples/auto_fit_check.exe'
$digestFile = Join-Path $sessionRoot 'fixture.sha256'
if ($Phase -ceq 'Build') {
    try {
        [void](New-Item -ItemType Directory -Path $sessionRoot)
        [void](New-Item -ItemType Directory -Path $target)
        $null = & rustup toolchain install $env:RUSTUP_TOOLCHAIN --profile minimal --no-self-update 2>&1
        if ($LASTEXITCODE -ne 0) { throw 'build' }
        $null = & cargo build --locked --manifest-path app/src-tauri/Cargo.toml --example auto_fit_check --target-dir $target 2>&1
        if ($LASTEXITCODE -ne 0) { throw 'build' }
        (Get-FileHash -LiteralPath $fixture -Algorithm SHA256).Hash.ToLowerInvariant() |
            Set-Content -LiteralPath $digestFile -Encoding ascii
        exit 0
    } catch {
        Write-Output 'AWM184 build_failed'
        exit 2
    }
}

$receipt = [ordered]@{
    schema = 1; baseline = $base; commit = $head; executable_sha256 = $null
    stage = 'provenance'; lock_state = 'not_acquired'; tree_verified_empty = $false
    root_removed = $false; sample = $null
}
$lock = $null
$cancel = $null
$timer = $null
try {
    $digest = (Get-FileHash -LiteralPath $fixture -Algorithm SHA256).Hash.ToLowerInvariant()
    $expected = Get-Content -LiteralPath $digestFile
    if ($expected -cne $digest) { throw 'provenance' }
    $receipt.executable_sha256 = $digest

    $receipt.stage = 'desktop_unverified'
    if (![Environment]::UserInteractive -or [Diagnostics.Process]::GetCurrentProcess().SessionId -eq 0) {
        throw 'desktop_unverified'
    }
    Add-Type -Path (Join-Path $PSScriptRoot 'Desktop.cs')
    if (![Awm184HostedPlatform]::IsInteractiveDesktop()) { throw 'desktop_unverified' }
    Add-Type -Path (Join-Path $PSScriptRoot 'ContrastJob.cs')

    $receipt.stage = 'lock_unavailable'
    $lockPath = Join-Path $runnerTemp 'awm-spike-measure.lock'
    $timer = [Diagnostics.Stopwatch]::StartNew()
    $lock = [ContrastJob]::Acquire($lockPath)
    $receipt.lock_state = 'retained'
    $receipt.stage = 'scene_start'
    [void](New-Item -ItemType Directory -Path $root)
    $cancel = [Threading.CancellationTokenSource]::new()
    $task = [ContrastJob]::Begin($fixture, $root, $cancel.Token)
    $left = 105000 - [int]$timer.ElapsedMilliseconds
    if ($left -le 0 -or !$task.Wait($left)) {
        $receipt.stage = 'hard_deadline'
        throw 'hard_deadline'
    }
    $result = $task.Result
    $receipt.tree_verified_empty = $result.TreeEmpty -and $result.ProcessExited
    if ($result.Stage -cne 'complete') {
        $receipt.stage = $result.Stage
        throw 'scene_unverified'
    }
    $receipt.stage = 'receipt_invalid'
    $sample = Convert-ContrastReceipt -Output $result.Output -ErrorOutput $result.Error -ExitCode $result.ExitCode
    if (!(Test-ContrastCompletion $result $sample $timer.ElapsedMilliseconds)) { throw 'receipt_invalid' }
    $receipt.stage = 'cleanup_unverified'
    foreach ($name in @('stdout.raw', 'stderr.raw')) {
        [IO.File]::Delete((Join-Path $root $name))
    }
    [IO.Directory]::Delete($root, $false)
    $receipt.root_removed = !(Test-Path -LiteralPath $root)
    if (!$receipt.root_removed -or !(Test-ContrastCompletion $result $sample $timer.ElapsedMilliseconds)) {
        throw 'cleanup_unverified'
    }
    $receipt.stage = 'lock_release_unverified'
    if (![ContrastJob]::Release($lock) -or (Test-Path -LiteralPath $lockPath)) { throw 'lock_release_unverified' }
    $receipt.lock_state = 'released'
    $receipt.sample = $sample
    $receipt.stage = 'passed'
} catch {
    # 本地流、异常、文件路径及环境内容都不发布。
} finally {
    if ($null -ne $cancel) { $cancel.Cancel(); $cancel.Dispose() }
    if ($null -ne $lock -and !$lock.IsClosed) { $lock.Dispose() }
    $receipt | ConvertTo-Json -Depth 8 | Set-Content -LiteralPath $receiptPath -Encoding utf8NoBOM
}
Write-Output "AWM184 $($receipt.stage)"
if ($receipt.stage -cne 'passed') { exit 1 }
