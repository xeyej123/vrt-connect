#Requires -Version 5.1
#Requires -RunAsAdministrator
[CmdletBinding()]
param(
    [Parameter(Mandatory)] [string] $AppDir,
    [ValidateSet('Install', 'Verify', 'Rollback', 'CheckIdle')] [string] $Action = 'Install',
    [string] $ExpectedVersion,
    [string] $ResultFile
)

$ErrorActionPreference = 'Stop'
$log = $null

function Write-IdleResult([string] $Status, [string] $Detail) {
    if (!$ResultFile) { return }
    $lines = @(
        "status=$Status",
        "log=$log",
        ('detail=' + ($Detail -replace '[\r\n]+', ' '))
    )
    $lines | Set-Content -LiteralPath $ResultFile -Encoding ASCII
}

try {
    . (Join-Path $PSScriptRoot 'VrtInstallerCommon.ps1')
    $log = New-VrtInstallerLog $Action
    Write-Output "Log: $log"
    Add-Content -LiteralPath $log -Value "Action: $Action" -Encoding UTF8
    $expected = Join-Path $script:VrtProgramFiles 'VRT Connect'
    if ($AppDir -ne $expected) {
        throw 'Setup requires the standard protected VRT Connect application directory.'
    }

    if ($Action -eq 'CheckIdle') {
        try {
            $state = Get-VrtIdleState
            if ($state.Clients.Count) {
                $detail = 'VRT Connect is running (PIDs: ' + (($state.Clients | ForEach-Object { $_.Pid }) -join ', ') + ').'
                Add-Content -LiteralPath $log -Value $detail -Encoding UTF8
                Write-IdleResult 'client_running' $detail
                exit 10
            }
            if ($state.Adapters.Count -or $state.Journal) {
                $parts = @()
                if ($state.Adapters.Count) {
                    $parts += 'active VRT adapters: ' + (($state.Adapters | ForEach-Object { $_.Name }) -join ', ')
                }
                if ($state.Journal) { $parts += 'the service recovery journal exists' }
                $detail = 'A VRT tunnel is active (' + ($parts -join '; ') + ').'
                Add-Content -LiteralPath $log -Value $detail -Encoding UTF8
                Write-IdleResult 'tunnel_active' $detail
                exit 11
            }
            if ($state.Transition) {
                $detail = "The VRT service is changing state ($($state.Service.State))."
                Add-Content -LiteralPath $log -Value $detail -Encoding UTF8
                Write-IdleResult 'service_transition' $detail
                exit 12
            }
            Add-Content -LiteralPath $log -Value 'VRT and its tunnel are idle.' -Encoding UTF8
            Write-IdleResult 'idle' 'VRT and its tunnel are idle.'
            exit 0
        } catch {
            $detail = $_.Exception.Message
            Add-Content -LiteralPath $log -Value ('STATE ERROR: ' + $detail) -Encoding UTF8
            Write-IdleResult 'error' $detail
            [Console]::Error.WriteLine($detail)
            exit 13
        }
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
    if ([string]::IsNullOrWhiteSpace($ExpectedVersion)) {
        throw 'Setup did not supply the expected release version.'
    }
    function Assert-ClientVersion([string] $Path) {
        $actual = (Get-Item -LiteralPath $Path).VersionInfo.ProductVersion
        if ($actual -ne $ExpectedVersion) {
            throw "Client version mismatch in $([IO.Path]::GetFileName($Path)): expected $ExpectedVersion, got '$actual'."
        }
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
        Assert-ClientVersion (Join-Path $AppDir 'vrt.exe')
        $running = Get-VrtService
        $serviceDir = Join-Path $script:VrtProgramFiles 'VRT Connect Service'
        if (!$running -or $running.State -ne 'Running' -or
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
    Assert-ClientVersion $binary
    $service = Get-VrtService
    $snapshot = [IO.Path]::ChangeExtension($log, '.recovery')
    $null = New-Item -ItemType Directory -Path $snapshot
    Set-Content -LiteralPath $marker -Value $snapshot -NoNewline -Encoding UTF8
    Add-Content -LiteralPath $log -Value "Service recovery directory: $snapshot" -Encoding UTF8
    $previous = @{ OwnerSid=$null }
    if ($service) {
        if ($service.PathName -notmatch ' tun-service (S-1-\d+(?:-\d+)+)$') { throw 'The existing service has an unexpected command line.' }
        $ownerSid = $Matches[1]
        Assert-VrtQuiescent
        $directory = Join-Path $script:VrtProgramFiles 'VRT Connect Service'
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
    if ($Action -eq 'CheckIdle' -and $ResultFile) {
        try { Write-IdleResult 'error' $message } catch {}
    }
    [Console]::Error.WriteLine($message)
    exit 1
}
