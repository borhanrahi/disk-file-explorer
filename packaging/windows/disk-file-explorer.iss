; Inno Setup script for Disk File Explorer.
; Builds a setup exe that installs to Program Files and creates an uninstaller
; (Apps & Features entry plus Uninstall Disk File Explorer in the Start Menu).
; Compile from the repo root with:
;   ISCC.exe /DAppVersion=0.1.10 packaging\windows\disk-file-explorer.iss

#ifndef AppVersion
  #define AppVersion "0.1.10"
#endif

#define AppName "Disk File Explorer"
#define AppExe "disk-file-explorer.exe"
#define StageDir "..\..\dist"
#define PortableName "disk-file-explorer-windows-x64.exe"

[Setup]
AppId=DiskFileExplorer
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
OutputBaseFilename=DiskFileExplorer-Setup-{#AppVersion}
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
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
Filename: "{app}\{#AppExe}"; Description: "{cm:LaunchProgram,{#AppName}}"; Flags: nowait postinstall skipifsilent

[UninstallDelete]
; Remove the unpacked libmpv DLL cache and any leftover files the app wrote.
Type: filesandordirs; Name: "{localappdata}\disk-file-explorer"
