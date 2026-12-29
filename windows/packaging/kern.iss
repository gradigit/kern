; Inno Setup script for Kern for Windows.
; Use scripts\package-windows.ps1 -InstallerCompiler with the path to ISCC.
; (Use Inno Setup 6.3+ or 7. See README.md in this directory.)
; The result is an unsigned per-user installer - no admin rights required.

#define AppName "Kern"
#ifndef KernBinary
  #define KernBinary SourcePath + "..\target\release\kern-shell.exe"
#endif
#ifndef RustNotices
  #error Use package-windows.ps1 to supply the Rust standard library notices
#endif
#define AppVersion GetStringFileInfo(KernBinary, "ProductVersion")
#if AppVersion == ""
  #error Kern executable is missing its product version
#endif
#define AppPublisher "Kern"
#define AppExe "Kern.exe"

[Setup]
#ifdef KernSmokeTest
AppId=KernInstallerSmokeTest
CreateUninstallRegKey=no
UsePreviousAppDir=no
#else
AppId={{8F4B2C1E-6A7D-4E2B-9C3F-2D5A1B7E9C40}
ChangesAssociations=yes
#endif
AppName={#AppName}
AppVersion={#AppVersion}
VersionInfoVersion={#AppVersion}
VersionInfoProductName={#AppName}
AppPublisher={#AppPublisher}
DefaultDirName={localappdata}\Programs\{#AppName}
DefaultGroupName={#AppName}
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
OutputDir=..\target\package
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
Source: "{#KernBinary}"; DestDir: "{app}"; DestName: "{#AppExe}"; Flags: ignoreversion
Source: "..\USAGE.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\README.windows.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\THIRD-PARTY-NOTICES.txt"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#RustNotices}"; DestDir: "{app}"; DestName: "COPYRIGHT-library.html"; Flags: ignoreversion
Source: "..\LIMITATIONS.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\..\LICENSE"; DestDir: "{app}"; Flags: ignoreversion

#ifndef KernSmokeTest
; Offer Kern in "Open with" without changing the user's default editor.
[Registry]
Root: HKCU; Subkey: "Software\Classes\Applications\Kern.exe"; ValueType: string; ValueName: "FriendlyAppName"; ValueData: "{#AppName}"; Flags: uninsdeletevalue uninsdeletekeyifempty
Root: HKCU; Subkey: "Software\Classes\Applications\Kern.exe\shell\open\command"; ValueType: string; ValueData: """{app}\{#AppExe}"" ""%1"""; Flags: uninsdeletevalue uninsdeletekeyifempty
Root: HKCU; Subkey: "Software\Classes\Applications\Kern.exe\SupportedTypes"; ValueType: string; ValueName: ".md"; ValueData: ""; Flags: uninsdeletevalue uninsdeletekeyifempty
Root: HKCU; Subkey: "Software\Classes\Applications\Kern.exe\SupportedTypes"; ValueType: string; ValueName: ".markdown"; ValueData: ""; Flags: uninsdeletevalue uninsdeletekeyifempty

[Icons]
Name: "{group}\{#AppName}"; Filename: "{app}\{#AppExe}"
Name: "{autodesktop}\{#AppName}"; Filename: "{app}\{#AppExe}"; Tasks: desktopicon

[Tasks]
Name: "desktopicon"; Description: "Create a desktop shortcut"; GroupDescription: "Additional shortcuts:"; Flags: unchecked

[Run]
Filename: "{app}\{#AppExe}"; Description: "Launch {#AppName}"; Flags: nowait postinstall skipifsilent
#endif

[Code]
function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  Folder: String;
begin
  Result := '';
  Folder := AddBackslash(ExpandConstant('{app}'));
  { Keep the two uninstallers from claiming the same files. }
  if FileExists(Folder + 'kern-install.json') then
  begin
    Result := 'This folder contains a Kern PowerShell installation. Choose a different folder or remove that copy with uninstall-windows.ps1 first.';
    Exit;
  end;
  { An upgrade may replace the files owned by a previous Kern Setup.
    A new install must leave pre-existing documents with those names alone. }
  if FileExists(Folder + 'unins000.exe') and FileExists(Folder + 'unins000.dat')
     and FileExists(Folder + '{#AppExe}') then
    Exit;
  if FileExists(Folder + '{#AppExe}') or FileExists(Folder + 'USAGE.md') or
     FileExists(Folder + 'README.windows.md') or FileExists(Folder + 'LIMITATIONS.md') or
     FileExists(Folder + 'THIRD-PARTY-NOTICES.txt') or FileExists(Folder + 'COPYRIGHT-library.html') or
     FileExists(Folder + 'LICENSE') then
    Result := 'This folder already contains files with names used by Kern. Choose another installation folder to keep those files.';
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  FileName: String;
  Shell, Link: Variant;
begin
  if CurUninstallStep <> usUninstall then
    Exit;
#ifdef KernSmokeTest
  FileName := ExpandConstant('{app}\Kern (background).lnk');
#else
  FileName := ExpandConstant('{userstartup}\Kern (background).lnk');
#endif
  if not FileExists(FileName) then
    Exit;
  try
    Shell := CreateOleObject('WScript.Shell');
    Link := Shell.CreateShortcut(FileName);
    if (CompareText(Link.TargetPath, ExpandConstant('{app}\{#AppExe}')) = 0) and
       (Link.Arguments = '--background') then
      if not DeleteFile(FileName) then
        Log('Unable to remove the Kern Startup shortcut.');
  except
    Log('Keeping unrecognized Startup shortcut. ' + GetExceptionMessage);
  end;
end;
