; 自适应窗口管理器 —— Inno Setup 安装脚本（用户级安装，免管理员）。
; 不要直接用 ISCC 编译：请运行 scripts\build_installer.ps1，它会先确认 dist\AdaptiveWM.exe 存在，
; 并从 pyproject.toml 读取版本号后通过 /DMyAppVersion 传进来。

#ifndef MyAppVersion
  #define MyAppVersion "0.0.0"
#endif
#define MyAppName "自适应窗口管理器"
#define MyAppExe "AdaptiveWM.exe"

[Setup]
; AppId 固定不变：升级、卸载都靠它认出“同一个程序”，不要改。
AppId={{6B0F3D52-7A1C-4E58-9C0E-2D4A8F51B3A7}
AppName={#MyAppName}
AppVersion={#MyAppVersion}
AppPublisher=Sprink1eT
; lowest = 不要管理员权限；此时 {autopf} 解析为 %LOCALAPPDATA%\Programs。
PrivilegesRequired=lowest
DefaultDirName={autopf}\AdaptiveWM
DefaultGroupName={#MyAppName}
DisableProgramGroupPage=yes
UninstallDisplayName={#MyAppName}
UninstallDisplayIcon={app}\{#MyAppExe}
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
OutputDir=..\dist
OutputBaseFilename=AdaptiveWM-Setup-{#MyAppVersion}
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
; 托盘程序没有可供 Restart Manager 关闭的窗口，所以改在 [Code] 里直接结束进程。
CloseApplications=no

[Tasks]
Name: "autostart"; Description: "登录 Windows 时自动启动（开机自启）"; Flags: unchecked
Name: "desktopicon"; Description: "创建桌面快捷方式"; Flags: unchecked

[Files]
Source: "..\dist\{#MyAppExe}"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\{#MyAppName}"; Filename: "{app}\{#MyAppExe}"
Name: "{autodesktop}\{#MyAppName}"; Filename: "{app}\{#MyAppExe}"; Tasks: desktopicon

[Registry]
; 值名和写法必须与 wm.autostart 一致（VALUE_NAME = AdaptiveWM，路径加引号），
; 这样程序“选项”页里的开机自启开关能识别并关闭它。卸载时一并删除。
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: string; ValueName: "AdaptiveWM"; ValueData: """{app}\{#MyAppExe}"""; Flags: uninsdeletevalue; Tasks: autostart

[Run]
Filename: "{app}\{#MyAppExe}"; Description: "立即启动 {#MyAppName}"; Flags: nowait postinstall skipifsilent

[Code]
// 覆盖安装和卸载前都要先退出正在运行的程序，否则 exe 被占用，文件替换/删除会失败。
procedure StopApp();
var
  ResultCode: Integer;
begin
  Exec(ExpandConstant('{sys}\taskkill.exe'), '/F /IM {#MyAppExe}', '', SW_HIDE,
    ewWaitUntilTerminated, ResultCode);
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
begin
  StopApp();
  Result := '';
end;

function InitializeUninstall(): Boolean;
begin
  StopApp();
  Result := True;
end;