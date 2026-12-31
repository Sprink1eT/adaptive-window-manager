# Disposable, interactive GitHub runner only. Nothing from a browser's stdout or stderr is relayed.
$ErrorActionPreference = 'Stop'
if (!$IsWindows -or $env:RUNNER_ENVIRONMENT -cne 'github-hosted' -or !$env:RUNNER_TEMP -or
    $env:GITHUB_REPOSITORY -cne 'Sprink1eT/adaptive-window-manager' -or
    $env:GITHUB_ACTOR -cne 'Sprink1eT' -or $env:GITHUB_TRIGGERING_ACTOR -cne 'Sprink1eT' -or
    $env:GITHUB_EVENT_NAME -cne 'push' -or $env:GITHUB_RUN_ATTEMPT -cne '1' -or
    $env:GITHUB_REF -cne 'refs/heads/codex/678-tab-slack-b' -or ![Environment]::UserInteractive) {
    throw 'Hosted desktop required'
}
if (!(Get-Process explorer -ErrorAction Ignore | Where-Object SessionId -eq ([Diagnostics.Process]::GetCurrentProcess().SessionId)) -or (Get-Process chrome -ErrorAction Ignore)) { throw 'Dedicated clean desktop required' }
$chrome = Join-Path $env:ProgramFiles 'Google\Chrome\Application\chrome.exe'
if (!(Test-Path -LiteralPath $chrome -PathType Leaf)) { throw 'Stock browser unavailable' }
$version = [Diagnostics.FileVersionInfo]::GetVersionInfo($chrome)
'VIEW678 chrome={0}.{1}.{2}.{3}' -f $version.FileMajorPart,$version.FileMinorPart,$version.FileBuildPart,$version.FilePrivatePart
$root = Join-Path $env:RUNNER_TEMP ('view678-' + [guid]::NewGuid())
$lock = Join-Path $env:RUNNER_TEMP 'awm-spike-measure.lock'
$guard = $probe = $null
$created = $ok = $exited = $cleanProcesses = $false
try {
    $null = New-Item -ItemType Directory -Path $root
    $created = $true
    $fw = Join-Path $env:windir 'Microsoft.NET\Framework64\v4.0.30319'
    $exe = Join-Path $root 'probe.exe'
    & "$fw\csc.exe" /nologo /platform:x64 /target:exe "/out:$exe" "/r:$fw\WPF\UIAutomationClient.dll" `
        "/r:$fw\WPF\UIAutomationTypes.dll" "/r:$fw\WPF\WindowsBase.dll" "$PSScriptRoot\tab-layout.cs"
    if ($LASTEXITCODE) { throw 'Build failed' }
    $info = [Diagnostics.ProcessStartInfo]::new($exe)
    $info.WorkingDirectory = $root
    $info.ArgumentList.Add($chrome)
    $info.UseShellExecute = $false
    $info.RedirectStandardOutput = $info.RedirectStandardError = $true
    # Passing a string as the last argument may select FileStream's bool useAsync overload.
    $guard = [IO.FileStream]::new($lock,'CreateNew','ReadWrite','None',1,[IO.FileOptions]::DeleteOnClose)
    $probe = [Diagnostics.Process]::Start($info)
    $stdout = $probe.StandardOutput.ReadToEndAsync()
    $null = $probe.StandardError.ReadToEndAsync()
    if (!$probe.WaitForExit(92000) -or !$stdout.Wait(1500)) { throw 'Timeout' }
    $samples = $pairs = 0
    foreach ($line in $stdout.Result.Split([char]10)) {
        if ($line.Trim() -cmatch '^VIEW678 [a-z0-9_ =.-]+$') {
            $line.Trim()
            if ($line.Trim() -ceq 'VIEW678 exits=1') { $exited = $true }
            if ($line -cmatch '^VIEW678 predict=') { $samples++ }
            if ($line -cmatch '^VIEW678 reveal=') { $pairs++ }
        }
    }
    $ok = $probe.ExitCode -eq 0 -and $exited -and !(Get-Process chrome -ErrorAction Ignore) -and $samples -eq 12 -and $pairs -eq 12
} catch { $ok = $false }
finally {
    try {
        if ($probe) {
            if (!$probe.HasExited) { $probe.Kill(); $null = $probe.WaitForExit(2000) }
            if (!$probe.HasExited) { throw 'Probe still running' }
            $probe.Dispose()
            # Closing the job also terminates the child tree on measurement failure.
            # Verify separately, even if the probe did not reach its success marker.
            for ($i = 0; $i -lt 16; $i++) {
                if ([Diagnostics.Process]::GetProcessesByName('chrome').Length -eq 0) {
                    $cleanProcesses = $true
                    break
                }
                Start-Sleep -Milliseconds 125
            }
        }
        # A file may remain temporarily busy even after all browser jobs report zero processes.
        for ($i = 0; $created -and $i -lt 6 -and (Test-Path -LiteralPath $root); $i++) {
            if ($i) { Start-Sleep -Milliseconds 350 }
            if ([IO.File]::GetAttributes($root) -band [IO.FileAttributes]::ReparsePoint) { throw 'Root changed' }
            try { Remove-Item -LiteralPath $root -Recurse -Force }
            catch { continue }
        }
    } catch { $ok = $false }
    finally { if ($guard) { $guard.Dispose() } }
}
for ($i = 0; $guard -and $i -lt 8 -and (Test-Path -LiteralPath $lock); $i++) {
    Start-Sleep -Milliseconds 125
}
$rootGone = $created -and !(Test-Path -LiteralPath $root)
$lockGone = $null -ne $guard -and !(Test-Path -LiteralPath $lock)
Write-Output "VIEW678 root_removed=$rootGone lock_released=$lockGone"
Write-Output "VIEW678 probe_and_chrome_gone=$cleanProcesses"
if (!$rootGone -or !$lockGone) {
    Write-Output 'VIEW678 cleanup=failed'
    exit 1
}
if (!$ok -or !$cleanProcesses) {
    if ($cleanProcesses) { Write-Output 'VIEW678 incomplete process_cleanup=verified' }
    else { Write-Output 'VIEW678 incomplete process_cleanup=unverified' }
    exit 1
}
Write-Output 'VIEW678 cleanup=ok'
