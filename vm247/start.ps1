$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
if ($env:RUNNER_ENVIRONMENT -ne 'github-hosted' -or $env:GITHUB_REPOSITORY -ne 'Sprink1eT/adaptive-window-manager' -or
    $env:GITHUB_REF -ne 'refs/heads/test/247-vm-probe' -or $env:GITHUB_RUN_ATTEMPT -ne '1') { throw 'Isolated runner required' }
$clock = [Diagnostics.Stopwatch]::StartNew()
$key = [guid]::NewGuid().ToString('N')
$root = Join-Path $env:RUNNER_TEMP "awm247-$key"
$name = "Awm.Probe.$key"
$aliasFile = Join-Path $env:LOCALAPPDATA "Microsoft\WindowsApps\awm247-$key.exe"
$lockName = 'G:\Temp\awm-spike-measure.lock'
$lock = $null
$mapped = $false
$created = $false
$regAttempt = $false
$fullName = $null
$child = $null
$clean = $true
$reason = 'environment'
$pass = $false
try {
    if (-not (Get-Command Add-AppxPackage -ErrorAction SilentlyContinue)) { throw 'Appx unavailable' }
    if ((Get-AppxPackage -Name $name) -or (Test-Path $aliasFile)) { throw 'Registration conflict' }
    $null = New-Item -Path $root -ItemType Directory
    $created = $true
    $layout = (New-Item -Path (Join-Path $root 'package') -ItemType Directory).FullName
    $reason = 'package-preparation'
    Copy-Item 'app\src-tauri\target\debug\examples\vm247_probe.exe' $layout
    $manifest = Join-Path $layout 'AppxManifest.xml'
    (Get-Content -Raw vm247\AppxManifest.xml).Replace('RUNKEY',$key) | Set-Content $manifest -Encoding UTF8
    Add-Type -AssemblyName System.Drawing
    foreach ($item in @{store=50;small=44;large=150}.GetEnumerator()) {
        $image = New-Object System.Drawing.Bitmap($item.Value,$item.Value)
        try { $image.Save((Join-Path $layout ($item.Key + '.png')), [System.Drawing.Imaging.ImageFormat]::Png) }
        finally { $image.Dispose() }
    }
    # Current-user loose-layout registration only. Never enable developer mode, add
    # certificates, change policy or install the executable package for all users.
    $reason = 'registration-not-permitted'
    $regAttempt = $true
    Add-AppxPackage -Register $manifest -ErrorAction Stop -WarningAction SilentlyContinue | Out-Null
    $reg = @(Get-AppxPackage -Name $name)
    if ($reg.Count -ne 1 -or $reg[0].InstallLocation -ne $layout -or
        $reg[0].Publisher -ne 'CN=AwmProbe' -or $reg[0].Version.ToString() -ne '1.0.0.0') { throw 'Registration mismatch' }
    $fullName = $reg[0].PackageFullName
    $reason = 'alias-unavailable'
    for ($i=0; $i -lt 25 -and -not (Test-Path $aliasFile); $i++) { Start-Sleep -Milliseconds 100 }
    if (-not (Test-Path $aliasFile)) { throw 'Missing alias' }
    $reason = 'measurement-lock'
    if (-not (Get-PSDrive -Name G -ErrorAction SilentlyContinue)) {
        $null = New-Item -ItemType Directory -Path (Join-Path $root 'Temp')
        subst G: $root | Out-Null
        if ($LASTEXITCODE -ne 0) { throw 'G unavailable' }
        $mapped = $true
    }
    if (-not (Test-Path 'G:\Temp' -PathType Container) -or (Test-Path "$lockName.wait")) { throw 'Lock path busy' }
    $lock = [IO.FileStream]::new($lockName, [IO.FileMode]::CreateNew, [IO.FileAccess]::ReadWrite,
        [IO.FileShare]::None, 4096, [IO.FileOptions]::DeleteOnClose)
    if ($clock.Elapsed.TotalSeconds -gt 45) { throw 'Preflight budget' }
    $reason = 'launch'
    $psi = New-Object Diagnostics.ProcessStartInfo
    $psi.FileName = $aliasFile
    $psi.UseShellExecute = $false
    $psi.RedirectStandardOutput = $true
    $psi.RedirectStandardError = $true
    $psi.CreateNoWindow = $true
    $psi.EnvironmentVariables['VM247_PACKAGE'] = $reg[0].PackageFullName
    $child = [Diagnostics.Process]::Start($psi)
    $read = $child.StandardOutput.ReadToEndAsync()
    $ignored = $child.StandardError.ReadToEndAsync()
    $reason = 'probe-timeout'
    if (-not $child.WaitForExit(25000)) { throw 'Timeout' }
    if (-not $read.Wait(1500) -or -not $ignored.Wait(1500)) { throw 'Pipe still open' }
    $receipt = $read.Result.Trim()
    $reason = 'unexpected-receipt'
    if ($receipt -cmatch '^VM247_STOP_([a-z_]{1,20})$') { $reason = $Matches[1] }
    if ($child.ExitCode -ne 0 -or $receipt -cne 'VM247_CONTROLLED_SEEN_UNVERIFIED') { throw 'No witness' }
    $pass = $true
} catch {
    Write-Host "VM247 blocked=$reason"
} finally {
    if ($child) {
        try {
            if (-not $child.HasExited) {
                # Only the retained handle returned by our own launch is eligible.
                if ($child.MainModule.FileName -ne (Join-Path $layout 'vm247_probe.exe')) { throw 'Unowned' }
                $child.Kill()
                if (-not $child.WaitForExit(4000)) { throw 'Cleanup' }
            }
            $child.Dispose()
        } catch { $clean = $false }
    }
    if ($regAttempt) {
        try {
            $left = @(Get-AppxPackage -Name $name)
            foreach ($entry in $left) {
                if ($entry.InstallLocation -ne $layout -or $entry.Publisher -ne 'CN=AwmProbe' -or
                    $entry.Version.ToString() -ne '1.0.0.0' -or $entry.Name -ne $name -or
                    ($fullName -and $entry.PackageFullName -ne $fullName)) { throw 'Unexpected package' }
                Remove-AppxPackage -Package $entry.PackageFullName -ErrorAction Stop | Out-Null
            }
            if (Get-AppxPackage -Name $name) { throw 'Still registered' }
            for ($j=0; $j -lt 30 -and (Test-Path -LiteralPath $aliasFile); $j++) { Start-Sleep -Milliseconds 100 }
            if (Test-Path -LiteralPath $aliasFile) { throw 'Execution alias remains' }
        } catch { $clean = $false }
    }
    if ($lock) {
        try {
            $lock.Dispose()
            if (Test-Path $lockName) { throw 'Lock not released' }
        } catch { $clean = $false }
    }
    if ($mapped) {
        try {
            $map = @(subst)
            if ($map -notcontains "G:\: => $root") { throw 'Drive ownership lost' }
            subst G: /D | Out-Null
            if ($LASTEXITCODE -ne 0 -or (Test-Path 'G:\')) { throw 'Drive not released' }
        } catch { $clean = $false }
    }
    if ($created -and $clean) {
        try {
            Remove-Item -LiteralPath $root -Recurse -Force
            if (Test-Path $root) { throw 'Temporary files remain' }
        } catch { $clean = $false }
    }
    Write-Host "VM247 cleanup=$clean"
}
if (-not $clean -or -not $pass) { throw 'VM247 did not pass; inspect sanitized status' }
Write-Host 'VM247 controlled_only=true hidden_create=true show=true controlled_hide_seen=true replay_equal=true evidence_complete=false ordinary_app_recordings=0'
