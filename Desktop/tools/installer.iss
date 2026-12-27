#ifndef AppVersion
  #error AppVersion must be supplied by package.ps1
#endif

[Setup]
AppId={{1E89235B-1293-41EC-99C2-CFA055D29F12}
AppName=DeltaTorX
AppVersion={#AppVersion}
AppPublisher=horvickk
AppPublisherURL=https://github.com/horvickk/DeltaTorX
AppSupportURL=https://github.com/horvickk/DeltaTorX/issues
AppUpdatesURL=https://github.com/horvickk/DeltaTorX/releases
DefaultDirName={localappdata}\Programs\DeltaTorX
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0.19041
UninstallDisplayIcon={app}\DeltaTorX.exe
SetupIconFile=..\dist\app.ico
Compression=lzma2/fast
SolidCompression=yes
WizardStyle=modern
OutputDir=..\dist\release
OutputBaseFilename=deltatorx-v{#AppVersion}-windows-x64-setup

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"
Name: "russian"; MessagesFile: "compiler:Languages\Russian.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
Source: "..\dist\DeltaTorX\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs

[Icons]
Name: "{autoprograms}\DeltaTorX"; Filename: "{app}\DeltaTorX.exe"
Name: "{autodesktop}\DeltaTorX"; Filename: "{app}\DeltaTorX.exe"; Tasks: desktopicon

[Code]
procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  Current: String;
  Key: String;
begin
  Key := 'Software\Microsoft\Windows\CurrentVersion\Run';
  if CurUninstallStep = usUninstall then
    if RegQueryStringValue(HKCU, Key, 'DeltaTorX', Current) then
      if CompareText(Current, '"' + ExpandConstant('{app}\DeltaTorX.exe') + '" --startup') = 0 then
        RegDeleteValue(HKCU, Key, 'DeltaTorX');
end;

[Run]
Filename: "{app}\DeltaTorX.exe"; Description: "{cm:LaunchProgram,DeltaTorX}"; Flags: nowait postinstall skipifsilent
