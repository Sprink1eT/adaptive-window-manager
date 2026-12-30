$ErrorActionPreference = 'Stop'
if (!$IsWindows -or $env:RUNNER_ENVIRONMENT -cne 'github-hosted' -or !$env:RUNNER_TEMP -or
    $env:GITHUB_REPOSITORY -cne 'Sprink1eT/adaptive-window-manager' -or
    $env:GITHUB_REF -cne 'refs/heads/codex/601-shell-regions' -or ![Environment]::UserInteractive) {
    throw 'Hosted desktop required'
}
$lock = Join-Path $env:RUNNER_TEMP 'awm-spike-measure.lock'
$dir = Join-Path $env:RUNNER_TEMP ('shell601-' + [guid]::NewGuid())
$exe = "$dir.exe"
$fw = Join-Path $env:windir 'Microsoft.NET\Framework64\v4.0.30319'
& "$fw\csc.exe" /nologo /platform:x64 /target:exe "/out:$exe" /r:Microsoft.CSharp.dll /r:System.Core.dll `
    "/r:$fw\WPF\UIAutomationClient.dll" "/r:$fw\WPF\UIAutomationTypes.dll" "/r:$fw\WPF\WindowsBase.dll" "$PSScriptRoot\shell-regions.cs"
if ($LASTEXITCODE) { throw 'Build failed' }
$guard = $p = $null
$created = $ok = $canDelete = $false
try {
    $guard = [IO.FileStream]::new($lock,'CreateNew','ReadWrite','None',1,[IO.FileOptions]::DeleteOnClose)
    $null = New-Item -ItemType Directory -Path $dir
    $created = $true
    $info = [Diagnostics.ProcessStartInfo]::new($exe)
    $info.UseShellExecute = $false
    $info.RedirectStandardOutput = $info.RedirectStandardError = $true
    $p = [Diagnostics.Process]::Start($info)
    $out = $p.StandardOutput.ReadToEndAsync()
    $null = $p.StandardError.ReadToEndAsync()
    if (!$p.WaitForExit(80000) -or !$out.Wait(1500)) { throw 'Timeout' }
    foreach ($line in $out.Result.Split([char]10)) {
        if ($line.Trim() -cmatch '^SHELL601 [a-z0-9_ =-]+$') { $line.Trim() }
    }
    $closed = $out.Result.Contains("SHELL601 closed=1")
    $canDelete = $closed -or !$out.Result.Contains("SHELL601 opening=1")
    $ok = $p.ExitCode -eq 0 -and $closed -and $out.Result.Contains("SHELL601 stable=")
} catch { $ok = $false }
finally {
    try {
        if ($p -and !$p.HasExited) { $p.Kill(); $null = $p.WaitForExit(2000) }
        if ($created -and $canDelete) { [IO.Directory]::Delete($dir,$false) }
        [IO.File]::Delete($exe)
    } catch { $ok = $false }
    finally { if ($guard) { $guard.Dispose() } }
}
$lockGone = $null -ne $guard -and !(Test-Path -LiteralPath $lock)
$removed = $created -and !(Test-Path -LiteralPath $dir) -and !(Test-Path -LiteralPath $exe)
Write-Output "SHELL601 folder_and_probe_removed=$removed lock_released=$lockGone"
if (!$ok -or !$removed -or !$lockGone) { Write-Output 'SHELL601 incomplete'; exit 1 }
