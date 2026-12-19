param([Parameter(Mandatory)][ValidateSet('Build', 'Run')][string]$Phase)
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $true
$baseline = 'fdf7aa5d40bd9a1668c5d40b86b050fc1cc230d8'
$branch = 'refs/heads/test/266-hosted-stack-fdf7aa5-native'
if ($env:GITHUB_ACTIONS -ne 'true' -or $env:RUNNER_ENVIRONMENT -ne 'github-hosted' -or
    $env:RUNNER_OS -ne 'Windows' -or $env:GITHUB_REPOSITORY -cne 'Sprink1eT/adaptive-window-manager' -or
    $env:GITHUB_REF -cne $branch -or $env:GITHUB_RUN_ATTEMPT -ne '1' -or
    $env:GITHUB_RUN_ID -notmatch '^\d+$' -or $env:GITHUB_SHA -cnotmatch '^[a-f0-9]{40}$') {
    throw 'hosted_environment_unverified'
}
$event = Get-Content -LiteralPath $env:GITHUB_EVENT_PATH -Raw | ConvertFrom-Json
if ($event.repository.private -ne $false -or $event.created -ne $true -or $event.ref -cne $branch -or
    $event.before -cne ('0' * 40) -or $event.after -cne $env:GITHUB_SHA) { throw 'hosted_event_unverified' }
$root = Join-Path $env:RUNNER_TEMP "awm-266-hosted-$env:GITHUB_RUN_ID"
$source = Join-Path $root 'source'
$example = 'app/src-tauri/examples/auto_fit_toast_check'
$known = @(
    '.github/scripts/verify-266-hosted-stack.ps1',
    '.github/workflows/verify-266-hosted-stack.yml',
    "$example.rs",
    "$example/hosted_layout.rs",
    "$example/hosted_layout_tests.rs",
    "$example/hosted/hosted-stack.tsx",
    "$example/hosted/hosted-stack.css",
    "$example/hosted/hosted-client-arm.test.tsx",
    "$example/hosted/hosted-client-105.json"
)

function Assert-Source {
    if ((git rev-parse HEAD) -cne $env:GITHUB_SHA -or (git rev-parse HEAD^) -cne $baseline) {
        throw 'hosted_commit_not_direct_child'
    }
    $changed = @(git diff --name-only $baseline HEAD)
    if (Compare-Object -CaseSensitive $known $changed) { throw 'hosted_changed_paths_unexpected' }
    git diff --quiet HEAD --
    git diff --quiet $baseline HEAD -- app/ui app/src-tauri/src app/src-tauri/crates app/src-tauri/Cargo.toml app/src-tauri/Cargo.lock app/src-tauri/tauri.conf.json app/package.json app/package-lock.json
}

function Get-InteractiveDesktop {
    Add-Type -TypeDefinition @'
using System;
using System.Text;
using System.Runtime.InteropServices;
public static class Hosted266Desktop {
  [DllImport("user32.dll")] public static extern IntPtr OpenInputDesktop(uint flags, bool inherit, uint access);
  [DllImport("user32.dll")] public static extern bool CloseDesktop(IntPtr desktop);
  [DllImport("user32.dll")] public static extern IntPtr GetProcessWindowStation();
  [DllImport("user32.dll")] public static extern IntPtr GetThreadDesktop(uint thread);
  [DllImport("kernel32.dll")] public static extern uint GetCurrentThreadId();
  [DllImport("user32.dll", CharSet = CharSet.Unicode)]
  static extern bool GetUserObjectInformation(IntPtr obj, int index, StringBuilder buffer, int length, out int needed);
  public static bool Named(IntPtr obj, string name) {
    int needed;
    var buffer = new StringBuilder(64);
    return obj != IntPtr.Zero && GetUserObjectInformation(obj, 2, buffer, buffer.Capacity * 2, out needed)
      && buffer.ToString() == name;
  }
}
'@
    $session = [Diagnostics.Process]::GetCurrentProcess().SessionId
    $inputDesktop = [Hosted266Desktop]::OpenInputDesktop(0, $false, 1)
    try {
        $interactive = [Environment]::UserInteractive -and $session -gt 0 -and
            [Hosted266Desktop]::Named([Hosted266Desktop]::GetProcessWindowStation(), 'WinSta0') -and
            [Hosted266Desktop]::Named($inputDesktop, 'Default') -and
            [Hosted266Desktop]::Named([Hosted266Desktop]::GetThreadDesktop([Hosted266Desktop]::GetCurrentThreadId()), 'Default')
    } finally {
        if ($inputDesktop -ne [IntPtr]::Zero) { $null = [Hosted266Desktop]::CloseDesktop($inputDesktop) }
    }
    return $interactive
}

