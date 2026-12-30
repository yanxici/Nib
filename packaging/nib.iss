#define MyAppName "Nib"
#ifdef AppVersion
  #define MyAppVersion AppVersion
#else
  #ifndef MyAppVersion
    #define MyAppVersion "0.3.1"
  #endif
#endif
#ifndef ExeSource
  #define ExeSource "..\target\dist\Nib.exe"
#endif
#define MyAppPublisher "Nib Contributors"
#define MyAppExeName "Nib.exe"

[Setup]
AppId={{A8CBFEC6-3C41-4D68-8BB6-5F3C5A874D5D}
AppName={#MyAppName}
AppVersion={#MyAppVersion}
AppPublisher={#MyAppPublisher}
DefaultDirName={localappdata}\Programs\Nib
DefaultGroupName=Nib
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
OutputDir=..\dist
OutputBaseFilename=Nib-Setup-{#MyAppVersion}
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
UninstallDisplayName=Nib
UninstallDisplayIcon={app}\{#MyAppExeName}
SetupIconFile=nib.ico
CloseApplications=yes
RestartApplications=no
SetupLogging=yes

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "Create a desktop shortcut"; GroupDescription: "Additional icons:"; Flags: unchecked

[Files]
Source: "{#ExeSource}"; DestDir: "{app}"; DestName: "{#MyAppExeName}"; Flags: ignoreversion
Source: "..\README.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\README.en.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\LICENSE-MIT"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\LICENSE-APACHE"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{group}\Nib"; Filename: "{app}\{#MyAppExeName}"
Name: "{autodesktop}\Nib"; Filename: "{app}\{#MyAppExeName}"; Tasks: desktopicon

[Run]
Filename: "{app}\{#MyAppExeName}"; Description: "Launch Nib"; Flags: nowait postinstall skipifsilent
