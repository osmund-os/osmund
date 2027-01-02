; OSmund for Windows — Inno Setup 6 System-Wide Installer (WinGet & Microsoft Store ready)
; Installs read-only binaries into C:\Program Files\OSmund\bin\ (Admin-owned ACL)
; including Bloodlang primary WM (`osmund-wm-win.exe`) & Shell (`osmund-shell.exe`),
; supervisor (`osmund-win-shell.exe`), CLI (`osmund-win.exe` / `osmund.exe`),
; Flea (`flea-gui.exe` / `osmund-win-files.exe`), legacy fallback (`osmund-win-wm.exe`),
; backward-compatible `obuntu-win.exe` & `osmund.cmd` shims, and rollback scripts.
; Packages canonical `core/ui/quickshell/` 1:1 directly from the OSmund monorepo (zero sync scripts).
; Uninstall automatically restores explorer.exe cleanly and removes any Winlogon\Shell override.

#ifndef MyAppVersion
  #define MyAppVersion "0.2.0"
#endif
#ifndef MyAppName
  #define MyAppName "OSmund for Windows"
#endif
#ifndef MyShortName
  #define MyShortName "OSmund"
#endif
#ifndef MyAppPublisher
  #define MyAppPublisher "OSmund"
#endif
#ifndef MyAppURL
  #define MyAppURL "https://osmund.uk"
#endif
#ifndef MyAppSupportURL
  #define MyAppSupportURL "https://github.com/osmund-os/osmund/issues"
#endif
#ifndef MyInstallDirName
  #define MyInstallDirName "OSmund"
#endif
#ifndef MyInstallerPrefix
  #define MyInstallerPrefix "OSmund-Windows-Setup"
#endif
#ifndef MyAppGuid
  #define MyAppGuid "3A6F8C21-9D4E-4B17-8A52-054D554E4401"
#endif
#ifndef MyAppExeName
  #define MyAppExeName "osmund-win.exe"
#endif

