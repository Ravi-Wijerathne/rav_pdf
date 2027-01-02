; Inno Setup 6 installer script for RAV PDF (NFR-05.9, NFR-06.5)
; Expected preprocessor defines passed via ISCC.exe /D...:
;   AppVersion   - display version string (e.g. 2.0.2)
;   VersionInfo  - numeric 4-part version (e.g. 2.0.2.0)
;   InnoArch     - x64compatible or arm64
;   DistDir      - directory containing ravpdf-gui.exe, ravpdf.exe, docs
;   IconFile     - path to ravpdf.ico
;   OutputDir    - directory where setup .exe will be written
;   OutputBase   - output base filename without .exe
;   RepoRoot     - repository root directory

#ifndef AppVersion
  #define AppVersion "0.1.0"
#endif
#ifndef VersionInfo
  #define VersionInfo "0.1.0.0"
#endif
#ifndef InnoArch
  #define InnoArch "x64compatible"
#endif
#ifndef DistDir
  #define DistDir "staging"
#endif
#ifndef OutputDir
  #define OutputDir "."
#endif
#ifndef OutputBase
  #define OutputBase "ravpdf-setup"
#endif
#ifndef RepoRoot
  #define RepoRoot "..\.."
#endif

#define MyAppName "RAV PDF"
#define MyAppPublisher "RavPDF Development Team"
#define MyAppURL "https://github.com/Ravi-Wijerathne/rav_pdf"
#define MyAppExeName "ravpdf-gui.exe"