function Get-InstalledWebView2Versions {
    $programFiles = [Environment]::GetFolderPath('ProgramFilesX86')
    if (!$programFiles) { return }
    $installation = Join-Path $programFiles 'Microsoft/EdgeWebView/Application'
    Get-ChildItem -LiteralPath $installation -Directory -ErrorAction SilentlyContinue |
        Where-Object { $_.Name -match '^\d{1,4}(\.\d{1,8}){3}$' -and
            (Test-Path -LiteralPath (Join-Path $_.FullName 'msedgewebview2.exe') -PathType Leaf) } |
        ForEach-Object { [Version]$_.Name } | Sort-Object -Descending
}

function Test-Desktop {
    $imageAllowed = $env:ImageOS -cin @('win25', 'win25-vs2026')
    $versionValid = $env:ImageVersion -cmatch '\A[0-9]+(\.[0-9]+){1,3}\z'
    $interactive = try { Get-InteractiveDesktop } catch { $false }
    $versions = @(try { Get-InstalledWebView2Versions } catch { })
    $runtimePresent = $versions.Count -gt 0
    Write-Host "AWM266_PRECHECK image_allowed=$imageAllowed image_version_valid=$versionValid interactive_default_desktop=$interactive webview2_present=$runtimePresent"
    if (!$imageAllowed) { throw 'hosted_image_os_unverified' }
    if (!$versionValid) { throw 'hosted_image_version_unverified' }
    if (!$interactive) { throw 'hosted_interactive_desktop_unverified' }
    if (!$runtimePresent) { throw 'hosted_webview2_unverified' }
    return [ordered]@{
        runner = 'windows-2025'
        imageOS = $env:ImageOS
        imageVersion = $env:ImageVersion
        interactiveDefaultDesktop = $true
        installedWebView2 = [string]$versions[0]
    }
}

function Invoke-HostedBuildCommand([string]$Stage, [string]$Command, [string[]]$Arguments) {
    try {
        & $Command @Arguments *> (Join-Path $root "$Stage.log")
        if ($LASTEXITCODE -ne 0) { throw 'nonzero exit' }
    } catch {
        throw "hosted_build_$Stage"
    }
}

Assert-Source
$desktop = Test-Desktop
$fixture = Join-Path $source 'app/src-tauri/target/debug/examples/auto_fit_toast_check.exe'

if ($Phase -eq 'Build') {
    if (Test-Path -LiteralPath $root) { throw 'hosted_build_root_already_exists' }
    New-Item -ItemType Directory -Path $root | Out-Null
    git -c core.autocrlf=false archive --format=zip -o "$root/source.zip" HEAD
    Expand-Archive -LiteralPath "$root/source.zip" -DestinationPath $source
    Push-Location $source
    try {
        # 诊断入口只覆盖 VM 仓外构建副本。
        git apply "$example/diagnostics/frontend.patch"
        Copy-Item -LiteralPath "$example/diagnostics/diagnostic-card-witness.ts" -Destination 'app/ui/src/auto-fit/diagnostic-card-witness.ts'
        Copy-Item -LiteralPath "$example/hosted/hosted-stack.tsx" -Destination 'app/ui/src/hosted-stack.tsx'
        Copy-Item -LiteralPath "$example/hosted/hosted-stack.css" -Destination 'app/ui/src/hosted-stack.css'
        $index = Join-Path $source 'app/ui/index.html'
        $html = [IO.File]::ReadAllText($index)
        if ([regex]::Matches($html, '/src/main\.tsx').Count -ne 1) { throw 'hosted_asset_entry_unexpected' }
        [IO.File]::WriteAllText($index, $html.Replace('/src/main.tsx', '/src/hosted-stack.tsx'))
        Push-Location app
        try {
            $env:npm_config_cache = Join-Path $root 'npm-cache'
            Invoke-HostedBuildCommand 'npm_install' npm @('ci', '--no-audit', '--no-fund')
            Invoke-HostedBuildCommand 'frontend' npm @('run', 'build')
            Invoke-HostedBuildCommand 'toolchain' rustup @('toolchain', 'install', $env:RUSTUP_TOOLCHAIN, '--profile', 'minimal', '--no-self-update')
            Invoke-HostedBuildCommand 'fixture' cargo @('build', '--locked', '--manifest-path', 'src-tauri/Cargo.toml',
                '--example', 'auto_fit_toast_check', '--features', 'tauri/custom-protocol')
        } finally { Pop-Location }
    } finally { Pop-Location }
    $preflight = @(& $fixture --hosted-layout-preflight 2>$null)
    if ($preflight.Count -ne 1 -or
        $preflight[0] -cne 'AWM266_PREFLIGHT embedded_fixture=true embedded_witness=true') {
        throw 'hosted_embedded_assets_unverified'
    }
    [ordered]@{
        baseline = $baseline; head = $env:GITHUB_SHA
        exeSha256 = (Get-FileHash -LiteralPath $fixture -Algorithm SHA256).Hash; desktop = $desktop
    } | ConvertTo-Json -Depth 5 | Set-Content -LiteralPath "$root/build-proof.json" -Encoding utf8
    return
}

