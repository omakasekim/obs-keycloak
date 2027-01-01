; KeyCloak for OBS Studio: the installer for Windows. packaging\windows\build.ps1 -Installer builds it, and says
; where the files for the two kinds of processors are:
;
;   iscc /DVersion=1.0.0 /DX64=C:\...\dist\windows-x64 /DArm64=C:\...\dist\windows-arm64 /OC:\...\dist installer.iss
;
; It puts the plugin where every OBS Studio on the computer looks for plugins. Only administrators may write there,
; so it asks for their rights. Of the two builds it installs the one that the OBS Studio on the computer can load.
;
; This file holds Korean text, so it begins with the mark that says it is UTF-8: Inno Setup needs that.

#if Ver < EncodeVer(6, 3, 0)
  #error Inno Setup 6.3 or newer is needed
#endif
#ifndef Version
  #error Version is not set: build this with packaging\windows\build.ps1 -Installer
#endif
#ifndef X64
  #error X64 is not set: build this with packaging\windows\build.ps1 -Installer
#endif
#ifndef Arm64
  #error Arm64 is not set: build this with packaging\windows\build.ps1 -Installer
#endif
#define Name "KeyCloak for OBS Studio"
#define Url "https://github.com/omakasekim/obs-keycloak"
#define Korean FileExists(AddBackslash(CompilerPath) + "Languages\Korean.isl")

