# #280 单次 Windows 验收，绝不在个人电脑运行。只观察本次进程自己的欢迎页。
$ErrorActionPreference = 'Stop'
if ($env:RUNNER_ENVIRONMENT -cne 'github-hosted' -or $env:RUNNER_OS -cne 'Windows' -or
    $env:RUNNER_ARCH -cne 'X64' -or $env:GITHUB_RUN_ATTEMPT -ne '1' -or
    $env:GITHUB_EVENT_NAME -cne 'workflow_dispatch' -or $env:GITHUB_REF -cne 'refs/heads/codex/280-onboarding-wiring' -or
    $env:GITHUB_REPOSITORY -cne 'Sprink1eT/adaptive-window-manager' -or
    (Get-Content -LiteralPath $env:GITHUB_EVENT_PATH -Raw | ConvertFrom-Json).repository.private -ne $false) {
    throw 'hosted_dispatch_required'
}
$session = [Diagnostics.Process]::GetCurrentProcess().SessionId
if (!$session -or ![Environment]::UserInteractive -or !(Get-Process explorer | Where-Object SessionId -eq $session)) { throw 'no_desktop' }
if (Get-Process AdaptiveWM -ErrorAction SilentlyContinue) { throw 'unexpected_instance' }
if ($env:ADAPTIVE_WM_ENABLE_AUTO_FIT_DEV) { throw 'unexpected_dev_switch' }
$binary = (Resolve-Path -LiteralPath 'src-tauri/target/release/AdaptiveWM.exe').Path
$sha = (Get-FileHash -LiteralPath $binary).Hash
Write-Host "source=$env:GITHUB_SHA image=$env:ImageVersion exe_sha256=$sha"
Add-Type -AssemblyName UIAutomationClient,UIAutomationTypes
$buttons = [Windows.Automation.PropertyCondition]::new([Windows.Automation.AutomationElement]::ControlTypeProperty, [Windows.Automation.ControlType]::Button)
$labels = @('启用自动适配', '保持关闭')
function Test-Welcome([Diagnostics.Process]$App, [int]$Index) {
    $clock = [Diagnostics.Stopwatch]::StartNew()
    do {
        Start-Sleep -Milliseconds 150
        $App.Refresh()
        if ($App.HasExited) { throw 'early_exit' }
        if ($App.MainWindowHandle -eq [IntPtr]::Zero) { continue }
        $window = $App.MainWindowHandle
        $root = [Windows.Automation.AutomationElement]::FromHandle($window)
        if ($root.Current.ProcessId -ne $App.Id) { throw 'window_owner_mismatch' }
        $pair = @($root.FindAll([Windows.Automation.TreeScope]::Descendants, $buttons) |
            Where-Object { $_.Current.Name -cin $labels })
        if ($pair.Count -ne 2) { continue }
        if ($pair[0].Current.Name -cne $labels[0] -or $pair[1].Current.Name -cne $labels[1]) { throw 'wrong_order' }
        if (@($pair | Where-Object { !$_.Current.IsEnabled -or $_.Current.IsOffscreen }).Count) { continue }
        $App.Refresh()
        if ($App.HasExited -or $App.MainWindowHandle -ne $window -or $root.Current.ProcessId -ne $App.Id) { throw 'lost_owner' }
        if (!$pair[1].Current.HasKeyboardFocus) { continue }
        Write-Host 'welcome=visible order=verified focus=kept_off'
        $pair[$Index].GetCurrentPattern([Windows.Automation.InvokePattern]::Pattern).Invoke()
        return
    } while ($clock.Elapsed.TotalSeconds -lt 15)
    throw 'welcome_or_focus_unverified'
}
function Test-Choice([int]$Index) {
    $choice = @('enabled', 'kept_off')[$Index]
    $checked = @('on','off')[$Index]
    $dir = Join-Path $env:RUNNER_TEMP "awm-280-$choice"
    if (Test-Path -LiteralPath $dir) { throw 'profile_already_exists' }
    New-Item -ItemType Directory -Path $dir | Out-Null
    $log = Join-Path $dir 'AdaptiveWM/logs/adaptive-wm.log'
    $db = Join-Path $dir 'AdaptiveWM/adaptive-wm.db'
    foreach ($launch in 1,2) {
        $prior = if (Test-Path -LiteralPath $log) { @(Get-Content -LiteralPath $log).Count } else { 0 }
        $start = [Diagnostics.ProcessStartInfo]::new($binary)
        $start.UseShellExecute = $false
        $start.Environment['LOCALAPPDATA'] = $dir
        $profileDir = Join-Path $dir "webview-$launch"
        if (Test-Path -LiteralPath $profileDir) { throw 'profile_reused' }
        $start.Environment['WEBVIEW2_USER_DATA_FOLDER'] = $profileDir
        $app = [Diagnostics.Process]::Start($start)
        try {
            # 刚启动时 MainModule 可能尚不可读。仅对空路径短等，任何身份不符仍立即停止。
            for ($i = 0; $i -lt 20; $i++) {
                $app.Refresh()
                if ($app.HasExited -or $app.SessionId -ne $session) { throw 'process_owner_mismatch' }
                $path = $app.Path
                if ($path) { break }
                Start-Sleep -Milliseconds 50
            }
            if ($path -ne $binary) { throw 'process_path_mismatch' }
            if ($launch -eq 1) { Test-Welcome $app $Index }
            $stable = $null
            $confirmed = $false
            $timer = [Diagnostics.Stopwatch]::StartNew()
            do {
                Start-Sleep -Milliseconds 180
                $app.Refresh()
                if ($app.HasExited) { throw 'early_exit' }
                # tao 0.38 的 0×0 消息窗也带 WS_VISIBLE，.NET 会将它算作主窗。
                if ($launch -eq 2 -and $app.MainWindowHandle -ne [IntPtr]::Zero) {
                    $item = [Windows.Automation.AutomationElement]::FromHandle($app.MainWindowHandle)
                    if ($item.Current.ProcessId -ne $app.Id -or $item.Current.ClassName -cne 'Tao Thread Event Target') { throw 'unexpected_restart_window' }
                }
                if (!(Test-Path -LiteralPath $log)) { continue }
                $lines = Get-Content -LiteralPath $log | Select-Object -Skip $prior
                if (@($lines | Select-String -SimpleMatch 'tray ready: registration confirmed').Count -lt 1) { continue }
                $latest = $lines | Select-String -SimpleMatch 'tray presentation items=' | Select-Object -Last 1
                if (!$latest -or !$latest.Line.EndsWith("auto_fit=$checked")) { $stable = $null; continue }
                if (!$stable) { $stable = [Diagnostics.Stopwatch]::StartNew() }
                if ($stable.Elapsed.TotalSeconds -ge 2) { $confirmed = $true; break }
            } while ($timer.Elapsed.TotalSeconds -lt 12)
            if (!$confirmed) { throw 'switch_not_confirmed' }
            $app.Refresh()
            if ($app.HasExited -or $app.Path -ne $binary) { throw 'lost_owner' }
            if ($launch -eq 1) {
                if ($app.MainWindowHandle -eq [IntPtr]::Zero) { throw 'main_missing' }
                $page = [Windows.Automation.AutomationElement]::FromHandle($app.MainWindowHandle)
                if ($page.Current.ProcessId -ne $app.Id) { throw 'window_owner_mismatch' }
                if (@($page.FindAll([Windows.Automation.TreeScope]::Descendants, $buttons) |
                    Where-Object { $_.Current.Name -cin $labels }).Count) { throw 'welcome_still_visible' }
                if (!(Test-Path -LiteralPath $profileDir)) { throw 'webview_positive_control_missing' }
            } elseif (Test-Path -LiteralPath $profileDir) { throw 'unexpected_restart_webview' }
            python -I -c "import sqlite3,sys,pathlib; db=sqlite3.connect(pathlib.Path(sys.argv[1]).resolve().as_uri()+'?mode=ro',uri=True); assert db.execute('select auto_fit_onboarding from app_settings where id=1').fetchone()==(sys.argv[2],); assert db.execute('select count(*) from manual_geometry').fetchone()==(0,)" $db $choice
            if ($LASTEXITCODE) { throw 'choice_or_empty_seed_unverified' }
            Write-Host "choice=$choice launch=$launch tray=$checked stored=verified empty_seed=true"
        } finally {
            # 仅终止由本步骤直接持有的独立进程，验证异常重启也保留选择，不代替正常退出验收。
            if (!$app.HasExited) { $app.Kill() }
            if (!$app.WaitForExit(5000)) { throw 'process_not_stopped' }
            $app.Dispose()
        }
    }
}
$lock = [IO.FileStream]::new((Join-Path $env:RUNNER_TEMP 'awm-spike-measure.lock'),[IO.FileMode]::CreateNew,[IO.FileAccess]::Write,[IO.FileShare]::None,4096,[IO.FileOptions]::DeleteOnClose)
try {
    Test-Choice 1
    Test-Choice 0
} finally { $lock.Dispose() }
if (Get-Process AdaptiveWM -ErrorAction SilentlyContinue) { throw 'process_remaining' }
Write-Host 'onboarding=verified product_processes=0'