function Get-HostedSceneExpected([string]$Scene) {
    switch -CaseSensitive ($Scene) {
        'pair-native' { return 'pair_ready' }
        'revision-native' { return 'revision_ready' }
        'clip-native' { return 'expected_reject' }
        default { throw 'hosted_receipt_invalid' }
    }
}

function Test-HostedGeometryReason([string]$Reason) {
    return $Reason -cin @('hosted_geometry_client_size', 'hosted_geometry_system_scale',
        'hosted_geometry_client_size_read', 'hosted_geometry_system_scale_read', 'hosted_geometry_client_origin_read',
        'hosted_geometry_dpr', 'hosted_geometry_viewport', 'hosted_geometry_card_rects',
        'hosted_geometry_button_point', 'hosted_geometry_natural_height', 'hosted_geometry_reported_height',
        'hosted_geometry_height_mismatch', 'hosted_geometry_unstable', 'hosted_geometry_report_stale',
        'hosted_geometry_client_changed', 'hosted_geometry_natural_height_changed', 'hosted_geometry_resize')
}

function Test-HostedSceneReason([string]$Reason) {
    return (Test-HostedGeometryReason $Reason) -or $Reason -cin @('hosted_scope_changed',
        'hosted_page_incomplete', 'hosted_page_timeout', 'hosted_sample_timeout', 'hosted_sample_expired',
        'hosted_sample_unexpected', 'hosted_sample_decode', 'hosted_script_dispatch',
        'hosted_desktop_not_interactive', 'hosted_webview_create', 'hosted_hwnd', 'hosted_window_identity')
}

