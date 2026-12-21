# #283 一次性安装预验。仅从本分支手动调度的 GitHub 临时 VM 调用，拒绝本地运行。
$ErrorActionPreference = 'Stop'
if ($env:RUNNER_ENVIRONMENT -cne 'github-hosted' -or $env:RUNNER_OS -cne 'Windows' -or
    $env:RUNNER_ARCH -cne 'X64' -or $env:GITHUB_RUN_ATTEMPT -cne '1' -or
    $env:GITHUB_EVENT_NAME -cne 'workflow_dispatch' -or $env:GITHUB_REF -cne 'refs/heads/codex/283-appnotification-spike' -or
    $env:GITHUB_REPOSITORY -cne 'Sprink1eT/adaptive-window-manager' -or
    (Get-Content -LiteralPath $env:GITHUB_EVENT_PATH -Raw | ConvertFrom-Json).repository.private -ne $false) {
    throw 'hosted_dispatch_required'
}

$session = [Diagnostics.Process]::GetCurrentProcess().SessionId
$admin = [Security.Principal.WindowsPrincipal]::new([Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole(
    [Security.Principal.WindowsBuiltInRole]::Administrator)
$il = [regex]::Match((whoami.exe /groups | Out-String), 'S-1-16-(\d+)').Groups[1].Value
$medium = !$admin -and $il -eq '8192' -and $session -gt 0 -and [Environment]::UserInteractive
Write-Host "sha=$env:GITHUB_SHA image=$env:ImageVersion session=$session administrator=$admin integrity=$il"

function Get-RuntimeCount {
    try {
        Import-Module Appx -UseWindowsPowerShell -WarningAction SilentlyContinue -ErrorAction Stop
        return @(Get-AppxPackage -Name Microsoft.WindowsAppRuntime* -ErrorAction Stop).Count
    }
    catch { return 'unknown' }
}

$name = 'AdaptiveWM-Probe283'
$id = 'com.sprink1et.adaptivewm.probe283'
$root = Join-Path $env:LOCALAPPDATA $name
$key = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\$name"
$owned = @($root, $key, "HKCU:\Software\Sprink1eT\$name", "$env:APPDATA\$id", "$env:LOCALAPPDATA\$id",
    "$([Environment]::GetFolderPath('DesktopDirectory'))\$name.lnk", "$([Environment]::GetFolderPath('Programs'))\$name.lnk")
function Assert-NoProbeProcess {
    if (Get-Process -Name AdaptiveWM, appnotification-probe -ErrorAction SilentlyContinue) { throw 'process_present' }
}
function Assert-ProbeAbsent {
    foreach ($path in $owned) { if (Test-Path -LiteralPath $path) { throw 'installation_present' } }
    $run = 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Run'
    if ((Test-Path -LiteralPath $run) -and $name -in (Get-Item -LiteralPath $run).Property) { throw 'startup_entry_present' }
    Assert-NoProbeProcess
}
Assert-ProbeAbsent
$before = Get-RuntimeCount
Write-Host "previous_install=false runtime_packages_before=$before"

# VM 不运行 WebView，禁止 Tauri 的默认引导程序安装或更新 WebView2。
$overlay = Join-Path $env:RUNNER_TEMP 'probe283-vm.json'
'{"bundle":{"windows":{"webviewInstallMode":{"type":"skip"}}}}' | Set-Content -LiteralPath $overlay
& "$PSScriptRoot/build.ps1"
npm run tauri -- build --bundles nsis --config "$PSScriptRoot/tauri.probe.json" --config $overlay --ci --no-sign -- --locked
if ($LASTEXITCODE) { throw 'probe_bundle_failed' }
$nsi = Get-Content -LiteralPath 'src-tauri/target/release/nsis/x64/installer.nsi'
foreach ($line in @('!define PRODUCTNAME "AdaptiveWM-Probe283"', '!define BUNDLEID "com.sprink1et.adaptivewm.probe283"',
        '!define INSTALLMODE "currentUser"', '!define ARCH "x64"', '!define INSTALLWEBVIEW2MODE ""', '!define MINIMUMWEBVIEW2VERSION ""')) {
    if ($line -cnotin $nsi) { throw 'unexpected_installer_mode' }
}
$installer = @(Get-ChildItem 'src-tauri/target/release/bundle/nsis' -Filter "$($name)_*_x64-setup.exe" -File)
if ($installer.Count -ne 1) { throw 'missing_or_ambiguous_installer' }
Write-Host "installer_sha256=$((Get-FileHash -LiteralPath $installer[0].FullName).Hash)"

# /NS 禁止创建快捷方式，静默安装不传 /R，避免启动主程序。
$uninstaller = Join-Path $root 'uninstall.exe'
$exe = "$root\probe283\appnotification-probe.exe"
try {
    $setup = Start-Process $installer[0].FullName -ArgumentList '/S','/NS' -WindowStyle Hidden -Wait -PassThru
    Assert-NoProbeProcess
    if ($setup.ExitCode -ne 0 -or (Get-ItemPropertyValue $key InstallLocation).Trim('"') -ne $root -or
        !(Test-Path -LiteralPath "$root\AdaptiveWM.exe" -PathType Leaf) -or
        !(Test-Path -LiteralPath $uninstaller -PathType Leaf)) { throw 'install_failed' }
    $files = @(Get-ChildItem -LiteralPath "$root\probe283" -Force)
    if ($files.Count -ne 4) { throw 'unexpected_file_count' }
    foreach ($file in 'appnotification-probe.exe','Microsoft.WindowsAppRuntime.dll','Microsoft.Internal.FrameworkUdk.dll','license.txt') {
        $hash = (Get-FileHash -LiteralPath "$root\probe283\$file").Hash
        if ($hash -ne (Get-FileHash -LiteralPath "$PSScriptRoot\target\nsis\$file").Hash) { throw 'installed_hash_mismatch' }
        Write-Host "$file sha256=$hash"
    }
    Write-Host 'installed_files=verified'
    if ($medium) {
        # 直接调用 asInvoker 探针，保留同一普通用户令牌。仅接受完整的注册与注销回执。
        $receipt = @(& $exe --register 2>&1) -join ' '
        if ($LASTEXITCODE -or $receipt -cnotmatch '^supported=true manager=ok handler=ok registered=true setting=[0-9]+ initial_history=0 unregister_all=Ok\(\(\)\)$') {
            throw 'registration_or_cleanup_failed'
        }
        Write-Host 'registration=verified unregister_all=verified'
    } else {
        Write-Host '::warning::registration=unverified unregister_all=unverified (requires interactive medium integrity)'
    }
} finally {
    # 模板会探测正在运行的程序，遇到意外进程立即停止，不能交给卸载程序关闭。
    Assert-NoProbeProcess
    if (Test-Path -LiteralPath $uninstaller -PathType Leaf) {
        $remove = Start-Process $uninstaller -ArgumentList '/S','/DELETEAPPDATA' -WindowStyle Hidden -Wait -PassThru
        if ($remove.ExitCode) { throw 'uninstall_failed' }
    }
    Assert-ProbeAbsent
    $after = Get-RuntimeCount
    Write-Host "nsis_cleanup=verified runtime_packages_after=$after"
    if ("$before" -ne "$after") { throw 'runtime_package_count_changed' }
}
