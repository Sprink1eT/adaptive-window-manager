param([Parameter(Mandatory)][ValidatePattern('^(seven|notepad|chrome|edge|ise|firefox|cmake|idle|reference)([0-9]{0,2})_(base|swap|bare|watch|audit|pulse|listen|points|still)$')][string]$Series)
$ErrorActionPreference='Stop'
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


if (!$IsWindows -or ![Environment]::Is64BitProcess -or !$env:RUNNER_TEMP -or
    $env:GITHUB_ACTOR -cne 'Sprink1eT' -or $env:GITHUB_TRIGGERING_ACTOR -cne 'Sprink1eT' -or
    $env:GITHUB_REPOSITORY -cne 'Sprink1eT/adaptive-window-manager' -or
    $env:GITHUB_REF -cne 'refs/heads/codex/692-first-layout' -or $env:GITHUB_EVENT_NAME -cne 'push' -or
    $env:GITHUB_RUN_ATTEMPT -cne '1' -or !(Test-InteractiveDesktop)) { throw 'Wrong environment' }
$root = Join-Path $env:RUNNER_TEMP ('layout-' + [guid]::NewGuid())
$lock = Join-Path $env:RUNNER_TEMP 'awm-spike-measure.lock'
$child = $guard = $null
$timer = [Diagnostics.Stopwatch]::new()
$made = $ok = $done = $restored = $exited = $false
try {
    $null = New-Item -ItemType Directory -Path $root
    $made = $true
    $probe = "$root\layout.exe"
    $unit = "$root\unit.exe"
    & rustc --version
    & rustc --edition=2021 --test replay.rs -D warnings -o $unit
    if ($LASTEXITCODE) { throw 'Unit build' }
    & $unit
    if ($LASTEXITCODE) { throw 'Tests' }
    & rustc --edition=2021 main.rs -D warnings -O -o $probe
    if ($LASTEXITCODE) { throw 'Build' }
    $system = "$env:SystemRoot\System32"
    $profileDir = "$root\profile"
    $null = New-Item -ItemType Directory -Path $profileDir
    $extra = @()
    $case,$mode=$Series.Split('_')
    $kind=$case -replace '[0-9]+$',''
    $reference=$kind -eq 'reference'
    $edge=$kind -eq 'edge'
    if ($edge) { $kind='chrome' }
    $trialSize=0
    if ($case -match '([0-9]+)$') { $trialSize=[int]$Matches[1] }
    if ($trialSize -gt 60 -and $kind -ne 'notepad') { throw 'Input' }
    if ($kind -eq 'chrome' -and $trialSize -gt 10) { throw 'Tabs' }
    switch ($kind) {
        'reference' {
            $extra=@([string]$trialSize)
            $exe = "$root\reference.exe"
            $fw = "$env:SystemRoot\Microsoft.NET\Framework64\v4.0.30319"
            & "$fw\csc.exe" /nologo /platform:x64 /target:winexe "/out:$exe" "/r:$fw\WPF\PresentationCore.dll" "/r:$fw\WPF\PresentationFramework.dll" "/r:$fw\WPF\WindowsBase.dll" "/r:$fw\System.Xaml.dll" "$PSScriptRoot\reference.cs"
            if ($LASTEXITCODE) { throw 'Reference' }
        }
        'chrome' {
            $exe="$env:ProgramFiles\Google\Chrome\Application\chrome.exe"
            if ($edge) {
                $exe=Join-Path ${env:ProgramFiles(x86)} 'Microsoft\Edge\Application\msedge.exe'
                if (!(Test-Path -LiteralPath $exe)) { $exe="$env:ProgramFiles\Microsoft\Edge\Application\msedge.exe" }
            }
            if (!$trialSize) { $trialSize=5 }
            $extra=@('--no-first-run','--no-default-browser-check','--disable-background-networking',
                '--disable-background-mode','--disable-default-apps','--disable-extensions',
                '--disable-component-update','--disable-sync','--disable-domain-reliability',
                '--no-pings','--disable-quic','--metrics-recording-only',
                '--proxy-server=http://127.0.0.1:9','--host-resolver-rules=MAP * ~NOTFOUND',
                '--window-size=960,620','--window-position=8,8',"--user-data-dir=$profileDir") + @('about:blank')*$trialSize
        }
        'firefox' {
            $exe="$env:ProgramFiles\Mozilla Firefox\firefox.exe"
            @'
user_pref("browser.shell.checkDefaultBrowser",false);
user_pref("browser.aboutwelcome.enabled",false);
user_pref("browser.startup.homepage_override.mstone","ignore");
user_pref("browser.startup.page",0);
user_pref("datareporting.policy.dataSubmissionEnabled",false);
user_pref("network.proxy.type",1);
user_pref("network.proxy.http","127.0.0.1");
user_pref("network.proxy.http_port",9);
user_pref("network.proxy.ssl","127.0.0.1");
user_pref("network.proxy.ssl_port",9);
'@ | Set-Content -LiteralPath "$profileDir\user.js" -Encoding ascii
            $extra=@('-no-remote','-new-instance','-wait-for-browser','-offline','-profile',$profileDir,
                '-width','960','-height','620','-left','10','-top','10') + @('about:blank')*5
        }
        'notepad' {
            $exe="$system\notepad.exe"
            $extra=@("$root\sample.txt")
            $columns=if ($trialSize -ge 50) {150} elseif ($trialSize -ge 25) {70} else {30}
            if (!$trialSize) { $columns=70; $trialSize=22 }
            [IO.File]::WriteAllLines($extra[0],[string[]](@('x'*$columns)*$trialSize))
        }
        'seven' {
            $exe="$env:ProgramFiles\7-Zip\7zFM.exe"
            $extra=@("$root\items")
            $null=New-Item -ItemType Directory -Path $extra[0]
            if (!$trialSize) { $trialSize=11 }
            foreach ($n in 1..$trialSize) { [IO.File]::WriteAllText("$root\items\item$n.txt",'') }
        }
        'ise' { $exe="$system\WindowsPowerShell\v1.0\powershell_ise.exe"; $extra=@('-NoProfile') }
        'cmake' {
            $exe="$env:ProgramFiles\CMake\bin\cmake-gui.exe"
            if (!(Test-Path -LiteralPath $exe)) { $exe=Join-Path (Split-Path (Get-Command cmake.exe)[0].Source) 'cmake-gui.exe' }
        }
        'idle' {
            $exe=Join-Path (Split-Path (Get-Command python.exe -CommandType Application)[0].Source) 'pythonw.exe'
            [IO.File]::WriteAllText("$root\blank.py",'')
            $extra=@('-I','-B','-m','idlelib','-n','-e',"$root\blank.py")
        }
    }
    if (!(Test-Path -LiteralPath $exe -PathType Leaf)) { throw 'Unavailable' }
    $v=[Diagnostics.FileVersionInfo]::GetVersionInfo($exe)
    'BUILD692 {0}.{1}.{2}.{3}' -f $v.FileMajorPart,$v.FileMinorPart,$v.FileBuildPart,$v.FilePrivatePart
    $name=[IO.Path]::GetFileNameWithoutExtension($exe)
    $prior=@(Get-Process -Name $name -ErrorAction Ignore | ForEach-Object Id)
    $info=[Diagnostics.ProcessStartInfo]::new($probe)
    $info.WorkingDirectory=$root
    $info.UseShellExecute=$false
    $info.RedirectStandardOutput=$info.RedirectStandardError=$true
    $info.Environment.Clear()
    foreach ($key in @('SystemRoot','WINDIR','SystemDrive','ComSpec','PATH','PATHEXT','ProgramFiles','ProgramFiles(x86)',
        'CommonProgramFiles','ProgramData','USERPROFILE','LOCALAPPDATA','APPDATA','HOMEDRIVE','HOMEPATH',
        'USERNAME','OS','PROCESSOR_ARCHITECTURE','RUNNER_ENVIRONMENT','GITHUB_REPOSITORY','GITHUB_REF',
        'GITHUB_RUN_ATTEMPT','GITHUB_EVENT_NAME','GITHUB_ACTOR','GITHUB_TRIGGERING_ACTOR')) {
        $value = [Environment]::GetEnvironmentVariable($key)
        if ($value) { $info.Environment[$key]=$value }
    }
    foreach ($key in @('HOME','TMP','TEMP')) { $info.Environment[$key]=$root }
    $info.ArgumentList.Add($mode)
    $info.ArgumentList.Add($exe)
    foreach ($arg in $extra) { $info.ArgumentList.Add($arg) }
    if ((Test-Path "$lock.wait") -or (Test-Path ([IO.Path]::ChangeExtension($lock,'wait')))) { throw 'Queued' }
    $guard=[IO.FileStream]::new($lock,'CreateNew','ReadWrite','None',1,[IO.FileOptions]::DeleteOnClose)
    $timer.Start()
    $child=[Diagnostics.Process]::Start($info)
    $stdout=$child.StandardOutput.ReadToEndAsync()
    $null=$child.StandardError.ReadToEndAsync()
    if (!$child.WaitForExit(104000) -or !$stdout.Wait(1200)) { throw 'Deadline' }
    $sealed=$false
    $steps=0
    foreach ($line in $stdout.Result.Split([char]10)) {
        $safe=$line.Trim()
        if ($safe -cmatch '^LAB (BEGIN|STEP|RESTORE|READ|NATIVE|AUX|WIDTHS|ASK|COLD|GROUP|GOAL|PRE|VOTE|SEAL|TRACE|EXIT|DONE|EVENTS|SCENE|STATUS|HR|FALLBACK|FIT|METRICS|UI|BIND|UNBIND|SUB|HIT|BAND|ALT|LEGACY|ROLE|AT) [0-9 ,-]+$' -or
            $safe -cmatch '^LAB STOP [a-z-]+$') {
            $safe
            if ($safe.StartsWith('LAB SEAL 0 ')) { $sealed=$true }
            if ($safe.StartsWith('LAB STEP ')) {
                if ($steps -gt 0 -and !$sealed -and $mode -ne 'bare') { throw 'Missing seal' }
                $steps++
            }
            if ($safe -ceq 'LAB DONE 1') { $done=$true }
            if ($safe.StartsWith('LAB RESTORE 1 ')) { $restored=$true }
            if ($safe.StartsWith('LAB EXIT 1 ')) { $exited=$true }
        }
    }
    $ok=$steps -eq 19 -and $child.ExitCode -eq 0 -and $done -and $restored -and $exited
    if ($ok -and $reference) {
        $log=Join-Path $root 'truth.dat'
        $lines=[IO.File]::ReadAllLines($log)
        if ($lines.Length -lt 5 -or $lines.Length -gt 1200) { throw 'Label count' }
        $seen=@{}
        foreach($v in $lines){
            if ($v -cmatch '^ORACLE( -?[0-9]+){15}$') { $v;continue }
            if ($v -cnotmatch '^LABEL( -?[0-9]+){6}$') { throw 'Label' }
            if (!$seen.ContainsKey($v)) { $v;$seen[$v]=$true }
        }
    }
} finally {
    if ($child) {
        if (!$child.HasExited) { $child.Kill($true); $null=$child.WaitForExit(1400) }
        $child.Dispose()
    }
    try {
        $clear=$false
        for ($i=0; $i -lt 15 -and $name; $i++) {
            if (!(Get-Process -Name $name -ErrorAction Ignore | Where-Object { $_.Id -notin $prior })) {
                $clear=$true
                break
            }
            Start-Sleep -Milliseconds 160
        }
        for ($i=0; $made -and $i -lt 10 -and (Test-Path -LiteralPath $root); $i++) {
            if ([IO.File]::GetAttributes($root) -band [IO.FileAttributes]::ReparsePoint) { break }
            if ($i) { Start-Sleep -Milliseconds 300 }
            try { [IO.Directory]::Delete($root,$true) } catch {}
        }
    } finally {
        if ($guard) { $guard.Dispose() }
    }
    $empty=$made -and !(Test-Path -LiteralPath $root)
    $released=$null -ne $guard -and !(Test-Path -LiteralPath $lock)
    'CHECK692 processes={0} scratch={1} lock={2} elapsed_ms={3}' -f $clear,$empty,$released,$timer.ElapsedMilliseconds
    if (!$clear -or !$empty -or !$released -or $timer.ElapsedMilliseconds -ge 120000) { $ok=$false }
}
if (!$ok) { throw 'Incomplete experiment' }
