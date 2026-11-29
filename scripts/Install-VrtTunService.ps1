#Requires -RunAsAdministrator
[CmdletBinding()]
param(
    [Parameter(Mandatory)]
    [string] $Binary,
    [Parameter(Mandatory)]
    [ValidatePattern('^[a-fA-F0-9]{64}$')]
    [string] $Sha256,
    [Parameter(Mandatory)]
    [string] $SingBox,
    [Parameter(Mandatory)]
    [ValidatePattern('^[a-fA-F0-9]{64}$')]
    [string] $SingBoxSha256,
    [Parameter(Mandatory)]
    [ValidatePattern('^S-1-(\d+-){2,15}\d+$')]
    [string] $OwnerSid,
    [switch] $Update
)

$ErrorActionPreference = 'Stop'
$name = 'VRTConnectTunnel'
$programFiles = if ($env:ProgramW6432) { $env:ProgramW6432 } else { [Environment]::GetFolderPath([Environment+SpecialFolder]::ProgramFiles) }
$directory = Join-Path $programFiles 'VRT Connect Service'
$destination = Join-Path $directory 'vrt.exe'
$coreDestination = Join-Path $directory 'sing-box.exe'
$source = (Get-Item -LiteralPath $Binary).FullName
$null = [System.Security.Principal.SecurityIdentifier]::new($OwnerSid)
$imagePath = '"{0}" tun-service {1}' -f $destination, $OwnerSid
$admins = [System.Security.Principal.SecurityIdentifier]::new('S-1-5-32-544')

function Protect-ServiceDirectory {
    $entry = Get-Item -LiteralPath $directory
    if ($entry.Attributes -band [IO.FileAttributes]::ReparsePoint) {
        throw 'The service directory cannot be a reparse point.'
    }
    $acl = [System.Security.AccessControl.DirectorySecurity]::new()
    $acl.SetSecurityDescriptorSddlForm('D:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)')
    $acl.SetOwner($admins)
    Set-Acl -LiteralPath $directory -AclObject $acl
}
if ($Update) {
    $installed = Get-CimInstance Win32_Service -Filter "Name = '$name'"
    if (-not $installed -or $installed.PathName -ne $imagePath) {
        throw 'The installed service does not match the expected VRT image and owner.'
    }
    Protect-ServiceDirectory
    foreach ($item in $destination, $coreDestination) {
        if ((Get-Item -LiteralPath $item).Attributes -band [IO.FileAttributes]::ReparsePoint) {
            throw 'A service executable cannot be a reparse point.'
        }
    }
    $staged = Join-Path $directory 'vrt.new'
    $coreStaged = Join-Path $directory 'sing-box.new'
    $backup = Join-Path $directory 'vrt.previous'
    $coreBackup = Join-Path $directory 'sing-box.previous'
    foreach ($stale in $staged, $coreStaged, $backup, $coreBackup) {
        if (Test-Path -LiteralPath $stale) {
            Remove-Item -LiteralPath $stale -Force
        }
    }
    Copy-Item -LiteralPath $source -Destination $staged
    Copy-Item -LiteralPath $SingBox -Destination $coreStaged
    try {
        if ((Get-FileHash -Algorithm SHA256 -LiteralPath $staged).Hash -ne $Sha256) {
            throw 'The staged VRT copy does not match the expected SHA-256.'
        }
        if ((Get-FileHash -Algorithm SHA256 -LiteralPath $coreStaged).Hash -ne $SingBoxSha256) {
            throw 'The staged sing-box copy does not match the expected SHA-256.'
        }
        Stop-Service -Name $name
        try {
            [IO.File]::Replace($staged, $destination, $backup)
            [IO.File]::Replace($coreStaged, $coreDestination, $coreBackup)
            Start-Service -Name $name
        } catch {
            if (Test-Path -LiteralPath $backup) {
                [IO.File]::Replace($backup, $destination, $null)
            }
            if (Test-Path -LiteralPath $coreBackup) {
                [IO.File]::Replace($coreBackup, $coreDestination, $null)
            }
            Start-Service -Name $name -ErrorAction SilentlyContinue
            throw
        }
    } finally {
        foreach ($temp in $staged, $coreStaged) {
            if (Test-Path -LiteralPath $temp) {
                Remove-Item -LiteralPath $temp -Force
            }
        }
    }
    foreach ($old in $backup, $coreBackup) {
        if (Test-Path -LiteralPath $old) {
            Remove-Item -LiteralPath $old -Force -ErrorAction SilentlyContinue
        }
    }
    return
}
if ((Test-Path -LiteralPath $directory) -or (Get-Service -Name $name -ErrorAction SilentlyContinue)) {
    throw 'The VRT service or its installation directory already exists.'
}

$null = New-Item -Path $directory -ItemType Directory
$registered = $false
try {
    # Keep LocalSystem binaries writable exclusively by SYSTEM and Administrators.
    Protect-ServiceDirectory
    Copy-Item -LiteralPath $source -Destination $destination
    Copy-Item -LiteralPath $SingBox -Destination $coreDestination
    if ((Get-FileHash -Algorithm SHA256 -LiteralPath $destination).Hash -ne $Sha256) {
        throw 'The installed copy does not match the expected SHA-256.'
    }
    if ((Get-FileHash -Algorithm SHA256 -LiteralPath $coreDestination).Hash -ne $SingBoxSha256) {
        throw 'The installed sing-box copy does not match the expected SHA-256.'
    }
    New-Service -Name $name -DisplayName 'VRT Connect Network Service' `
        -Description 'Owns the Wintun adapter and temporary routes for VRT Connect.' `
        -BinaryPathName $imagePath -StartupType Manual | Out-Null
    $registered = $true
    sc.exe failure $name reset= 86400 actions= restart/1000/restart/2000/restart/10000 | Out-Null
    if ($LASTEXITCODE -ne 0) { throw 'Could not set SCM recovery actions.' }
    Start-Service -Name $name
} catch {
    if (-not $registered) {
        if (Test-Path -LiteralPath $destination) {
            Remove-Item -LiteralPath $destination
        }
        if (Test-Path -LiteralPath $coreDestination) {
            Remove-Item -LiteralPath $coreDestination
        }
        Remove-Item -LiteralPath $directory
    }
    throw
}
