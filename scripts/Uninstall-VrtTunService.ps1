#Requires -RunAsAdministrator
[CmdletBinding()]
param(
    [string] $LogPath,
    [switch] $Force
)

$ErrorActionPreference = 'Stop'
if (-not $LogPath) {
    $LogPath = Join-Path $env:TEMP 'VRTConnect-service-uninstall.log'
}
$log = $LogPath
New-Item -ItemType Directory -Force -Path (Split-Path -Parent $log) | Out-Null
$name = 'VRTConnectTunnel'
$programFiles = if ($env:ProgramW6432) { $env:ProgramW6432 } else { [Environment]::GetFolderPath([Environment+SpecialFolder]::ProgramFiles) }
$directory = Join-Path $programFiles 'VRT Connect Service'

function Write-Log([string] $Message) {
    $line = '{0} {1}' -f (Get-Date -Format 'yyyy-MM-dd HH:mm:ss'), $Message
    Add-Content -LiteralPath $log -Value $line -Encoding UTF8
}

try {
    $service = Get-CimInstance Win32_Service -Filter "Name = '$name'" -ErrorAction SilentlyContinue
    if (-not $service) {
        Write-Log 'No VRT service is registered.'
        exit 0
    }
    if ($service.PathName -notlike '*VRT Connect Service\vrt.exe*') {
        throw 'The installed VRTConnectTunnel service does not belong to VRT Connect.'
    }

    $active = @(Get-CimInstance Win32_NetworkAdapter -ErrorAction SilentlyContinue |
        Where-Object { $_.NetConnectionID -like 'vrt-*' })
    if ($active.Count -gt 0 -and -not $Force) {
        throw 'An active VRT tunnel was detected. Stop it before removing the service.'
    }

    if ($service.State -ne 'Stopped') {
        Write-Log 'Stopping the VRT service.'
        Stop-Service -Name $name -Force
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
        $remaining = Get-CimInstance Win32_Service -Filter "Name = '$name'" -ErrorAction SilentlyContinue
    } while ($remaining -and (Get-Date) -lt $deadline)
    if ($remaining) {
        throw "The VRT service is still registered (sc.exe exit $deleteCode)."
    }

    if (Test-Path -LiteralPath $directory) {
        $item = Get-Item -LiteralPath $directory
        if ($item.Attributes -band [IO.FileAttributes]::ReparsePoint) {
            throw 'The VRT service directory cannot be a reparse point.'
        }
        if ($item.FullName -ne $directory) {
            throw 'The VRT service directory path is unexpected.'
        }
        Remove-Item -LiteralPath $directory -Recurse -Force
    }
    Write-Log 'VRT service and its installation directory removed.'
    exit 0
} catch {
    Write-Log ('ERROR: {0}' -f $_.Exception.Message)
    Write-Error $_.Exception.Message
    exit 1
}
