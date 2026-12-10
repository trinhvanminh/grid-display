; Inno Setup script for Grid Display (Windows x64).
;
; Build the executable first:
;   cargo xwin build --target x86_64-pc-windows-msvc --release
;     (or, on Windows: cargo build --target x86_64-pc-windows-msvc --release)
;
; Then compile this script with Inno Setup 6.3 or newer:
;   .\scripts\package-windows.ps1
;
; The resulting installer is written to dist\windows.

#define MyAppName "Grid Display"
#define MyAppPublisher "Grid Display"
#define MyAppExeName "grid-display.exe"
#define WebView2ClientGuid "{F3017226-FE2A-4295-8BDF-00C3A9A7E4C5}"

#ifndef MyAppExePath
#define MyAppExePath "..\..\target\x86_64-pc-windows-msvc\release\grid-display.exe"
#endif

#ifndef MyAppVersion
#error MyAppVersion must be supplied by scripts/package-windows.ps1
#endif

#ifndef VCRedistPath
#error VCRedistPath must be supplied by scripts/package-windows.ps1
#endif

#ifndef WebView2SetupPath
#error WebView2SetupPath must be supplied by scripts/package-windows.ps1
#endif

[Setup]
AppId={{5B8F9A0E-6F0B-4D4C-9A3E-2D7C1B5E8A41}
AppName={#MyAppName}
AppVersion={#MyAppVersion}
AppPublisher={#MyAppPublisher}
DefaultDirName={autopf}\Grid Display
DefaultGroupName={#MyAppName}
DisableProgramGroupPage=yes
OutputDir=..\..\dist\windows
OutputBaseFilename=GridDisplay-{#MyAppVersion}-x64-setup
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0.17763
PrivilegesRequired=admin
CloseApplications=yes
RestartApplications=no
UninstallDisplayIcon={app}\{#MyAppExeName}
VersionInfoVersion={#MyAppVersion}.0
VersionInfoProductName={#MyAppName}

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
; The MSVC build links WebView2Loader statically. The WebView2 runtime and
; Visual C++ runtime are embedded only when they are not already installed.
Source: "{#MyAppExePath}"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#VCRedistPath}"; DestDir: "{tmp}"; DestName: "vc_redist.x64.exe"; Flags: deleteafterinstall; Check: NeedsVCRuntime
Source: "{#WebView2SetupPath}"; DestDir: "{tmp}"; DestName: "MicrosoftEdgeWebview2Setup.exe"; Flags: deleteafterinstall; Check: NeedsWebView2Runtime

[Icons]
Name: "{group}\{#MyAppName}"; Filename: "{app}\{#MyAppExeName}"
Name: "{autodesktop}\{#MyAppName}"; Filename: "{app}\{#MyAppExeName}"; Tasks: desktopicon

[Run]
Filename: "{tmp}\vc_redist.x64.exe"; Parameters: "/quiet /norestart"; Description: "Installing Microsoft Visual C++ Redistributable"; Flags: waituntilterminated; Check: NeedsVCRuntime
Filename: "{tmp}\MicrosoftEdgeWebview2Setup.exe"; Parameters: "/silent /install"; Description: "Installing Microsoft Edge WebView2 Runtime"; Flags: waituntilterminated; Check: NeedsWebView2Runtime
Filename: "{app}\{#MyAppExeName}"; Description: "{cm:LaunchProgram,{#StringChange(MyAppName, '&', '&&')}}"; Flags: nowait postinstall skipifsilent

[Code]
function WebView2RuntimeInstalled: Boolean;
var
  Version: String;
begin
  Result := False;
  Version := '';

  // Per-machine, 64-bit view.
  if RegQueryStringValue(HKLM, 'SOFTWARE\Microsoft\EdgeUpdate\Clients\{#WebView2ClientGuid}', 'pv', Version) then
    Result := Version <> '';
  // Per-machine, 32-bit view (WOW6432Node).
  if (not Result) and RegQueryStringValue(HKLM, 'SOFTWARE\WOW6432Node\Microsoft\EdgeUpdate\Clients\{#WebView2ClientGuid}', 'pv', Version) then
    Result := Version <> '';
  // Per-user installs.
  if (not Result) and RegQueryStringValue(HKCU, 'Software\Microsoft\EdgeUpdate\Clients\{#WebView2ClientGuid}', 'pv', Version) then
    Result := Version <> '';
end;

function VCRuntimeInstalled: Boolean;
var
  Installed: Cardinal;
begin
  Result :=
    RegQueryDWordValue(HKLM, 'SOFTWARE\Microsoft\VisualStudio\14.0\VC\Runtimes\x64', 'Installed', Installed)
    and (Installed = 1);
end;

function NeedsVCRuntime: Boolean;
begin
  Result := not VCRuntimeInstalled;
end;

function NeedsWebView2Runtime: Boolean;
begin
  Result := not WebView2RuntimeInstalled;
end;
