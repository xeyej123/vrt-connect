# Проверка установщика VRT Connect 0.1.0-alpha.6

Ручной сценарий для `VRT-Connect-Setup-x64.exe` и переносимого архива. Тест требует прав администратора и меняет установку службы. **Не выполняйте его на машине, где активный VPN нужен для работы, без окна обслуживания или отдельной VM.** Установщик не отключает Defender, не меняет маршруты вручную и не запускает VPN автоматически.

## Статус на 2026-11-29

- Alpha.5 Setup установлен на этой машине после остановки туннеля: `/VERYSILENT` завершился с кодом 0; клиент и служба имеют версию `0.1.0-alpha.5`, служба `Running`, активного `vrt-` адаптера нет. Личный ярлык `VRT Connect` запустил клиент и корректно закрыл процесс. Манифест 7 файлов пользовательских данных до/после установки совпал; `tun-preflight` службы вернул JSON без ошибок.
- Alpha.6 подготовлена в отдельной сборочной директории `target\alpha6\dist` и **не установлена**. Установленный alpha.5 и его VPN-сеанс не затрагивались.
- `PrepareToInstall` ранее проверен на живой установке alpha.2 при работающем portable TUI и активном `vrt-` адаптере: установщик вернул сообщение «VRT Connect запущен…», завершился с кодом 7 и **не изменил** установленный клиент, PID/состояние службы, процессы или адаптер. Alpha.6 использует ту же non-WMI проверку.
- Полные сценарии чистой установки, удаления, UAC с другим администратором и GUI-мастера на этой машине **ещё не выполнены**: они требуют отдельной VM или другого окна обслуживания. Локальное обновление alpha.5, проверка запуска/закрытия и preflight уже выполнены.

## Артефакты

| Артефакт | Путь |
| --- | --- |
| Установщик | `target\alpha6\dist\installer\VRT-Connect-Setup-x64.exe` |
| SHA-256 установщика | `target\alpha6\dist\installer\SHA256SUMS.txt` |
| Переносимый ZIP | `target\alpha6\dist\portable\vrt-0.1.0-alpha.6-windows-x64.zip` |
| SHA-256 ZIP | `target\alpha6\dist\portable\SHA256SUMS.txt` |
| Пользовательские данные | `%LOCALAPPDATA%\VRT\VRTConnect\data` (legacy `%LOCALAPPDATA%\VRTConnect`) |
| Служба | `VRTConnectTunnel` |
| Каталог службы | `%ProgramFiles%\VRT Connect Service` |

Перед тестом сверьте SHA-256:

```powershell
Get-FileHash .\target\alpha6\dist\installer\VRT-Connect-Setup-x64.exe -Algorithm SHA256
Get-FileHash .\target\alpha6\dist\portable\vrt-0.1.0-alpha.6-windows-x64.zip -Algorithm SHA256
```

## Подготовка и снимок состояния

Выполните в обычной PowerShell, без запуска установщика. Хеши пользовательских файлов фиксируют содержимое, но не выводят секреты в консоль.

```powershell
$data = Join-Path $env:LOCALAPPDATA 'VRT\VRTConnect\data'
if (!(Test-Path -LiteralPath $data)) { $data = Join-Path $env:LOCALAPPDATA 'VRTConnect' }
$before = Join-Path $env:TEMP 'vrt-userdata-before.txt'
Get-ChildItem -LiteralPath $data -Recurse -File -ErrorAction SilentlyContinue |
  ForEach-Object {
    $rel = $_.FullName.Substring($data.Length + 1)
    '{0}  {1}' -f (Get-FileHash -LiteralPath $_.FullName -Algorithm SHA256).Hash, $rel
  } | Sort-Object | Set-Content -LiteralPath $before
"User data manifest: $before"

Get-Service VRTConnectTunnel -ErrorAction SilentlyContinue |
  Format-List Name,Status,StartType
Get-CimInstance Win32_Service -Filter "Name='VRTConnectTunnel'" |
  Select-Object Name,State,StartMode,PathName
Get-CimInstance Win32_NetworkAdapter |
  Where-Object { $_.NetConnectionID -like 'vrt-*' } |
  Select-Object Name,NetConnectionID,NetEnabled
Get-Process vrt -ErrorAction SilentlyContinue |
  Select-Object Id,ProcessName,StartTime

# Не изменяйте эти таблицы вручную; сохраните вывод для сравнения.
Get-NetRoute -ErrorAction SilentlyContinue |
  Where-Object { $_.InterfaceAlias -like 'vrt-*' -or $_.DestinationPrefix -in @('0.0.0.0/0','::/0') } |
  Select-Object DestinationPrefix,InterfaceAlias,NextHop,RouteMetric
```