[Setup]
AppId={{7D7A2F1C-8A4B-4F32-9C1B-2E5A9E44D001}
AppName={#MyAppName}
AppVersion={#AppVersion}
AppVerName={#MyAppName} {#AppVersion}
AppPublisher={#MyAppPublisher}
AppPublisherURL={#MyAppURL}
AppSupportURL={#MyAppURL}/issues
AppUpdatesURL={#MyAppURL}/releases
VersionInfoVersion={#VersionInfo}
DefaultDirName={autopf}\{#MyAppName}
DefaultGroupName={#MyAppName}
AllowNoIcons=yes
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
ArchitecturesAllowed={#InnoArch}
ArchitecturesInstallIn64BitMode={#InnoArch}
OutputDir={#OutputDir}
OutputBaseFilename={#OutputBase}
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
ChangesAssociations=yes
ChangesEnvironment=yes
UninstallDisplayIcon={app}\{#MyAppExeName}
#ifdef IconFile
  #if FileExists(IconFile)
SetupIconFile={#IconFile}
  #endif
#endif

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked
Name: "addtopath"; Description: "Add RAV PDF CLI (ravpdf) to PATH"; GroupDescription: "Command-line integration:"; Flags: unchecked

[Files]
Source: "{#DistDir}\ravpdf-gui.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#DistDir}\ravpdf.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#RepoRoot}\README.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#RepoRoot}\LICENSE-MIT"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#RepoRoot}\LICENSE-APACHE"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{group}\{#MyAppName}"; Filename: "{app}\{#MyAppExeName}"
Name: "{group}\{cm:UninstallProgram,{#MyAppName}}"; Filename: "{uninstallexe}"
Name: "{autodesktop}\{#MyAppName}"; Filename: "{app}\{#MyAppExeName}"; Tasks: desktopicon

[Registry]
; File associations: .pdf, .fdf, .xfdf (NFR-05.9)
; Register under OpenWithProgids/SupportedTypes without overriding the user's existing default viewer.
Root: HKA; Subkey: "Software\Classes\.pdf\OpenWithProgids"; ValueType: string; ValueName: "RavPDF.Document"; ValueData: ""; Flags: uninsdeletevalue
Root: HKA; Subkey: "Software\Classes\RavPDF.Document"; ValueType: string; ValueName: ""; ValueData: "PDF Document"; Flags: uninsdeletekey
Root: HKA; Subkey: "Software\Classes\RavPDF.Document\DefaultIcon"; ValueType: string; ValueName: ""; ValueData: "{app}\{#MyAppExeName},0"
Root: HKA; Subkey: "Software\Classes\RavPDF.Document\shell\open\command"; ValueType: string; ValueName: ""; ValueData: """{app}\{#MyAppExeName}"" ""%1"""

Root: HKA; Subkey: "Software\Classes\.fdf\OpenWithProgids"; ValueType: string; ValueName: "RavPDF.FDF"; ValueData: ""; Flags: uninsdeletevalue
Root: HKA; Subkey: "Software\Classes\RavPDF.FDF"; ValueType: string; ValueName: ""; ValueData: "PDF Forms Data Format"; Flags: uninsdeletekey
Root: HKA; Subkey: "Software\Classes\RavPDF.FDF\DefaultIcon"; ValueType: string; ValueName: ""; ValueData: "{app}\{#MyAppExeName},0"
Root: HKA; Subkey: "Software\Classes\RavPDF.FDF\shell\open\command"; ValueType: string; ValueName: ""; ValueData: """{app}\{#MyAppExeName}"" ""%1"""

Root: HKA; Subkey: "Software\Classes\.xfdf\OpenWithProgids"; ValueType: string; ValueName: "RavPDF.XFDF"; ValueData: ""; Flags: uninsdeletevalue
Root: HKA; Subkey: "Software\Classes\RavPDF.XFDF"; ValueType: string; ValueName: ""; ValueData: "XML Forms Data Format"; Flags: uninsdeletekey
Root: HKA; Subkey: "Software\Classes\RavPDF.XFDF\DefaultIcon"; ValueType: string; ValueName: ""; ValueData: "{app}\{#MyAppExeName},0"
Root: HKA; Subkey: "Software\Classes\RavPDF.XFDF\shell\open\command"; ValueType: string; ValueName: ""; ValueData: """{app}\{#MyAppExeName}"" ""%1"""

Root: HKA; Subkey: "Software\Classes\Applications\{#MyAppExeName}\SupportedTypes"; ValueType: string; ValueName: ".pdf"; ValueData: ""
Root: HKA; Subkey: "Software\Classes\Applications\{#MyAppExeName}\SupportedTypes"; ValueType: string; ValueName: ".fdf"; ValueData: ""
Root: HKA; Subkey: "Software\Classes\Applications\{#MyAppExeName}\SupportedTypes"; ValueType: string; ValueName: ".xfdf"; ValueData: ""

; Optional PATH entry for ravpdf CLI
Root: HKLM; Subkey: "SYSTEM\CurrentControlSet\Control\Session Manager\Environment"; ValueType: expandsz; ValueName: "Path"; ValueData: "{olddata};{app}"; Tasks: addtopath; Check: IsAdminInstallMode and NeedsAddPathSystem
Root: HKCU; Subkey: "Environment"; ValueType: expandsz; ValueName: "Path"; ValueData: "{olddata};{app}"; Tasks: addtopath; Check: (not IsAdminInstallMode) and NeedsAddPathUser

[Run]
Filename: "{app}\{#MyAppExeName}"; Description: "{cm:LaunchProgram,{#StringChange(MyAppName, '&', '&&')}}"; Flags: nowait postinstall skipifsilent
Filename: "{app}\{#MyAppExeName}"; Flags: nowait; Check: ShouldRelaunch

[Code]
function ShouldRelaunch: Boolean;
begin
  Result := ExpandConstant('{param:RAVPDF_RELAUNCH|0}') = '1';
end;

function NeedsAddPath(PathToAdd: string; IsSystemWide: Boolean): Boolean;
var
  OrigPath: string;
  RootKey: Integer;
  SubKey: string;
begin
  if IsSystemWide then
  begin
    RootKey := HKEY_LOCAL_MACHINE;
    SubKey := 'SYSTEM\CurrentControlSet\Control\Session Manager\Environment';
  end
  else
  begin
    RootKey := HKEY_CURRENT_USER;
    SubKey := 'Environment';
  end;

  if not RegQueryStringValue(RootKey, SubKey, 'Path', OrigPath) then
  begin
    Result := True;
    exit;
  end;

  Result := Pos(';' + Uppercase(PathToAdd) + ';', ';' + Uppercase(OrigPath) + ';') = 0;
end;

function NeedsAddPathSystem: Boolean;
begin
  Result := NeedsAddPath(ExpandConstant('{app}'), True);
end;

function NeedsAddPathUser: Boolean;
begin
  Result := NeedsAddPath(ExpandConstant('{app}'), False);
end;
