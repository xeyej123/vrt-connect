#Requires -Version 7.4
#Requires -RunAsAdministrator
[CmdletBinding()]
param(
    [Parameter(Mandatory)] [ValidateSet('Backup', 'Rollback')] [string] $Action,
    [Parameter(Mandatory)] [ValidatePattern('^[a-zA-Z0-9-]{1,48}$')] [string] $BackupId,
    [string] $DataDir = (Join-Path $env:LOCALAPPDATA 'VRT\VRTConnect\data')
)

$ErrorActionPreference = 'Stop'
$programFiles = if ($env:ProgramW6432) { $env:ProgramW6432 } else { $env:ProgramFiles }
$app = Join-Path $programFiles 'VRT Connect'
$serviceDir = Join-Path $programFiles 'VRT Connect Service'
$serviceBackup = @('vrt.exe', 'sing-box.exe')
$backup = Join-Path $programFiles "VRT Connect Upgrade Backup-$BackupId"
$serviceName = 'VRTConnectTunnel'

function Assert-PlainTree([string] $Path) {
    foreach ($item in @(Get-Item -LiteralPath $Path -Force) + @(Get-ChildItem -LiteralPath $Path -Force -Recurse)) {
        if ($item.Attributes -band [IO.FileAttributes]::ReparsePoint) {
            throw 'A VRT directory contains a reparse point. Use a verified manual backup.'
        }
    }
}

function Get-IdleService {
    $service = Get-CimInstance Win32_Service -Filter "Name='$serviceName'"
    $prefix = '"{0}" tun-service ' -f (Join-Path $serviceDir 'vrt.exe')
    if (!$service -or $service.StartName -ne 'LocalSystem' -or $service.PathName -notmatch ('^' + [regex]::Escape($prefix) + '(S-1-\d+(?:-\d+)+)$')) {
        throw 'The existing VRT service has an unexpected identity or image path.'
    }
    $owner = $Matches[1]
    if ($service.State -notin @('Running', 'Stopped')) { throw 'The VRT service is changing state. Retry later.' }
    $clients = @(Get-CimInstance Win32_Process -Filter "Name='vrt.exe'" | Where-Object ProcessId -ne $service.ProcessId)
    $adapters = @(Get-CimInstance Win32_NetworkAdapter | Where-Object NetConnectionID -like 'vrt-*')
    if ($clients.Count -or $adapters.Count -or (Test-Path -LiteralPath (Join-Path $serviceDir 'routes.json'))) {
        throw 'VRT is open or still has a tunnel or route journal. Disconnect and close it normally, then retry.'
    }
    [pscustomobject]@{ OwnerSid = $owner }
}

function FileHashes([string] $Root) {
    Get-ChildItem -LiteralPath $Root -Recurse -Force -File | ForEach-Object {
        [pscustomobject]@{
            Path = [IO.Path]::GetRelativePath($Root, $_.FullName)
            Hash = (Get-FileHash -LiteralPath $_.FullName -Algorithm SHA256).Hash
        }
    } | Sort-Object Path
}