Проводите сценарии с активным туннелем в отдельной VM или согласованном окне. Setup и деинсталлятор должны отказать при активном VRT. После проверки отказа отключите тестовый профиль штатно из TUI.

## T01. Чистая установка

1. Убедитесь, что `VRTConnectTunnel` отсутствует, а TUI не запущен.
2. Запустите `VRT-Connect-Setup-x64.exe` обычным пользователем.
3. Примите UAC. Проверьте, что запрос относится к установщику VRT Connect.
4. Пройдите мастер на русском и на английском (запустите Setup повторно с другим языком до установки).
5. Выберите ярлык на рабочем столе; оставьте запуск после установки включённым.
6. Установите в предложенный `Program Files\VRT Connect`.

Ожидаемо:

- файлы установлены в `Program Files\VRT Connect`;
- `VRTConnectTunnel` зарегистрирована и находится в `Running`;
- служба использует `Program Files\VRT Connect Service`;
- ярлыки есть в меню «Пуск» и на общем рабочем столе;
- запись видна в «Приложениях и возможностях»;
- VPN не подключён автоматически;
- TUI открылся **без** повышения прав.

## T02. Ярлык при UAC с другим администратором

1. Войдите обычным пользователем.
2. Запустите установщик и на UAC введите учётные данные другого администратора.
3. Завершите установку с выбранным ярлыком.
4. Проверьте `C:\Users\Public\Desktop\VRT Connect.lnk` и рабочий стол обычного пользователя.
5. Проверьте SID владельца в `PathName` службы и SID обычного пользователя:

```powershell
(Get-CimInstance Win32_Service -Filter "Name='VRTConnectTunnel'").PathName
whoami /user
```

Ожидаемо:

- ярлык находится на общем рабочем столе и виден обычному пользователю;
- ярлык не привязан к профилю администратора, повысившего права;
- в `PathName` службы указан SID интерактивного пользователя, а не администратора;
- TUI обычного пользователя может открыть TUN-сеанс через службу.

## T03. Отказ от ярлыка

1. Удалите установку или запустите Setup с отключённым пунктом ярлыка.
2. Проверьте, что общий ярлык не создан.
3. Убедитесь, что меню «Пуск» и запись в приложениях всё равно созданы.

## T04. Служба и сетевой стек

1. После установки не подключайтесь к VPN.
2. Проверьте службу, каталог, ACL и хеши:

```powershell
Get-Service VRTConnectTunnel | Format-List Name,Status
(Get-Acl 'C:\Program Files\VRT Connect Service').Access |
  Select-Object IdentityReference,FileSystemRights,AccessControlType
Get-FileHash 'C:\Program Files\VRT Connect Service\vrt.exe' -Algorithm SHA256
Get-FileHash 'C:\Program Files\VRT Connect Service\sing-box.exe' -Algorithm SHA256
```

Ожидаемо:

- служба работает в простое и не создаёт `vrt-` адаптер;
- маршруты и DNS не изменены;
- доступ к каталогу службы есть только у Administrators и SYSTEM;
- отсутствуют обращения к Defender, его исключениям и политикам.