[Setup]
AppId={{{#MyAppGuid}}
AppName={#MyAppName}
AppVersion={#MyAppVersion}
AppVerName={#MyAppName} {#MyAppVersion}
AppPublisher={#MyAppPublisher}
AppPublisherURL={#MyAppURL}
AppSupportURL={#MyAppSupportURL}
AppUpdatesURL={#MyAppURL}/releases
DefaultDirName={autopf}\{#MyInstallDirName}
DefaultGroupName={#MyAppName}
AllowNoIcons=yes
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
PrivilegesRequired=admin
OutputDir=..\..\dist\installer
OutputBaseFilename={#MyInstallerPrefix}-v{#MyAppVersion}-x64
Compression=lzma2/ultra64
SolidCompression=yes
WizardStyle=modern
ChangesEnvironment=yes
DisableProgramGroupPage=yes
SetupIconFile=..\..\..\..\core\brand\icons\osmund.ico
UninstallDisplayIcon={app}\share\icons\osmund.ico
UninstallDisplayName={#MyAppName}
CloseApplications=yes
RestartApplications=no

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "addpath"; Description: "Add {#MyAppName} CLI (`osmund-win` + `obuntu-win` alias) to system PATH"; Flags: checkedonce
Name: "debsupport"; Description: "Optional: Enable native zero-WSL .deb & CLI shims (undo anytime via '{#MyAppExeName} linux undo')"; Flags: unchecked
Name: "launchsetup"; Description: "Open interactive {#MyShortName} Setup Wizard after install (opt-in desktop, slimming & fast boot)"; Flags: checkedonce

[Files]
; Primary Bloodlang WM & Shell (`osmund-wm-win.exe` + `osmund-shell.exe`)
Source: "..\..\dist\windows\osmund-wm-win.exe"; DestDir: "{app}\bin"; Flags: ignoreversion skipifsourcedoesntexist
Source: "..\..\dist\windows\osmund-shell.exe"; DestDir: "{app}\bin"; Flags: ignoreversion skipifsourcedoesntexist
Source: "..\..\dist\bundle\osmund-wm-win.exe"; DestDir: "{app}\bin"; Flags: ignoreversion skipifsourcedoesntexist
Source: "..\..\dist\bundle\osmund-shell.exe"; DestDir: "{app}\bin"; Flags: ignoreversion skipifsourcedoesntexist
; Core OSmund for Windows native Rust binaries (built in os\windows\dist\windows\)
Source: "..\..\dist\windows\osmund-win.exe"; DestDir: "{app}\bin"; Flags: ignoreversion
; Native `osmund.exe` PE alias (invoked directly by `osmund-doctor-core` playbooks & CLI spec)
Source: "..\..\dist\windows\osmund.exe"; DestDir: "{app}\bin"; Flags: ignoreversion
; Backward-compatible `obuntu-win.exe` alias binary for existing scripts/scheduled tasks/MCP configs
Source: "..\..\dist\windows\obuntu-win.exe"; DestDir: "{app}\bin"; Flags: ignoreversion
; Supervisor (`osmund-win-shell.exe`), legacy fallback WM (`osmund-win-wm.exe`), and Flea file manager (`flea-gui.exe` / `osmund-win-files.exe`)
Source: "..\..\dist\windows\osmund-win-shell.exe"; DestDir: "{app}\bin"; Flags: ignoreversion
Source: "..\..\dist\windows\osmund-win-wm.exe"; DestDir: "{app}\bin"; Flags: ignoreversion
Source: "..\..\dist\windows\osmund-win-files.exe"; DestDir: "{app}\bin"; Flags: ignoreversion
Source: "..\..\dist\bundle\flea-gui.exe"; DestDir: "{app}\bin"; Flags: ignoreversion skipifsourcedoesntexist
; Standalone UAC-safe rollback script (restores explorer.exe or legacy fallback without breaking Winlogon\Shell)
Source: "..\..\scripts\rollback-osmund-windows.ps1"; DestDir: "{app}\scripts"; Flags: ignoreversion
; CLI shims (`osmund.cmd` for cross-OS CLI spec parity + `obuntu-win.cmd` legacy safety alias)
Source: "..\shims\osmund.cmd"; DestDir: "{app}\bin"; Flags: ignoreversion
Source: "..\shims\obuntu-win.cmd"; DestDir: "{app}\bin"; Flags: ignoreversion
; Optional LogonUI Credential Provider v2 DLL (`OSmundCredentialProvider.dll`, opt-in via `osmund-win login enable-provider`)
Source: "..\..\dist\windows\OSmundCredentialProvider.dll"; DestDir: "{app}\bin"; Flags: ignoreversion skipifsourcedoesntexist
Source: "..\..\dist\windows\ObuntuCredentialProvider.dll"; DestDir: "{app}\bin"; Flags: ignoreversion skipifsourcedoesntexist
; Canonical OSmund Ring + British Scarlet Arc application icon
Source: "..\..\..\..\core\brand\icons\osmund.ico"; DestDir: "{app}\share\icons"; Flags: ignoreversion
; Optional bundled real Quickshell Qt6/QML + real GPUI Flea (staged under dist\bundle\ when present)
Source: "..\..\dist\bundle\*"; DestDir: "{app}\bin"; Excludes: "vc_redist.x64.exe"; Flags: ignoreversion recursesubdirs createallsubdirs skipifsourcedoesntexist
; Quickshell, Qt and Flea need the Visual C++ runtime, which a clean Windows does not have
Source: "..\..\dist\bundle\vc_redist.x64.exe"; DestDir: "{tmp}"; Flags: deleteafterinstall skipifsourcedoesntexist
; Canonical shared OSmund QML shell directly from `core/ui/quickshell/` (1:1 monorepo source, zero manual sync scripts)
Source: "..\..\..\..\core\ui\quickshell\*"; DestDir: "{app}\quickshell"; Flags: ignoreversion recursesubdirs createallsubdirs
Source: "..\..\upstream\menu\*"; DestDir: "{app}\share\menu"; Flags: ignoreversion recursesubdirs createallsubdirs
Source: "..\..\windows\themes\wallpapers\*"; DestDir: "{app}\wallpapers"; Flags: ignoreversion recursesubdirs createallsubdirs skipifsourcedoesntexist
Source: "..\..\windows\fonts\*"; DestDir: "{app}\fonts"; Flags: ignoreversion recursesubdirs createallsubdirs skipifsourcedoesntexist
Source: "..\..\windows\fonts\SymbolsNerdFontMono-Regular.ttf"; DestDir: "{autofonts}"; FontInstall: "Symbols Nerd Font Mono"; Flags: onlyifdoesntexist uninsneveruninstall skipifsourcedoesntexist

[Icons]
Name: "{autoprograms}\{#MyAppName}\{#MyShortName} Setup"; Filename: "{app}\bin\{#MyAppExeName}"; Parameters: "setup"; IconFilename: "{app}\share\icons\osmund.ico"
Name: "{autoprograms}\{#MyAppName}\{#MyShortName} Doctor"; Filename: "{app}\bin\{#MyAppExeName}"; Parameters: "doctor"; IconFilename: "{app}\share\icons\osmund.ico"
Name: "{autoprograms}\{#MyAppName}\Restore Windows Explorer"; Filename: "{app}\bin\{#MyAppExeName}"; Parameters: "shell restore"; IconFilename: "{app}\share\icons\osmund.ico"

[Run]
; Microsoft Store Win32 compliance: NEVER silently replace explorer.exe, modify services, or alter boot
; during /VERYSILENT Store installation! Users explicitly opt in via the Setup Wizard or CLI.
Filename: "{tmp}\vc_redist.x64.exe"; Parameters: "/install /quiet /norestart"; StatusMsg: "Installing the Visual C++ runtime..."; Flags: waituntilterminated; Check: FileExists(ExpandConstant('{tmp}\vc_redist.x64.exe'))
Filename: "{app}\bin\{#MyAppExeName}"; Parameters: "mcp register"; Flags: runhidden waituntilterminated
Filename: "{app}\bin\{#MyAppExeName}"; Parameters: "linux enable"; Flags: runhidden waituntilterminated; Tasks: debsupport
Filename: "{app}\bin\{#MyAppExeName}"; Parameters: "setup"; Description: "Open {#MyAppName} Setup"; Flags: nowait postinstall skipifsilent; Tasks: launchsetup

[UninstallRun]
; Microsoft Store Win32 compliance: always cleanly unregister optional greeter, undo .deb shims,
; and restore default explorer.exe shell before removing binaries so the OS is left 100% stock.
Filename: "{app}\bin\{#MyAppExeName}"; Parameters: "greeter uninstall"; Flags: runhidden waituntilterminated; RunOnceId: "OSmundUninstallGreeter"
Filename: "{app}\bin\{#MyAppExeName}"; Parameters: "linux undo"; Flags: runhidden waituntilterminated; RunOnceId: "OSmundUndoDeb"
Filename: "{app}\bin\{#MyAppExeName}"; Parameters: "shell restore"; Flags: runhidden waituntilterminated; RunOnceId: "OSmundRestoreExplorer"

[Code]
const
  EnvKey = 'SYSTEM\CurrentControlSet\Control\Session Manager\Environment';
  WinlogonKey = 'SOFTWARE\Microsoft\Windows NT\CurrentVersion\Winlogon';
  RunKey = 'Software\Microsoft\Windows\CurrentVersion\Run';
  DirOpenKey = 'Software\Classes\Directory\shell\open\command';

procedure RestoreWinlogonShellSafe();
var
  ShellVal, LowerVal, DirCmd, LowerDirCmd: string;
begin
  if RegQueryStringValue(HKEY_CURRENT_USER, WinlogonKey, 'Shell', ShellVal) then
  begin
    LowerVal := Lowercase(Trim(ShellVal));
    if (LowerVal = '') or (Pos('osmund', LowerVal) > 0) or (Pos('obuntu', LowerVal) > 0) then
      RegDeleteValue(HKEY_CURRENT_USER, WinlogonKey, 'Shell');
  end;
  RegWriteDWordValue(HKEY_LOCAL_MACHINE, WinlogonKey, 'AutoRestartShell', 1);
  RegDeleteValue(HKEY_CURRENT_USER, RunKey, 'OSmundShell');
  if RegQueryStringValue(HKEY_CURRENT_USER, DirOpenKey, '', DirCmd) then
  begin
    LowerDirCmd := Lowercase(Trim(DirCmd));
    if (Pos('osmund-win-files', LowerDirCmd) > 0) or (Pos('flea-gui', LowerDirCmd) > 0) then
      RegDeleteKeyIncludingSubkeys(HKEY_CURRENT_USER, DirOpenKey);
  end;
end;

procedure AddToSystemPath(Dir: string);
var
  PathVal: string;
begin
  if not RegQueryStringValue(HKEY_LOCAL_MACHINE, EnvKey, 'Path', PathVal) then
    PathVal := '';
  if Pos(';' + Lowercase(Dir) + ';', ';' + Lowercase(PathVal) + ';') = 0 then
  begin
    if (PathVal <> '') and (PathVal[Length(PathVal)] <> ';') then
      PathVal := PathVal + ';';
    PathVal := PathVal + Dir;
    RegWriteExpandStringValue(HKEY_LOCAL_MACHINE, EnvKey, 'Path', PathVal);
  end;
end;

procedure RemoveFromSystemPath(Dir: string);
var
  PathVal, LowerPath, LowerDir: string;
  P: Integer;
begin
  if not RegQueryStringValue(HKEY_LOCAL_MACHINE, EnvKey, 'Path', PathVal) then
    Exit;
  LowerPath := ';' + Lowercase(PathVal) + ';';
  LowerDir := ';' + Lowercase(Dir) + ';';
  P := Pos(LowerDir, LowerPath);
  if P > 0 then
  begin
    Delete(PathVal, P, Length(Dir) + 1);
    if (Length(PathVal) > 0) and (PathVal[Length(PathVal)] = ';') then
      Delete(PathVal, Length(PathVal), 1);
    RegWriteExpandStringValue(HKEY_LOCAL_MACHINE, EnvKey, 'Path', PathVal);
  end;
end;

procedure CurStepChanged(CurStep: TSetupStep);
begin
  if (CurStep = ssPostInstall) and WizardIsTaskSelected('addpath') then
    AddToSystemPath(ExpandConstant('{app}\bin'));
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
begin
  if CurUninstallStep = usUninstall then
    RestoreWinlogonShellSafe();
  if CurUninstallStep = usPostUninstall then
  begin
    RestoreWinlogonShellSafe();
    RemoveFromSystemPath(ExpandConstant('{app}\bin'));
  end;
end;
