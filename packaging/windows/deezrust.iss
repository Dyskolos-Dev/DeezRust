; DeezRust installer (Inno Setup 6).
;
;   iscc /DAppVersion=1.2.3 /DSourceExe=..\..\target\release\deezrust.exe deezrust.iss
;
; Defines (all but AppVersion have defaults):
;   AppVersion  full version shown to the user, e.g. 1.2.3 or 1.2.3-beta.1   (required)
;   SourceExe   the release build of deezrust.exe
;   OutputDir   where the installer is written
; Output: DeezRust-Setup-<AppVersion>-x64.exe, the name dz-updater looks for.

#ifndef AppVersion
  #error Pass the version: iscc /DAppVersion=1.2.3 deezrust.iss
#endif
#ifndef SourceExe
  #define SourceExe "..\..\target\release\deezrust.exe"
#endif
#ifndef OutputDir
  #define OutputDir "..\..\dist"
#endif

; Numeric x.y.z for the exe version resource (drops any -beta.N / -rc.N suffix).
#define PosDash Pos("-", AppVersion)
#if PosDash > 0
  #define NumericVersion Copy(AppVersion, 1, PosDash - 1)
#else
  #define NumericVersion AppVersion
#endif

#define AppName "DeezRust"
#define AppExe "deezrust.exe"

[Setup]
; Never change AppId: it is how an upgrade finds the existing install.
AppId={{8F3C5B6E-2D4A-4C71-9B1E-6A7D0F5E3C21}
AppName={#AppName}
AppVersion={#AppVersion}
AppVerName={#AppName} {#AppVersion}
AppPublisher=Dyskolos_
AppPublisherURL=https://dyskolos.fr
AppSupportURL=https://dyskolos.fr
AppUpdatesURL=https://github.com/Dyskolos-Dev/DeezRust/releases
VersionInfoVersion={#NumericVersion}.0
VersionInfoCompany=Dyskolos_
VersionInfoCopyright=Made with a heart by Dyskolos_ - https://dyskolos.fr
VersionInfoProductName={#AppName}
VersionInfoDescription={#AppName} Setup

; Per-user install in %LOCALAPPDATA%\Programs\DeezRust, no admin prompt.
PrivilegesRequired=lowest
DefaultDirName={autopf}\{#AppName}
DefaultGroupName={#AppName}
DisableProgramGroupPage=yes
DisableDirPage=auto
UsePreviousAppDir=yes

ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible

OutputDir={#OutputDir}
OutputBaseFilename=DeezRust-Setup-{#AppVersion}-x64
; The logo, made by `cargo run -p deezrust --example gen_brand` and committed.
SetupIconFile=..\..\assets\brand\generated\deezrust.ico
UninstallDisplayIcon={app}\{#AppExe}
UninstallDisplayName={#AppName}
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern

; Upgrades: close the running app (silent updates are launched while it exits) and never reboot.
CloseApplications=yes
CloseApplicationsFilter=*.exe
RestartApplications=no
AlwaysRestart=no

[Languages]
Name: "french"; MessagesFile: "compiler:Languages\French.isl"
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
Source: "{#SourceExe}"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
; The icon is the one embedded in the exe (build.rs), spelled out so that shortcuts never
; fall back to a generic one.
Name: "{autoprograms}\{#AppName}"; Filename: "{app}\{#AppExe}"; IconFilename: "{app}\{#AppExe}"
Name: "{autodesktop}\{#AppName}"; Filename: "{app}\{#AppExe}"; IconFilename: "{app}\{#AppExe}"; Tasks: desktopicon

[Run]
; Interactive install: the usual "Launch DeezRust" checkbox on the last page.
Filename: "{app}\{#AppExe}"; Description: "{cm:LaunchProgram,{#AppName}}"; Flags: nowait postinstall skipifsilent
; Silent upgrade (dz-updater): start the new version again, unless /NORELAUNCH=1 was given
; (install scheduled for when the user quit the app).
Filename: "{app}\{#AppExe}"; Flags: nowait; Check: ShouldRelaunch

[Code]
function ShouldRelaunch: Boolean;
begin
  Result := WizardSilent and (ExpandConstant('{param:NORELAUNCH|0}') <> '1');
end;