function Read-AllowedReceipt($value, [string]$scene) {
    $resultNames = @('expected_reject', 'pair_ready', 'revision_ready', 'control_mismatch', 'animation_unverified')
    $dpi = (Read-BoundedNumbers @($value.systemDpi) 1 384)[0]
    $scale = (Read-BoundedNumbers @($value.webviewScale) 1 4)[0]
    $client = Read-BoundedNumbers $value.clientPhysical 2 8192
    if ($value.scene -cne $scene -or $value.observation -cnotin $resultNames -or
        $dpi -lt 96 -or $dpi % 1 -ne 0 -or $scale -ne ($dpi / 96) -or
        $value.nativeButtonHit -isnot [bool] -or
        $value.motionEvidence -cnotin @('normal_observed', 'reduced_styles_verified', 'normal_unverified') -or
        @($client | Where-Object { $_ -le 0 -or $_ % 1 -ne 0 }).Count -ne 0 -or
        $value.page.cardRects -isnot [array] -or $value.page.cardRects.Count -ne 2) { throw 'hosted_receipt_invalid' }
    $page = [ordered]@{}
    foreach ($name in @('stable', 'animationSeen', 'reducedMotion', 'motionStylesDisabled', 'reportCurrent', 'identityMatched',
        'pendingHeight', 'pendingRevision', 'complete', 'separated', 'ancestorClipped',
        'domButtonHit', 'armed', 'revisionRejected', 'revisionSynced')) {
        if ($value.page[$name] -isnot [bool]) { throw 'hosted_receipt_boolean' }
        $page[$name] = $value.page[$name]
    }
    $motion = if (!$page.reducedMotion -and !$page.motionStylesDisabled -and $page.animationSeen) {
        'normal_observed'
    } elseif ($page.reducedMotion -and $page.motionStylesDisabled -and !$page.animationSeen) {
        'reduced_styles_verified'
    } else { 'normal_unverified' }
    if ($value.motionEvidence -cne $motion) { throw 'hosted_receipt_invalid' }
    $page.viewport = Read-BoundedNumbers $value.page.viewport 2 8192
    $page.dpr = (Read-BoundedNumbers @($value.page.dpr) 1 4)[0]
    if ($page.dpr -ne $scale -or
        @($page.viewport | Where-Object { $_ -le 0 }).Count -ne 0) { throw 'hosted_receipt_invalid' }
    $page.cardRects = [Collections.Generic.List[object]]::new()
    foreach ($rect in $value.page.cardRects) {
        $edges = Read-BoundedNumbers $rect 4 8192
        if ($edges[0] -ge $edges[2] -or $edges[1] -ge $edges[3]) { throw 'hosted_receipt_invalid' }
        $page.cardRects.Add($edges)
    }
    $page.naturalHeight = (Read-BoundedNumbers @($value.page.naturalHeight) 1 256)[0]
    $page.reportedHeight = (Read-BoundedNumbers @($value.page.reportedHeight) 1 256)[0]
    if ($page.naturalHeight -le 0 -or $page.naturalHeight % 1 -ne 0 -or
        $page.reportedHeight -ne $page.naturalHeight) { throw 'hosted_receipt_invalid' }
    return [ordered]@{
        scene = $scene; observation = [string]$value.observation; systemDpi = $dpi
        webviewScale = $scale
        clientPhysical = $client
        page = $page; motionEvidence = [string]$value.motionEvidence
        normalAnimation = if ($value.motionEvidence -ceq 'normal_observed') { 'observed' } else { 'unverified' }
        nativeButtonHit = $value.nativeButtonHit -eq $true
    }
}

function New-HostedLock([string]$lockPath) {
    if (-not ('Hosted266Lock' -as [type])) {
        Add-Type -TypeDefinition @'
using System;
using System.IO;
using System.Linq;
using System.Runtime.InteropServices;
using System.Security.Cryptography;
using System.Text;
using Microsoft.Win32.SafeHandles;

public sealed class Hosted266Lock : IDisposable {
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    static extern SafeFileHandle CreateFileW(string path, uint access, uint share, IntPtr security,
        uint disposition, uint flags, IntPtr template);

    [StructLayout(LayoutKind.Sequential)]
    struct DispositionInfo { public byte DeleteFile; }

    [DllImport("kernel32.dll", SetLastError = true)]
    [return: MarshalAs(UnmanagedType.Bool)]
    static extern bool SetFileInformationByHandle(SafeFileHandle file, int infoClass,
        ref DispositionInfo info, uint size);

    readonly FileStream stream;
    readonly byte[] marker;

    public Hosted266Lock(string path) {
        // GENERIC_READ | GENERIC_WRITE | DELETE, CREATE_NEW, no sharing.
        var handle = CreateFileW(path, 0xC0010000, 0, IntPtr.Zero, 1, 0x00200080, IntPtr.Zero);
        if (handle.IsInvalid) { handle.Dispose(); throw new IOException("hosted_lock_pending"); }
        marker = Encoding.ASCII.GetBytes("awm266:" + Convert.ToHexString(RandomNumberGenerator.GetBytes(16)));
        try {
            stream = new FileStream(handle, FileAccess.ReadWrite, 4096, false);
            stream.Write(marker);
            stream.Flush(true);
        } catch {
            if (stream != null) stream.Dispose();
            else handle.Dispose();
            throw;
        }
    }

    public bool IsOwner() {
        if (stream.Length != marker.Length) return false;
        byte[] readback = new byte[marker.Length];
        stream.Position = 0;
        stream.ReadExactly(readback);
        return marker.SequenceEqual(readback);
    }

    public bool ReleaseVerified() {
        if (!IsOwner()) return false;
        var info = new DispositionInfo { DeleteFile = 1 };
        // 删除本进程独占句柄指向的文件。无路径删除，也不预设退出即删除。
        return SetFileInformationByHandle(stream.SafeFileHandle, 4, ref info,
            (uint)Marshal.SizeOf<DispositionInfo>());
    }

    public void Dispose() { stream.Dispose(); }
}
'@
    }
    return [Hosted266Lock]::new($lockPath)
}

