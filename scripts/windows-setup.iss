; Builds the Windows setup, for one account and without administrator rights:
;   cargo build --release --locked
;   iscc scripts\windows-setup.iss
; The result is target\Disk-Timeline-Setup.exe. It needs Inno Setup 6.

#ifndef Exe
#define Exe "..\target\release\disk-timeline.exe"
#endif
#ifndef Title
#define Title "Disk Timeline"
#endif
#ifndef Output
#define Output "Disk-Timeline-Setup"
#endif
#ifndef License
#define License "..\LICENSE"
#endif
#ifndef OutDir
#define OutDir "..\target"
#endif
#define Version GetVersionNumbersString(Exe)

[Setup]
AppId=com.2tsoftwareapp.disk-timeline
AppName={#Title}
AppVersion={#Version}
#if Title != "Disk Timeline"
UninstallDisplayName={#Title}
#endif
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
OutputDir={#OutDir}
OutputBaseFilename={#Output}
SetupIconFile=..\assets\icons\disk-timeline.ico
UninstallDisplayIcon={app}\disk-timeline.exe
WizardStyle=modern
Compression=lzma2
SolidCompression=yes
; The icon keeps the program running after its window closes.
CloseApplications=force
RestartApplications=no

[Files]
Source: "{#Exe}"; DestDir: "{app}"; DestName: "disk-timeline.exe"; Flags: ignoreversion
Source: "..\assets\icons\disk-timeline.png"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#License}"; DestDir: "{app}"; DestName: "LICENSE.txt"; Flags: ignoreversion
#ifdef Notices
Source: "{#Notices}"; DestDir: "{app}"; DestName: "THIRD-PARTY.txt"; Flags: ignoreversion
#endif

[Icons]
Name: "{autoprograms}\Disk Timeline"; Filename: "{app}\disk-timeline.exe"; AppUserModelID: "disk-timeline"

[Run]
Filename: "{app}\disk-timeline.exe"; Description: "Open {#Title}"; Flags: nowait postinstall skipifsilent

[UninstallRun]
Filename: "{sys}\taskkill.exe"; Parameters: "/F /IM disk-timeline.exe"; Flags: runhidden; RunOnceId: "Stop"
Filename: "{sys}\schtasks.exe"; Parameters: "/Delete /F /TN ""Disk Timeline daily scan"""; Flags: runhidden; RunOnceId: "DailyScan"

[Registry]
; The app writes these itself. They are named here so that uninstalling takes them away. The scans stay.
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueName: "disk-timeline"; ValueType: none; Flags: uninsdeletevalue dontcreatekey
Root: HKCU; Subkey: "Software\Classes\AppUserModelId\disk-timeline"; ValueType: none; Flags: uninsdeletekey dontcreatekey
