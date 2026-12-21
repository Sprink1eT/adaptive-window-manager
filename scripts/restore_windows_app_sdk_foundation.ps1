[CmdletBinding()]
param(
    [string] $Version = "2.7.2",
    [string] $PackageRoot = (Join-Path $env:USERPROFILE ".nuget\packages\microsoft.windowsappsdk.foundation")
)

$ErrorActionPreference = "Stop"
$versionRoot = Join-Path $PackageRoot $Version
$metadata = Join-Path $versionRoot "metadata\Microsoft.Windows.AppNotifications.winmd"
$native = Join-Path $versionRoot "runtimes-framework\win-x64\native\Microsoft.WindowsAppRuntime.dll"

if ((Test-Path -LiteralPath $metadata -PathType Leaf) -and
    (Test-Path -LiteralPath $native -PathType Leaf)) {
    Write-Host "Windows App SDK Foundation $Version already exists at $versionRoot"
    exit 0
}

$tempRoot = Join-Path ([System.IO.Path]::GetTempPath()) ("awm-windowsappsdk-" + [Guid]::NewGuid())
$archive = Join-Path $tempRoot "foundation.nupkg"
try {
    New-Item -ItemType Directory -Force -Path $tempRoot | Out-Null
    $uri = "https://api.nuget.org/v3-flatcontainer/microsoft.windowsappsdk.foundation/$Version/microsoft.windowsappsdk.foundation.$Version.nupkg"
    Write-Host "Downloading Windows App SDK Foundation $Version"
    Invoke-WebRequest -Uri $uri -OutFile $archive
    New-Item -ItemType Directory -Force -Path $versionRoot | Out-Null
    Expand-Archive -LiteralPath $archive -DestinationPath $versionRoot -Force
    if (!(Test-Path -LiteralPath $metadata -PathType Leaf) -or
        !(Test-Path -LiteralPath $native -PathType Leaf)) {
        throw "Downloaded Foundation package is missing metadata or x64 native runtime files."
    }
    Write-Host "Restored Windows App SDK Foundation $Version to $versionRoot"
}
finally {
    if (Test-Path -LiteralPath $tempRoot) {
        Remove-Item -LiteralPath $tempRoot -Recurse -Force
    }
}

