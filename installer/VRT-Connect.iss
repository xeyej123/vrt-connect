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
DisableDirPage=no
UsePreviousAppDir=yes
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
en.VrtTunnelText=An active VRT tunnel was detected. Updating or removing the network service will stop the tunnel and may interrupt connectivity.%n%nContinue?
ru.VrtTunnelText=Обнаружен активный туннель VRT. Обновление или удаление сетевой службы остановит туннель и может прервать подключение.%n%nПродолжить?
en.PortableText=A portable VRT Connect installation was found at:%n%1%n%nIts subscriptions, profiles, settings, HWID and themes in %2 will be reused. The portable folder will not be removed automatically.
ru.PortableText=Найдена portable-установка VRT Connect:%n%1%n%nЕё подписки, профили, настройки, HWID и темы в %2 будут использованы повторно. Папка portable-версии не удаляется автоматически.
en.StateFailedText=Setup could not query running VRT processes or network adapters.%n%nContinue only if VRT Connect is closed and no VRT tunnel is active.
ru.StateFailedText=Не удалось проверить запущенные процессы VRT и сетевые адаптеры.%n%nПродолжайте только если VRT Connect закрыт и туннель VRT не активен.
en.ServiceFailedText=The VRT network service could not be installed or updated.%n%nApplication files are installed. TUN mode will be unavailable until the service is fixed.%n%nLog: %1
ru.ServiceFailedText=Не удалось установить или обновить сетевую службу VRT.%n%nФайлы приложения установлены. Режим TUN будет недоступен, пока служба не будет исправлена.%n%nЖурнал: %1
en.UninstallServiceFailedText=The VRT network service could not be removed. Uninstallation was stopped to avoid leaving a broken service.%n%nLog: %1
ru.UninstallServiceFailedText=Не удалось удалить сетевую службу VRT. Удаление остановлено, чтобы не оставить нерабочую службу.%n%nЖурнал: %1
en.KeepDataText=VRT Connect has been removed.%n%nUser data was preserved in %1: subscriptions, profiles, settings, HWID and themes. Delete that folder manually only if you want to remove them.
ru.KeepDataText=VRT Connect удалён.%n%nПользовательские данные сохранены в %1: подписки, профили, настройки, HWID и темы. Удаляйте эту папку вручную только если хотите стереть их.

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: checkedonce

[Files]
Source: "{#PayloadDir}\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs

[Icons]
Name: "{autoprograms}\{#AppName}\{#AppName}.lnk"; Filename: "{app}\vrt.exe"; WorkingDir: "{app}"; IconFilename: "{app}\vrt.exe"; Comment: "{cm:AppComment}"
Name: "{autoprograms}\{#AppName}\Uninstall {#AppName}.lnk"; Filename: "{uninstallexe}"; IconFilename: "{app}\vrt.exe"; Comment: "{cm:UninstallAppComment}"
Name: "{autodesktop}\{#AppName}.lnk"; Filename: "{app}\vrt.exe"; WorkingDir: "{app}"; IconFilename: "{app}\vrt.exe"; Comment: "{cm:AppComment}"; Tasks: desktopicon

[Run]
Filename: "{app}\vrt.exe"; Description: "{cm:LaunchProgram,{#AppName}}"; Flags: nowait postinstall skipifsilent runasoriginaluser

[Code]
var
  TunnelStopConfirmed: Boolean;

function PortablePath(): String;
begin
  Result := ExpandConstant('{localappdata}\Programs\VRTConnect\vrt.exe');
  if not FileExists(Result) then
    Result := ExpandConstant('{sd}\VRTConnect\vrt.exe');
  if not FileExists(Result) then
    Result := '';
end;

function VarText(const Value: Variant): String;
begin
  if VarIsNull(Value) or VarIsEmpty(Value) then
    Result := ''
  else
    Result := Value;
end;

function ReadVrtState(var TuiRunning, TunnelActive: Boolean): Boolean;
var
  Locator, Service, Items: Variant;
  I: Integer;
  CommandLine, ExecutablePath, Connection: String;
begin
  TuiRunning := False;
  TunnelActive := False;
  Result := False;
  try
    Locator := CreateOleObject('WbemScripting.SWbemLocator');
    Service := Locator.ConnectServer('', 'root\CIMV2', '', '');
    Items := Service.ExecQuery('SELECT Name, CommandLine, ExecutablePath FROM Win32_Process WHERE Name=''vrt.exe''');
    for I := 0 to Items.Count - 1 do
    begin
      CommandLine := VarText(Items.Item(I).CommandLine);
      ExecutablePath := VarText(Items.Item(I).ExecutablePath);
      if (Pos('tun-service', Lowercase(CommandLine)) = 0) and
         (Pos('vrt connect service', Lowercase(ExecutablePath)) = 0) then
      begin
        TuiRunning := True;
        Break;
      end;
    end;
    Items := Service.ExecQuery('SELECT Name, NetConnectionID FROM Win32_NetworkAdapter');
    for I := 0 to Items.Count - 1 do
    begin
      Connection := VarText(Items.Item(I).NetConnectionID);
      if Lowercase(Copy(Connection, 1, 4)) = 'vrt-' then
      begin
        TunnelActive := True;
        Break;
      end;
    end;
    Result := True;
  except
    Result := False;
  end;
end;

