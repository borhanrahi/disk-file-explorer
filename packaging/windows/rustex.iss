; Inno Setup script for RustEx.
; Builds a setup exe that installs to Program Files and creates an uninstaller
; (Apps & Features entry plus Uninstall RustEx in the Start Menu).
; Compile from the repo root with:
;   ISCC.exe /DAppVersion=0.1.11 packaging\windows\rustex.iss

#ifndef AppVersion
  #define AppVersion "0.1.11"
#endif

#define AppName "RustEx"
#define AppExe "rustex.exe"
#define StageDir "..\..\dist"
#define PortableName "rustex-windows-x64.exe"

[Setup]
AppId=RustEx
AppName={#AppName}
AppVersion={#AppVersion}
AppVerName={#AppName} {#AppVersion}
AppPublisher={#AppName}
AppPublisherURL=https://github.com/
DefaultDirName={autopf}\{#AppName}
DefaultGroupName={#AppName}
DisableProgramGroupPage=yes
PrivilegesRequired=admin
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
OutputDir={#StageDir}
OutputBaseFilename=RustEx-Setup-{#AppVersion}
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
SetupIconFile=..\..\assets\logo\rustex.ico
UninstallDisplayName={#AppName}
UninstallDisplayIcon={app}\{#AppExe}
Uninstallable=yes
CloseApplications=yes

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
Source: "{#StageDir}\{#PortableName}"; DestDir: "{app}"; DestName: "{#AppExe}"; Flags: ignoreversion

[Icons]
Name: "{group}\{#AppName}"; Filename: "{app}\{#AppExe}"
Name: "{group}\Uninstall {#AppName}"; Filename: "{uninstallexe}"
Name: "{autodesktop}\{#AppName}"; Filename: "{app}\{#AppExe}"; Tasks: desktopicon

[Run]
; No skipifsilent: the in-app updater runs the setup silently and expects
; the app to come back afterwards.
Filename: "{app}\{#AppExe}"; Description: "{cm:LaunchProgram,{#AppName}}"; Flags: nowait postinstall

[UninstallDelete]
; Remove the unpacked libmpv DLL cache and any leftover files the app wrote.
Type: filesandordirs; Name: "{localappdata}\rustex"
