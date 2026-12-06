; Inno Setup script for Nexa (Windows)
; Per-user install — no UAC/admin prompt required.
; Build: ISCC /DMyAppVersion=2.0.0 packaging\nexa_gui.iss
;
; The AppId GUID is fixed forever — Inno uses it to detect and replace prior installs
; on upgrade. Never change it across releases.

#ifndef MyAppVersion
  #define MyAppVersion "0.0.0"
#endif

#define MyAppName      "Nexa"
#define MyAppPublisher "Nexa"
#define MyAppExeName   "nexa-gui.exe"

[Setup]
AppId={{8C4E9A21-5F3B-4D72-A19E-3E6B0C4F8D12}
AppName={#MyAppName}
AppVersion={#MyAppVersion}
AppPublisher={#MyAppPublisher}
AppVerName={#MyAppName} {#MyAppVersion}

; Per-user install — no UAC prompt.
; {autopf} resolves to %LocalAppData%\Programs when PrivilegesRequired=lowest.
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
DefaultDirName={autopf}\{#MyAppName}
DefaultGroupName={#MyAppName}
DisableProgramGroupPage=yes

SetupIconFile=assets\icon.ico
UninstallDisplayIcon={app}\{#MyAppExeName}
WizardStyle=modern
Compression=lzma2/max
SolidCompression=yes

OutputDir=..\out
OutputBaseFilename=Nexa-Setup-{#MyAppVersion}

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; Flags: unchecked

[Files]
; Native Rust release binaries — nexa-gui.exe and nexa.exe
Source: "..\dist\nexa-gui\*"; DestDir: "{app}"; Flags: recursesubdirs createallsubdirs ignoreversion

[Icons]
Name: "{autoprograms}\{#MyAppName}"; Filename: "{app}\{#MyAppExeName}"
Name: "{autodesktop}\{#MyAppName}";  Filename: "{app}\{#MyAppExeName}"; Tasks: desktopicon

[Run]
Filename: "{app}\{#MyAppExeName}"; Description: "{cm:LaunchProgram,{#MyAppName}}"; \
  Flags: nowait postinstall skipifsilent