function ConfirmTunnelStop(): Boolean;
begin
  Result := MsgBox(ExpandConstant('{cm:VrtTunnelText}'), mbConfirmation, MB_YESNO) = IDYES;
end;

function InstallService(): Boolean;
var
  Params, Script, LogPath: String;
  ResultCode: Integer;
begin
  Script := ExpandConstant('{app}\scripts\Install-VrtFromSetup.ps1');
  LogPath := ExpandConstant('{tmp}\VRTConnect-service-install.log');
  Params := '-NoProfile -ExecutionPolicy Bypass -File "' + Script + '" -AppDir "' +
            ExpandConstant('{app}') + '" -LogPath "' + LogPath + '"';
  if TunnelStopConfirmed then
    Params := Params + ' -Force';
  Result := Exec(ExpandConstant('{sys}\WindowsPowerShell\v1.0\powershell.exe'),
                 Params, ExpandConstant('{app}'), SW_HIDE, ewWaitUntilTerminated, ResultCode);
  if Result then
    Result := (ResultCode = 0);
  if (not Result) and (not WizardSilent) then
    MsgBox(FmtMessage(ExpandConstant('{cm:ServiceFailedText}'), [LogPath]), mbError, MB_OK);
end;

function InitializeSetup(): Boolean;
var
  TuiRunning, TunnelActive: Boolean;
  Portable: String;
begin
  Result := True;
  TunnelStopConfirmed := False;
  Portable := PortablePath();
  if (Portable <> '') and (not WizardSilent) then
    MsgBox(FmtMessage(ExpandConstant('{cm:PortableText}'), [Portable,
      ExpandConstant('{localappdata}\VRTConnect')]), mbInformation, MB_OK);

  while True do
  begin
    if not ReadVrtState(TuiRunning, TunnelActive) then
    begin
      if WizardSilent then
      begin
        Result := False;
        Exit;
      end;
      if MsgBox(ExpandConstant('{cm:StateFailedText}'), mbError, MB_YESNO) = IDNO then
      begin
        Result := False;
        Exit;
      end;
      Break;
    end;
    if not TuiRunning then
      Break;
    if WizardSilent then
    begin
      Result := False;
      Exit;
    end;
    if MsgBox(ExpandConstant('{cm:VrtRunningText}'), mbError, MB_RETRYCANCEL) = IDCANCEL then
    begin
      Result := False;
      Exit;
    end;
  end;

  if TunnelActive then
  begin
    if WizardSilent then
    begin
      Result := False;
      Exit;
    end;
    if ConfirmTunnelStop() then
      TunnelStopConfirmed := True
    else
    begin
      Result := False;
      Exit;
    end;
  end;
end;

procedure CurStepChanged(CurStep: TSetupStep);
begin
  if CurStep = ssPostInstall then
    InstallService();
end;

function InitializeUninstall(): Boolean;
var
  TuiRunning, TunnelActive: Boolean;
begin
  Result := True;
  TunnelStopConfirmed := False;

  while True do
  begin
    if not ReadVrtState(TuiRunning, TunnelActive) then
    begin
      if UninstallSilent then
      begin
        Result := False;
        Exit;
      end;
      if MsgBox(ExpandConstant('{cm:StateFailedText}'), mbError, MB_YESNO) = IDNO then
      begin
        Result := False;
        Exit;
      end;
      Break;
    end;
    if not TuiRunning then
      Break;
    if UninstallSilent then
    begin
      Result := False;
      Exit;
    end;
    if MsgBox(ExpandConstant('{cm:VrtRunningText}'), mbError, MB_RETRYCANCEL) = IDCANCEL then
    begin
      Result := False;
      Exit;
    end;
  end;

  if TunnelActive then
  begin
    if UninstallSilent then
    begin
      Result := False;
      Exit;
    end;
    if ConfirmTunnelStop() then
      TunnelStopConfirmed := True
    else
    begin
      Result := False;
      Exit;
    end;
  end;
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  Params, Script, LogPath: String;
  ResultCode: Integer;
  Ok: Boolean;
begin
  if CurUninstallStep = usUninstall then
  begin
    Script := ExpandConstant('{app}\scripts\Uninstall-VrtTunService.ps1');
    if FileExists(Script) then
    begin
      LogPath := ExpandConstant('{tmp}\VRTConnect-service-uninstall.log');
      Params := '-NoProfile -ExecutionPolicy Bypass -File "' + Script +
                '" -LogPath "' + LogPath + '"';
      if TunnelStopConfirmed then
        Params := Params + ' -Force';
      Ok := Exec(ExpandConstant('{sys}\WindowsPowerShell\v1.0\powershell.exe'),
                 Params, ExpandConstant('{app}'), SW_HIDE, ewWaitUntilTerminated, ResultCode);
      if (not Ok) or (ResultCode <> 0) then
      begin
        if not UninstallSilent then
          MsgBox(FmtMessage(ExpandConstant('{cm:UninstallServiceFailedText}'), [LogPath]), mbError, MB_OK);
        Abort;
      end;
    end;
  end
  else if CurUninstallStep = usPostUninstall then
  begin
    if not UninstallSilent then
      MsgBox(FmtMessage(ExpandConstant('{cm:KeepDataText}'), [
        ExpandConstant('{localappdata}\VRTConnect')]), mbInformation, MB_OK);
  end;
end;
