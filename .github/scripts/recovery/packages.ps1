# Disposable Windows runner only. Data pins are independent of the live downloads.
# No package manager scripts from the network are evaluated.
function Get-VerifiedExtract([string]$kind,[string]$scratch) {
    if (!$env:RUNNER_TEMP -or $env:RUNNER_ENVIRONMENT -cne 'github-hosted' -or
        $env:GITHUB_REF -cne 'refs/heads/codex/693-first-open' -or
        [IO.Path]::GetDirectoryName($scratch) -ine $env:RUNNER_TEMP.TrimEnd('\') -or
        [IO.Path]::GetFileName($scratch) -notmatch '^recovery-[0-9a-f-]{36}$') { throw 'Wrong host' }
    # Fixed SHA-256 from ScoopInstaller/Extras@72d124f9ee8e87efb428efd0dfb2c10b54ffc02d
    # x64 package bytes only. Vendor's HTTPS distribution URLs, no latest alias.
    switch ($kind) {
        'code' {
            $uri='https://update.code.visualstudio.com/1.151.1/win32-x64-archive/stable'
            $hash='4e6ab3d7468ea9c0aeb743c81a38af44031605be9e410f62d6f830ed5e46d75a'
        }
        'sumatra' {
            $uri='https://www.sumatrapdfreader.org/dl/rel/3.6.1/SumatraPDF-3.6.1-64.zip'
            $hash='98b33a518d42986856d225064b0cd2d3643ecf78cbf84ab873d26cc51877a544'
        }
        'vlc' {
            $uri='https://download.videolan.org/pub/vlc/3.0.24/win64/vlc-3.0.24-win64.7z'
            $hash='1ed59c09152e78aff84663fa76efab26057716576db74332858810e5ef54ae1f'
        }
        'office' {
            $uri='https://download.documentfoundation.org/libreoffice/stable/26.8.4/win/x86_64/LibreOffice_26.8.4_Win_x86-64.msi'
            $hash='ee44cbdb322e78eb730ccc4f6a3363443f71918b8ac7970dd3297a44da4588db'
        }
        default {throw 'No pin'}
    }
    $package="$scratch\package.bin"
    if ($kind -eq 'office') { $package="$scratch\package.msi" }
    $dir="$scratch\unpacked"
    $null=New-Item -ItemType Directory -Path $dir
    $status=& "$env:SystemRoot\System32\curl.exe" --disable --silent --fail --proto '=https' --proto-redir '=https' --location --max-redirs 5 --connect-timeout 15 --max-time 115 --max-filesize 560000000 --output $package --write-out '%{response_code}' $uri
    $code=$LASTEXITCODE
    Write-Host "SOURCE693 $kind $code $status"
    if ($code -or $status -ne '200' -or !(Test-Path -LiteralPath $package -PathType Leaf)) { throw 'Vendor unavailable' }
    if ((Get-FileHash -LiteralPath $package -Algorithm SHA256).Hash -ine $hash) { throw 'Digest mismatch' }
    Write-Host "PIN693 $kind $hash"
    if ($kind -eq 'office') {
        # Native Windows Installer administrative image only. Never /i, no
        # installation into this machine, shell integration or elevated launch.
        $p=Start-Process -FilePath "$env:SystemRoot\System32\msiexec.exe" -ArgumentList @('/a',('"' + $package + '"'),'/qn','/norestart',('TARGETDIR="' + $dir + '"')) -PassThru -Wait
        if ($p.ExitCode) { throw "Temporary image $($p.ExitCode)" }
        $p.Dispose()
    } else {
        & "$env:ProgramFiles\7-Zip\7z.exe" x $package "-o$dir" -bso0 -bse0 -bsp0 -y
        if ($LASTEXITCODE) { throw 'Archive' }
    }
    if ([IO.File]::GetAttributes($dir) -band [IO.FileAttributes]::ReparsePoint) { throw 'Output' }
    return $dir
}
function Get-OnlyImage([string]$folder,[string]$pattern) {
    $list=@(Get-ChildItem -LiteralPath $folder -Recurse -File -Filter $pattern)
    if ($list.Length -ne 1 -or ($list[0].Attributes -band [IO.FileAttributes]::ReparsePoint)) { throw "Unexpected image count $($list.Length)" }
    return $list[0].FullName
}
function Write-OfficeSample([string]$folder,[string]$app) {
    # Self-contained Flat ODF. No external references, formulas, macros, templates or links.
    $head='<?xml version="1.0" encoding="UTF-8"?>'
    $head+='<office:document xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0" xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0" xmlns:table="urn:oasis:names:tc:opendocument:xmlns:table:1.0" office:version="1.2" office:mimetype="application/vnd.oasis.opendocument.'
    if ($app -eq 'writer') {
        $file="$folder\demo.fodt"
        $body='text"><office:body><office:text>'+'<text:p>Sample paragraph for an offline page.</text:p>'*24+'</office:text>'
    } else {
        $file="$folder\demo.fods"
        $body='spreadsheet"><office:body><office:spreadsheet><table:table table:name="A">'
        $row='<table:table-row>'
        for($k=1;$k -le 12;$k++) { $row+='<table:table-cell office:value-type="float" office:value="'+$k+'"><text:p>'+$k+'</text:p></table:table-cell>' }
        $row+='</table:table-row>'
        $body+=$row*20+'</table:table></office:spreadsheet>'
    }
    $xml=$head+$body+'</office:body></office:document>'
    $null=[xml]$xml
    [IO.File]::WriteAllText($file,$xml,[Text.Encoding]::ASCII)
    return $file
}
