; VRT Connect installer for Windows 11 x64.
; Built with Inno Setup 6.7+ (modern dark wizard). No external GUI framework.

#define AppName "VRT Connect"
#define AppVersion "0.1.0-alpha.2"
#define AppPublisher "Vector Runtime Technologies"
#define AppURL "https://github.com/xeyej123/vrt-connect"
#define PayloadDir "..\dist\installer-payload"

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
VersionInfoVersion=0.1.0.2
VersionInfoProductVersion=0.1.0.2
VersionInfoCompany={#AppPublisher}
VersionInfoDescription={#AppName} Setup
VersionInfoProductName={#AppName}
VersionInfoCopyright=Copyright (C) 2026 Vector Runtime Technologies

DefaultDirName={autopf}\VRT Connect
DefaultGroupName={#AppName}
DisableProgramGroupPage=yes
OutputDir=..\dist\installer
OutputBaseFilename=VRT-Connect-Setup-x64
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
Name: "{commonprograms}\{#AppName}\{#AppName}"; Filename: "{app}\vrt.exe"; WorkingDir: "{app}"; IconFilename: "{app}\vrt.exe"; Comment: "{cm:AppComment}"
Name: "{commondesktop}\{#AppName}"; Filename: "{app}\vrt.exe"; WorkingDir: "{app}"; IconFilename: "{app}\vrt.exe"; Comment: "{cm:AppComment}"; Tasks: desktopicon

[Run]
Filename: "{app}\vrt.exe"; Description: "{cm:LaunchProgram,{#AppName}}"; Flags: nowait postinstall skipifsilent runasoriginaluser unchecked; Check: CanLaunchClient

[Code]

var
  ServiceInstalled, InstallationCommitted: Boolean;
  InstallationError: String;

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

function IdleError(): String;
var
  Locator, Wmi, Items: Variant;
  I, ServicePid: Integer;
begin
  Result := CustomMessage('StateFailedText');
  try
    Locator := CreateOleObject('WbemScripting.SWbemLocator');
    Wmi := Locator.ConnectServer('', 'root\CIMV2', '', '');
    Items := Wmi.ExecQuery('SELECT ProcessId FROM Win32_Service WHERE Name=''VRTConnectTunnel''');
    ServicePid := 0;
    if Items.Count = 1 then
      ServicePid := Items.Item(0).ProcessId;
    Items := Wmi.ExecQuery('SELECT ProcessId FROM Win32_Process WHERE Name=''vrt.exe''');
    for I := 0 to Items.Count - 1 do
      if Items.Item(I).ProcessId <> ServicePid then
      begin
        Result := CustomMessage('VrtRunningText');
        Exit;
      end;
    Items := Wmi.ExecQuery('SELECT NetConnectionID FROM Win32_NetworkAdapter');
    for I := 0 to Items.Count - 1 do
      if Lowercase(Copy(VarText(Items.Item(I).NetConnectionID), 1, 4)) = 'vrt-' then
      begin
        Result := CustomMessage('VrtTunnelText');
        Exit;
      end;
    Result := '';
  except
    Log(GetExceptionMessage);
  end;
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
begin
  if (CompareText(ExpandConstant('{app}'), ExpandConstant('{pf64}\VRT Connect')) <> 0) or
     (not HasPlainPaths(ExpandConstant('{app}'))) then
    Result := CustomMessage('BadAppDir')
  else
    Result := IdleError();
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
    Params := Params + ' -AppDir "' + ExpandConstant('{app}') + '" -Action ' + Action;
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

function InitializeUninstall(): Boolean;
var
  Error: String;
begin
  Error := IdleError();
  if (Error = '') and (not HasPlainPaths(ExpandConstant('{app}'))) then Error := CustomMessage('BadAppDir');
  Result := Error = '';
  if (not Result) and (not UninstallSilent) then MsgBox(Error, mbError, MB_OK);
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
end;
