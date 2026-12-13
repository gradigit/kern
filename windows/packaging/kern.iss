; Inno Setup script for Kern for Windows.
; Compile with:  iscc windows\packaging\kern.iss
; (Inno Setup 6 must be installed; see README.md in this directory.)
; The result is an unsigned per-user installer - no admin rights required.

#define AppName "Kern"
#define AppVersion "0.1.4"
#define AppPublisher "Kern"
#define AppExe "Kern.exe"

[Setup]
AppId={{8F4B2C1E-6A7D-4E2B-9C3F-2D5A1B7E9C40}
AppName={#AppName}
AppVersion={#AppVersion}
AppPublisher={#AppPublisher}
DefaultDirName={localappdata}\Programs\{#AppName}
DefaultGroupName={#AppName}
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
OutputDir=..\..\..\.swarm\scratch\installer
OutputBaseFilename=Kern-{#AppVersion}-windows-x64-setup
SetupIconFile=..\assets\kern.ico
UninstallDisplayIcon={app}\{#AppExe}
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
; Unsigned: SmartScreen will warn. Sign the output with signtool if a
; certificate is available (see README.md).

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Files]
Source: "..\target\release\kern-shell.exe"; DestDir: "{app}"; DestName: "{#AppExe}"; Flags: ignoreversion
Source: "..\USAGE.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\README.windows.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\LIMITATIONS.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\LICENSE"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{group}\{#AppName}"; Filename: "{app}\{#AppExe}"
Name: "{autodesktop}\{#AppName}"; Filename: "{app}\{#AppExe}"; Tasks: desktopicon

[Tasks]
Name: "desktopicon"; Description: "Create a desktop shortcut"; GroupDescription: "Additional shortcuts:"; Flags: unchecked

[Run]
Filename: "{app}\{#AppExe}"; Description: "Launch {#AppName}"; Flags: nowait postinstall skipifsilent

[UninstallDelete]
Type: filesandordirs; Name: "{app}"
