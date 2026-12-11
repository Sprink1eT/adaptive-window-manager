param([Parameter(Mandatory)][string]$StateFile)
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Windows.Forms,System.Drawing
$form = [Windows.Forms.Form]::new()
$form.Text = "WinUI 3 排布隔离靶 · PID $PID"
$form.StartPosition = 'Manual'
$form.Bounds = [Drawing.Rectangle]::new(260, 140, 1060, 745)
$form.Add_Resize({ $form.Invalidate() })
$form.Add_MouseDown({ [IO.File]::AppendAllText($StateFile, "click" + [Environment]::NewLine) })
$form.Add_Paint({
    param($sender, $eventArgs)
    $brushes = @([Drawing.Brushes]::MidnightBlue, [Drawing.Brushes]::DarkCyan,
        [Drawing.Brushes]::Firebrick, [Drawing.Brushes]::DarkGoldenrod, [Drawing.Brushes]::SlateBlue)
    for ($i = 0; $i -lt $brushes.Count; $i++) {
        $width = [int][Math]::Ceiling($sender.ClientSize.Width / $brushes.Count)
        $eventArgs.Graphics.FillRectangle($brushes[$i], $i * $width, 0, $width, $sender.ClientSize.Height)
    }
})
$form.Add_Shown({ [IO.File]::WriteAllLines($StateFile, @($form.Handle.ToInt64().ToString())) })
try { [Windows.Forms.Application]::Run($form) } finally { $form.Dispose() }
