# 测量脚本公共函数：靶窗口、SendInput、进程树内存/CPU/GPU、统计、测量互斥锁。
# 动画与“靶窗口”都由本脚本自己生成，不碰用户正在用的窗口。

Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public static class Win {
  [StructLayout(LayoutKind.Sequential)] public struct KEYBDINPUT { public ushort wVk, wScan; public uint dwFlags, time; public IntPtr extra; }
  [StructLayout(LayoutKind.Explicit, Size = 40)] public struct INPUT { [FieldOffset(0)] public uint type; [FieldOffset(8)] public KEYBDINPUT ki; }
  [StructLayout(LayoutKind.Sequential)] public struct RECT { public int L, T, R, B; }
  [DllImport("user32.dll")] public static extern uint SendInput(uint n, INPUT[] inputs, int size);
  [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
  [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
  [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
  [DllImport("user32.dll")] public static extern bool MoveWindow(IntPtr h, int x, int y, int w, int hh, bool repaint);
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern IntPtr FindWindow(string cls, string title);
  [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h, uint msg, IntPtr w, IntPtr l);
  [DllImport("user32.dll")] public static extern void keybd_event(byte vk, byte scan, uint flags, UIntPtr extra);
  [DllImport("dwmapi.dll")] public static extern int DwmGetWindowAttribute(IntPtr h, int attr, out RECT r, int size);
  [StructLayout(LayoutKind.Sequential)] public struct MOUSEINPUT { public int dx, dy; public uint mouseData, dwFlags, time; public IntPtr extra; }
  [StructLayout(LayoutKind.Explicit, Size = 40)] public struct MINPUT { [FieldOffset(0)] public uint type; [FieldOffset(8)] public MOUSEINPUT mi; }
  [StructLayout(LayoutKind.Sequential)] public struct POINT { public int X, Y; }
  public delegate bool EnumProc(IntPtr h, IntPtr l);
  [DllImport("user32.dll")] public static extern bool EnumWindows(EnumProc p, IntPtr l);
  [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
  [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
  [DllImport("user32.dll")] public static extern IntPtr WindowFromPoint(POINT p);
  [DllImport("user32.dll")] public static extern IntPtr GetAncestor(IntPtr h, uint flags);
  [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
  [DllImport("user32.dll")] public static extern IntPtr GetWindowLongPtr(IntPtr h, int idx);
  [DllImport("user32.dll")] public static extern uint SendInput(uint n, MINPUT[] inputs, int size);
  public static void Click() {   // 在当前光标位置点一下左键
    var i = new MINPUT[2]; i[0].type = 0; i[0].mi.dwFlags = 2; i[1].type = 0; i[1].mi.dwFlags = 4;
    SendInput(2, i, Marshal.SizeOf(typeof(MINPUT)));
  }
  public static IntPtr RootAt(int x, int y) { var p = new POINT { X = x, Y = y }; return GetAncestor(WindowFromPoint(p), 2); }
  // 某进程下的全部可见顶层窗口：返回 "hwnd,宽x高,exstyle"
  public static string[] VisibleWindowsOf(uint pid) {
    var list = new System.Collections.Generic.List<string>();
    EnumWindows((h, l) => { uint p; GetWindowThreadProcessId(h, out p);
      if (p == pid && IsWindowVisible(h)) { RECT r; GetWindowRect(h, out r);
        list.Add(h.ToInt64() + "," + (r.R - r.L) + "x" + (r.B - r.T) + ",0x" + GetWindowLongPtr(h, -20).ToInt64().ToString("x")); }
      return true; }, IntPtr.Zero);
    return list.ToArray();
  }
  public static void Key(ushort vk, bool up) {
    var i = new INPUT[1]; i[0].type = 1; i[0].ki.wVk = vk; i[0].ki.dwFlags = up ? 2u : 0u;
    SendInput(1, i, Marshal.SizeOf(typeof(INPUT)));
  }
  public static void Chord(ushort fkey) {   // Ctrl+Alt+F<n>
    Key(0x11, false); Key(0x12, false); Key(fkey, false); Key(fkey, true); Key(0x12, true); Key(0x11, true);
  }
  public static void ForceForeground(IntPtr h) {
    keybd_event(0x12, 0, 0, UIntPtr.Zero); keybd_event(0x12, 0, 2, UIntPtr.Zero); // 按一下 Alt 解除前台锁
    SetForegroundWindow(h);
  }
}
'@

$script:VK = @{ Arrange = 0x7A; Undo = 0x7B; Settings = 0x79 }   # F11 / F12 / F10

function Enter-MeasureLock {
    # 独占创建锁文件；对方在测就每 30 s 重试，最长 90 分钟
    $lock = 'G:\Temp\awm-spike-measure.lock'
    $deadline = (Get-Date).AddMinutes(90)
    while ($true) {
        try { New-Item -ItemType File -Path $lock -ErrorAction Stop | Out-Null; return }
        catch { if ((Get-Date) -gt $deadline) { throw '等锁超时 90 分钟' }; Start-Sleep 30 }
    }
}
function Exit-MeasureLock { Remove-Item 'G:\Temp\awm-spike-measure.lock' -ErrorAction SilentlyContinue }

function Start-Target {
    # 靶窗口是 powershell 里的 WinForms 窗体；控制台窗口隐藏，窗体按标题找句柄
    $target = Join-Path $PSScriptRoot 'target-window.ps1'
    $p = Start-Process powershell -PassThru -ArgumentList '-NoProfile','-ExecutionPolicy','Bypass','-STA','-File',$target
    # FindWindow 在本环境返回 0，改用 Process.MainWindowHandle（控制台藏起来后主窗口就是窗体）
    $h = [IntPtr]::Zero
    for ($i = 0; $i -lt 100; $i++) {
        $p.Refresh(); if ($p.MainWindowTitle -eq 'AWM-Target') { $h = $p.MainWindowHandle; break }; Start-Sleep -Milliseconds 100
    }
    return [pscustomobject]@{ Proc = $p; Hwnd = $h }
}
function Set-TargetForeground($t) {
    [Win]::MoveWindow($t.Hwnd, 700, 200, 900, 700, $true) | Out-Null
    for ($i = 0; $i -lt 10; $i++) {
        [Win]::ForceForeground($t.Hwnd); Start-Sleep -Milliseconds 100
        if ([Win]::GetForegroundWindow() -eq $t.Hwnd) { return $true }
    }
    return $false
}
function Get-VisibleRect($h) {
    $r = New-Object Win+RECT
    [Win]::DwmGetWindowAttribute($h, 9, [ref]$r, 16) | Out-Null   # DWMWA_EXTENDED_FRAME_BOUNDS
    return "[$($r.L),$($r.T),$($r.R),$($r.B)]"
}

function Get-Tree([int]$rootPid) {
    $all = Get-CimInstance Win32_Process | Select-Object ProcessId, ParentProcessId, Name
    $ids = [System.Collections.Generic.List[int]]::new(); $ids.Add($rootPid)
    for ($i = 0; $i -lt $ids.Count; $i++) {
        foreach ($c in $all | Where-Object ParentProcessId -eq $ids[$i]) { if (-not $ids.Contains([int]$c.ProcessId)) { $ids.Add([int]$c.ProcessId) } }
    }
    return $ids
}
function Get-TreeMemory([int]$rootPid) {
    # Private Working Set，来自性能计数器（与任务管理器“详细信息→工作集(专用)”同源）
    $ids = Get-Tree $rootPid
    $rows = Get-CimInstance Win32_PerfFormattedData_PerfProc_Process | Where-Object { $ids -contains [int]$_.IDProcess }
    $detail = $rows | ForEach-Object { [pscustomobject]@{ Pid = $_.IDProcess; Name = $_.Name; PrivateWsMB = [math]::Round($_.WorkingSetPrivate / 1MB, 1); PrivateBytesMB = [math]::Round($_.PrivateBytes / 1MB, 1) } }
    $sum = [math]::Round(($detail | Measure-Object PrivateWsMB -Sum).Sum, 1)
    $bytes = [math]::Round(($detail | Measure-Object PrivateBytesMB -Sum).Sum, 1)
    return [pscustomobject]@{ TotalMB = $sum; PrivateBytesMB = $bytes; Detail = $detail }
}
function Get-TreeCpuSeconds([int]$rootPid) {
    $t = 0.0
    foreach ($i in Get-Tree $rootPid) { $p = Get-Process -Id $i -ErrorAction SilentlyContinue; if ($p) { $t += $p.TotalProcessorTime.TotalSeconds } }
    return $t
}
function Get-TreeGpu([int]$rootPid) {
    # GPU Engine 计数器实例名形如 pid_1234_luid_..._engtype_3D；把进程树各引擎利用率相加
    $ids = Get-Tree $rootPid
    $s = (Get-Counter '\GPU Engine(*)\Utilization Percentage' -ErrorAction SilentlyContinue).CounterSamples
    $sum = 0.0
    foreach ($x in $s) { if ($x.InstanceName -match '^pid_(\d+)_' -and ($ids -contains [int]$Matches[1])) { $sum += $x.CookedValue } }
    return $sum
}

function Get-Percentile([double[]]$v, [double]$q) {
    if (-not $v -or $v.Count -eq 0) { return $null }
    $s = $v | Sort-Object
    $k = [math]::Min($s.Count - 1, [math]::Max(0, [math]::Ceiling($q * $s.Count) - 1))
    return [math]::Round($s[$k], 2)
}

function Read-Metrics($path, $kind) {
    if (-not (Test-Path $path)) { return @() }
    return @(Get-Content $path | ForEach-Object { $_ | ConvertFrom-Json } | Where-Object kind -eq $kind)
}
function Stop-App($p) {
    foreach ($i in (Get-Tree $p.Id | Sort-Object -Descending)) { Stop-Process -Id $i -Force -ErrorAction SilentlyContinue }
}