[Setup]
AppId={{FD37F252-60EB-4432-A155-CE5C5C7B224B}
AppName={#Name}
AppVersion={#Version}
AppVerName={#Name} {#Version}
AppPublisher=omakasekim
AppPublisherURL={#Url}
AppSupportURL={#Url}/issues
AppUpdatesURL={#Url}/releases
VersionInfoVersion={#Version}
VersionInfoDescription={#Name} Setup
DefaultDirName={commonappdata}\obs-studio\plugins\obs-keycloak
UsePreviousAppDir=no
DisableDirPage=yes
DisableProgramGroupPage=yes
DisableReadyPage=yes
PrivilegesRequired=admin
ArchitecturesAllowed=x64compatible or arm64
ArchitecturesInstallIn64BitMode=x64compatible or arm64
MinVersion=10.0
LicenseFile=..\..\LICENSE
OutputBaseFilename=obs-keycloak-{#Version}-windows-setup
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
; OBS Studio is never closed for its owner, who may be live at this moment: see PrepareToInstall.
CloseApplications=no
ShowLanguageDialog=no
UsePreviousLanguage=no
UninstallDisplayName={#Name}
#ifdef SignTool
; The name of a sign tool that was given to the compiler with /S.
SignTool={#SignTool}
SignedUninstaller=yes
#endif

[Languages]
Name: "en"; MessagesFile: "compiler:Default.isl"
#if Korean
Name: "ko"; MessagesFile: "compiler:Languages\Korean.isl"
#endif

[Messages]
en.FinishedHeadingLabel=KeyCloak is installed
en.FinishedLabelNoIcons=Restart OBS Studio if it is open.%n%nIn the Audio Mixer, click the three dots of your microphone and choose Filters. Click + and choose "KeyCloak (hide keystrokes)".%n%nThat is all: the preset "Balanced" protects you from then on.
en.FinishedLabel=Restart OBS Studio if it is open.%n%nIn the Audio Mixer, click the three dots of your microphone and choose Filters. Click + and choose "KeyCloak (hide keystrokes)".%n%nThat is all: the preset "Balanced" protects you from then on.
#if Korean
ko.FinishedHeadingLabel=KeyCloak 설치를 마쳤습니다
ko.FinishedLabelNoIcons=OBS Studio가 열려 있으면 다시 시작하세요.%n%n오디오 믹서에서 마이크의 점 세 개(⋮)를 누르고 '필터'를 고르세요. + 를 누르고 'KeyCloak (키보드 소리 숨기기)'를 고르세요.%n%n이게 전부입니다. 기본 프리셋 '균형'이 그때부터 보호합니다.
ko.FinishedLabel=OBS Studio가 열려 있으면 다시 시작하세요.%n%n오디오 믹서에서 마이크의 점 세 개(⋮)를 누르고 '필터'를 고르세요. + 를 누르고 'KeyCloak (키보드 소리 숨기기)'를 고르세요.%n%n이게 전부입니다. 기본 프리셋 '균형'이 그때부터 보호합니다.
#endif

[CustomMessages]
en.StartObs=Start OBS Studio
en.CloseObs=OBS Studio is open and is using KeyCloak.%n%nClose OBS Studio, then click Retry.
en.ObsOpen=OBS Studio is still open, so nothing was changed. Close OBS Studio, then run this again.
#if Korean
ko.StartObs=OBS Studio 시작
ko.CloseObs=OBS Studio가 열려 있고 KeyCloak을 사용하고 있습니다.%n%nOBS Studio를 닫은 다음 [다시 시도]를 누르세요.
ko.ObsOpen=OBS Studio가 아직 열려 있어서 아무것도 바꾸지 않았습니다. OBS Studio를 닫고 다시 실행하세요.
#endif

[InstallDelete]
; What an older version has left here: the keyboard helper of versions before 1.0, and texts that are gone.
Type: files; Name: "{app}\bin\64bit\keycloak-hook.exe"
Type: filesandordirs; Name: "{app}\data\locale"

[Files]
; The helper lies beside the plugin: that is where the plugin looks for it.
Source: "{#X64}\obs-keycloak\bin\64bit\obs-keycloak.dll"; DestDir: "{app}\bin\64bit"; Flags: ignoreversion; Check: not ForArm
Source: "{#X64}\obs-keycloak\bin\64bit\keycloak-sentinel.exe"; DestDir: "{app}\bin\64bit"; Flags: ignoreversion; Check: not ForArm
Source: "{#Arm64}\obs-keycloak\bin\64bit\obs-keycloak.dll"; DestDir: "{app}\bin\64bit"; Flags: ignoreversion; Check: ForArm
Source: "{#Arm64}\obs-keycloak\bin\64bit\keycloak-sentinel.exe"; DestDir: "{app}\bin\64bit"; Flags: ignoreversion; Check: ForArm
Source: "{#X64}\obs-keycloak\data\*"; DestDir: "{app}\data"; Flags: ignoreversion recursesubdirs createallsubdirs

[Run]
; OBS Studio looks for its files from the folder of its program, and belongs to the user, not to the administrator.
Filename: "{code:ObsProgram}"; WorkingDir: "{code:ObsBin}"; Description: "{cm:StartObs}"; Flags: nowait postinstall skipifsilent runasoriginaluser; Check: ObsWaits

[Code]
var
  Looked: Boolean;
  Obs: String;

// For which processor a program is made, as its header says: $8664 for Intel and AMD, $AA64 for ARM.
// 0 if the file cannot be read.
function MachineOf(const FileName: String): Integer;
var
  Stream: TFileStream;
  Buffer: AnsiString;
  Header: Integer;
begin
  Result := 0;
  try
    Stream := TFileStream.Create(FileName, fmOpenRead or fmShareDenyNone);
    try
      SetLength(Buffer, 4);
      Stream.Position := 60;
      Stream.ReadBuffer(Buffer, 4);
      Header := Ord(Buffer[1]) or (Ord(Buffer[2]) shl 8) or (Ord(Buffer[3]) shl 16) or (Ord(Buffer[4]) shl 24);
      Stream.Position := Header + 4;
      Stream.ReadBuffer(Buffer, 2);
      Result := Ord(Buffer[1]) or (Ord(Buffer[2]) shl 8);
    finally
      Stream.Free;
    end;
  except
    Result := 0;
  end;
end;

function HoldsObs(const Folder: String): Boolean;
begin
  Result := (Folder <> '') and FileExists(AddBackslash(Folder) + 'bin\64bit\obs64.exe');
end;

// The folder of the OBS Studio that is installed on this computer: its own installer writes it down, and Steam
// keeps it in a folder of its own. Empty if there is none, or one that lies somewhere else.
function ObsFolder(): String;
var
  Folder: String;
begin
  if not Looked then begin
    Looked := True;
    Obs := '';
    if IsWin64 and RegQueryStringValue(HKLM64, 'SOFTWARE\OBS Studio', '', Folder) and HoldsObs(Folder) then
      Obs := Folder
    else if RegQueryStringValue(HKLM32, 'SOFTWARE\OBS Studio', '', Folder) and HoldsObs(Folder) then
      Obs := Folder
    else if RegQueryStringValue(HKLM32, 'SOFTWARE\Valve\Steam', 'InstallPath', Folder) and
        HoldsObs(AddBackslash(Folder) + 'steamapps\common\OBS Studio') then
      Obs := AddBackslash(Folder) + 'steamapps\common\OBS Studio';
  end;
  Result := Obs;
end;

function ObsBin(Param: String): String;
begin
  Result := AddBackslash(ObsFolder()) + 'bin\64bit';
end;

function ObsProgram(Param: String): String;
begin
  Result := ObsBin('') + '\obs64.exe';
end;

// OBS Studio only loads a plugin that is made for the same kind of processor as itself, and on Windows on ARM that
// can be either. Where no OBS Studio is found, the kind of this computer is taken.
function ForArm(): Boolean;
var
  Machine: Integer;
begin
  Machine := 0;
  if ObsFolder() <> '' then
    Machine := MachineOf(ObsProgram(''));
  if Machine = $AA64 then
    Result := True
  else if Machine = $8664 then
    Result := False
  else
    Result := IsArm64;
end;

// Whether a program of this name runs, for any user.
function Runs(const Name: String): Boolean;
var
  Locator, Service, Found: Variant;
begin
  Result := False;
  try
    Locator := CreateOleObject('WbemScripting.SWbemLocator');
    Service := Locator.ConnectServer('.', 'root\CIMV2');
    Found := Service.ExecQuery('SELECT ProcessId FROM Win32_Process WHERE Name = "' + Name + '"');
    Result := Found.Count > 0;
  except
    Result := False;
  end;
end;

// Whether OBS Studio is there and can be started: a second one beside one that runs would only complain.
function ObsWaits(): Boolean;
begin
  Result := (ObsFolder() <> '') and not Runs('obs64.exe');
end;

// Whether a program has the file open, as OBS Studio has the plugin for as long as it runs.
function InUse(const FileName: String): Boolean;
var
  Stream: TFileStream;
begin
  Result := False;
  if FileExists(FileName) then begin
    try
      Stream := TFileStream.Create(FileName, fmOpenReadWrite or fmShareExclusive);
      Stream.Free;
    except
      Result := True;
    end;
  end;
end;

// Ends the helper, so that its file can be replaced or removed. It ends by itself when asked. The helper of another
// account may not hear this one, and the keyboard helper of versions before 1.0 was never asked: those are ended.
procedure StopHelpers();
var
  Helper: String;
  Code: Integer;
begin
  Helper := ExpandConstant('{app}\bin\64bit\keycloak-sentinel.exe');
  if FileExists(Helper) then
    Exec(Helper, '--stop', '', SW_HIDE, ewWaitUntilTerminated, Code);
  Exec(ExpandConstant('{sys}\taskkill.exe'), '/F /IM keycloak-sentinel.exe /IM keycloak-hook.exe', '', SW_HIDE,
    ewWaitUntilTerminated, Code);
end;

// Asks for OBS Studio to be closed, for as long as it has the plugin open. False if the user gives up.
function ObsClosed(): Boolean;
begin
  Result := True;
  while InUse(ExpandConstant('{app}\bin\64bit\obs-keycloak.dll')) do begin
    if SuppressibleMsgBox(CustomMessage('CloseObs'), mbError, MB_RETRYCANCEL, IDCANCEL) <> IDRETRY then begin
      Result := False;
      Exit;
    end;
  end;
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
begin
  Result := '';
  if ObsClosed() then
    StopHelpers()
  else
    Result := CustomMessage('ObsOpen');
end;

function InitializeUninstall(): Boolean;
begin
  Result := ObsClosed();
  if Result then
    StopHelpers();
end;
