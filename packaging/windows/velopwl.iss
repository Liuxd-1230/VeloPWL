; VeloPWL Windows Installer Script (Inno Setup 6)
; Installs per-user under %LOCALAPPDATA%\VeloPWL (no UAC needed, enabling seamless remote self-updates!)

#ifndef MyAppVersion
  #define MyAppVersion "0.4.1"
#endif
#ifndef StageDir
  #define StageDir "..\..\dist-release\stage\VeloPWL"
#endif
#ifndef OutputDirPath
  #define OutputDirPath "..\..\dist-release"
#endif

#define MyAppName "VeloPWL"
#define MyAppPublisher "Liuxd-1230"
#define MyAppURL "https://github.com/Liuxd-1230/VeloPWL"
#define MyAppExeName "VeloPWL.exe"

[Setup]
AppId={{7D58A1E0-3C74-4F62-9B2A-82C1D9C04F11}
AppName={#MyAppName}
AppVersion={#MyAppVersion}
AppVerName={#MyAppName} {#MyAppVersion}
AppPublisher={#MyAppPublisher}
AppPublisherURL={#MyAppURL}
AppSupportURL={#MyAppURL}/issues
AppUpdatesURL={#MyAppURL}/releases
DefaultDirName={localappdata}\{#MyAppName}
DefaultGroupName={#MyAppName}
AllowNoIcons=yes
LicenseFile=..\..\LICENSE
OutputDir={#OutputDirPath}
OutputBaseFilename=VeloPWL-Setup-v{#MyAppVersion}-windows-x86_64
Compression=lzma2/ultra64
SolidCompression=yes
WizardStyle=modern
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
CloseApplications=yes
RestartApplications=no
UninstallDisplayName={#MyAppName} ({#MyAppVersion})

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "Create a &desktop shortcut"; GroupDescription: "Additional icons:"

[Files]
Source: "{#StageDir}\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs

[Icons]
Name: "{group}\{#MyAppName}"; Filename: "{app}\VeloPWL.exe"; WorkingDir: "{app}"; Comment: "Launch VeloPWL Native Desktop App"
Name: "{group}\{#MyAppName} (Browser Debug)"; Filename: "{app}\VeloPWL.cmd"; WorkingDir: "{app}"; Comment: "Launch VeloPWL in Browser Debug Mode (http://127.0.0.1:3001)"
Name: "{group}\Uninstall {#MyAppName}"; Filename: "{uninstallexe}"
Name: "{autodesktop}\{#MyAppName}"; Filename: "{app}\VeloPWL.exe"; WorkingDir: "{app}"; Tasks: desktopicon; Comment: "Launch VeloPWL Native Desktop App"

[Run]
Filename: "{app}\VeloPWL.exe"; WorkingDir: "{app}"; Description: "Launch {#MyAppName} Desktop App"; Flags: nowait postinstall skipifsilent

[UninstallDelete]
Type: filesandordirs; Name: "{app}\.velopwl-update-staging"
Type: filesandordirs; Name: "{app}\.update-backup"
Type: files; Name: "{app}\.velopwl-write-test"
