$ErrorActionPreference = 'Stop'
if ($env:RUNNER_ENVIRONMENT -cne 'github-hosted' -or $env:GITHUB_REPOSITORY -cne 'Sprink1eT/adaptive-window-manager' -or
    $env:GITHUB_REF -cne 'refs/heads/codex/686-one-editor' -or
    !(Get-Process explorer -ErrorAction Ignore | Where-Object SessionId -eq ([Diagnostics.Process]::GetCurrentProcess().SessionId)) -or (Get-Process AdaptiveWM,window_memory,AwmProbeA -ErrorAction Ignore)) { throw 'Dedicated runner required' }
$testDir = New-Item -ItemType Directory -Path (Join-Path $env:RUNNER_TEMP ('tray-' + [guid]::NewGuid()))
$framework = Join-Path $env:windir 'Microsoft.NET\Framework64\v4.0.30319'
$lock = Join-Path $env:RUNNER_TEMP 'awm-spike-measure.lock'
$exe = Join-Path $testDir 'Check.exe'
$bin = (Resolve-Path 'product/app/src-tauri/target/release/AdaptiveWM.exe').Path
$failed = $false
try {
    & "$framework\csc.exe" /nologo /codepage:65001 /platform:x64 /target:exe /out:$exe /r:System.Windows.Forms.dll /r:System.Drawing.dll "/r:$framework\WPF\UIAutomationClient.dll" "/r:$framework\WPF\UIAutomationTypes.dll" "/r:$framework\WPF\WindowsBase.dll" "$PSScriptRoot\tray-check.cs"
    if ($LASTEXITCODE) { throw 'Driver compilation' }
    Copy-Item -LiteralPath ./goal.exe -Destination $testDir.FullName
    $case = 'onlyone'
    $gate = [IO.File]::Open($lock,'CreateNew','Write','None')
    try {
        $p = Start-Process $exe -ArgumentList @(('"' + $testDir.FullName + '"'),('"' + $bin + '"'),$case) -PassThru -NoNewWindow
        if (-not $p.WaitForExit(95000)) { $p.Kill($true); throw 'Deadline exceeded' }
        Write-Output "TRAY_RESULT $case exit=$($p.ExitCode)"
        if ($p.ExitCode -ne 0) { $failed = $true }
    } finally {
        try {
            if ($p -and !$p.HasExited) { $p.WaitForExit(3000) | Out-Null }
            if (Get-Process AdaptiveWM,window_memory,AwmProbeA -ErrorAction SilentlyContinue) { throw 'Unexpected residue' }
            for ($i=0;$i -lt 8;$i++) {
                $remaining = Get-CimInstance Win32_Process -Filter "Name='msedgewebview2.exe'" | Where-Object { $_.CommandLine -and $_.CommandLine.Contains($testDir.FullName) }
                if (!$remaining) { break }
                Start-Sleep -Milliseconds 400
            }
            if ($remaining) { throw 'WebView residue' }
            Write-Output 'TRAY-CHECK no app or isolated WebView residue'
        } finally { $gate.Dispose(); [IO.File]::Delete($lock) }
        if (Test-Path -LiteralPath $lock) { throw "Lock residue" }
        Write-Output "TRAY-CHECK dedicated runner lock released"
    }
} finally {
    if ($testDir) {
        for ($i=0;$i -lt 15 -and (Test-Path $testDir);$i++) {
            Start-Sleep -Milliseconds 300
            Remove-Item -LiteralPath $testDir.FullName -Recurse -Force -ErrorAction SilentlyContinue
        }
        if (Test-Path $testDir) { throw 'Temporary profile cleanup failed' }
        Write-Output 'TRAY-CHECK temporary profiles removed'
    }
}
if ($failed) { throw 'Tray evidence incomplete; see individual checks' }
