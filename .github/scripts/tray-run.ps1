$ErrorActionPreference = 'Stop'
if ($env:RUNNER_ENVIRONMENT -cne 'github-hosted' -or $env:GITHUB_REPOSITORY -cne 'Sprink1eT/adaptive-window-manager' -or
    $env:TRAY_CASE -notin '543','549','554','556','561','563','567','572','573','579','583') { throw 'Hosted runner only' }
$testDir = New-Item -ItemType Directory -Path (Join-Path $env:RUNNER_TEMP ('tray-' + [guid]::NewGuid()))
$framework = Join-Path $env:windir 'Microsoft.NET\Framework64\v4.0.30319'
$lock = Join-Path $env:RUNNER_TEMP 'awm-spike-measure.lock'
$exe = Join-Path $testDir 'Check.exe'
$bin = (Resolve-Path 'build-tray/AdaptiveWM.exe').Path
$failed = $false
try {
    & "$framework\csc.exe" /nologo /codepage:65001 /platform:x64 /target:exe /out:$exe /r:System.Windows.Forms.dll /r:System.Drawing.dll "/r:$framework\WPF\UIAutomationClient.dll" "/r:$framework\WPF\UIAutomationTypes.dll" "/r:$framework\WPF\WindowsBase.dll" "$PSScriptRoot\tray-check.cs"
    if ($LASTEXITCODE) { throw 'Driver compilation' }
    if ($env:TRAY_CASE -eq '549') {
        $loaded=(Get-FileHash build-tray/window_memory.exe -Algorithm SHA256).Hash
        if ($loaded -cne (Get-Content build-tray/standalone-sha256)) { throw 'Standalone changed' }
        Write-Output "TRAY-CHECK standalone=$loaded"
    }
    if ($env:TRAY_CASE -in '549','563','567','569','579') {
        $vs = & "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe" -latest -products '*' -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
        $cmd = Join-Path $testDir 'compile.cmd'
        @(
            '@echo off',
            ('call "' + $vs + '\VC\Auxiliary\Build\vcvars64.bat" >nul || exit /b 1'),
            ('cl /utf-8 /nologo /EHsc /Fe:"' + $testDir + '\Context.exe" /Fo:"' + $testDir + '\Context.obj" "' + $PSScriptRoot + '\tray-context.cpp" ole32.lib oleaut32.lib user32.lib')
        ) | Set-Content -Encoding ascii $cmd
        & $cmd
        if ($LASTEXITCODE) { throw 'UIA compilation' }
    }
    $cases = if ($env:TRAY_CASE -eq '583') { 'boot','busykey','broken','homeundo','groups' } elseif ($env:TRAY_CASE -eq '579') { 'homeundo','last','groups' } elseif ($env:TRAY_CASE -eq '572') { 'except' } elseif ($env:TRAY_CASE -eq '573') { 'hotkeys','except' } elseif ($env:TRAY_CASE -eq '567') { 'groups','last' } elseif ($env:TRAY_CASE -eq '563') { 'last' } elseif ($env:TRAY_CASE -eq '561') { 'recent' } elseif ($env:TRAY_CASE -eq '543') { 'memory','conflict' } elseif ($env:TRAY_CASE -eq '554') { 'page','memory' } elseif ($env:TRAY_CASE -eq '556') { 'menu' } else { 'shell','standalone' }
    foreach ($case in $cases) {
        $gate = [IO.File]::Open($lock,'CreateNew','Write','None')
        try {
            $p = Start-Process $exe -ArgumentList @(('"' + $testDir.FullName + '"'),('"' + $bin + '"'),$case) -PassThru -NoNewWindow
            if (-not $p.WaitForExit(112000)) { $p.Kill($true); throw 'Deadline exceeded' }
            Write-Output "TRAY_RESULT $case exit=$($p.ExitCode)"
            if ($p.ExitCode -ne 0) { $failed = $true }
        } finally {
            try {
                if ($p -and !$p.HasExited) { $p.WaitForExit(3000) | Out-Null }
                if (Get-Process AdaptiveWM,AwmProbeA,AwmProbeB,window_memory -ErrorAction SilentlyContinue) { throw 'Unexpected residue' }
                for ($i=0;$i -lt 8;$i++) {
                    $remaining = Get-CimInstance Win32_Process -Filter "Name='msedgewebview2.exe'" | Where-Object { $_.CommandLine -and $_.CommandLine.Contains($testDir.FullName) }
                    if (!$remaining) { break }
                    Start-Sleep -Milliseconds 400
                }
                if ($remaining) { throw 'WebView residue' }
                Write-Output 'TRAY-CHECK no app, fixture or isolated WebView residue'
            } finally { $gate.Dispose(); [IO.File]::Delete($lock) }
        }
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