function Start-HostedProcess([string]$scene, [string]$nonce) {
    $start = [Diagnostics.ProcessStartInfo]::new($fixture)
    $start.UseShellExecute = $false
    $start.CreateNoWindow = $true
    $start.RedirectStandardOutput = $true
    $start.RedirectStandardError = $true
    $start.Environment['AWM_266_HOSTED_PREFLIGHT'] = 'verified'
    $start.Environment['AWM_266_SCENE_NONCE'] = $nonce
    $start.Environment['TEMP'] = $env:RUNNER_TEMP
    $start.Environment['TMP'] = $env:RUNNER_TEMP
    $start.ArgumentList.Add('--hosted-layout')
    $start.ArgumentList.Add($scene)
    return [Diagnostics.Process]::Start($start)
}

function Get-HostedTimeLeft([Diagnostics.Stopwatch]$timer) {
    return [Math]::Max(0, 115000 - [int]$timer.ElapsedMilliseconds)
}

function Read-HostedOutput($process, [Diagnostics.Stopwatch]$timer) {
    $outTask = $process.StandardOutput.ReadToEndAsync()
    $errTask = $process.StandardError.ReadToEndAsync()
    $left = Get-HostedTimeLeft $timer
    if (!$left -or !$process.WaitForExit($left)) { throw 'hosted_process_timeout' }
    $left = Get-HostedTimeLeft $timer
    if (!$left -or ![Threading.Tasks.Task]::WaitAll([Threading.Tasks.Task[]]@($outTask, $errTask), $left)) {
        throw 'hosted_process_output_timeout'
    }
    return @{ stdout = $outTask.Result; stderr = $errTask.Result }
}

function Test-HostedRootRetired([int]$pidFromProcess, [string]$nonce) {
    $name = "AdaptiveWM-auto-fit-toast-check-$pidFromProcess-$nonce"
    # 只读本轮确定的路径。访问失败和目录确实不存在是不同的结果。
    try {
        $null = Get-Item -LiteralPath (Join-Path $env:RUNNER_TEMP $name) -Force -ErrorAction Stop
        return $false
    } catch [Management.Automation.ItemNotFoundException] {
        # 还须能核对本轮启动时选定的父目录仍可读。
        $parent = Get-Item -LiteralPath $env:RUNNER_TEMP -Force -ErrorAction Stop
        return $parent.PSIsContainer -and !($parent.Attributes -band [IO.FileAttributes]::ReparsePoint)
    }
}

function Read-BoundedNumbers($values, [int]$Count, [double]$Limit, [bool]$AllowNull = $false) {
    if ($values -isnot [array] -or $values.Count -ne $Count) { throw 'hosted_receipt_invalid' }
    $numbers = @(
        foreach ($n in $values) {
            if ($null -eq $n -and $AllowNull) { $null; continue }
            if (($n -isnot [long] -and $n -isnot [int] -and $n -isnot [double] -and $n -isnot [decimal]) -or
                ![double]::IsFinite([double]$n) -or [Math]::Abs([double]$n) -gt $Limit) {
                throw 'hosted_receipt_invalid'
            }
            [double]$n
        }
    )
    return ,$numbers
}

