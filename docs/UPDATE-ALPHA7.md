# Обновление VRT Connect с alpha.6 до alpha.7

Подготовьте установщик и сохраните эту инструкцию локально, если действующий туннель обеспечивает доступ в интернет. Установка требует окна обслуживания. Отключение и повторное подключение выполняет пользователь.

## Проверка установщика

Откройте обычный PowerShell и проверьте локальный установщик.

```powershell
Set-Location 'C:\Users\User\vrt-connect'
$dist = Resolve-Path '.\target\alpha7\dist-fixed\installer'
$setup = Join-Path $dist 'VRT-Connect-Setup-x64.exe'
$expected = ((Get-Content (Join-Path $dist 'SHA256SUMS.txt') -TotalCount 1) -split '\s+')[0]
if ((Get-FileHash -LiteralPath $setup -Algorithm SHA256).Hash -ne $expected) {
    throw 'Контрольная сумма установщика не совпала.'
}
```

## Резервная копия и установка

1. В alpha.6 нажмите Disconnect, дождитесь статуса отключения и закройте клиент обычным способом. Службу вручную останавливать не нужно.
2. Откройте PowerShell 7.4 или новее от администратора под той же учётной записью. Если используется нестандартный каталог данных, передайте его через `-DataDir`. При UAC с другой учётной записью укажите фактический каталог данных пользователя VRT, например `C:\Users\User\AppData\Local\VRT\VRTConnect\data`.

   ```powershell
   Set-Location 'C:\Users\User\vrt-connect'
   .\scripts\Protect-VrtUpgrade.ps1 -Action Backup -BackupId before-alpha7
   ```

3. Дождитесь `Snapshot created`. Если идентификатор уже занят, выберите новый и запишите его для отката. Снимок содержит клиент, файлы службы и данные пользователя, включая подписки, HWID, темы и настройки. При ошибке снимка остановитесь до запуска Setup.
4. В Проводнике запустите `target\alpha7\dist-fixed\installer\VRT-Connect-Setup-x64.exe` и подтвердите UAC. Первая сборка из `dist` ошибочно требовала исполняемый файл alpha.6. При новой ошибке сохраните журнал из `C:\Program Files\VRT Connect Installer Logs` и воспользуйтесь процедурой отката.
5. В обычном PowerShell проверьте клиент и связь со службой.

   ```powershell
   $vrt = Join-Path $env:ProgramFiles 'VRT Connect\vrt.exe'
   & $vrt --version
   & $vrt tun-preflight --json
   ```

6. Откройте VRT Connect через ярлык. Проверьте версию внизу окна, подписки, выбранный профиль и настройки. Затем подключитесь из клиента и проверьте доступ в интернет. Если хост не поддерживает Sixel, приложение показывает ISO-коды вместо картинок.

## Классическое окно после обновления

Если общие ярлыки установленной alpha.7 открывают Windows Terminal, в PowerShell от администратора из репозитория выполните `.\scripts\Set-VrtClassicShortcuts.ps1`. Сценарий меняет только существующие ярлыки VRT на общем рабочем столе и в меню «Пуск». Классическое окно откроется при следующем запуске клиента.

## Откат

Отключите туннель и закройте клиент штатно. В PowerShell 7.4 или новее от администратора выполните команду с тем же идентификатором снимка.

```powershell
Set-Location 'C:\Users\User\vrt-connect'
.\scripts\Protect-VrtUpgrade.ps1 -Action Rollback -BackupId before-alpha7
```

Сценарий сверит снимок и восстановит файлы alpha.6 в стандартном каталоге приложения и службе. Текущие пользовательские данные остаются на месте. Сохранённый снимок содержит их копию для отдельного восстановления при необходимости.

Ярлык alpha.7 может всё ещё указывать на `vrt-window.exe`. Для первого запуска восстановленной alpha.6 используйте обычный PowerShell пользователя.

```powershell
$vrt = Join-Path $env:ProgramFiles 'VRT Connect\vrt.exe'
& $vrt --version
& "$env:SystemRoot\System32\conhost.exe" $vrt
```

После отката ориентируйтесь на `vrt.exe --version`. Запись в «Установленных приложениях» может сохранить номер alpha.7. Деинсталлятор alpha.7 при откате не запускайте, поскольку он удаляет общую службу.
