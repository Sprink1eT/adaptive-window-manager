# 仅供 #283 的 x64 探针使用。依赖只解到自己的 target，不修改用户的 NuGet 缓存。
$ErrorActionPreference = 'Stop'
if ($PSVersionTable.PSEdition -eq 'Desktop') { Add-Type -AssemblyName System.IO.Compression.FileSystem }
$target = Join-Path $PSScriptRoot 'target'
$stage = Join-Path $target 'nsis'
$metadata = Join-Path $target 'metadata'
New-Item -ItemType Directory -Path $stage, $metadata -Force | Out-Null

function Expand-ProbeDependency([string]$component, [string]$sha256, [string[]]$entries) {
    $id = "microsoft.windowsappsdk.$component"
    $relative = "$id/2.7.2/$id.2.7.2.nupkg"
    $package = Join-Path $env:USERPROFILE ".nuget/packages/$relative"
    if (!(Test-Path -LiteralPath $package -PathType Leaf)) {
        $package = Join-Path $target "$id.2.7.2.nupkg"
        if (!(Test-Path -LiteralPath $package)) {
            Invoke-WebRequest "https://api.nuget.org/v3-flatcontainer/$relative" -OutFile $package
        }
    }
    if ((Get-FileHash -LiteralPath $package).Hash -ne $sha256) {
        throw "Unexpected $id 2.7.2 package digest"
    }
    $zip = [IO.Compression.ZipFile]::OpenRead($package)
    try {
        foreach ($entry in $entries) {
            $file = $zip.GetEntry($entry)
            if (!$file) { throw "$entry missing in $id" }
            $dir = if ($entry.StartsWith('metadata/')) { $metadata } else { $stage }
            [IO.Compression.ZipFileExtensions]::ExtractToFile($file, (Join-Path $dir $file.Name), $true)
        }
    } finally {
        $zip.Dispose()
    }
}

$native = 'runtimes-framework/win-x64/native'
Expand-ProbeDependency 'foundation' 'A9ADC6A1B868AA3FF4B726A27998F2C6D40DE025CA3AA5F695D7D93B04062B38' @(
    'license.txt', 'metadata/Microsoft.Windows.AppNotifications.winmd', "$native/Microsoft.WindowsAppRuntime.dll"
)
# Register 首次调用会延迟加载 FrameworkUdk，仅复制 Foundation 会以 0xC06D007E 退出。
Expand-ProbeDependency 'interactiveexperiences' '0C13E1AA123401481AE230B313D40304084002256013925AEE96C89F372744B5' @(
    "$native/Microsoft.Internal.FrameworkUdk.dll"
)

$arch = 'x86_64-pc-windows-msvc'
& cargo build --manifest-path "$PSScriptRoot/Cargo.toml" --release --locked --target $arch --target-dir $target
if ($LASTEXITCODE) { throw 'Probe build failed' }
Copy-Item -LiteralPath "$target/$arch/release/appnotification-probe.exe" -Destination $stage -Force
Write-Host 'probe_staged=true'
