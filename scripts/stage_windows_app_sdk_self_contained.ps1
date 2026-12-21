[CmdletBinding()]
param(
    [string] $Version = "2.7.2",
    [ValidateSet("x64", "x86", "arm64")]
    [string] $Architecture = "x64",
    [string] $Destination = (Join-Path $PSScriptRoot "..\app\src-tauri\resources\windows-app-sdk"),
    [string] $ManifestPath = ""
)

$ErrorActionPreference = "Stop"
$nuget = Join-Path $env:USERPROFILE ".nuget\packages"
$foundation = Join-Path $nuget "microsoft.windowsappsdk.foundation\$Version\runtimes-framework\win-$Architecture\native"
if (-not (Test-Path -LiteralPath $foundation -PathType Container)) {
    throw "Windows App SDK Foundation runtime was not found at $foundation. Restore Microsoft.WindowsAppSDK.Foundation $Version first."
}

New-Item -ItemType Directory -Force -Path $Destination | Out-Null
Get-ChildItem -LiteralPath $Destination -Force | Remove-Item -Recurse -Force
Get-ChildItem -LiteralPath $foundation -File | Copy-Item -Destination $Destination -Force

$inventory = Get-ChildItem -LiteralPath $Destination -File | Sort-Object Name | ForEach-Object {
    [ordered]@{ name = $_.Name; bytes = $_.Length; sha256 = (Get-FileHash -LiteralPath $_.FullName -Algorithm SHA256).Hash }
}
$inventory | ConvertTo-Json -Depth 3 | Set-Content -LiteralPath (Join-Path $Destination 'inventory.json') -Encoding utf8

if ($ManifestPath) {
    $fragment = Join-Path $nuget "microsoft.windowsappsdk.foundation\$Version\runtimes-framework\package.appxfragment"
    [xml] $xml = Get-Content -LiteralPath $fragment
    $ns = New-Object System.Xml.XmlNamespaceManager($xml.NameTable)
    $ns.AddNamespace('m', 'http://schemas.microsoft.com/appx/manifest/foundation/windows10')
    $lines = [System.Collections.Generic.List[string]]::new()
    $lines.Add("<?xml version='1.0' encoding='utf-8' standalone='yes'?>")
    $lines.Add("<assembly manifestVersion='1.0' xmlns:asmv3='urn:schemas-microsoft-com:asm.v3' xmlns:winrtv1='urn:schemas-microsoft-com:winrt.v1' xmlns='urn:schemas-microsoft-com:asm.v1'>")
    foreach ($server in $xml.SelectNodes('//m:InProcessServer', $ns)) {
        $dll = $server.Path
        $lines.Add("  <asmv3:file name='$dll'>")
        foreach ($class in $server.SelectNodes('./m:ActivatableClass', $ns)) {
            $name = $class.ActivatableClassId
            $lines.Add("    <winrtv1:activatableClass name='$name' threadingModel='both'/>")
        }
        $lines.Add("  </asmv3:file>")
    }
    $lines.Add('</assembly>')
    $manifestDirectory = Split-Path -Parent $ManifestPath
    New-Item -ItemType Directory -Force -Path $manifestDirectory | Out-Null
    $lines | Set-Content -LiteralPath $ManifestPath -Encoding utf8
    Write-Host "Generated WinRT registration manifest at $ManifestPath"
}
Write-Host "Staged Windows App SDK Foundation $Version ($Architecture) to $Destination"
