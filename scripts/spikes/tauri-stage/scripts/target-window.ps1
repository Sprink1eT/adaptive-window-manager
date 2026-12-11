# 测量用靶窗口：一个普通 WinForms 窗口，标题固定，用来代替用户的真实窗口
Add-Type -AssemblyName System.Windows.Forms
Add-Type -Name Con -Namespace Spike -MemberDefinition '[DllImport("kernel32.dll")] public static extern IntPtr GetConsoleWindow(); [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr h, int c);'
$f = New-Object System.Windows.Forms.Form
$f.Text = 'AWM-Target'
$f.BackColor = [System.Drawing.Color]::OrangeRed   # 鲜艳底色，便于肉眼判断 Acrylic 是否透出背后内容
$f.StartPosition = 'Manual'
$f.Location = New-Object System.Drawing.Point(700, 200)
$f.Size = New-Object System.Drawing.Size(900, 700)
# 窗体出现后再藏掉本进程的控制台（用 -WindowStyle Hidden 启动会把窗体也藏掉）
$f.Add_Shown({ [Spike.Con]::ShowWindow([Spike.Con]::GetConsoleWindow(), 0) | Out-Null })
[System.Windows.Forms.Application]::Run($f)
