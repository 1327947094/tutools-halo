; Tutools-Halo installer script (Inno Setup 6).
; Build: iscc installer\tutools-halo.iss
; Relative paths resolve against this script's folder, so the repo root is "..".
; Requires Inno Setup 6.3+ because of ArchitecturesInstallIn64BitMode=x64compatible.
; Red line: this script must never contain online update / telemetry configuration.

#define AppName "Tutools-Halo"
#define AppVersion "0.1.0"
#define AppExeName "halo.exe"

[Setup]
AppId={{8E2F5A31-9C4B-4A7D-8F25-3B1E6C0D4A72}
AppName={#AppName}
AppVersion={#AppVersion}
AppVerName={#AppName} {#AppVersion}
AppPublisher=Tutools-Halo
DefaultDirName={autopf}\Tutools-Halo
DefaultGroupName=Tutools-Halo
DisableProgramGroupPage=yes
OutputDir=output
OutputBaseFilename=Tutools-Halo-{#AppVersion}-setup
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0
SetupIconFile=..\crates\halo-app\assets\icons\icon.ico
UninstallDisplayIcon={app}\{#AppExeName}
UninstallDisplayName={#AppName}

[Tasks]
Name: "desktopicon"; Description: "Create a desktop shortcut"; GroupDescription: "Additional shortcuts:"; Flags: unchecked
Name: "autostart"; Description: "Start {#AppName} with Windows (minimized, --autostart)"; GroupDescription: "Startup:"; Flags: unchecked

[Files]
Source: "D:\workspace\halo-target\release\{#AppExeName}"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\crates\halo-app\assets\scene-preview-index-a160.json"; DestDir: "{app}\assets"; Flags: ignoreversion
Source: "..\crates\halo-app\assets\distribution.json"; DestDir: "{app}\assets"; Flags: ignoreversion
Source: "..\crates\halo-app\assets\icons\icon.ico"; DestDir: "{app}\assets\icons"; Flags: ignoreversion
Source: "..\crates\halo-app\assets\icons\icon-256.png"; DestDir: "{app}\assets\icons"; Flags: ignoreversion

[Icons]
Name: "{group}\{#AppName}"; Filename: "{app}\{#AppExeName}"
Name: "{group}\Uninstall {#AppName}"; Filename: "{uninstallexe}"
Name: "{autodesktop}\{#AppName}"; Filename: "{app}\{#AppExeName}"; Tasks: desktopicon

[Registry]
; Same HKCU Run value the app writes itself (halo-win startup.rs, F02):
; value name Tutools-Halo, data "<exe>" --autostart. Never create a second key.
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: string; ValueName: "Tutools-Halo"; ValueData: """{app}\{#AppExeName}"" --autostart"; Tasks: autostart; Flags: uninsdeletevalue

[Run]
Filename: "{app}\{#AppExeName}"; Description: "Launch {#AppName}"; Flags: nowait postinstall skipifsilent

[UninstallDelete]
; Program files only. The user data folder is never deleted from here (see [Code]).
Type: filesandordirs; Name: "{app}\assets"

[Code]
procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  DataDir: String;
begin
  if CurUninstallStep <> usPostUninstall then
    Exit;
  DataDir := ExpandConstant('{localappdata}\Tutools-Halo');
  if not DirExists(DataDir) then
    Exit;
  if MsgBox('Tutools-Halo kept its settings in:' + #13#10 + DataDir + #13#10 + #13#10 +
            'Delete this folder now?' + #13#10 +
            'Choose No to keep your settings for a reinstall.',
            mbConfirmation, MB_YESNO or MB_DEFBUTTON2) = IDYES then
    DelTree(DataDir, True, True, True);
end;
