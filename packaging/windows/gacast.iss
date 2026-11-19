; Inno Setup script for the per-user Windows installer.
;
;     iscc /DVersion=0.2.0 /DSourceDir=<dir with gacast.exe> /DOutputDir=<dir> gacast.iss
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
OutputDir={#OutputDir}
OutputBaseFilename=gacast-{#Version}-windows-x86_64-setup
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
; Asks a running gacast to close before files are replaced.
CloseApplications=yes
RestartApplications=no

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"
Name: "german"; MessagesFile: "compiler:Languages\German.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
Source: "{#SourceDir}\*"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\gacast"; Filename: "{app}\gacast.exe"
Name: "{autodesktop}\gacast"; Filename: "{app}\gacast.exe"; Tasks: desktopicon

[Run]
Filename: "{app}\gacast.exe"; Description: "{cm:LaunchProgram,gacast}"; Flags: nowait postinstall skipifsilent

[UninstallDelete]
; What self-updates leave behind (see crates/gacast-update).
Type: files; Name: "{app}\*.update-old"
Type: files; Name: "{app}\*.update-new"
