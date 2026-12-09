; VRT Connect installer for Windows 11 x64.
; Built with Inno Setup 6.7+ (modern dark wizard). No external GUI framework.

#define AppName "VRT Connect"
#define AppVersion "0.1.0-alpha.9"
#define AppPublisher "Vector Runtime Technologies"
#define AppURL "https://github.com/xeyej123/vrt-connect"
#ifndef PayloadDir
#define PayloadDir "..\dist\installer-payload"
#endif
#ifndef OutputDir
#define OutputDir "..\dist\installer"
#endif

[Setup]
AppId={{080F2728-A1DF-4F2E-BD90-218A817193EE}
AppName={#AppName}
AppVersion={#AppVersion}
AppVerName={#AppName} {#AppVersion}
AppPublisher={#AppPublisher}
AppPublisherURL={#AppURL}
AppSupportURL={#AppURL}/issues
AppUpdatesURL={#AppURL}/releases
AppCopyright=Copyright (C) 2026 Vector Runtime Technologies
VersionInfoVersion=0.1.0.9
VersionInfoProductVersion=0.1.0.9
VersionInfoCompany={#AppPublisher}
VersionInfoDescription={#AppName} Setup
VersionInfoProductName={#AppName}
VersionInfoCopyright=Copyright (C) 2026 Vector Runtime Technologies

DefaultDirName={autopf}\VRT Connect
DefaultGroupName={#AppName}
DisableProgramGroupPage=yes
OutputBaseFilename=VRT-Connect-Setup-x64
OutputDir={#OutputDir}
SetupIconFile=..\assets\vrt.ico
UninstallDisplayIcon={app}\vrt.exe
UninstallDisplayName={#AppName}
Uninstallable=yes

Compression=lzma2/ultra64
SolidCompression=yes
LZMAUseSeparateProcess=yes
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0.22621
PrivilegesRequired=admin

WizardStyle=modern dark
WizardImageFile=wizard-large.png
WizardSmallImageFile=wizard-small.png
WizardImageBackColor=#070809
DisableWelcomePage=no
DisableDirPage=yes
UsePreviousAppDir=no
UsePreviousTasks=yes
UsePreviousLanguage=yes
AllowNoIcons=no
ShowLanguageDialog=auto

CloseApplications=no
RestartApplications=no
AppMutex=Local\VRTConnectTui
SetupLogging=yes

[Languages]
Name: "en"; MessagesFile: "compiler:Default.isl"
Name: "ru"; MessagesFile: "compiler:Languages\Russian.isl"

[CustomMessages]
en.AppComment=Native Rust VPN client
ru.AppComment=Нативный VPN-клиент на Rust
en.UninstallAppComment=Remove VRT Connect
ru.UninstallAppComment=Удалить VRT Connect
en.VrtRunningText=VRT Connect is running. Close the client (including any portable copy) and click Retry.%n%nSetup will not terminate it automatically.
ru.VrtRunningText=VRT Connect запущен. Закройте клиент (включая portable-копию) и нажмите «Повторить».%n%nУстановщик не будет завершать его автоматически.
en.VrtTunnelText=Disconnect the active VRT tunnel and close the client before updating or removing it.
ru.VrtTunnelText=Отключите активный туннель VRT и закройте клиент перед обновлением или удалением.
en.PortableText=A portable VRT Connect installation was found at:%n%1%n%nIts subscriptions, profiles, settings, HWID and themes in %2 will be reused. The portable folder will not be removed automatically.
ru.PortableText=Найдена portable-установка VRT Connect:%n%1%n%nЕё подписки, профили, настройки, HWID и темы в %2 будут использованы повторно. Папка portable-версии не удаляется автоматически.
en.StateFailedText=Setup could not verify that VRT is idle. Resolve the Windows query error and retry.
ru.StateFailedText=Не удалось проверить состояние VRT. Устраните ошибку запроса Windows и повторите попытку.
en.ServiceFailedText=The mandatory VRT network service could not be installed or updated.%n%n%1
ru.ServiceFailedText=Не удалось установить или обновить обязательную сетевую службу VRT.%n%n%1
en.BadAppDir=Install VRT Connect into the standard protected Program Files directory.
ru.BadAppDir=Установите VRT Connect в защищённый стандартный каталог Program Files.
en.UninstallServiceFailedText=The VRT network service could not be removed. Uninstallation was stopped to avoid leaving a broken service.%n%nLog: %1
ru.UninstallServiceFailedText=Не удалось удалить сетевую службу VRT. Удаление остановлено, чтобы не оставить нерабочую службу.%n%nЖурнал: %1
en.KeepDataText=VRT Connect has been removed.%n%nUser data was preserved in %1: subscriptions, profiles, settings, HWID and themes. Delete that folder manually only if you want to remove them.
ru.KeepDataText=VRT Connect удалён.%n%nПользовательские данные сохранены в %1: подписки, профили, настройки, HWID и темы. Удаляйте эту папку вручную только если хотите стереть их.

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: checkedonce

[Files]
Source: "{#PayloadDir}\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs
Source: "{#PayloadDir}\vrt.exe"; DestName: "vrt-setup-client.exe"; Flags: dontcopy
Source: "{#PayloadDir}\cores\sing-box\1.14.5\sing-box.exe"; DestName: "vrt-setup-core.exe"; Flags: dontcopy
Source: "{#PayloadDir}\SHA256SUMS.txt"; DestName: "vrt-setup-hashes.txt"; Flags: dontcopy
Source: "{#PayloadDir}\scripts\*.ps1"; Flags: dontcopy

[Icons]
Name: "{commonprograms}\{#AppName}\{#AppName}"; Filename: "{app}\vrt-window.exe"; WorkingDir: "{app}"; IconFilename: "{app}\vrt.exe"; Comment: "{cm:AppComment}"
Name: "{commondesktop}\{#AppName}"; Filename: "{app}\vrt-window.exe"; WorkingDir: "{app}"; IconFilename: "{app}\vrt.exe"; Comment: "{cm:AppComment}"; Tasks: desktopicon

[Run]
Filename: "{app}\vrt-window.exe"; Parameters: "--write-fragment"; WorkingDir: "{app}"; Flags: runhidden runasoriginaluser
Filename: "{sys}\WindowsPowerShell\v1.0\powershell.exe"; Parameters: "-NoProfile -NonInteractive -ExecutionPolicy Bypass -File ""{app}\scripts\Archive-VrtShortcuts.ps1"""; WorkingDir: "{app}"; Flags: runhidden nowait runasoriginaluser; Check: CanLaunchClient
Filename: "{app}\vrt-window.exe"; Parameters: ""; Description: "{cm:LaunchProgram,{#AppName}}"; Flags: nowait postinstall skipifsilent runasoriginaluser unchecked; Check: CanLaunchClient

[Code]

var
  ServiceInstalled, InstallationCommitted, PortableNoticeShown: Boolean;
  InstallationError, PortablePathFound: String;

function VarText(const Value: Variant): String;
begin
  if VarIsNull(Value) or VarIsEmpty(Value) then
    Result := ''
  else
    Result := Value;
end;

function NativeAttributes(Name: String): Cardinal;
  external 'GetFileAttributesW@kernel32.dll stdcall';

function HasPlainPaths(const Root: String): Boolean;
var
  Attributes: Cardinal;
  Entry: TFindRec;
begin
  Result := False;
  Attributes := NativeAttributes(Root);
  if Attributes = $FFFFFFFF then
  begin
    Result := not (DirExists(Root) or FileExists(Root));
    Exit;
  end;
  if (Attributes and $400) <> 0 then Exit;
  if FindFirst(Root + '\*', Entry) then
  try
    repeat
      if (Entry.Name <> '.') and (Entry.Name <> '..') then
      begin
        if (Entry.Attributes and $400) <> 0 then Exit;
        if ((Entry.Attributes and $10) <> 0) and (not HasPlainPaths(Root + '\' + Entry.Name)) then Exit;
      end;
    until not FindNext(Entry);
  finally
    FindClose(Entry);
  end;
  Result := True;
end;

function VrtHasData(const Root: String): Boolean;
begin
  Result := FileExists(Root + '\config.json') or
    DirExists(Root + '\subscriptions') or
    DirExists(Root + '\secrets') or
    DirExists(Root + '\themes');
end;

function VrtDataRoot(): String;
var
  Preferred, Legacy: String;
begin
  Preferred := ExpandConstant('{localappdata}\VRT\VRTConnect\data');
  Legacy := ExpandConstant('{localappdata}\VRTConnect');
  if VrtHasData(Preferred) then
    Result := Preferred
  else if VrtHasData(Legacy) then
    Result := Legacy
  else
    Result := Preferred;
end;

function PortablePath(): String;
var
  Candidate: String;
begin
  Result := '';
  Candidate := ExpandConstant('{localappdata}\Programs\VRTConnect\vrt.exe');
  if FileExists(Candidate) then begin Result := ExtractFileDir(Candidate); Exit; end;
  Candidate := ExpandConstant('{localappdata}\Programs\VRTConnect-alpha2\vrt.exe');
  if FileExists(Candidate) then begin Result := ExtractFileDir(Candidate); Exit; end;
  Candidate := ExpandConstant('{localappdata}\Programs\VRTConnect-alpha3\vrt.exe');
  if FileExists(Candidate) then begin Result := ExtractFileDir(Candidate); Exit; end;
  Candidate := ExpandConstant('{localappdata}\Programs\vrt-connect\vrt.exe');
  if FileExists(Candidate) then begin Result := ExtractFileDir(Candidate); Exit; end;
  Candidate := ExpandConstant('{localappdata}\Programs\vrt-connect-alpha2\vrt.exe');
  if FileExists(Candidate) then begin Result := ExtractFileDir(Candidate); Exit; end;
  Candidate := ExpandConstant('{localappdata}\Programs\vrt-connect-alpha3\vrt.exe');
  if FileExists(Candidate) then Result := ExtractFileDir(Candidate);
end;

function InitializeSetup(): Boolean;
begin
  Result := True;
  PortablePathFound := PortablePath();
end;

function CheckIdleState(const ScriptDir: String; var Detail, LogPath: String): Integer;
var
  Params, Script, ResultFile, Line: String;
  ExitCode, I: Integer;
  Output: TExecOutput;
  Lines: TArrayOfString;
begin
  Result := -1;
  Detail := '';
  LogPath := '';
  Script := ScriptDir + '\Install-VrtFromSetup.ps1';
  if not FileExists(Script) then
  begin
    Detail := 'Installer check script not found: ' + Script;
    Exit;
  end;
  ResultFile := ExpandConstant('{tmp}\vrt-idle-result.txt');
  if FileExists(ResultFile) then DeleteFile(ResultFile);
  Params := '-NoProfile -NonInteractive -ExecutionPolicy Bypass -File "' + Script +
    '" -AppDir "' + ExpandConstant('{app}') + '" -Action CheckIdle -ResultFile "' + ResultFile + '"';
  if not ExecAndCaptureOutput(ExpandConstant('{sys}\WindowsPowerShell\v1.0\powershell.exe'),
       Params, ScriptDir, SW_HIDE, ewWaitUntilTerminated, ExitCode, Output) then
  begin
    Detail := 'Could not start Windows PowerShell: ' + SysErrorMessage(ExitCode);
    Exit;
  end;
  Result := ExitCode;
  for I := 0 to GetArrayLength(Output.StdErr) - 1 do
    Log('CheckIdle stderr: ' + Output.StdErr[I]);
  for I := 0 to GetArrayLength(Output.StdOut) - 1 do
    Log('CheckIdle stdout: ' + Output.StdOut[I]);
  if FileExists(ResultFile) and LoadStringsFromFile(ResultFile, Lines) then
    for I := 0 to GetArrayLength(Lines) - 1 do
    begin
      Line := Lines[I];
      if Pos('detail=', Line) = 1 then
        Detail := Copy(Line, 8, Length(Line))
      else if Pos('log=', Line) = 1 then
        LogPath := Copy(Line, 5, Length(Line));
    end;
  if Detail = '' then Detail := 'PowerShell exit code ' + IntToStr(ExitCode);
  if LogPath = '' then LogPath := '(see Setup log)';
end;

function CheckIdleMessage(Code: Integer; const Detail, LogPath: String): String;
begin
  case Code of
    0: Result := '';
    10: Result := CustomMessage('VrtRunningText');
    11: Result := CustomMessage('VrtTunnelText');
  else
    Result := CustomMessage('StateFailedText');
  end;
  if Result <> '' then
    Result := Result + #13#10 + Detail + #13#10 + 'Log: ' + LogPath;
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  Detail, LogPath: String;
  Code: Integer;
begin
  if (CompareText(ExpandConstant('{app}'), ExpandConstant('{pf64}\VRT Connect')) <> 0) or
     (not HasPlainPaths(ExpandConstant('{app}'))) then
  begin
    Result := CustomMessage('BadAppDir');
    Exit;
  end;
  ExtractTemporaryFile('Install-VrtFromSetup.ps1');
  ExtractTemporaryFile('VrtInstallerCommon.ps1');
  Code := CheckIdleState(ExpandConstant('{tmp}'), Detail, LogPath);
  Result := CheckIdleMessage(Code, Detail, LogPath);
end;

function RunServiceScript(const ScriptName, Directory, Action: String): String;
var
  Params, Script, Line: String;
  ExitCode, I: Integer;
  Output: TExecOutput;
begin
  Script := Directory + '\' + ScriptName;
  Params := '-NoProfile -NonInteractive -ExecutionPolicy Bypass -File "' + Script + '"';
  if ScriptName = 'Install-VrtFromSetup.ps1' then
    Params := Params + ' -AppDir "' + ExpandConstant('{app}') + '" -Action ' + Action +
      ' -ExpectedVersion "{#AppVersion}"';
  Result := '';
  if not ExecAndCaptureOutput(ExpandConstant('{sys}\WindowsPowerShell\v1.0\powershell.exe'),
       Params, Directory, SW_HIDE, ewWaitUntilTerminated, ExitCode, Output) then
  begin
    Result := SysErrorMessage(ExitCode);
    Exit;
  end;
  if ExitCode <> 0 then
    Result := 'PowerShell exit code ' + IntToStr(ExitCode);
  for I := 0 to GetArrayLength(Output.StdErr) - 1 do
  begin
    Line := Output.StdErr[I];
    Log(Line);
    if ExitCode <> 0 then Result := Result + #13#10 + Line;
  end;
  for I := 0 to GetArrayLength(Output.StdOut) - 1 do
  begin
    Line := Output.StdOut[I];
    Log(Line);
    if (ExitCode <> 0) and (Pos('Log: ', Line) = 1) then
      Result := Result + #13#10 + Line;
  end;
end;

procedure InstallRequiredService();
var
  Error: String;
begin
  ExtractTemporaryFile('vrt-setup-client.exe');
  ExtractTemporaryFile('vrt-setup-core.exe');
  ExtractTemporaryFile('vrt-setup-hashes.txt');
  ExtractTemporaryFile('Install-VrtFromSetup.ps1');
  ExtractTemporaryFile('Install-VrtTunService.ps1');
  ExtractTemporaryFile('Uninstall-VrtTunService.ps1');
  ExtractTemporaryFile('VrtInstallerCommon.ps1');
  Error := RunServiceScript('Install-VrtFromSetup.ps1', ExpandConstant('{tmp}'), 'Install');
  if Error <> '' then
    RaiseException(FmtMessage(CustomMessage('ServiceFailedText'), [Error]));
  ServiceInstalled := True;
end;

procedure RemoveVerifiedShortcut(const Link, Target: String);
var
  Shell, Shortcut: Variant;
begin
  if not FileExists(Link) then Exit;
  try
    Shell := CreateOleObject('WScript.Shell');
    Shortcut := Shell.CreateShortcut(Link);
    if CompareText(VarText(Shortcut.TargetPath), Target) = 0 then
      if not DeleteFile(Link) then Log('Could not remove legacy shortcut: ' + Link);
  except
    Log(GetExceptionMessage);
  end;
end;

procedure CurStepChanged(CurStep: TSetupStep);
var
  Error: String;
begin
  if CurStep = ssInstall then InstallRequiredService();
  if CurStep = ssPostInstall then
  begin
    Error := RunServiceScript('Install-VrtFromSetup.ps1', ExpandConstant('{tmp}'), 'Verify');
    if Error <> '' then
    begin
      Log(Error);
      InstallationError := FmtMessage(CustomMessage('ServiceFailedText'), [Error]);
      MsgBox(InstallationError, mbError, MB_OK);
      Exit;
    end;
    InstallationCommitted := True;
    RemoveVerifiedShortcut(ExpandConstant('{commondesktop}\VRT Connect.lnk.lnk'), ExpandConstant('{app}\vrt.exe'));
    RemoveVerifiedShortcut(ExpandConstant('{commonprograms}\VRT Connect\VRT Connect.lnk.lnk'), ExpandConstant('{app}\vrt.exe'));
    RemoveVerifiedShortcut(ExpandConstant('{commonprograms}\VRT Connect\Uninstall VRT Connect.lnk.lnk'), ExpandConstant('{uninstallexe}'));
  end;
end;

function CanLaunchClient(): Boolean;
begin
  Result := InstallationCommitted;
end;

function GetCustomSetupExitCode(): Integer;
begin
  if InstallationCommitted then Result := 0 else Result := 20;
end;

procedure CurPageChanged(CurPageID: Integer);
begin
  if (CurPageID = wpWelcome) and (PortablePathFound <> '') and
     (not PortableNoticeShown) and (not WizardSilent) then
  begin
    PortableNoticeShown := True;
    MsgBox(FmtMessage(CustomMessage('PortableText'), [PortablePathFound, VrtDataRoot()]),
      mbInformation, MB_OK);
  end;
  if (CurPageID = wpFinished) and (InstallationError <> '') then
  begin
    WizardForm.FinishedHeadingLabel.Caption := CustomMessage('StateFailedText');
    WizardForm.FinishedLabel.Caption := InstallationError;
  end;
end;

procedure DeinitializeSetup();
var
  Error: String;
begin
  if ServiceInstalled and (not InstallationCommitted) then
  begin
    Error := RunServiceScript('Install-VrtFromSetup.ps1', ExpandConstant('{tmp}'), 'Rollback');
    if Error <> '' then
    begin
      Log(Error);
      MsgBox(FmtMessage(CustomMessage('ServiceFailedText'), [Error]), mbError, MB_OK);
    end;
  end;
end;

procedure RemoveVrtFragment();
var
  Params: String;
  ExitCode: Integer;
begin
  Params := '-NoProfile -NonInteractive -ExecutionPolicy Bypass -File "' +
    ExpandConstant('{app}\scripts\Remove-VrtFragment.ps1') + '"';
  if not ExecAsOriginalUser(ExpandConstant('{sys}\WindowsPowerShell\v1.0\powershell.exe'),
       Params, ExpandConstant('{app}\scripts'), SW_HIDE, ewWaitUntilTerminated, ExitCode) then
    Log('Could not start Remove-VrtFragment.ps1')
  else if ExitCode <> 0 then
    Log('Remove-VrtFragment.ps1 exit code: ' + IntToStr(ExitCode));
end;

function InitializeUninstall(): Boolean;
var
  Detail, LogPath, Error: String;
  Code: Integer;
begin
  Code := CheckIdleState(ExpandConstant('{app}\scripts'), Detail, LogPath);
  Error := CheckIdleMessage(Code, Detail, LogPath);
  if (Error = '') and (not HasPlainPaths(ExpandConstant('{app}'))) then
    Error := CustomMessage('BadAppDir');
  Result := Error = '';
  if (not Result) and (not UninstallSilent) then MsgBox(Error, mbError, MB_OK);
  // Remove the Windows Terminal fragment before the script itself is deleted
  // with the application files. The script runs with the original user's
  // rights and touches only Fragments\VRT\vrt.json plus the empty VRT folder.
  if Result then RemoveVrtFragment();
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  Error: String;
begin
  if CurUninstallStep = usUninstall then
  begin
    Error := RunServiceScript('Uninstall-VrtTunService.ps1', ExpandConstant('{app}\scripts'), '');
    if Error <> '' then
    begin
      if not UninstallSilent then MsgBox(Error, mbError, MB_OK);
      Log(Error);
      Abort;
    end;
  end;
  if (CurUninstallStep = usPostUninstall) and (not UninstallSilent) then
    MsgBox(FmtMessage(CustomMessage('KeepDataText'), [VrtDataRoot()]), mbInformation, MB_OK);
end;
