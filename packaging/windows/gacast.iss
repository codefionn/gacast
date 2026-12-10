; Inno Setup script for the per-user Windows installer.
;
;     iscc /DVersion=0.2.0 /DSourceDir=<dir with gacast.exe> /DOutputDir=<dir> gacast.iss
;
; It installs silently with
;
;     gacast-<version>-windows-x86_64-setup.exe /VERYSILENT /SUPPRESSMSGBOXES /NORESTART
;
; which is what the Microsoft Store runs. release.yml installs and uninstalls it that way on
; every tag.
;
; It installs every file in SourceDir into %LOCALAPPDATA%\Programs\gacast without admin
; rights. The app's self-update (crates/gacast-update) replaces the files in that directory,
; so it must stay writable by the user; an install under Program Files would not be.

#ifndef Version
  #error Pass /DVersion=<version>
#endif
#ifndef SourceDir
  #error Pass /DSourceDir=<dir with gacast.exe>
#endif
#ifndef OutputDir
  #define OutputDir "."
#endif

[Setup]
; Never change the AppId: Windows finds earlier installs by it.
AppId={{E2909E60-2635-4087-A498-7DBB0D9CBB72}
AppName=gacast
AppVersion={#Version}
AppVerName=gacast {#Version}
AppPublisher=Fionn Langhans
AppPublisherURL=https://codefionn.eu
PrivilegesRequired=lowest
DefaultDirName={userpf}\gacast
DisableDirPage=yes
DefaultGroupName=gacast
DisableProgramGroupPage=yes
UninstallDisplayIcon={app}\gacast.exe
SetupIconFile=gacast.ico
OutputDir={#OutputDir}
OutputBaseFilename=gacast-{#Version}-windows-x86_64-setup
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
; Closes a running gacast before files are replaced. "force" also ends one that does not
; answer, so a silent install never stops at a dialog or needs a restart.
CloseApplications=force
RestartApplications=no

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"
Name: "german"; MessagesFile: "compiler:Languages\German.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked
; Starts gacast in the tray when the user signs in to Windows. A silent install (the Store, the
; self-update) keeps the choice of the install before it.
Name: "autostart"; Description: "{cm:AutoStartProgram,gacast}"; GroupDescription: "{cm:AutoStartProgramGroupDescription}"; Flags: unchecked

[Files]
Source: "{#SourceDir}\*"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
; The AppUserModelID must be gacast_app::APP_ID: Windows shows the app's toasts only for an id
; that a Start menu shortcut carries.
Name: "{autoprograms}\gacast"; Filename: "{app}\gacast.exe"; AppUserModelID: "eu.codefionn.gacast"
Name: "{autodesktop}\gacast"; Filename: "{app}\gacast.exe"; AppUserModelID: "eu.codefionn.gacast"; Tasks: desktopicon

[Registry]
; --background starts gacast in the notification area without a window.
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: string; ValueName: "gacast"; ValueData: """{app}\gacast.exe"" --background"; Flags: uninsdeletevalue; Tasks: autostart
; An install without the task takes away the entry an earlier one made.
Root: HKCU; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: none; ValueName: "gacast"; Flags: deletevalue; Tasks: not autostart

[Run]
Filename: "{app}\gacast.exe"; Description: "{cm:LaunchProgram,gacast}"; Flags: nowait postinstall skipifsilent

[UninstallDelete]
; What self-updates leave behind (see crates/gacast-update).
Type: files; Name: "{app}\*.update-old"
Type: files; Name: "{app}\*.update-new"