## T05. Обнаружение portable-установки и сохранение данных

1. Создайте или используйте portable-копию в `%LOCALAPPDATA%\Programs\VRTConnect`.
2. Добавьте тестовый профиль, смените тему и язык, проверьте наличие `secrets\subscription-device-id`.
3. Сохраните манифест `vrt-userdata-before.txt` (см. выше).
4. Запустите Setup.

Ожидаемо:

- Setup оставляет portable-каталог и после проверки переносит личный `VRT Connect.lnk`, указывающий на portable-копию, в `%LOCALAPPDATA%\Programs\VRTConnect-backup`; общий ярлык установленного клиента остаётся один;
- после установки TUI видит те же подписки, профили, тему и язык;
- файлы в `%LOCALAPPDATA%\VRT\VRTConnect\data` не изменились по содержимому (сравните манифест);
- HWID не пересоздан.

Повторно выполните манифест после установки и сравните:

```powershell
$data = Join-Path $env:LOCALAPPDATA 'VRT\VRTConnect\data'
if (!(Test-Path -LiteralPath $data)) { $data = Join-Path $env:LOCALAPPDATA 'VRTConnect' }
$after = Join-Path $env:TEMP 'vrt-userdata-after.txt'
Get-ChildItem -LiteralPath $data -Recurse -File -ErrorAction SilentlyContinue |
  ForEach-Object {
    $rel = $_.FullName.Substring($data.Length + 1)
    '{0}  {1}' -f (Get-FileHash -LiteralPath $_.FullName -Algorithm SHA256).Hash, $rel
  } | Sort-Object | Set-Content -LiteralPath $after
Compare-Object (Get-Content $before) (Get-Content $after)
```

Пустой `Compare-Object` означает, что пользовательские данные сохранены.

## T06. Повторная установка и обновление

1. Запустите Setup поверх установленной alpha.6.
2. Проверьте стандартный каталог Program Files, выбранный язык и опцию общего ярлыка. Ярлыки должны запускать ConHost с аргументом `"{app}\vrt.exe"` и значком VRT. Проверьте отдельное окно с заголовком `VRT Connect — BEYOND THE INTERFACE`. Для сравнения запустите `{app}\vrt-window.exe` в Windows Terminal. Если хост не поддерживает Sixel, ожидаются ISO-коды стран. Добавьте фиктивный старый `.lnk.lnk` с правильной целью и второй с посторонней целью, затем проверьте очистку только первого в соответствующем каталоге; личный portable/дублирующий ярлык должен оказаться в `%LOCALAPPDATA%\Programs\VRTConnect-backup`.
3. Проверьте обновление службы:

```powershell
(Get-Item 'C:\Program Files\VRT Connect Service\vrt.exe').VersionInfo |
  Select-Object FileVersion,ProductVersion
(Get-Item 'C:\Program Files\VRT Connect Service\sing-box.exe').VersionInfo |
  Select-Object FileVersion,ProductVersion
Get-Service VRTConnectTunnel | Select-Object Status
```

Ожидаемо:

- `vrt.exe` и `sing-box.exe` обновлены согласованно;
- служба снова `Running`;
- пользовательские данные не изменились;
- повторной регистрации или дубликата службы нет.

## T07. Запущенный TUI и конфликт экземпляров

1. Откройте TUI.
2. Запустите Setup. Ожидаемо: предложение закрыть клиент (Retry/Cancel), Setup не завершает его сам.
3. Нажмите Cancel — установка не начинается.
4. Закройте TUI и повторите — установка продолжается.
5. Запустите второй экземпляр TUI в той же сессии. Ожидаемо: сообщение «VRT Connect is already running» и код возврата 1.
6. Запустите Setup в silent-режиме при открытом TUI. Ожидаемо: установка отменяется без остановки службы.

## T08. Активный туннель: установка/обновление

