; 自适应窗口管理器 —— Inno Setup 安装脚本（用户级安装，免管理员）。
; 不要直接用 ISCC 编译：请运行 scripts\build_installer.ps1，它会先确认 dist\AdaptiveWM.exe 存在，
; 并从 pyproject.toml 读取版本号后通过 /DMyAppVersion 传进来。

; ISCC.exe 的文件版本可能为零，Ver 来自真正编译安装包的引擎。
#if DecodeVer(Ver, 4) != RequiredInnoVersion
  #error Inno Setup version mismatch. Run build_installer.ps1 -PortableInno.
#endif

#ifndef MyAppVersion
  #define MyAppVersion "0.0.0"
#endif
#define MyAppName "自适应窗口管理器"
#define MyAppExe "AdaptiveWM.exe"
; 与 wm.app 的单实例互斥量同名：互斥量存在就说明程序正在运行。
#define MyAppMutex "Local\AdaptiveWindowManager_SingleInstance"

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
SetupIconFile=assets\app.ico
UninstallDisplayIcon={app}\{#MyAppExe}
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
OutputDir=..\dist
OutputBaseFilename=AdaptiveWM-Setup-{#MyAppVersion}
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
; 托盘程序没有可供 Restart Manager 关闭的窗口，退出逻辑写在下面的代码段里（先优雅退出，超时再强杀）。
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
; 值名和写法必须与 wm.autostart 一致（VALUE_NAME = AdaptiveWM，路径加引号并带 --autostart 参数），
; 这样程序“选项”页里的开机自启开关能识别并关闭它，启动时也能判断这是开机自启。
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: string; ValueName: "AdaptiveWM"; ValueData: """{app}\{#MyAppExe}"" --autostart"; Tasks: autostart
; 不带 Tasks 的 none 条目只负责登记“卸载时删值”：即使安装时没勾自启、事后才在程序里开启，卸载也不会残留。
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: none; ValueName: "AdaptiveWM"; Flags: dontcreatekey uninsdeletevalue

[Run]
Filename: "{app}\{#MyAppExe}"; Description: "立即启动 {#MyAppName}"; Flags: nowait postinstall skipifsilent

[Code]
const
  GracefulWaitStepMs = 250;
  GracefulWaitSteps = 40; // 最多等 10 秒，让探测取消并还原窗口

function AppRunning(): Boolean;
begin
  Result := CheckForMutexes('{#MyAppMutex}');
end;

// 覆盖安装和卸载前都要先退出正在运行的程序，否则 exe 被占用，文件替换/删除会失败。
// 直接 taskkill /F 会跳过探测中的窗口还原并丢掉撤销记录，所以先让程序自己走正常退出
// （exe --quit 通知旧实例），等它退干净；超时才强杀兜底。
procedure StopApp();
var
  ResultCode, Step: Integer;
  Exe: String;
begin
  if not AppRunning() then
    Exit;
  Exe := ExpandConstant('{app}\{#MyAppExe}');
  if FileExists(Exe) then
    Exec(Exe, '--quit', '', SW_HIDE, ewWaitUntilTerminated, ResultCode);
  for Step := 1 to GracefulWaitSteps do
  begin
    if not AppRunning() then
      Break;
    Sleep(GracefulWaitStepMs);
  end;
  // 单文件 exe 的引导进程在主进程退出后还要一小会儿才收尾；补一刀强杀，保证文件不被占用
  Sleep(GracefulWaitStepMs);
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
