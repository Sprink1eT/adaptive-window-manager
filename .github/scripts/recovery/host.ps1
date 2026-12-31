param([Parameter(Mandatory)][ValidatePattern('^(light_|normal_)?(seven|note|paint|chdoc|fxdoc|eddoc|ise|config|cmake|ilview|chpdf|fxpdf|edpdf|terminal|code|vlc|sumatra|calc|writer|forms|embed|swing|wpf)_[0-9]{1,3}_[0-9]{3,4}_[0-9]{3,4}$')][string]$Series)
$ErrorActionPreference='Stop'
. "$PSScriptRoot\check.ps1"
$root = Join-Path $env:RUNNER_TEMP ('recovery-' + [guid]::NewGuid())
$lock = Join-Path $env:RUNNER_TEMP 'awm-spike-measure.lock'
$child = $guard = $null
$timer = [Diagnostics.Stopwatch]::new()
$made = $ok = $done = $restored = $exited = $false
try {
    $null = New-Item -ItemType Directory -Path $root
    $made = $true
    $probe = "$root\recovery.exe"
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
    $extra=@()
    $channel=if ($Series.StartsWith('light_')) { 'light' } elseif ($Series.StartsWith('normal_')) { 'normal' } else { 'full' }
    $kind,$test,$w,$h=($Series -replace '^(light_|normal_)','').Split('_')
    $n=[int]$test
    $pf86=[Environment]::GetEnvironmentVariable('ProgramFiles(x86)')
    $fw="$env:SystemRoot\Microsoft.NET\Framework64\v4.0.30319"
    $sdk="$pf86\Microsoft SDKs\Windows\v10.0A\bin\NETFX 4.8 Tools"
    $oracle=$false
    $image=$null
    if ($kind -match 'pdf$' -or $kind -eq 'sumatra') {
        & rustc --edition=2021 paper.rs -D warnings -o "$root\paper.exe"
        if ($LASTEXITCODE) { throw 'Local fixture' }
        & "$root\paper.exe" "$root\demo.pdf"
        if ($LASTEXITCODE) { throw 'Local document' }
        $page=([uri]::new("$root\demo.pdf")).AbsoluteUri
    }
    if ($kind -match 'doc$') {
        if ($n -gt 100) { throw 'Workload' }
        $src=@('//! A compact collection of operations.','pub enum Mode {A,B,C}','pub mod data {}','pub struct Group(pub u32);','pub trait View {}')
        1..$n | ForEach-Object { $src+="pub fn item_$_() {}" }
        [IO.File]::WriteAllLines("$root\demo.rs",[string[]]$src)
        & rustdoc --edition=2021 -o "$root\doc" "$root\demo.rs"
        if ($LASTEXITCODE) { throw 'Documentation' }
        $page=([uri]::new("$root\doc\demo\index.html")).AbsoluteUri
    }
    if ($kind -match '^(ch|ed|fx)(doc|pdf)$') {
        if (!$page) { throw 'Content' }
        if ($kind.StartsWith('fx')) {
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
                '-width',$w,'-height',$h,'-left','14','-top','14',$page)
        } else {
            $exe="$env:ProgramFiles\Google\Chrome\Application\chrome.exe"
            if ($kind.StartsWith('ed')) {
                $exe="$pf86\Microsoft\Edge\Application\msedge.exe"
                if (!(Test-Path -LiteralPath $exe)) { $exe="$env:ProgramFiles\Microsoft\Edge\Application\msedge.exe" }
            }
            $extra=@('--no-first-run','--no-default-browser-check','--disable-background-networking',
                '--disable-background-mode','--disable-default-apps','--disable-extensions',
                '--disable-component-update','--disable-sync','--disable-domain-reliability',
                '--no-pings','--disable-quic','--metrics-recording-only',
                '--proxy-server=http://127.0.0.1:9','--host-resolver-rules=MAP * ~NOTFOUND',
                "--window-size=$w,$h",'--window-position=14,14',"--user-data-dir=$profileDir",$page)
        }
    }
    if ($kind -in @('code','vlc','sumatra','calc','writer')) {
        . "$PSScriptRoot\packages.ps1"
        $bundle=if ($kind -in @('calc','writer')) {'office'} else {$kind}
        $dir=Get-VerifiedExtract $bundle $root
        switch ($bundle) {
            'code' {
                $exe=Get-OnlyImage $dir 'Code.exe'
                $null=New-Item -ItemType Directory -Path "$profileDir\User"
                $null=New-Item -ItemType Directory -Path "$root\extensions"
                # Only a geometry fixture in a new disposable profile. Never an existing installation.
                $store=New-Item -ItemType Directory -Path "$profileDir\User\globalStorage"
                $initial=@{windowsState=@{lastActiveWindow=@{uiState=@{width=[int]$w;height=[int]$h;x=16;y=20;mode=1}};openedWindows=@()}}
                [IO.File]::WriteAllText("$store\storage.json",($initial | ConvertTo-Json -Depth 6))
                $settings='{"update.mode":"none","workbench.startupEditor":"none","extensions.autoCheckUpdates":false,"extensions.autoUpdate":false,"telemetry.telemetryLevel":"off","workbench.enableExperiments":false,"window.restoreWindows":"none"}'
                [IO.File]::WriteAllText("$profileDir\User\settings.json",$settings)
                [IO.File]::WriteAllLines("$root\sample.txt",[string[]](@('x'*82)*$n))
                $extra=@('--new-window','--disable-extensions','--skip-welcome','--skip-release-notes','--disable-telemetry',
                    '--disable-background-networking','--proxy-server=http://127.0.0.1:9',
                    "--user-data-dir=$profileDir","--extensions-dir=$root\extensions","$root\sample.txt")
            }
            'vlc' {
                $exe=Get-OnlyImage $dir 'vlc.exe'
                $null=New-Item -ItemType Directory -Path (Join-Path (Split-Path $exe) 'portable')
                $extra=@('--ignore-config','--no-qt-privacy-ask','--no-qt-updates-notif','--no-one-instance','--no-audio')
            }
            'sumatra' {
                $exe=Get-OnlyImage $dir 'SumatraPDF*.exe'
                [IO.File]::WriteAllLines("$profileDir\SumatraPDF-settings.txt",[string[]]@("CheckForUpdates = false","WindowPos = 16 20 $w $h"))
                $extra=@('-appdata',$profileDir,'-restrict',"$root\demo.pdf")
            }
            'office' {
                $exe=Get-OnlyImage $dir 'soffice.exe'
                $image=Get-OnlyImage $dir 'soffice.bin'
                if ((Split-Path $image) -ine (Split-Path $exe)) { throw 'Office images' }
                $data=Write-OfficeSample $root $kind
                $profileUri=([uri]::new($profileDir)).AbsoluteUri
                $user="$profileDir\user"
                $null=New-Item -ItemType Directory -Path $user
                $settings='<?xml version="1.0" encoding="UTF-8"?><oor:items xmlns:oor="http://openoffice.org/2001/registry"><item oor:path="/org.openoffice.Office.Jobs/Jobs/org.openoffice.Office.Jobs:Job[&apos;UpdateCheck&apos;]/Arguments"><prop oor:name="AutoCheckEnabled" oor:op="fuse"><value>false</value></prop></item></oor:items>'
                $factory=if ($kind -eq 'calc') { 'com.sun.star.sheet.SpreadsheetDocument' } else { 'com.sun.star.text.TextDocument' }
                $item='<item oor:path="/org.openoffice.Setup/Office/Factories/org.openoffice.Setup:Factory[&apos;'+$factory+'&apos;]"><prop oor:name="ooSetupFactoryWindowAttributes" oor:op="fuse"><value>24,52,'+$w+','+$h+';1;0,0,0,0;</value></prop></item>'
                $settings=$settings.Replace('</oor:items>',($item+'</oor:items>'))
                $null=[xml]$settings
                [IO.File]::WriteAllText("$user\registrymodifications.xcu",$settings)
                $extra=@("-env:UserInstallation=$profileUri",'--nologo','--norestore','--nodefault','--nofirststartwizard',$data)
            }
        }
    }
    switch ($kind) {
        'note' {
            $exe="$system\notepad.exe"
            $extra=@("$root\sample.txt")
            $columns=if ($n -ge 50) {150} elseif ($n -ge 25) {84} else {62}
            [IO.File]::WriteAllLines($extra[0],[string[]](@('x'*$columns)*$n))
        }
        'seven' {
            $exe="$env:ProgramFiles\7-Zip\7zFM.exe"
            $extra=@("$root\items")
            $null=New-Item -ItemType Directory -Path $extra[0]
            for ($j=0; $j -lt $n; $j++) { [IO.File]::WriteAllText("$root\items\item$j.txt",'') }
        }
        'paint' {
            $exe="$system\mspaint.exe"
            $extra=@("$root\demo.bmp")
            $canvas=[Drawing.Bitmap]::new(10*$n,6*$n)
            try { $canvas.Save($extra[0],[Drawing.Imaging.ImageFormat]::Bmp) } finally { $canvas.Dispose() }
        }
        'terminal' {
            $exe="$env:ProgramFiles\Git\usr\bin\mintty.exe"
            if (!(Test-Path -LiteralPath "$env:ProgramFiles\Git\usr\bin\printf.exe")) { throw 'Console fixture' }
            $extra=@('-d','-p','14,14','-s','60,18','-h','always','-e','/usr/bin/printf',('x'*$n))
        }
        'swing' {
            $exe="$env:JAVA_HOME\bin\javaw.exe"
            & "$env:JAVA_HOME\bin\javac.exe" -encoding UTF-8 -d $root "$PSScriptRoot\DesktopGrid.java"
            if ($LASTEXITCODE) { throw 'Swing fixture' }
            $extra=@('-classpath',$root,'DesktopGrid',$w,$h)
        }
        'forms' {
            $oracle=$true
            $exe="$root\split.exe"
            & "$fw\csc.exe" /nologo /platform:x64 /target:winexe "/out:$exe" "/r:$fw\System.Windows.Forms.dll" "/r:$fw\System.Drawing.dll" "$PSScriptRoot\split.cs"
            if ($LASTEXITCODE) { throw 'Reference build' }
            $extra=@($w,$h,$test)
        }
        'embed' {
            $oracle=$true
            $ide="$env:ProgramFiles\Microsoft Visual Studio\18\Enterprise\Common7\IDE"
            # Use only the SDK that came with the official hosted image.
            foreach ($component in @('Microsoft.Web.WebView2.Core','Microsoft.Web.WebView2.WinForms','WebView2Loader')) {
                $hits=Get-ChildItem -LiteralPath $ide -Recurse -File -Filter "$component.dll" -ErrorAction Ignore
                $chosen=$null
                foreach ($hit in $hits) {
                    if ($hit.VersionInfo.FileVersion -notlike '1.0.2903.4*') { continue }
                    if ($component -eq 'WebView2Loader') {
                        $buf=[IO.File]::ReadAllBytes($hit.FullName)
                        $offset=[BitConverter]::ToInt32($buf,60)
                        if ([BitConverter]::ToUInt16($buf,($offset+4)) -ne 34404) { continue }
                    }
                    $chosen=$hit
                    break
                }
                if (!$chosen) { throw "Missing pinned x64 component $component" }
                Copy-Item -LiteralPath $chosen.FullName -Destination "$root\$component.dll"
            }
            $exe="$root\embed.exe"
            Copy-Item -LiteralPath "$PSScriptRoot\work.html" -Destination "$root\work.html"
            & "$fw\csc.exe" /nologo /platform:x64 /target:winexe "/out:$exe" "/r:$root\Microsoft.Web.WebView2.Core.dll" "/r:$root\Microsoft.Web.WebView2.WinForms.dll" "/r:$fw\System.Windows.Forms.dll" "/r:$fw\System.Drawing.dll" "$PSScriptRoot\embed.cs"
            if ($LASTEXITCODE) { throw 'Reference build' }
            $extra=@($w,$h,$test)
        }
        'config' { $exe="$sdk\SvcConfigEditor.exe" }
        'ilview' {
            $exe="$sdk\ildasm.exe"
            [IO.File]::WriteAllText("$root\demo.cs",'public sealed class Demo {public int Count;}')
            & "$fw\csc.exe" /nologo /target:library "/out:$root\demo.dll" "$root\demo.cs"
            if ($LASTEXITCODE) { throw 'Fixture' }
            $extra=@("$root\demo.dll")
        }
        'cmake' { $exe="$env:ProgramFiles\CMake\bin\cmake-gui.exe" }
        'ise' { $exe="$system\WindowsPowerShell\v1.0\powershell_ise.exe"; $extra=@('-NoProfile') }
    }
    if (!(Test-Path -LiteralPath $exe -PathType Leaf)) { throw 'Unavailable' }
    if (!$image) { $image=$exe }
    $v=[Diagnostics.FileVersionInfo]::GetVersionInfo($exe)
    'BUILD693 {0}.{1}.{2}.{3}' -f $v.FileMajorPart,$v.FileMinorPart,$v.FileBuildPart,$v.FilePrivatePart
    $name=[IO.Path]::GetFileNameWithoutExtension($image)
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
    $info.ArgumentList.Add([string]$w)
    $info.ArgumentList.Add([string]$h)
    $info.ArgumentList.Add($image)
    $info.ArgumentList.Add($channel)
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
    $planned=0
    foreach ($line in $stdout.Result.Split([char]10)) {
        $safe=$line.Trim()
        if ($safe -cmatch '^LAB (FOUND|POINT|AFTER|REVISIT|FAST|ROOTS|SLOTS|DOWN|RAIL|LIGHT|CLOCK|WALK|HINT|EARLY|ROOM|BEGIN|STEP|RESTORE|AUX|COST|OBS|LOCAL|ITEM|PLAN|GOAL|SEAL|STILL|HR|EXIT|DONE) [0-9 ,-]+$' -or
            $safe -cmatch '^LAB STOP [a-z-]+$') {
            $safe
            if ($safe -cmatch '^LAB SEAL 0 ([0-9]+) ') { $sealed=$true;$planned=[int]$Matches[1] }
            if ($safe.StartsWith('LAB STEP ')) {
                if ($steps -gt 0 -and !$sealed) { throw 'Missing seal' }
                $steps++
            }
            if ($safe -ceq 'LAB DONE 1') { $done=$true }
            if ($safe.StartsWith('LAB RESTORE 1 ')) { $restored=$true }
            if ($safe.StartsWith('LAB EXIT 1 ')) { $exited=$true }
        }
    }
    $ok=$steps -eq $planned -and $steps -ge 6 -and $child.ExitCode -eq 0 -and $done -and $restored -and $exited
    if ($kind -eq 'swing') {
        $data=[IO.File]::ReadAllLines("$root\truth.dat")
        if ($data.Length -lt 2 -or $data.Length -gt 1200) { throw 'Swing data' }
        foreach($row in $data) {
            if ($row -cnotmatch '^LABEL( [0-9]+){10}$') { throw 'Swing label' }
            $row
        }
    }
    if ($oracle) {
        $count=0
        $truth="$root\truth.dat"
        if (Test-Path -LiteralPath $truth -PathType Leaf) {
            foreach($line in [IO.File]::ReadAllLines($truth)) {
                if ($line -cmatch '^PROOF( -?[0-9]+){6,8}$') { $line;continue }
                $pattern=if ($kind -eq 'embed') {'^ORACLE( -?[0-9]+){21}$'} else {'^ORACLE( -?[0-9]+){19}$'}
                if ($line -cnotmatch $pattern) { throw 'Reference data' }
                $line
                $count++
            }
        }
        if ($count -lt 3 -or $count -gt 2200) { throw 'Label count' }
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
    'CHECK693 processes={0} scratch={1} lock={2} elapsed_ms={3}' -f $clear,$empty,$released,$timer.ElapsedMilliseconds
    if (!$clear -or !$empty -or !$released -or $timer.ElapsedMilliseconds -ge 120000) { $ok=$false }
}
if (!$ok) { throw 'Incomplete experiment' }
