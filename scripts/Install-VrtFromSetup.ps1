#Requires -RunAsAdministrator
[CmdletBinding()]
param(
    [Parameter(Mandatory)]
    [string] $AppDir,
    [string] $LogPath,
    [switch] $Force
)

$ErrorActionPreference = 'Stop'
if (-not $LogPath) {
    $LogPath = Join-Path $env:TEMP 'VRTConnect-service-install.log'
}
$log = $LogPath
New-Item -ItemType Directory -Force -Path (Split-Path -Parent $log) | Out-Null
$name = 'VRTConnectTunnel'

function Write-Log([string] $Message) {
    $line = '{0} {1}' -f (Get-Date -Format 'yyyy-MM-dd HH:mm:ss'), $Message
    Add-Content -LiteralPath $log -Value $line -Encoding UTF8
}

function Get-InteractiveOwnerSid {
    try {
        $name = (Get-CimInstance Win32_ComputerSystem -ErrorAction Stop).UserName
        if ($name) {
            $account = New-Object System.Security.Principal.NTAccount -ArgumentList $name
            return $account.Translate([System.Security.Principal.SecurityIdentifier]).Value
        }
    } catch {
        Write-Log ('Could not resolve the interactive user: {0}' -f $_.Exception.Message)
    }
    return [Security.Principal.WindowsIdentity]::GetCurrent().User.Value
}

try {
    $AppDir = (Get-Item -LiteralPath $AppDir).FullName
    $binary = Join-Path $AppDir 'vrt.exe'
    $singBox = Join-Path $AppDir 'cores\sing-box\1.14.5\sing-box.exe'
    $installer = Join-Path $AppDir 'scripts\Install-VrtTunService.ps1'
    foreach ($path in @($binary, $singBox, $installer)) {
        if (-not (Test-Path -LiteralPath $path -PathType Leaf)) {
            throw "Missing required file: $path"
        }
    }

    $service = Get-CimInstance Win32_Service -Filter "Name = '$name'" -ErrorAction SilentlyContinue
    $ownerSid = $null
    if ($service) {
        if ($service.PathName -match 'tun-service\s+(S-1-\d+(?:-\d+)+)') {
            $ownerSid = $Matches[1]
        }
        if (-not $ownerSid) {
            throw 'The existing VRTConnectTunnel service does not match the VRT image format.'
        }
    } else {
        $ownerSid = Get-InteractiveOwnerSid
    }

    $active = @(Get-CimInstance Win32_NetworkAdapter -ErrorAction SilentlyContinue |
        Where-Object { $_.NetConnectionID -like 'vrt-*' })
    if ($active.Count -gt 0 -and -not $Force) {
        throw 'An active VRT tunnel was detected. Stop it before updating the service.'
    }

    $vrtHash = (Get-FileHash -LiteralPath $binary -Algorithm SHA256).Hash
    $singBoxHash = (Get-FileHash -LiteralPath $singBox -Algorithm SHA256).Hash
    $arguments = @{
        Binary       = $binary
        Sha256       = $vrtHash
        SingBox      = $singBox
        SingBoxSha256 = $singBoxHash
        OwnerSid     = $ownerSid
    }
    if ($service) {
        $arguments.Update = $true
    }

    Write-Log ('Installing service. update={0} owner={1}' -f [bool]$service, $ownerSid)
    & $installer @arguments

    $installed = Get-CimInstance Win32_Service -Filter "Name = '$name'" -ErrorAction SilentlyContinue
    if (-not $installed) {
        throw 'The VRT service was not registered.'
    }
    if ($installed.State -ne 'Running') {
        Start-Service -Name $name
    }
    Write-Log 'Service registered and running.'
    exit 0
} catch {
    Write-Log ('ERROR: {0}' -f $_.Exception.Message)
    Write-Error $_.Exception.Message
    exit 1
}
