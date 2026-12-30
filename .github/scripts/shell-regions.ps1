$ErrorActionPreference = 'Stop'
if (!$IsWindows -or $env:RUNNER_ENVIRONMENT -cne 'github-hosted' -or !$env:RUNNER_TEMP -or
    $env:GITHUB_REPOSITORY -cne 'Sprink1eT/adaptive-window-manager' -or
    $env:GITHUB_REF -cne 'refs/heads/codex/606-view-axis' -or ![Environment]::UserInteractive) {
    throw 'Hosted desktop required'
}
$lock = Join-Path $env:RUNNER_TEMP 'awm-spike-measure.lock'
$build = Join-Path $env:RUNNER_TEMP ('shell606-' + [guid]::NewGuid())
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
    $info.RedirectStandardOutput = $info.RedirectStandardError = $true
    $canDelete = $false
    $p = [Diagnostics.Process]::Start($info)
    $out = $p.StandardOutput.ReadToEndAsync()
    $null = $p.StandardError.ReadToEndAsync()
    if (!$p.WaitForExit(80000) -or !$out.Wait(1500)) { throw 'Timeout' }
    foreach ($line in $out.Result.Split([char]10)) {
        if ($line.Trim() -cmatch '^SHELL606 [a-z0-9_ =-]+$') { $line.Trim() }
    }
    $closed = $out.Result.Contains("SHELL606 closed=1")
    $canDelete = $closed -or !$out.Result.Contains("SHELL606 opening=1")
    $ok = $p.ExitCode -eq 0 -and $closed -and $out.Result.Contains("SHELL606 both_axes_repeated=1")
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
Write-Output "SHELL606 folder_and_probe_removed=$removed lock_released=$lockGone"
if (!$ok -or !$removed -or !$lockGone) { Write-Output 'SHELL606 incomplete'; exit 1 }