function Read-ViewportTrace($trace) {
    if ($trace -isnot [array] -or $trace.Count -ne 3) { throw 'hosted_receipt_invalid' }
    $stages = @('pair_initial', 'pair_settled', 'gate')
    $previous = -1
    $snapshots = for ($i = 0; $i -lt $stages.Count; $i++) {
        $sample = $trace[$i]
        if ($sample.animating -isnot [bool]) { throw 'hosted_receipt_invalid' }
        $time = (Read-BoundedNumbers @($sample.elapsedMs) 1 120000)[0]
        if ($time -lt 0 -or $time -lt $previous) { throw 'hosted_receipt_invalid' }
        $previous = $time
        $visual = $null
        $conditions = [Collections.Generic.List[string]]::new()
        if ($null -eq $sample.visual) {
            $conditions.Add('visual_absent_inner_fallback')
        } else {
            $visual = Read-BoundedNumbers $sample.visual 5 8192 $true
            if ($null -eq $visual[0] -or $visual[0] -le 0) { $conditions.Add('visual_width_invalid') }
            if ($null -eq $visual[1] -or $visual[1] -le 0) { $conditions.Add('visual_height_invalid') }
            if ($visual[2] -ne 1) { $conditions.Add('visual_scale_not_one') }
            if ($null -eq $visual[3] -or $visual[3] -ne 0) { $conditions.Add('visual_offset_x_not_zero') }
            if ($null -eq $visual[4] -or $visual[4] -ne 0) { $conditions.Add('visual_offset_y_not_zero') }
        }
        [ordered]@{
            stage = $stages[$i]; inner = Read-BoundedNumbers $sample.inner 2 8192; visual = $visual
            dpr = (Read-BoundedNumbers @($sample.dpr) 1 16)[0]; elapsedMs = $time
            animating = $sample.animating; viewportConditions = @($conditions.ToArray())
        }
    }
    return ,@($snapshots)
}

function Read-GeometryEvidence($value) {
    if ($value -isnot [System.Collections.IDictionary] -or $value.reportCurrent -isnot [bool] -or
        $value.axes -isnot [array] -or $value.axes.Count -ne 2 -or
        $value.axes[0] -isnot [bool] -or $value.axes[1] -isnot [bool] -or
        $value.cardRects -isnot [array] -or $value.cardRects.Count -gt 4) { throw 'hosted_receipt_invalid' }
    $rects = [Collections.Generic.List[object]]::new()
    foreach ($rect in $value.cardRects) { $rects.Add((Read-BoundedNumbers $rect 4 8192)) }
    $entry = [ordered]@{
        requiredPhysical = Read-BoundedNumbers $value.requested 2 8192
        effective = Read-BoundedNumbers $value.effective 2 8192
        dpr = (Read-BoundedNumbers @($value.dpr) 1 16)[0]
        delta = Read-BoundedNumbers $value.delta 2 131072
        axesWithinTolerance = @($value.axes[0], $value.axes[1])
        cardRects = $rects; reportCurrent = $value.reportCurrent
        trace = Read-ViewportTrace $value.trace
    }
    foreach ($name in 'client','outer','clientDelta') {
        $entry[$name] = if ($null -ne $value[$name]) { ,(Read-BoundedNumbers $value[$name] 2 131072) } else { $null }
    }
    foreach ($name in 'naturalHeight','reportedHeight','systemScale') {
        $entry[$name] = if ($null -ne $value[$name]) { (Read-BoundedNumbers @($value[$name]) 1 8192)[0] } else { $null }
    }
    return $entry
}

function Read-PairOutcome($value, [string]$scene, [int]$exitCode) {
    if (($value.sceneExitCode -isnot [long] -and $value.sceneExitCode -isnot [int]) -or
        $value.sceneExitCode -ne $exitCode) { throw 'hosted_receipt_invalid' }
    if ($value.observation -ceq 'scene_unverified') {
        if ($exitCode -ne 2 -or $value.reason -isnot [string] -or
            !(Test-HostedSceneReason $value.reason)) { throw 'hosted_receipt_invalid' }
        return [ordered]@{
            scene = $scene; observation = 'scene_unverified'; reason = $value.reason
            geometryEvidence = if ($null -ne $value.geometryEvidence) { Read-GeometryEvidence $value.geometryEvidence } else { $null }
        }
    }
    $entry = Read-AllowedReceipt $value $scene
    $entry.geometryEvidence = Read-GeometryEvidence $value.geometryEvidence
    $expected = Get-HostedSceneExpected $scene
    if ($exitCode -eq 0 -and $entry.observation -ceq $expected) {
        $page = $entry.page
        $size = @([math]::Round(320 * $entry.webviewScale, [MidpointRounding]::AwayFromZero),
            [math]::Ceiling($page.naturalHeight * $entry.webviewScale))
        if (!$page.identityMatched -or !$page.stable -or !$page.reportCurrent -or !$page.separated -or
            $page.pendingRevision -or $entry.motionEvidence -ceq 'normal_unverified' -or
            $entry.geometryEvidence.axesWithinTolerance -contains $false -or
            $entry.geometryEvidence.client -isnot [array] -or
            (Compare-Object $entry.clientPhysical $size -SyncWindow 0) -or
            (Compare-Object $entry.clientPhysical $entry.geometryEvidence.client -SyncWindow 0) -or
            (Compare-Object $entry.clientPhysical $entry.geometryEvidence.requiredPhysical -SyncWindow 0)) {
            throw 'hosted_receipt_invalid'
        }
        if ($expected -ceq 'expected_reject') {
            if ($page.armed -or $page.complete -or $page.pendingHeight -or !$page.ancestorClipped) { throw 'hosted_receipt_invalid' }
        } elseif (!$entry.nativeButtonHit -or !$page.domButtonHit -or !$page.armed -or !$page.complete -or
            $page.pendingHeight -or $page.ancestorClipped -or
            ($expected -ceq 'revision_ready' -and (!$page.revisionRejected -or !$page.revisionSynced))) {
            throw 'hosted_receipt_invalid'
        }
    } elseif (!(($exitCode -eq 1 -and $entry.observation -ceq 'control_mismatch') -or
        ($exitCode -eq 2 -and $entry.observation -ceq 'animation_unverified'))) {
        throw 'hosted_receipt_invalid'
    }
    return $entry
}

