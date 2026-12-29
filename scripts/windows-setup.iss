; Builds the Windows setup, for one account and without administrator rights:
;   cargo build --release --locked
;   iscc scripts\windows-setup.iss
; The result is target\Disk-Timeline-Setup.exe. It needs Inno Setup 6.

#define Exe "..\target\release\disk-timeline.exe"
#define Version GetVersionNumbersString(Exe)

[Setup]
AppId=com.2tsoftwareapp.disk-timeline
AppName=Disk Timeline
AppVersion={#Version}
AppPublisher=2T Software
AppPublisherURL=https://2tsoftwareapp.github.io/disk-timeline/
DefaultDirName={autopf}\Disk Timeline
DefaultGroupName=Disk Timeline
DisableProgramGroupPage=yes
DisableDirPage=yes
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0.17763
OutputDir=..\target
OutputBaseFilename=Disk-Timeline-Setup
SetupIconFile=..\assets\icons\disk-timeline.ico
UninstallDisplayIcon={app}\disk-timeline.exe
WizardStyle=modern
Compression=lzma2
SolidCompression=yes
; The icon keeps the program running after its window closes.
CloseApplications=force
RestartApplications=no

[Files]
Source: "{#Exe}"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\assets\icons\disk-timeline.png"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\LICENSE"; DestDir: "{app}"; DestName: "LICENSE.txt"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\Disk Timeline"; Filename: "{app}\disk-timeline.exe"; AppUserModelID: "disk-timeline"

[Run]
Filename: "{app}\disk-timeline.exe"; Description: "Open Disk Timeline"; Flags: nowait postinstall skipifsilent

[UninstallRun]
Filename: "{sys}\taskkill.exe"; Parameters: "/F /IM disk-timeline.exe"; Flags: runhidden; RunOnceId: "Stop"
Filename: "{sys}\schtasks.exe"; Parameters: "/Delete /F /TN ""Disk Timeline daily scan"""; Flags: runhidden; RunOnceId: "DailyScan"

[Registry]
; The app writes these itself. They are named here so that uninstalling takes them away. The scans stay.
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueName: "disk-timeline"; ValueType: none; Flags: uninsdeletevalue dontcreatekey
Root: HKCU; Subkey: "Software\Classes\AppUserModelId\disk-timeline"; ValueType: none; Flags: uninsdeletekey dontcreatekey
