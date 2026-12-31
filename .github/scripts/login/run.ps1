$ErrorActionPreference = 'Stop'
if ($env:RUNNER_ENVIRONMENT -cne 'github-hosted' -or $env:GITHUB_REPOSITORY -cne 'Sprink1eT/adaptive-window-manager' -or
    ![Environment]::UserInteractive -or !(Get-Process explorer -ErrorAction Ignore) -or (Get-Process AdaptiveWM -ErrorAction Ignore)) { throw 'Dedicated desktop required' }
$area = 'Software\AWMVerification_640'
$cu = [Microsoft.Win32.Registry]::CurrentUser
if ($cu.OpenSubKey($area)) { throw 'Unexpected registry data' }
$testDir = New-Item -ItemType Directory -Path (Join-Path $env:RUNNER_TEMP ('tray-' + [guid]::NewGuid()))
$framework = Join-Path $env:windir 'Microsoft.NET\Framework64\v4.0.30319'
$lock = Join-Path $env:RUNNER_TEMP 'awm-spike-measure.lock'
$exe = Join-Path $testDir 'Check.exe'
$bin = Join-Path $testDir 'AdaptiveWM.exe'
$owned = $false
try {
    Copy-Item product/app/src-tauri/target/release/AdaptiveWM.exe $bin
    & "$framework\csc.exe" /nologo /codepage:65001 /platform:x64 /target:exe /out:$exe /r:System.Windows.Forms.dll /r:System.Drawing.dll "/r:$framework\WPF\UIAutomationClient.dll" "/r:$framework\WPF\UIAutomationTypes.dll" "/r:$framework\WPF\WindowsBase.dll" "$PSScriptRoot\check.cs"
    if ($LASTEXITCODE) { throw 'Driver compilation' }
    $guard = [IO.FileStream]::new($lock,'CreateNew','ReadWrite','None',1,[IO.FileOptions]::DeleteOnClose)
    if ($cu.OpenSubKey($area)) { throw 'Registry not clean' }
    $cu.CreateSubKey($area).Close()
    $owned = $true
    $h = Start-Process $exe -PassThru -NoNewWindow -ArgumentList @(('"' + $testDir.FullName + '"'),('"' + $bin + '"'))
    if (!$h.WaitForExit(109000)) {throw 'Interaction timeout'}
    if ($h.ExitCode) { throw 'Driver stopped' }
} finally {
    if ($h -and !$h.HasExited) { $h.Kill($true); $null=$h.WaitForExit(2500) }
    if ($owned) { $cu.DeleteSubKeyTree($area) }
    if ($guard) { $guard.Dispose() }
    for ($i=0;$i -lt 10;$i++) {
        Start-Sleep -Milliseconds 500
        $wv = Get-CimInstance Win32_Process -Filter "Name='msedgewebview2.exe'" | Where-Object { $_.CommandLine -and $_.CommandLine.Contains($testDir.FullName) }
        if (!$wv -and !(Get-Process AdaptiveWM -ErrorAction Ignore)) { break }
    }
    if ($wv -or (Get-Process AdaptiveWM -ErrorAction Ignore)) { throw 'Residual process' }
    Remove-Item -LiteralPath $testDir.FullName -Recurse -Force
    if ((Test-Path $testDir.FullName) -or (Test-Path $lock) -or $cu.OpenSubKey($area)) { throw 'Cleanup incomplete' }
    'TRAY-CHECK no test process, isolated key, profile or lock left'
}
