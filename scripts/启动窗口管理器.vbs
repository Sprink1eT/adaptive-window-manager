' 双击无窗口启动自适应窗口管理器。
' 路径相对本脚本所在目录的上一级（仓库根），所以仓库搬家后仍然可用。
Dim fso, shell, scriptDir, repo, pythonw
Set fso = CreateObject("Scripting.FileSystemObject")
Set shell = CreateObject("WScript.Shell")
scriptDir = fso.GetParentFolderName(WScript.ScriptFullName)
repo = fso.GetParentFolderName(scriptDir)
pythonw = repo & "\.venv\Scripts\pythonw.exe"

If Not fso.FileExists(pythonw) Then
    MsgBox "找不到 " & pythonw & vbCrLf & "请先在仓库根目录运行 uv sync。", vbExclamation, "自适应窗口管理器"
    WScript.Quit 1
End If

' 窗口样式 0 = 隐藏；False = 不等待程序结束
shell.CurrentDirectory = repo
shell.Run """" & pythonw & """ -m wm.app", 0, False
