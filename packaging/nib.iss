#define MyAppName "Nib"
#ifdef AppVersion
  #define MyAppVersion AppVersion
#else
  #ifndef MyAppVersion
    #define MyAppVersion "0.3.5"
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
DisableDirPage=no
UsePreviousAppDir=yes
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
Name: "contextmenu"; Description: "Add ""Open with Nib"" to Explorer right-click menu and Open with list"; GroupDescription: "Windows Explorer integration:"

[Files]
Source: "{#ExeSource}"; DestDir: "{app}"; DestName: "{#MyAppExeName}"; Flags: ignoreversion
Source: "..\README.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\README.en.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\LICENSE-MIT"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\LICENSE-APACHE"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{group}\Nib"; Filename: "{app}\{#MyAppExeName}"
Name: "{autodesktop}\Nib"; Filename: "{app}\{#MyAppExeName}"; Tasks: desktopicon

[Registry]
Root: HKCU; Subkey: "Software\Classes\*\shell\Nib"; ValueType: string; ValueName: ""; ValueData: "用 Nib 打开"; Flags: uninsdeletekey; Tasks: contextmenu
Root: HKCU; Subkey: "Software\Classes\*\shell\Nib"; ValueType: string; ValueName: "Icon"; ValueData: """{app}\{#MyAppExeName}"",0"; Tasks: contextmenu
Root: HKCU; Subkey: "Software\Classes\*\shell\Nib\command"; ValueType: string; ValueName: ""; ValueData: """{app}\{#MyAppExeName}"" ""%1"""; Flags: uninsdeletekey; Tasks: contextmenu
Root: HKCU; Subkey: "Software\Classes\Applications\Nib.exe"; ValueType: string; ValueName: "FriendlyAppName"; ValueData: "Nib"; Flags: uninsdeletekey; Tasks: contextmenu
Root: HKCU; Subkey: "Software\Classes\Applications\Nib.exe\shell\open\command"; ValueType: string; ValueName: ""; ValueData: """{app}\{#MyAppExeName}"" ""%1"""; Tasks: contextmenu

[Run]
Filename: "{app}\{#MyAppExeName}"; Description: "Launch Nib"; Flags: nowait postinstall skipifsilent
Filename: "{app}\{#MyAppExeName}"; Flags: nowait skipifnotsilent; Check: ShouldRelaunchAfterSilentUpdate

[Code]
const
  PROCESS_QUERY_LIMITED_INFORMATION = $1000;

function EnumProcesses(var ProcessIds: DWORD; Count: DWORD; var Needed: DWORD): BOOL;
  external 'EnumProcesses@psapi.dll stdcall';
function OpenProcess(DesiredAccess: DWORD; InheritHandle: BOOL; ProcessId: DWORD): THandle;
  external 'OpenProcess@kernel32.dll stdcall';
function CloseHandle(Handle: THandle): BOOL;
  external 'CloseHandle@kernel32.dll stdcall';
function QueryFullProcessImageNameW(ProcessHandle: THandle; Flags: DWORD;
  ExeName: String; var Size: DWORD): BOOL;
  external 'QueryFullProcessImageNameW@kernel32.dll stdcall';
procedure SHChangeNotify(wEventId: Integer; uFlags: UINT; dwItem1, dwItem2: LongInt);
  external 'SHChangeNotify@shell32.dll stdcall';

procedure CurStepChanged(CurStep: TSetupStep);
begin
  if CurStep = ssPostInstall then
    // SHCNE_ASSOCCHANGED ($08000000) + SHCNF_IDLIST ($0000)
    SHChangeNotify($08000000, $0000, 0, 0);
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
begin
  if CurUninstallStep = usPostUninstall then
  begin
    // Remove shell menu keys even when they were enabled later from Nib's
    // in-app Settings rather than via the installer task.
    RegDeleteKeyIncludingSubkeys(HKEY_CURRENT_USER, 'Software\Classes\*\shell\Nib');
    RegDeleteKeyIncludingSubkeys(HKEY_CURRENT_USER, 'Software\Classes\Applications\Nib.exe');
    SHChangeNotify($08000000, $0000, 0, 0);
  end;
end;

// Find the directory of a running Nib.exe so in-app updates from older builds
// (which invoke the installer with /SILENT and without /DIR) still update the
// copy the user is actually running instead of DefaultDirName on C:.
var
  DetectedNibDir: String;

function FindRunningNibDir: String;
var
  Pids: array of DWORD;
  Needed, Count, i, BufLen: DWORD;
  Handle: THandle;
  Buf, Path: String;
begin
  Result := '';
  SetLength(Pids, 4096);
  Needed := 0;
  if not EnumProcesses(Pids[0], 16384, Needed) then
    exit;
  Count := Needed div 4;
  if Count > 4096 then
    Count := 4096;
  SetLength(Buf, 32768);
  for i := 0 to Count - 1 do
  begin
    Handle := OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, False, Pids[i]);
    if Handle <> 0 then
    begin
      SetLength(Buf, 32768);
      BufLen := 32768;
      if QueryFullProcessImageNameW(Handle, 0, Buf, BufLen) then
      begin
        SetLength(Buf, BufLen);
        Path := Buf;
        if CompareText(ExtractFileName(Path), '{#MyAppExeName}') = 0 then
        begin
          Log(Format('Found running %s (PID %d): %s', ['{#MyAppExeName}', Pids[i], Path]));
          Result := ExtractFileDir(Path);
          CloseHandle(Handle);
          exit;
        end;
      end;
      CloseHandle(Handle);
    end;
  end;
end;

function InitializeSetup(): Boolean;
begin
  // Capture the running copy as early as possible: the legacy updater closes
  // Nib right after spawning Setup, so Nib may already be gone later on.
  if ExpandConstant('{param:DIR}') = '' then
    DetectedNibDir := FindRunningNibDir;
  Result := True;
end;

procedure InitializeWizard;
begin
  if ExpandConstant('{param:DIR}') = '' then
  begin
    if DetectedNibDir = '' then
      DetectedNibDir := FindRunningNibDir;
    if DetectedNibDir <> '' then
    begin
      WizardForm.DirEdit.Text := DetectedNibDir;
      Log('Using running app directory for update: ' + DetectedNibDir);
    end;
  end;
end;

// Legacy in-app updaters (v0.3.1/v0.3.2) spawn Setup with `/SILENT` and then
// close Nib, which previously skipped `[Run]` and left the app closed. Relaunch
// Nib after a silent update, while leaving `/VERYSILENT` automation alone.
function ShouldRelaunchAfterSilentUpdate: Boolean;
begin
  Result := Pos('/VERYSILENT', Uppercase(GetCmdTail)) = 0;
end;
