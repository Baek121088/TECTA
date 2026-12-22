; The Windows installer. scripts\package.ps1 runs it:
;   ISCC /DVersion=0.0.1 /DStage=<staged files> /O<folder> installer.iss
; It installs for the current user only and needs no administrator rights.

[Setup]
AppId={{7C0C6E0B-3C1D-4B7E-9A55-7D1F0E5B6A21}
AppName=TECTA
AppVersion={#Version}
AppVerName=TECTA {#Version}
AppPublisher=TECTA contributors
AppPublisherURL=https://github.com/Baek121088/TECTA
AppSupportURL=https://github.com/Baek121088/TECTA/issues
AppUpdatesURL=https://github.com/Baek121088/TECTA/releases
VersionInfoVersion={#Version}
DefaultDirName={autopf}\TECTA
DisableProgramGroupPage=yes
DisableDirPage=no
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0
OutputBaseFilename=tecta-{#Version}-setup
SetupIconFile=..\assets\icon.ico
UninstallDisplayIcon={app}\tecta.exe
UninstallDisplayName=TECTA
WizardStyle=modern
Compression=lzma2/max
SolidCompression=yes
ChangesAssociations=yes
CloseApplications=yes
RestartApplications=no

[Languages]
Name: "en"; MessagesFile: "compiler:Default.isl"
Name: "ko"; MessagesFile: "compiler:Languages\Korean.isl"

[CustomMessages]
en.OpenProjects=Open .tecta projects with TECTA
ko.OpenProjects=.tecta 프로젝트를 TECTA로 열기

[Tasks]
Name: "open"; Description: "{cm:OpenProjects}"
Name: "desktop"; Description: "{cm:CreateDesktopIcon}"; Flags: unchecked

[Files]
Source: "{#Stage}\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs
; Tells TECTA to keep projects in Documents\TECTA.
Source: "installed.txt"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\TECTA"; Filename: "{app}\tecta.exe"
Name: "{autodesktop}\TECTA"; Filename: "{app}\tecta.exe"; Tasks: desktop

[Registry]
Root: HKA; Subkey: "Software\Classes\.tecta"; ValueType: string; ValueData: "TECTA.Project"; Flags: uninsdeletevalue uninsdeletekeyifempty; Tasks: open
Root: HKA; Subkey: "Software\Classes\TECTA.Project"; ValueType: string; ValueData: "TECTA project"; Flags: uninsdeletekey; Tasks: open
Root: HKA; Subkey: "Software\Classes\TECTA.Project\DefaultIcon"; ValueType: string; ValueData: """{app}\tecta.exe"",0"; Tasks: open
Root: HKA; Subkey: "Software\Classes\TECTA.Project\shell\open\command"; ValueType: string; ValueData: """{app}\tecta.exe"" ""%1"""; Tasks: open

[Run]
Filename: "{app}\tecta.exe"; Description: "{cm:LaunchProgram,TECTA}"; Flags: nowait postinstall skipifsilent
