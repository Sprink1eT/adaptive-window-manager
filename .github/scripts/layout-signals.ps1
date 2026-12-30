# Disposable, interactive GitHub runner only. Nothing from a browser's stdout or stderr is relayed.
$ErrorActionPreference = 'Stop'
if (!$IsWindows -or $env:RUNNER_ENVIRONMENT -cne 'github-hosted' -or !$env:RUNNER_TEMP -or
    $env:GITHUB_REPOSITORY -cne 'Sprink1eT/adaptive-window-manager' -or
    $env:GITHUB_REF -cne 'refs/heads/codex/598-layout-signals' -or ![Environment]::UserInteractive) {
    throw 'Hosted desktop required'
}
$chrome = Join-Path $env:ProgramFiles 'Google\Chrome\Application\chrome.exe'
if (!(Test-Path -LiteralPath $chrome -PathType Leaf)) { throw 'Stock browser unavailable' }
$version = [Diagnostics.FileVersionInfo]::GetVersionInfo($chrome)
'LAYOUT598 chrome={0}.{1}.{2}.{3}' -f $version.FileMajorPart,$version.FileMinorPart,$version.FileBuildPart,$version.FilePrivatePart
$root = Join-Path $env:RUNNER_TEMP ('layout598-' + [guid]::NewGuid())
$lock = Join-Path $env:RUNNER_TEMP 'awm-spike-measure.lock'
$guard = $probe = $null
$created = $ok = $false
try {
    $null = New-Item -ItemType Directory -Path $root
    $created = $true
    $fw = Join-Path $env:windir 'Microsoft.NET\Framework64\v4.0.30319'
    $exe = Join-Path $root 'probe.exe'
    & "$fw\csc.exe" /nologo /platform:x64 /target:exe "/out:$exe" "/r:$fw\WPF\UIAutomationClient.dll" `
        "/r:$fw\WPF\UIAutomationTypes.dll" "/r:$fw\WPF\WindowsBase.dll" "$PSScriptRoot\layout-signals.cs"
    if ($LASTEXITCODE) { throw 'Build failed' }
    $info = [Diagnostics.ProcessStartInfo]::new($exe)
    $info.WorkingDirectory = $root
    $info.ArgumentList.Add($chrome)
    $info.UseShellExecute = $false
    $info.RedirectStandardOutput = $info.RedirectStandardError = $true
    $guard = [IO.FileStream]::new($lock,'CreateNew','ReadWrite','None',1,'DeleteOnClose')
    $probe = [Diagnostics.Process]::Start($info)
    $stdout = $probe.StandardOutput.ReadToEndAsync()
    $null = $probe.StandardError.ReadToEndAsync()
    if (!$probe.WaitForExit(78000) -or !$stdout.Wait(1500)) { throw 'Timeout' }
    $samples = 0
    foreach ($line in $stdout.Result.Split([char]10)) {
        if ($line.Trim() -cmatch '^LAYOUT598 [a-z0-9_ =.-]+$') {
            $line.Trim()
            if ($line -cmatch '^LAYOUT598 case=') { $samples++ }
        }
    }
    $ok = $probe.ExitCode -eq 0 -and $samples -eq 3
} catch { $ok = $false }
finally {
    try {
        if ($probe) {
            if (!$probe.HasExited) { $probe.Kill(); $null = $probe.WaitForExit(2000) }
            $probe.Dispose()
        }
        if ($created) { Remove-Item -LiteralPath $root -Recurse -Force }
    } catch { $ok = $false }
    finally { if ($guard) { $guard.Dispose() } }
}
if ((Test-Path -LiteralPath $root) -or (Test-Path -LiteralPath $lock)) {
    Write-Output 'LAYOUT598 cleanup=failed'
    exit 1
}
if (!$ok) {
    Write-Output 'LAYOUT598 incomplete process_cleanup=unverified'
    exit 1
}
Write-Output 'LAYOUT598 cleanup=ok'
