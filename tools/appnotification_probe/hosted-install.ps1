# #283 一次性安装预验。仅从本分支手动调度的 GitHub 临时 VM 调用，拒绝本地运行。
$ErrorActionPreference = 'Stop'
$probeRoot = $PSScriptRoot
if ($env:RUNNER_ENVIRONMENT -cne 'github-hosted' -or $env:RUNNER_OS -cne 'Windows' -or
    $env:RUNNER_ARCH -cne 'X64' -or ![Environment]::Is64BitProcess -or $env:GITHUB_RUN_ATTEMPT -cne '1' -or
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

function Get-RuntimeSummary {
    try {
        if ($PSVersionTable.PSEdition -eq 'Core') { Import-Module Appx -UseWindowsPowerShell -WarningAction SilentlyContinue -ErrorAction Stop }
        $packages = @(Get-AppxPackage -Name Microsoft.WindowsAppRuntime* -ErrorAction Stop)
        # 只保留框架版本、四段包版本和架构，不输出包全名或用户信息。
        $versions = foreach ($pkg in $packages) {
            if ($pkg.PackageFullName -match '^Microsoft\.WindowsAppRuntime\.(\d+(?:\.\d+)?)_(\d+\.\d+\.\d+\.\d+)_(x64|x86|arm64|neutral)_') {
                "$($Matches[1])@$($Matches[2])-$($Matches[3])"
            } else { 'unknown' }
        }
        return "$($packages.Count) versions=$(@($versions | Sort-Object) -join ',')"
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
$before = Get-RuntimeSummary
Write-Host "previous_install=false runtime_packages_before=$before"

# VM 不运行 WebView，禁止 Tauri 的默认引导程序安装或更新 WebView2。
$overlay = Join-Path $env:RUNNER_TEMP 'probe283-vm.json'
'{"bundle":{"windows":{"webviewInstallMode":{"type":"skip"}}}}' | Set-Content -LiteralPath $overlay
# npm.ps1 会重新求值调用语句，自动变量在其上下文中会丢失。只传预先核准的两个绝对路径。
$build = Join-Path $probeRoot 'build.ps1'
$config = Join-Path $probeRoot 'tauri.probe.json'
foreach ($path in $build, $config, $overlay) {
    if (!(Test-Path -LiteralPath $path -PathType Leaf)) { throw 'probe_input_missing' }
}
& $build
npm.cmd run tauri -- build --bundles nsis --config $config --config $overlay --ci --no-sign -- --locked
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
        (Get-ItemPropertyValue $key UninstallString).Trim('"') -ne $uninstaller -or
        !(Test-Path -LiteralPath "$root\AdaptiveWM.exe" -PathType Leaf) -or
        !(Test-Path -LiteralPath $uninstaller -PathType Leaf)) { throw 'install_failed' }
    $files = @(Get-ChildItem -LiteralPath "$root\probe283" -Force)
    if ($files.Count -ne 4) { throw 'unexpected_file_count' }
    foreach ($file in 'appnotification-probe.exe','Microsoft.WindowsAppRuntime.dll','Microsoft.Internal.FrameworkUdk.dll','license.txt') {
        $hash = (Get-FileHash -LiteralPath "$root\probe283\$file").Hash
        $source = Join-Path $probeRoot "target\nsis\$file"
        if ($hash -ne (Get-FileHash -LiteralPath $source).Hash) { throw 'installed_hash_mismatch' }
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
        if ($admin -and $il -eq '12288') {
            # 无参数只调用 IsSupported，不获取管理器或写入通知注册。
            $stderr = Join-Path $env:RUNNER_TEMP 'probe283-support.txt'
            $load = Start-Process $exe -WindowStyle Hidden -RedirectStandardError $stderr -Wait -PassThru
            if ($load.ExitCode -ne 1 -or (Get-Content -LiteralPath $stderr -Raw).Trim() -cne 'Error: "AppNotificationManager unsupported"') {
                throw 'unexpected_elevated_support_result'
            }
            Write-Host 'is_supported=false (expected for elevated process)'
        }
    }
} finally {
    # 模板会探测正在运行的程序，遇到意外进程立即停止，不能交给卸载程序关闭。
    Assert-NoProbeProcess
    if (Test-Path -LiteralPath $uninstaller -PathType Leaf) {
        $remove = Start-Process $uninstaller -ArgumentList '/S','/DELETEAPPDATA' -WindowStyle Hidden -Wait -PassThru
        if ($remove.ExitCode) { throw 'uninstall_failed' }
    }
    Assert-ProbeAbsent
    $after = Get-RuntimeSummary
    Write-Host "nsis_cleanup=verified runtime_packages_after=$after"
    if ($before -ne $after) { throw 'runtime_packages_changed' }
}
