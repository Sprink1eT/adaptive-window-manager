# 测量锁（主管 2026-12-12 规则）：单次持锁 ≤ 2 分钟；等锁的一方写 .wait；对方在等时释放方不得马上重加；
# 不覆盖、不删除对方的锁。取锁最多等 30 秒，取不到就让出并撤掉自己的 .wait。
#   .\dock-lock.ps1 acquire   成功退出码 0，让出退出码 1
#   .\dock-lock.ps1 release   只释放自己的锁
param([Parameter(Mandatory)][ValidateSet('acquire', 'release')][string]$Action)
$lock = 'G:\Temp\awm-spike-measure.lock'
$wait = 'G:\Temp\awm-spike-measure.wait'
$token = 'tauri-spike-round2'
function Mine($path) { (Test-Path $path) -and ((Get-Content $path -Raw -ErrorAction SilentlyContinue) -like "$token*") }
if ($Action -eq 'release') {
    if (Mine $lock) { Remove-Item $lock -ErrorAction SilentlyContinue; Write-Output '已释放自己的锁' } else { Write-Output '锁不是本方持有，未改动' }
    exit 0
}
$deadline = (Get-Date).AddSeconds(30)
while ((Get-Date) -lt $deadline) {
    $waitOther = (Test-Path $wait) -and -not (Mine $wait)
    if (-not (Test-Path $lock) -and -not $waitOther) {
        try {
            $fs = [System.IO.File]::Open($lock, [System.IO.FileMode]::CreateNew, [System.IO.FileAccess]::Write, [System.IO.FileShare]::None)
            $bytes = [Text.Encoding]::UTF8.GetBytes("$token $(Get-Date -Format o)")
            $fs.Write($bytes, 0, $bytes.Length); $fs.Dispose()
            if (Mine $wait) { Remove-Item $wait -ErrorAction SilentlyContinue }
            Write-Output '已获取测量锁'; exit 0
        } catch { }
    }
    if (-not (Test-Path $wait)) { Set-Content $wait "$token $(Get-Date -Format o)" -Encoding UTF8 }
    Start-Sleep -Milliseconds 500
}
if (Mine $wait) { Remove-Item $wait -ErrorAction SilentlyContinue }
Write-Output '等待 30 秒仍未取得测量锁，本批让出'; exit 1
