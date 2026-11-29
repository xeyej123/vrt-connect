#Requires -Version 5.1
#Requires -RunAsAdministrator
[CmdletBinding()]
param(
    [Parameter(Mandatory)] [string] $AppDir,
    [ValidateSet('Install', 'Verify', 'Rollback')] [string] $Action = 'Install'
)

$ErrorActionPreference = 'Stop'
$log = $null
try {
    . (Join-Path $PSScriptRoot 'VrtInstallerCommon.ps1')
    $log = New-VrtInstallerLog $Action
    Write-Output "Log: $log"
    Add-Content -LiteralPath $log -Value 'Preparing VRT service installation.' -Encoding UTF8
    $expected = Join-Path ([Environment]::GetFolderPath('ProgramFiles')) 'VRT Connect'
    if ($AppDir -ne $expected) {
        throw 'Setup requires the standard protected VRT Connect application directory.'
    }
    $installer = Join-Path $PSScriptRoot 'Install-VrtTunService.ps1'
    $marker = Join-Path $PSScriptRoot 'service-before-setup.txt'
    if ($Action -eq 'Rollback') {
        $snapshot = Get-Content -LiteralPath $marker -Raw
        $previous = Get-Content -LiteralPath (Join-Path $snapshot 'state.json') -Raw | ConvertFrom-Json
        if ($previous.OwnerSid) {
            & $installer -Update -OwnerSid $previous.OwnerSid -Binary (Join-Path $snapshot 'vrt.exe') `
                -Sha256 $previous.VrtHash -SingBox (Join-Path $snapshot 'sing-box.exe') -SingBoxSha256 $previous.CoreHash
        } else {
            & (Join-Path $PSScriptRoot 'Uninstall-VrtTunService.ps1')
            if ($LASTEXITCODE -ne 0) { throw 'Could not remove the service registered by this setup.' }
        }
        Add-Content -LiteralPath $log -Value 'Previous service state restored.' -Encoding UTF8
        exit 0
    }
    $manifest = Get-Content -LiteralPath (Join-Path $PSScriptRoot 'vrt-setup-hashes.txt')
    function Find-PayloadHash([string] $RelativePath) {
        $rows = @($manifest | Where-Object { $_ -match ('^[a-fA-F0-9]{64}  ' + [regex]::Escape($RelativePath) + '$') })
        if ($rows.Count -ne 1) { throw "Payload checksum missing or duplicated: $RelativePath" }
        $rows[0].Substring(0, 64)
    }
    $vrtHash = Find-PayloadHash 'vrt.exe'
    $coreHash = Find-PayloadHash 'cores/sing-box/1.14.5/sing-box.exe'
    if ($Action -eq 'Verify') {
        if ((Get-VrtSha256 (Join-Path $AppDir 'vrt.exe')) -ne $vrtHash -or
            (Get-VrtSha256 (Join-Path $AppDir 'cores\sing-box\1.14.5\sing-box.exe')) -ne $coreHash) {
            throw 'Setup did not replace the client or its core with the expected files.'
        }
        $running = Get-CimInstance Win32_Service -Filter "Name='VRTConnectTunnel'"
        $serviceDir = Join-Path ([Environment]::GetFolderPath('ProgramFiles')) 'VRT Connect Service'
        if (!$running -or $running.State -ne 'Running' -or !$running.ProcessId -or
            (Get-VrtSha256 (Join-Path $serviceDir 'vrt.exe')) -ne $vrtHash -or
            (Get-VrtSha256 (Join-Path $serviceDir 'sing-box.exe')) -ne $coreHash) {
            throw 'SCM or the service binary hashes do not match the installed release.'
        }
        Add-Content -LiteralPath $log -Value 'Installed client and core match the verified service payload.' -Encoding UTF8
        exit 0
    }
    $binary = Join-Path $PSScriptRoot 'vrt-setup-client.exe'
    $singBox = Join-Path $PSScriptRoot 'vrt-setup-core.exe'
    if ((Get-VrtSha256 $binary) -ne $vrtHash -or (Get-VrtSha256 $singBox) -ne $coreHash) {
        throw 'The installed client or sing-box differs from the setup payload. Close the program holding the file and retry.'
    }
    if ((Get-Item -LiteralPath $binary).VersionInfo.ProductVersion -ne '0.1.0-alpha.2') {
        throw 'The installed client is not the alpha.2 executable expected by this installer.'
    }
    $service = Get-CimInstance Win32_Service -Filter "Name='VRTConnectTunnel'"
    $snapshot = [IO.Path]::ChangeExtension($log, '.recovery')
    $null = New-Item -ItemType Directory -Path $snapshot
    Set-Content -LiteralPath $marker -Value $snapshot -NoNewline -Encoding UTF8
    Add-Content -LiteralPath $log -Value "Service recovery directory: $snapshot" -Encoding UTF8
    $previous = @{ OwnerSid=$null }
    if ($service) {
        if ($service.PathName -notmatch ' tun-service (S-1-\d+(?:-\d+)+)$') { throw 'The existing service has an unexpected command line.' }
        $ownerSid = $Matches[1]
        Assert-VrtQuiescent $service.ProcessId
        $directory = Join-Path ([Environment]::GetFolderPath('ProgramFiles')) 'VRT Connect Service'
        $expectedImage = '"{0}" tun-service {1}' -f (Join-Path $directory 'vrt.exe'), $ownerSid
        if ($service.PathName -ne $expectedImage -or $service.StartName -ne 'LocalSystem') { throw 'Unexpected VRT service image or account.' }
        Copy-Item -LiteralPath @((Join-Path $directory 'vrt.exe'),(Join-Path $directory 'sing-box.exe')) -Destination $snapshot
        $previous = @{ OwnerSid=$ownerSid; VrtHash=(Get-VrtSha256 (Join-Path $snapshot 'vrt.exe')); CoreHash=(Get-VrtSha256 (Join-Path $snapshot 'sing-box.exe')) }
    } else { $ownerSid = Get-VrtInteractiveSid }
    $previous | ConvertTo-Json | Set-Content -LiteralPath (Join-Path $snapshot 'state.json') -Encoding UTF8
    $arguments = @{ Binary=$binary; Sha256=$vrtHash; SingBox=$singBox; SingBoxSha256=$coreHash; OwnerSid=$ownerSid }
    if ($service) { $arguments.Update = $true }
    & $installer @arguments
    try { Add-Content -LiteralPath $log -Value 'Verified VRT service installation.' -Encoding UTF8 } catch {}
    exit 0
} catch {
    $message = $_.Exception.Message
    if ($log) {
        try { Add-Content -LiteralPath $log -Value ('ERROR: ' + $message) -Encoding UTF8 } catch {}
    }
    [Console]::Error.WriteLine($message)
    exit 1
}