1. Подключите TUN в TUI и дождитесь появления `vrt-` адаптера.
2. Запустите Setup.
3. Ожидаемо Setup останавливается до обновления. Проверьте, что PID службы и состояние туннеля прежние.
4. Отключитесь и закройте TUI. Повторите установку и проверьте состояние службы `Running` и отсутствие автоматически запущенного VPN-сеанса.

## T09. Удаление с сохранением данных

1. Сохраните манифест `vrt-userdata-before.txt`.
2. Откройте «Приложения и возможности» и удалите VRT Connect (или запустите `unins000.exe`).
3. При активном туннеле удаление должно отмениться.
4. После штатного отключения и закрытия TUI повторите удаление.
5. Проверьте:

```powershell
Get-Service VRTConnectTunnel -ErrorAction SilentlyContinue
Test-Path 'C:\Program Files\VRT Connect Service'
Test-Path "$env:ProgramData\Microsoft\Windows\Start Menu\Programs\VRT Connect"
Test-Path 'C:\Users\Public\Desktop\VRT Connect.lnk'
$data = Join-Path $env:LOCALAPPDATA 'VRT\VRTConnect\data'
if (!(Test-Path -LiteralPath $data)) { $data = Join-Path $env:LOCALAPPDATA 'VRTConnect' }
Test-Path $data
```

Ожидаемо:

- служба и её каталог удалены;
- файлы установки и ярлыки удалены;
- запись в приложениях удалена;
- `%LOCALAPPDATA%\VRT\VRTConnect\data` (или legacy `%LOCALAPPDATA%\VRTConnect`) существует;
- portable-папка не удалена;
- манифест пользовательских данных совпадает;
- другие VPN-адаптеры и маршруты не изменены.

## T10. Silent-режим

```powershell
.\VRT-Connect-Setup-x64.exe /SILENT /LOG="$env:TEMP\vrt-setup.log"
```

Ожидаемо при отсутствии TUI и туннеля:

- служба регистрируется/обновляется;
- VPN не запускается;
- приложение не открывается;
- пользовательские данные не меняются.

При открытом TUI или активном туннеле silent-установка должна завершиться без остановки службы. Проверьте лог и `Get-Service`.

## T11. Логи и откат

- Служба: отдельный журнал установки, проверки, отката или удаления в `C:\Program Files\VRT Connect Installer Logs`.
- Проверка состояния перед установкой: отдельный `CheckIdle-*.log` в том же каталоге; Setup пишет путь к нему в сообщении и в свой `/LOG`.
- Снимок пары служебных файлов до обновления: `.recovery` рядом с журналом установки.
- Inno Setup: путь из `/LOG`.

В логах не должно быть UUID, паролей, токенов подписок, приватных ключей или HWID-значений. Если тест прерван, не удаляйте `%LOCALAPPDATA%\VRT\VRTConnect\data` (или legacy `%LOCALAPPDATA%\VRTConnect`); отключите сеанс в TUI и повторите Setup. Служба восстанавливает сеть из собственного журнала.

`tests/installer/Installer.Tests.ps1` проверяет операции на отдельном наборе файлов с имитатором SCM. Он охватывает отсутствие `Get-FileHash`, выбор SID по сессии, активный клиент, активный адаптер, журнал маршрутов, создание и удаление регистрации, блокировку файла, откат после сбоя запуска, обновление и повторную установку. Реальный GUI Setup, ACL SCM, IPC после установки и UAC с другими учётными данными проверяются отдельно по таблице.

## Итоговая таблица

| ID | Сценарий | Результат |
| --- | --- | --- |
| T01 | Чистая установка | |
| T02 | UAC с другим администратором | |
| T03 | Отказ от ярлыка | |
| T04 | Служба и сетевой стек | |
| T05 | Portable и сохранение данных | |
| T06 | Повторная установка | |
| T07 | Запущенный TUI / второй экземпляр | |
| T08 | Активный туннель | |
| T09 | Удаление | |
| T10 | Silent-режим | |
| T11 | Логи и откат | |
