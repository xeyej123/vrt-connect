#Requires -Version 5.1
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
. (Join-Path $PSScriptRoot 'VrtInstallerCommon.ps1')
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
    try {
        # The Inno child can start with a restricted module path; import the
        # security module explicitly before using Set-Acl.
        Import-Module Microsoft.PowerShell.Security -ErrorAction Stop
        Set-Acl -LiteralPath $directory -AclObject $acl
    } catch {
        # Native fallback for Windows PowerShell hosts where the module is
        # unavailable. SIDs keep this independent of the display language.
        $icacls = Join-Path $env:SystemRoot 'System32\icacls.exe'
        $applyArgs = @(
            $directory,
            '/inheritance:r',
            '/grant:r',
            '*S-1-5-18:(OI)(CI)F',
            '*S-1-5-32-544:(OI)(CI)F'
        )
        $apply = & $icacls @applyArgs 2>&1
        if ($LASTEXITCODE -ne 0) {
            throw ('Could not apply the service directory ACL: ' + ($apply -join ' '))
        }
        $ownerArgs = @($directory, '/setowner', '*S-1-5-32-544')
        $owner = & $icacls @ownerArgs 2>&1
        if ($LASTEXITCODE -ne 0) {
            throw ('Could not set the service directory owner: ' + ($owner -join ' '))
        }
    }
}
function Start-VerifiedService {
    Start-Service -Name $name
    (Get-Service -Name $name).WaitForStatus('Running', [TimeSpan]::FromSeconds(20))
    $running = Get-VrtService
    if (!$running -or $running.State -ne 'Running' -or $running.PathName -ne $imagePath) {
        throw 'SCM did not confirm the expected VRT service image and running state.'
    }
}
if ($Update) {
    $installed = Get-VrtService
    if (-not $installed -or $installed.PathName -ne $imagePath -or $installed.StartName -ne 'LocalSystem') {
        throw 'The installed service does not match the expected VRT image and owner.'
    }
    Assert-VrtQuiescent
    $wasRunning = $installed.State -eq 'Running'
    if (!$wasRunning -and $installed.State -ne 'Stopped') { throw 'The VRT service is changing state. Retry after it settles.' }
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
            throw 'A previous service update left staged or recovery files. Preserve those files and recover that update first.'
        }
    }
    try {
        Copy-Item -LiteralPath $source -Destination $staged
        Copy-Item -LiteralPath $SingBox -Destination $coreStaged
        if ((Get-VrtSha256 $staged) -ne $Sha256) {
            throw 'The staged VRT copy does not match the expected SHA-256.'
        }
        if ((Get-VrtSha256 $coreStaged) -ne $SingBoxSha256) {
            throw 'The staged sing-box copy does not match the expected SHA-256.'
        }
        Assert-VrtQuiescent
        if ($wasRunning) {
            Stop-Service -Name $name
            (Get-Service -Name $name).WaitForStatus('Stopped', [TimeSpan]::FromSeconds(20))
        }
        try {
            [IO.File]::Replace($staged, $destination, $backup)
            [IO.File]::Replace($coreStaged, $coreDestination, $coreBackup)
            Start-VerifiedService
        } catch {
            $failure = $_.Exception.Message
            try {
                if ((Get-Service -Name $name).Status -ne 'Stopped') {
                    Stop-Service -Name $name
                    (Get-Service -Name $name).WaitForStatus('Stopped', [TimeSpan]::FromSeconds(20))
                }
                if (Test-Path -LiteralPath $backup) {
                    [IO.File]::Replace($backup, $destination, [NullString]::Value)
                }
                if (Test-Path -LiteralPath $coreBackup) {
                    [IO.File]::Replace($coreBackup, $coreDestination, [NullString]::Value)
                }
                if ($wasRunning) { Start-VerifiedService }
            } catch {
                throw "Service update failed: $failure. Rollback also failed: $($_.Exception.Message)"
            }
            throw "Service update failed and the previous installation was restored: $failure"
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
if (Get-VrtService) {
    throw 'The VRT service already exists. Use the update operation.'
}
Assert-VrtQuiescent

$madeDirectory = !(Test-Path -LiteralPath $directory)
if ($madeDirectory) { $null = New-Item -Path $directory -ItemType Directory }
$registered = $false
$copied = @()
try {
    # Keep LocalSystem binaries writable exclusively by SYSTEM and Administrators.
    Protect-ServiceDirectory
    foreach ($existing in @($destination, $coreDestination) + @('vrt.new','sing-box.new','vrt.previous','sing-box.previous' | ForEach-Object { Join-Path $directory $_ })) {
        if (Test-Path -LiteralPath $existing) { throw 'An unregistered VRT installation has binaries or recovery files. Preserve and recover it before reinstalling.' }
    }
    Copy-Item -LiteralPath $source -Destination $destination
    $copied += $destination
    Copy-Item -LiteralPath $SingBox -Destination $coreDestination
    $copied += $coreDestination
    if ((Get-VrtSha256 $destination) -ne $Sha256) {
        throw 'The installed copy does not match the expected SHA-256.'
    }
    if ((Get-VrtSha256 $coreDestination) -ne $SingBoxSha256) {
        throw 'The installed sing-box copy does not match the expected SHA-256.'
    }
    New-Service -Name $name -DisplayName 'VRT Connect Network Service' `
        -Description 'Owns the Wintun adapter and temporary routes for VRT Connect.' `
        -BinaryPathName $imagePath -StartupType Manual | Out-Null
    $registered = $true
    sc.exe failure $name reset= 86400 actions= restart/1000/restart/2000/restart/10000 | Out-Null
    if ($LASTEXITCODE -ne 0) { throw 'Could not set SCM recovery actions.' }
    Start-VerifiedService
} catch {
    if ($registered) {
        $failure = $_.Exception.Message
        try {
            if ((Get-Service -Name $name).Status -ne 'Stopped') {
                Stop-Service -Name $name
                (Get-Service -Name $name).WaitForStatus('Stopped', [TimeSpan]::FromSeconds(20))
            }
            & (Join-Path $env:SystemRoot 'System32\sc.exe') delete $name | Out-Null
            if ($LASTEXITCODE -ne 0) { throw 'SCM could not remove the failed registration.' }
            $registered = $false
        } catch {
            throw "New VRT service failed: $failure. Cleanup failed: $($_.Exception.Message)"
        }
    }
    if (-not $registered) {
        foreach ($file in $copied) { Remove-Item -LiteralPath $file }
        if ($madeDirectory) { Remove-Item -LiteralPath $directory }
    }
    throw
}