function Invoke-Scene([string]$scene) {
    $nonce = -join (1..32 | ForEach-Object { [Security.Cryptography.RandomNumberGenerator]::GetInt32(10) })
    $timer = [Diagnostics.Stopwatch]::StartNew()
    $process = Start-HostedProcess $scene $nonce
    try {
        $pidFromProcess = $process.Id
        $output = Read-HostedOutput $process $timer
        if (!$process.HasExited) { throw 'hosted_process_timeout' }
        $prefix = 'AWM266_RECEIPT '
        $rows = @($output.stdout -split '\r?\n' | Where-Object { $_.StartsWith($prefix, [StringComparison]::Ordinal) })
        if ($rows.Count -ne 1 -or $process.ExitCode -notin @(0, 1, 2)) {
            $knownCodes = @('hosted_scope_changed', 'hosted_geometry_unverified', 'hosted_page_incomplete',
                'hosted_page_timeout', 'hosted_sample_timeout', 'hosted_webview_scale_unverified',
                'hosted_retirement_unverified', 'hosted_no_view', 'hosted_cancelled_during_retirement')
            $code = @($output.stderr -split '\r?\n' | Where-Object { $_ -clike 'UNVERIFIED code=*' } |
                ForEach-Object { $_.Substring('UNVERIFIED code='.Length) } |
                Where-Object { $_ -cin $knownCodes } | Select-Object -First 1)
            $reason = if ($code.Count) { $code[0] } else { 'hosted_scene_receipt_missing' }
            throw $reason
        }
        try {
            $value = ConvertFrom-Json -AsHashtable -InputObject $rows[0].Substring($prefix.Length)
            if ($value.scene -cne $scene) { throw 'hosted_receipt_invalid' }
        } catch { throw 'hosted_receipt_invalid' }
        if ($value.cleanup -isnot [System.Collections.IDictionary] -or
            $value.cleanup['nonce'] -cne $nonce -or
            $value.cleanup['browserExitConfirmed'] -isnot [bool] -or !$value.cleanup['browserExitConfirmed'] -or
            $value.cleanup['rootRemoved'] -isnot [bool] -or !$value.cleanup['rootRemoved'] -or
            !(Test-HostedRootRetired $pidFromProcess $nonce)) { throw 'hosted_cleanup_unverified' }
        if ($timer.ElapsedMilliseconds -ge 115000) { throw 'hosted_scene_budget_expired' }
        try {
            $entry = Read-PairOutcome $value $scene $process.ExitCode
        } catch {
            # 场次结论缺证与物理清退分别判定。只公开固定原因。
            $entry = [ordered]@{ scene = $scene; observation = 'outcome_unverified' }
        }
        $entry.purpose = switch -CaseSensitive ($scene) {
            'pair-native' { 'positive_control' }
            'revision-native' { 'revision_control' }
            'clip-native' { 'negative_control' }
        }
        $entry.sceneExitCode = $process.ExitCode
        $entry.cleanup = [ordered]@{ parentExited = $true; browserExitConfirmed = $true; rootRemoved = $true }
        return @{ entry = $entry; exit = $process.ExitCode }
    } finally {
        # 关闭本进程句柄；绝不杀进程，也不在未确认时删除隔离根。
        $process.Dispose()
    }
}

