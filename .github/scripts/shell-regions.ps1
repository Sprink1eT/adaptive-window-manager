$ErrorActionPreference = 'Stop'
if (!$IsWindows -or $env:RUNNER_ENVIRONMENT -cne 'github-hosted' -or !$env:RUNNER_TEMP -or
    $env:GITHUB_REPOSITORY -cne 'Sprink1eT/adaptive-window-manager' -or
    $env:GITHUB_REF -cne 'refs/heads/codex/625-before-content' -or ![Environment]::UserInteractive -or
    $env:GITHUB_ACTOR -cne 'Sprink1eT' -or $env:GITHUB_TRIGGERING_ACTOR -cne 'Sprink1eT' -or
    $env:GITHUB_EVENT_NAME -cne 'push' -or $env:GITHUB_RUN_ATTEMPT -cne '1') {
    throw 'Hosted desktop required'
}
$lock = Join-Path $env:RUNNER_TEMP 'awm-spike-measure.lock'
$build = Join-Path $env:RUNNER_TEMP ('shell625-' + [guid]::NewGuid())
$null = New-Item -ItemType Directory -Path $build
$dir = Join-Path $build 'blank'
$exe = "$dir.exe"
$guard = $p = $null
$created = $ok = $canDelete = $false
try {
    $vs = & "${env:ProgramFiles(x86)}\Microsoft Visual Studio\Installer\vswhere.exe" -latest -products '*' -requires Microsoft.VisualStudio.Component.VC.Tools.x86.x64 -property installationPath
    $cmd = Join-Path $build 'compile.cmd'
    @(
        '@echo off',
        ('call "' + $vs + '\VC\Auxiliary\Build\vcvars64.bat" >nul || exit /b 1'),
        'cd /d "%~dp0" || exit /b 1',
        ('cl /nologo /MT /EHsc /LD "' + $PSScriptRoot + '\shell-view.cpp" uuid.lib ole32.lib shell32.lib user32.lib advapi32.lib dwmapi.lib /link /OUT:shell-view.dll')
    ) | Set-Content -Encoding ascii $cmd
    & $cmd
    if ($LASTEXITCODE) { throw 'SDK helper build failed' }
    $fw = Join-Path $env:windir 'Microsoft.NET\Framework64\v4.0.30319'
    & "$fw\csc.exe" /nologo /platform:x64 /target:exe "/out:$exe" /r:Microsoft.CSharp.dll /r:System.Core.dll `
        "/r:$fw\WPF\UIAutomationClient.dll" "/r:$fw\WPF\UIAutomationTypes.dll" "/r:$fw\WPF\WindowsBase.dll" "$PSScriptRoot\shell-regions.cs"
    if ($LASTEXITCODE) { throw 'Build failed' }
    $guard = [IO.FileStream]::new($lock,'CreateNew','ReadWrite','None',1,[IO.FileOptions]::DeleteOnClose)
    $null = New-Item -ItemType Directory -Path $dir
    $created = $canDelete = $true
    foreach ($i in 1..32) { [IO.File]::WriteAllBytes((Join-Path $dir "$i.txt"), [byte[]]@()) }
    $info = [Diagnostics.ProcessStartInfo]::new($exe)
    $info.UseShellExecute = $false
    $info.RedirectStandardInput = $info.RedirectStandardOutput = $info.RedirectStandardError = $true
    $info.StandardInputEncoding = [Text.Encoding]::ASCII
    $canDelete = $false
    $p = [Diagnostics.Process]::Start($info)
    $timer = [Diagnostics.Stopwatch]::StartNew()
    $null = $p.StandardError.ReadToEndAsync()
    $closed = $complete = $opened = $false
    $predictions = @()
    while ($true) {
        $read = $p.StandardOutput.ReadLineAsync()
        if (!$read.Wait([Math]::Max(0,80000 - [int]$timer.ElapsedMilliseconds))) { throw 'Timeout' }
        $line = $read.Result
        if ($null -eq $line) { break }
        if ($line -cnotmatch '^SHELL625 [a-z0-9_ =-]+$') { continue }
        Write-Output $line
        if ($line -cmatch '^SHELL625 prediction=([a-z]+) ') { $predictions += $Matches[1] }
        if ($line -ceq 'SHELL625 seal=3') {
            $p.StandardInput.WriteLine($(if (($predictions -join ',') -ceq 'tall,narrow,short') { 'logged' } else { 'stop' }))
        }
        if ($line -ceq 'SHELL625 opening=1') { $opened = $true }
        if ($line -ceq 'SHELL625 closed=1') { $closed = $true }
        if ($line -ceq 'SHELL625 protocol_complete=1 natural_verified=1') { $complete = $true }
    }
    if (!$p.WaitForExit(1500)) { throw 'Timeout' }
    $canDelete = $closed -or !$opened
    $ok = $p.ExitCode -eq 0 -and $opened -and $closed -and $complete
} catch { $ok = $false }
finally {
    try {
        if ($p -and !$p.HasExited) { $p.Kill(); $null = $p.WaitForExit(2000) }
        if ($created -and $canDelete -and !([IO.File]::GetAttributes($dir) -band [IO.FileAttributes]::ReparsePoint)) {
            foreach ($i in 1..32) { [IO.File]::Delete((Join-Path $dir "$i.txt")) }
            [IO.Directory]::Delete($dir,$false)
        }
        foreach ($name in 'blank.exe','shell-view.dll','shell-view.obj','shell-view.exp','shell-view.lib','compile.cmd') {
            [IO.File]::Delete((Join-Path $build $name))
        }
        [IO.Directory]::Delete($build,$false)
    } catch { $ok = $false }
    finally { if ($guard) { $guard.Dispose() } }
}
$lockGone = $null -ne $guard -and !(Test-Path -LiteralPath $lock)
$removed = $created -and !(Test-Path -LiteralPath $build)
Write-Output "SHELL625 folder_and_probe_removed=$removed lock_released=$lockGone"
if (!$ok -or !$removed -or !$lockGone) { Write-Output 'SHELL625 incomplete'; exit 1 }
