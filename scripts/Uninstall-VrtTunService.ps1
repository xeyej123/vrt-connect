#Requires -Version 5.1
#Requires -RunAsAdministrator
[CmdletBinding()]
param()

$ErrorActionPreference = 'Stop'
. (Join-Path $PSScriptRoot 'VrtInstallerCommon.ps1')
$log = New-VrtInstallerLog 'uninstall'
Write-Output "Log: $log"
$name = 'VRTConnectTunnel'
$programFiles = if ($env:ProgramW6432) { $env:ProgramW6432 } else { [Environment]::GetFolderPath([Environment+SpecialFolder]::ProgramFiles) }
$directory = Join-Path $programFiles 'VRT Connect Service'

function Write-Log([string] $Message) {
    $line = '{0} {1}' -f (Get-Date -Format 'yyyy-MM-dd HH:mm:ss'), $Message
    Add-Content -LiteralPath $log -Value $line -Encoding UTF8
}

try {
    $service = Get-CimInstance Win32_Service -Filter "Name = '$name'"
    if (-not $service) {
        Write-Log 'No VRT service is registered.'
        exit 0
    }
    $image = '"{0}" tun-service ' -f (Join-Path $directory 'vrt.exe')
    if ($service.StartName -ne 'LocalSystem' -or $service.PathName -notmatch ('^' + [regex]::Escape($image) + 'S-1-\d+(?:-\d+)+$')) {
        throw 'The installed VRTConnectTunnel service does not belong to VRT Connect.'
    }

    Assert-VrtQuiescent $service.ProcessId
    $ownedFiles = @('vrt.exe', 'sing-box.exe')
    $item = Get-Item -LiteralPath $directory
    if (($item.Attributes -band [IO.FileAttributes]::ReparsePoint) -or $item.FullName -ne $directory) {
        throw 'The VRT service directory is not its expected physical path.'
    }
    foreach ($file in $ownedFiles) {
        if ((Get-Item -LiteralPath (Join-Path $directory $file)).Attributes -band [IO.FileAttributes]::ReparsePoint) {
            throw 'A VRT service binary is a reparse point.'
        }
    }

    if ($service.State -ne 'Stopped') {
        Write-Log 'Stopping the VRT service.'
        Stop-Service -Name $name
        $deadline = (Get-Date).AddSeconds(30)
        do {
            Start-Sleep -Milliseconds 250
            $current = Get-Service -Name $name -ErrorAction SilentlyContinue
        } while ($current -and $current.Status -ne 'Stopped' -and (Get-Date) -lt $deadline)
        if ($current -and $current.Status -ne 'Stopped') {
            throw 'The VRT service did not stop.'
        }
    }

    Write-Log 'Deleting the VRT service registration.'
    & (Join-Path $env:SystemRoot 'System32\sc.exe') delete $name | Out-Null
    $deleteCode = $LASTEXITCODE
    $deadline = (Get-Date).AddSeconds(15)
    do {
        Start-Sleep -Milliseconds 250
        $remaining = Get-CimInstance Win32_Service -Filter "Name = '$name'"
    } while ($remaining -and (Get-Date) -lt $deadline)
    if ($remaining) {
        throw "The VRT service is still registered (sc.exe exit $deleteCode)."
    }

    foreach ($file in $ownedFiles) { Remove-Item -LiteralPath (Join-Path $directory $file) }
    if (!(Get-ChildItem -LiteralPath $directory -Force | Select-Object -First 1)) {
        Remove-Item -LiteralPath $directory
    }
    Write-Log 'VRT service and binaries removed. Other files were preserved.'
    exit 0
} catch {
    Write-Log ('ERROR: {0}' -f $_.Exception.Message)
    [Console]::Error.WriteLine($_.Exception.Message)
    exit 1
}
