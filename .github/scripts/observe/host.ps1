param([Parameter(Mandatory)][ValidateSet('mixed','chrome','firefox')][string]$Series)
$ErrorActionPreference = 'Stop'
# Same desktop checks as the repository's windows-desktop-acceptance.ps1.
function Test-InteractiveDesktop {
    if ($env:RUNNER_ENVIRONMENT -cne 'github-hosted' -or -not [Environment]::UserInteractive -or
        [Diagnostics.Process]::GetCurrentProcess().SessionId -eq 0) { return $false }
    Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
using System.Text;
public static class AcceptanceDesktop {
    [DllImport("user32.dll")] public static extern IntPtr OpenInputDesktop(uint flags, bool inherit, uint access);
    [DllImport("user32.dll")] public static extern bool CloseDesktop(IntPtr desktop);
    [DllImport("user32.dll")] public static extern IntPtr GetProcessWindowStation();
    [DllImport("user32.dll")] public static extern IntPtr GetThreadDesktop(uint tid);
    [DllImport("kernel32.dll")] public static extern uint GetCurrentThreadId();
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] private static extern bool GetUserObjectInformation(
        IntPtr obj, int index, StringBuilder value, int len, out uint used);
    public static string Name(IntPtr handle) {
        var text = new StringBuilder(128);
        uint used;
        return GetUserObjectInformation(handle, 2, text, 256, out used) ? text.ToString() : "";
    }
}
'@
    $desktop = [AcceptanceDesktop]::OpenInputDesktop(0, $false, 1)
    if ($desktop -eq [IntPtr]::Zero) { return $false }
    try {
        $threadDesktop = [AcceptanceDesktop]::GetThreadDesktop([AcceptanceDesktop]::GetCurrentThreadId())
        return [AcceptanceDesktop]::Name([AcceptanceDesktop]::GetProcessWindowStation()) -ceq 'WinSta0' -and
            [AcceptanceDesktop]::Name($threadDesktop) -ceq 'Default' -and
            [AcceptanceDesktop]::Name($desktop) -ceq 'Default'
    } finally {
        $null = [AcceptanceDesktop]::CloseDesktop($desktop)
    }
}

if (!$IsWindows -or !$env:RUNNER_TEMP -or $env:GITHUB_REPOSITORY -cne 'Sprink1eT/adaptive-window-manager' -or
    $env:GITHUB_ACTOR -cne 'Sprink1eT' -or $env:GITHUB_TRIGGERING_ACTOR -cne 'Sprink1eT' -or
    $env:GITHUB_EVENT_NAME -cne 'push' -or $env:GITHUB_RUN_ATTEMPT -cne '1' -or
    $env:GITHUB_REF -cne 'refs/heads/codex/688-blind-layout' -or !(Test-InteractiveDesktop)) {
    throw 'Need an isolated hosted desktop'
}
# On this image unrelated Firefox processes may already be present. Never
# observe them. Only a newly created, single-owner job may supply a target.
if ($Series -cne 'firefox') { throw 'Firefox replay only' }
$existing = @(Get-Process -Name firefox -ErrorAction Ignore | ForEach-Object Id)
'BASE688 preexisting={0}' -f $existing.Count
function Test-Clean {
    $other = @(Get-Process -Name firefox -ErrorAction Ignore | Where-Object { $_.Id -notin $existing })
    return $other.Count -eq 0
}
$python = (Get-Command python.exe -CommandType Application)[0].Source
$root = Join-Path $env:RUNNER_TEMP ('lab688-' + [guid]::NewGuid())
$lock = Join-Path $env:RUNNER_TEMP 'awm-spike-measure.lock'
$guard = $child = $null
$created = $ok = $end = $false
$watch = [Diagnostics.Stopwatch]::new()
try {
    $null = New-Item -ItemType Directory -Path $root
    $created = $true
    $tester = Join-Path $root 'tests.exe'
    $ranker = Join-Path $root 'blind.exe'
    & rustc --version
    & $python --version
    & rustc --edition=2021 --test blind.rs -D warnings -o $tester
    if ($LASTEXITCODE) { throw 'test build' }
    & $tester
    if ($LASTEXITCODE) { throw 'unit tests' }
    & rustc --edition=2021 blind.rs -D warnings -o $ranker
    if ($LASTEXITCODE) { throw 'build' }
    & $python -I -B ./offline.py $ranker
    if ($LASTEXITCODE) { throw 'offline checks' }
    if ((Test-Path "$lock.wait") -or (Test-Path ([IO.Path]::ChangeExtension($lock,'wait')))) {
        throw 'Desktop queued'
    }
    $info = [Diagnostics.ProcessStartInfo]::new($python)
    foreach ($arg in @('-I','-B','-u',"$PSScriptRoot\series.py",$Series,$root,$ranker)) {
        $info.ArgumentList.Add($arg)
    }
    $info.WorkingDirectory = $root
    $info.UseShellExecute = $false
    $info.RedirectStandardOutput = $info.RedirectStandardError = $true
    $guard = [IO.FileStream]::new($lock,'CreateNew','ReadWrite','None',1,[IO.FileOptions]::DeleteOnClose)
    $watch.Start()
    $child = [Diagnostics.Process]::Start($info)
    $stdout = $child.StandardOutput.ReadToEndAsync()
    $null = $child.StandardError.ReadToEndAsync()
    if (!$child.WaitForExit(105000) -or !$stdout.Wait(1500)) { throw 'Timeout' }
    foreach ($line in $stdout.Result.Split([char]10)) {
        $safe = $line.Trim()
        if ($safe -cmatch '^LAB (host|blind|sealed|key|end|fatal) \[[0-9a-zA-Z{}"\[\]_,:.-]+\]$') {
            $safe
            if ($safe.StartsWith('LAB end ')) { $end = $true }
        }
    }
    $ok = $child.ExitCode -eq 0 -and $end
} finally {
    if ($child) {
        if (!$child.HasExited) { $child.Kill($true); $null = $child.WaitForExit(1500) }
        $child.Dispose()
    }
    for ($i = 0; $i -lt 12 -and !(Test-Clean); $i++) { Start-Sleep -Milliseconds 150 }
    $clear = Test-Clean
    try {
        for ($i = 0; $created -and $i -lt 8 -and (Test-Path -LiteralPath $root); $i++) {
            if ([IO.File]::GetAttributes($root) -band [IO.FileAttributes]::ReparsePoint) { break }
            if ($i) { Start-Sleep -Milliseconds 300 }
            try { [IO.Directory]::Delete($root,$true) } catch {}
        }
    } finally {
        if ($guard) { $guard.Dispose() }
    }
    $empty = $created -and !(Test-Path -LiteralPath $root)
    $released = $null -ne $guard -and !(Test-Path -LiteralPath $lock)
    'CHECK688 processes={0} scratch={1} lock={2} elapsed_ms={3}' -f $clear,$empty,$released,$watch.ElapsedMilliseconds
    if (!$clear -or !$empty -or !$released -or $watch.ElapsedMilliseconds -ge 120000) { $ok = $false }
}
if (!$ok) { throw 'Incomplete run or cleanup' }
