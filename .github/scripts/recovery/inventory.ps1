$ErrorActionPreference='Stop'
. "$PSScriptRoot\check.ps1"
# Only explicitly named products / dependencies on a clean hosted image.
# No user folders, process discovery, installed-app registry, window creation or UIA.
$p=$env:ProgramFiles
$x=[Environment]::GetEnvironmentVariable('ProgramFiles(x86)')
$w="$env:WINDIR\System32"
$vs="$p\Microsoft Visual Studio\18\Enterprise\Common7\IDE"
$sdk="$x\Microsoft SDKs\Windows\v10.0A\bin\NETFX 4.8 Tools"
$git="$p\Git"
'PLATFORM693 os={0} image={1} version={2} desktop=1' -f ([Environment]::OSVersion.Version),$env:ImageOS,$env:ImageVersion
function Find-Binary([string]$key,[string[]]$locations) {
    foreach ($path in $locations) {
        if (!$path) { continue }
        $match=Get-Item -Path $path -ErrorAction Ignore | Where-Object { !$_.PSIsContainer } | Select-Object -First 1
        if (!$match) { continue }
        $info=[Diagnostics.FileVersionInfo]::GetVersionInfo($match.FullName)
        'CAP693 {0} 1 {1}.{2}.{3}.{4}' -f $key,$info.FileMajorPart,$info.FileMinorPart,$info.FileBuildPart,$info.FilePrivatePart
        return
    }
    "CAP693 $key 0 -"
}
$fixed=[ordered]@{
    zip="$p\7-Zip\7zFM.exe"
    note="$w\notepad.exe"
    paint="$w\mspaint.exe"
    wordpad="$p\Windows NT\Accessories\wordpad.exe"
    media="$p\Windows Media Player\wmplayer.exe"
    magnify="$w\Magnify.exe"
    charm="$w\charmap.exe"
    draw="$p\Inkscape\bin\inkscape.exe"
    image="$p\GIMP*\bin\gimp-*.exe"
    vlc="$p\VideoLAN\VLC\vlc.exe"
    pdf=@("$p\Adobe\Acrobat*\Acrobat\Acrobat.exe","$x\Adobe\Acrobat*\Reader\AcroRd32.exe")
    libre=@("$p\LibreOffice\program\soffice.exe","$x\LibreOffice\program\soffice.exe")
    word=@("$p\Microsoft Office\root\Office*\WINWORD.EXE","$x\Microsoft Office\root\Office*\WINWORD.EXE")
    excel=@("$p\Microsoft Office\root\Office*\EXCEL.EXE","$x\Microsoft Office\root\Office*\EXCEL.EXE")
    powerpoint=@("$p\Microsoft Office\root\Office*\POWERPNT.EXE","$x\Microsoft Office\root\Office*\POWERPNT.EXE")
    thunder="$p\Mozilla Thunderbird\thunderbird.exe"
    zoom="$p\Zoom\bin\Zoom.exe"
    wechat=@("$p\Tencent\WeChat\WeChat.exe","$x\Tencent\WeChat\WeChat.exe","$p\Tencent\Weixin\Weixin.exe")
    steam="$x\Steam\Steam.exe"
    autocad="$p\Autodesk\AutoCAD*\acad.exe"
    blender="$p\Blender Foundation\Blender*\blender.exe"
    qt="$p\CMake\bin\cmake-gui.exe"
    ise="$w\WindowsPowerShell\v1.0\powershell_ise.exe"
    chrome="$p\Google\Chrome\Application\chrome.exe"
    edge=@("$x\Microsoft\Edge\Application\msedge.exe","$p\Microsoft\Edge\Application\msedge.exe")
    fox="$p\Mozilla Firefox\firefox.exe"
    webview=@("$x\Microsoft\EdgeWebView\Application\*\msedgewebview2.exe","$p\Microsoft\EdgeWebView\Application\*\msedgewebview2.exe")
    iehost="$w\ieframe.dll"
    code="$p\Microsoft VS Code\Code.exe"
    notepadpp="$p\Notepad++\notepad++.exe"
    vs="$vs\devenv.exe"
    blend="$vs\Blend.exe"
    wcfclient="$vs\WcfTestClient.exe"
    svcconfig="$sdk\SvcConfigEditor.exe"
    ildasm="$sdk\ildasm.exe"
    winsdk="$x\Windows Kits\10\bin\*\x64\inspect.exe"
    rich="$w\msftedit.dll"
    jconsole="$env:JAVA_HOME\bin\jconsole.exe"
    swing="$env:JAVA_HOME\bin\javaw.exe"
    wish="$git\mingw64\bin\wish.exe"
    gitgui="$git\mingw64\bin\git-gui.exe"
    gitk=@("$git\cmd\gitk.exe","$git\mingw64\bin\gitk.exe","$git\mingw64\bin\gitk")
    mintty="$git\usr\bin\mintty.exe"
    pgadmin="$p\PostgreSQL\*\pgAdmin 4\runtime\pgAdmin4.exe"
    workbench="$p\MySQL\MySQL Workbench*\MySQLWorkbench.exe"
    ssms=@("$p\Microsoft SQL Server Management Studio*\Common7\IDE\Ssms.exe","$x\Microsoft SQL Server Management Studio*\Common7\IDE\Ssms.exe")
    winmerge="$p\WinMerge\WinMergeU.exe"
    winforms="$env:WINDIR\Microsoft.NET\Framework64\v4.0.30319\System.Windows.Forms.dll"
    wpf="$env:WINDIR\Microsoft.NET\Framework64\v4.0.30319\WPF\PresentationFramework.dll"
    winui="$w\Windows.UI.Xaml.dll"
    framework="$w\Windows.ApplicationModel.dll"
    wmpocx="$w\wmp.dll"
    pdfview="$w\Windows.Data.Pdf.dll"
    xamltools="$vs\CommonExtensions\Microsoft\XamlDiagnostics\XamlDiagnostics.dll"
}
foreach($kv in $fixed.GetEnumerator()){ Find-Binary $kv.Key $kv.Value }
foreach($name in @('rustdoc','javac','pythonw','cmake-gui','Code','gitk','git-gui','dotnet','wt')){
    $hit=Get-Command "$name.exe" -CommandType Application -ErrorAction Ignore | Select-Object -First 1
    Find-Binary "path-$name" @($hit.Source)
}
# Only within the preinstalled VS IDE, look for three specified embeddable components.
foreach($name in @('WebView2Loader','Microsoft.Web.WebView2.WinForms','Microsoft.Web.WebView2.Core','Microsoft.UI.Xaml','CefSharp.WinForms')){
    $file=Get-ChildItem -LiteralPath $vs -Recurse -File -Filter "$name.dll" -ErrorAction Ignore | Select-Object -First 1
    Find-Binary "sdk-$name" @($file.FullName)
}
foreach($app in @('Microsoft.WindowsCalculator','Microsoft.WindowsTerminal','Microsoft.Windows.Photos','Microsoft.WindowsNotepad','Microsoft.Paint','Microsoft.WindowsAppRuntime*','MSTeams','Microsoft.OutlookForWindows')){
    try {
        $pkg=Get-AppxPackage -Name $app -ErrorAction Stop | Select-Object -First 1
        if ($pkg) { "PKG693 $app 1 $($pkg.Version)" } else { "PKG693 $app 0 -" }
    } catch { "PKG693 $app -1 -" }
}
