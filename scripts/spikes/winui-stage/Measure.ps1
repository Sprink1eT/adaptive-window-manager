#Requires -Version 7.0
[CmdletBinding()]
param(
    [string]$Jit = "$PSScriptRoot/out/jit/WinUIStage.exe",
    [string]$Aot = "$PSScriptRoot/out/aot/WinUIStage.exe",
    [switch]$Smoke,
    [ValidateSet('cpu','gpu')][string]$StageOnly,
    [switch]$PrivateMemory
)

$ErrorActionPreference = 'Stop'
$lockPath = 'G:\Temp\awm-spike-measure.lock'
$deadline = [DateTime]::UtcNow.AddMinutes(90)
while ($true) {
    try {
        New-Item -ItemType File -Path $lockPath -ErrorAction Stop | Out-Null
        break
    } catch {
        if (!(Test-Path -LiteralPath $lockPath) -or [DateTime]::UtcNow -ge $deadline) { throw }
        Start-Sleep 30
    }
}
try {
    & "$PSScriptRoot/MeasureCore.ps1" -Jit $Jit -Aot $Aot -Smoke:$Smoke -StageOnly $StageOnly -PrivateMemory:$PrivateMemory
} finally {
    Remove-Item -LiteralPath $lockPath
}
