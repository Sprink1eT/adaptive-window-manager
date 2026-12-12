#Requires -Version 7.0
[CmdletBinding()]
param(
    [string]$Publish = "$PSScriptRoot/out/aot",
    [string]$Zip = "$PSScriptRoot/out/WinUIStage-AOT-x64.zip"
)

$ErrorActionPreference = 'Stop'
$source = (Resolve-Path -LiteralPath $Publish).Path
$output = [IO.Path]::GetFullPath($Zip)
if ($output.StartsWith($source + [IO.Path]::DirectorySeparatorChar, [StringComparison]::OrdinalIgnoreCase)) {
    throw 'ZIP 必须存放在发布目录之外'
}
if (!(Test-Path -LiteralPath (Join-Path $source 'WinUIStage.exe'))) { throw '发布目录中没有 WinUIStage.exe' }
$files = @(Get-ChildItem -LiteralPath $source -File -Recurse -Force | Where-Object Extension -NE '.pdb')
$archive = [IO.Compression.ZipFile]::Open($output, [IO.Compression.ZipArchiveMode]::Create)
try {
    foreach ($file in $files) {
        $entry = [IO.Path]::GetRelativePath($source, $file.FullName).Replace('\', '/')
        [void][IO.Compression.ZipFileExtensions]::CreateEntryFromFile($archive, $file.FullName,
            $entry, [IO.Compression.CompressionLevel]::Optimal)
    }
} finally { $archive.Dispose() }

$archive = [IO.Compression.ZipFile]::OpenRead($output)
try {
    if ($archive.Entries.Count -ne $files.Count) { throw 'ZIP 文件数量和发布目录不一致' }
    foreach ($file in $files) {
        $name = [IO.Path]::GetRelativePath($source, $file.FullName).Replace('\', '/')
        $entry = $archive.GetEntry($name)
        if (!$entry -or $entry.Length -ne $file.Length) { throw "ZIP 条目不匹配 · $name" }
        $stream = $entry.Open()
        try {
            if ((Get-FileHash -InputStream $stream).Hash -ne (Get-FileHash -LiteralPath $file.FullName).Hash) {
                throw "ZIP 校验失败 · $name"
            }
        } finally { $stream.Dispose() }
    }
} finally { $archive.Dispose() }

[pscustomobject]@{
    Path = $output
    Files = $files.Count
    Bytes = (Get-Item -LiteralPath $output).Length
    ExpandedBytes = ($files | Measure-Object Length -Sum).Sum
    SHA256 = (Get-FileHash -LiteralPath $output).Hash
}