$idle = Get-IdleService
if ($Action -eq 'Backup') {
    if (Test-Path -LiteralPath $backup) { throw 'Choose a new BackupId. An existing backup will be preserved.' }
    if (!(Test-Path -LiteralPath (Join-Path $DataDir 'subscriptions') -PathType Container)) {
        throw 'Point DataDir to the existing VRT user data directory for the account that runs the TUI.'
    }
    Assert-PlainTree $serviceDir
    $hasApp = Test-Path -LiteralPath (Join-Path $app 'vrt.exe') -PathType Leaf
    $appAcl = $null
    if ($hasApp) {
        Assert-PlainTree $app
        $appAcl = Get-Acl -LiteralPath $app
        $appAcl.SetAccessRuleProtection($true, $true)
    }
    $null = New-Item -ItemType Directory -Path $backup
    $acl = [Security.AccessControl.DirectorySecurity]::new()
    $acl.SetSecurityDescriptorSddlForm('D:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)')
    $acl.SetOwner([Security.Principal.SecurityIdentifier]::new('S-1-5-32-544'))
    Set-Acl -LiteralPath $backup -AclObject $acl
    $snapshot = Join-Path $backup 'snapshot'
    $oldService = Join-Path $snapshot 'service'
    $oldData = Join-Path $snapshot 'data'
    $null = New-Item -ItemType Directory -Path $oldService, $oldData -Force
    foreach ($file in $serviceBackup) { Copy-Item -LiteralPath (Join-Path $serviceDir $file) -Destination $oldService }
    if ($hasApp) { Copy-Item -LiteralPath $app -Destination (Join-Path $snapshot 'application') -Recurse -Force }
    foreach ($name in @('config.json', 'config.json.bak', 'subscriptions', 'secrets', 'themes')) {
        $source = Join-Path $DataDir $name
        if (Test-Path -LiteralPath $source) {
            Assert-PlainTree $source
            Copy-Item -LiteralPath $source -Destination $oldData -Recurse -Force
        }
    }
    $manifest = [pscustomobject]@{ OwnerSid = $idle.OwnerSid; HasApp = $hasApp; AppAcl = $appAcl.Sddl; Files = @(FileHashes $snapshot) }
    $manifest | ConvertTo-Json -Depth 4 | Set-Content -LiteralPath (Join-Path $backup 'backup.json') -Encoding utf8
    Write-Output "Snapshot created: $backup"
    return
}

Assert-PlainTree $backup
$snapshot = Join-Path $backup 'snapshot'
$manifest = Get-Content -LiteralPath (Join-Path $backup 'backup.json') -Raw | ConvertFrom-Json
if ($manifest.OwnerSid -ne $idle.OwnerSid) { throw 'The service owner differs from the backup.' }
$actual = @(FileHashes $snapshot)
$expected = @($manifest.Files | Sort-Object Path)
if (!$actual.Count -or @(Compare-Object $expected $actual -Property Path, Hash).Count) { throw 'The backup is incomplete or a checksum changed.' }

$installer = Join-Path $PSScriptRoot 'Install-VrtTunService.ps1'
if (!(Test-Path -LiteralPath $installer -PathType Leaf)) { throw 'The repository service installer is missing.' }
$oldService = Join-Path $snapshot 'service'
$parameters = @{
    Binary = Join-Path $oldService 'vrt.exe'
    SingBox = Join-Path $oldService 'sing-box.exe'
    Sha256 = ($expected | Where-Object Path -eq 'service\vrt.exe').Hash
    SingBoxSha256 = ($expected | Where-Object Path -eq 'service\sing-box.exe').Hash
    OwnerSid = $idle.OwnerSid
    Update = $true
}

$attempt = Join-Path $backup ('rollback-' + [guid]::NewGuid().ToString('N'))
$null = New-Item -ItemType Directory -Path $attempt
$replaced = Join-Path $attempt 'replaced-application'
$prepared = Join-Path $attempt 'prepared-application'
$movedApp = $false
$restoredApp = $false
if ($manifest.HasApp) { Copy-Item -LiteralPath (Join-Path $snapshot 'application') -Destination $prepared -Recurse -Force }
$null = Get-IdleService
try {
    if ($manifest.HasApp) {
        if (Test-Path -LiteralPath $app) {
            Assert-PlainTree $app
            Move-Item -LiteralPath $app -Destination $replaced
            $movedApp = $true
        }
        Move-Item -LiteralPath $prepared -Destination $app
        $restoredApp = $true
        $acl = [Security.AccessControl.DirectorySecurity]::new()
        $acl.SetSecurityDescriptorSddlForm($manifest.AppAcl, [Security.AccessControl.AccessControlSections]::Access)
        Set-Acl -LiteralPath $app -AclObject $acl
    }
    $null = Get-IdleService
    & $installer @parameters
} catch {
    if ($restoredApp) { Move-Item -LiteralPath $app -Destination $prepared }
    if ($movedApp) { Move-Item -LiteralPath $replaced -Destination $app }
    throw
}
Write-Output "Previous service binaries restored. Backup retained at: $backup"
if (!$manifest.HasApp) { Write-Output 'Start the previous portable client from its original directory.' }