function Invoke-HostedScenes([string]$LockPath) {
    $receipt = [ordered]@{
        run = 'incomplete'; failureScene = $null; reason = $null; lockState = 'not_acquired'
        scenes = [Collections.Generic.List[object]]::new()
    }
    $scene = 'before_scenarios'
    $lock = $null
    $mayRelease = $false
    try {
        $lock = New-HostedLock $LockPath
        $receipt.lockState = 'retained'
        foreach ($scene in @('pair-native', 'revision-native', 'clip-native')) {
            $mayRelease = $false
            if (!$lock.IsOwner()) { throw 'hosted_lock_ownership_unverified' }
            $result = Invoke-Scene $scene
            $mayRelease = $true
            $receipt.scenes.Add($result.entry)
            Write-Host ("AWM266 {0} {1}" -f $result.entry.scene, $result.entry.observation)
            if ($result.entry.observation -ceq 'scene_unverified') { throw $result.entry.reason }
            if ($result.exit -ne 0 -or $result.entry.observation -cne (Get-HostedSceneExpected $scene)) {
                if ($scene -ceq 'pair-native') { throw 'hosted_control_not_confirmed' }
                if ($scene -ceq 'revision-native') { throw 'hosted_revision_unverified' }
                throw 'hosted_clip_unverified'
            }
        }
        $receipt.run = 'layout_scenarios_completed'
    } catch {
        $receipt.failureScene = $scene
        $allowed = @('hosted_process_timeout', 'hosted_process_output_timeout', 'hosted_receipt_invalid',
            'hosted_scene_budget_expired', 'hosted_cleanup_unverified', 'hosted_scope_changed',
            'hosted_geometry_unverified', 'hosted_page_incomplete', 'hosted_page_timeout', 'hosted_sample_timeout',
            'hosted_webview_scale_unverified', 'hosted_retirement_unverified', 'hosted_no_view',
            'hosted_scene_receipt_missing', 'hosted_control_not_confirmed', 'hosted_revision_unverified', 'hosted_clip_unverified', 'hosted_lock_ownership_unverified',
            'hosted_cancelled_during_retirement')
        $receipt.reason = if ($_.Exception.Message -cin $allowed -or (Test-HostedSceneReason $_.Exception.Message)) { $_.Exception.Message } else { 'hosted_incomplete' }
    } finally {
        if ($null -ne $lock) {
            $released = $false
            try {
                if ($mayRelease -and $lock.IsOwner()) { $released = $lock.ReleaseVerified() }
            } catch {
                $released = $false
            } finally {
                try { $lock.Dispose() } catch { $released = $false }
            }
            if ($released) {
                $receipt.lockState = 'released'
            } elseif ($mayRelease) {
                $receipt.run = 'incomplete'
                $receipt.reason = 'hosted_lock_release_unconfirmed'
            }
        }
    }
    return $receipt
}
$build = Get-Content -LiteralPath "$root/build-proof.json" -Raw | ConvertFrom-Json
if ($build.head -cne $env:GITHUB_SHA -or $build.baseline -cne $baseline -or
    $build.exeSha256 -cne (Get-FileHash -LiteralPath $fixture -Algorithm SHA256).Hash -or
    $build.desktop.imageOS -cne $desktop.imageOS -or
    $build.desktop.imageVersion -cne $desktop.imageVersion -or
    $build.desktop.installedWebView2 -cne $desktop.installedWebView2) { throw 'hosted_build_proof_invalid' }

$receipt = Invoke-HostedScenes -LockPath (Join-Path $env:RUNNER_TEMP 'awm-spike-measure.lock')
$receipt.baseline = $baseline
$receipt.head = $env:GITHUB_SHA
$receipt.exeSha256 = $build.exeSha256
$receipt.desktop = $desktop
$receipt | ConvertTo-Json -Depth 9 | Set-Content -LiteralPath "$root/receipt.json" -Encoding utf8
if ($receipt.run -ne 'layout_scenarios_completed') { throw 'hosted_layout_unverified' }
