#Requires -Version 7.4
#Requires -RunAsAdministrator
[CmdletBinding(DefaultParameterSetName = 'Run')]
param(
    [Parameter(ParameterSetName = 'Run')]
    [ValidateRange(1, 100000)] [int] $Profile = 1,
    [Parameter(ParameterSetName = 'Run')]
    [ValidateRange(60, 900)] [int] $TimeoutSeconds = 240,
    [Parameter(ParameterSetName = 'Run')]
    [switch] $KeepCapture,
    [Parameter(ParameterSetName = 'Run')]
    [switch] $UpdateService,
    [Parameter(ParameterSetName = 'Run')]
    [switch] $ScopedSplit,
    [Parameter(ParameterSetName = 'Run')]
    [string] $Probe = (Join-Path $PSScriptRoot '..\target\vrt-offline\wintun.exe'),
    [Parameter(ParameterSetName = 'Watch', Mandatory)]
    [switch] $Watch,
    [Parameter(ParameterSetName = 'Watch', Mandatory)]
    [string] $RunDirectory
)

$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $false
$serviceName = 'VRTConnectTunnel'
$serviceDirectory = Join-Path ([Environment]::GetFolderPath('ProgramFiles')) 'VRT Connect Service'
$serviceBinary = Join-Path $serviceDirectory 'vrt.exe'
$journal = Join-Path $serviceDirectory 'routes.json'
$sid = [Security.Principal.WindowsIdentity]::GetCurrent().User.Value
$serviceImage = '"{0}" tun-service {1}' -f $serviceBinary, $sid
$pktmon = Join-Path $env:SystemRoot 'System32\pktmon.exe'
$sc = Join-Path $env:SystemRoot 'System32\sc.exe'
$reportRoot = Join-Path $serviceDirectory 'OfflineTests'

function Write-JsonFile($Path, $Value) {
    [IO.File]::WriteAllText("$Path.part", (ConvertTo-Json -InputObject $Value -Depth 8))
    [IO.File]::Move("$Path.part", $Path, $true)
}

function Get-VrtService {
    $service = Get-CimInstance Win32_Service -Filter "Name='$serviceName'"
    if (!$service -or $service.PathName -ne $serviceImage -or $service.StartName -ne 'LocalSystem') {
        throw 'Unexpected VRT service image, account or owner SID.'
    }
    $service
}

function Get-VrtAdapters {
    Get-NetAdapter -IncludeHidden | Where-Object Name -Match '^vrt-[0-9a-f]{32}$'
}

function Protect-ReportDirectory($Path) {
    $directory = Get-Item -LiteralPath $Path
    if ($directory.Attributes -band [IO.FileAttributes]::ReparsePoint) {
        throw 'The report directory cannot be a reparse point.'
    }
    $acl = [Security.AccessControl.DirectorySecurity]::new()
    $acl.SetSecurityDescriptorSddlForm("D:P(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)(A;OICI;GRGX;;;$sid)")
    $acl.SetOwner([Security.Principal.SecurityIdentifier]::new('S-1-5-32-544'))
    Set-Acl -LiteralPath $Path -AclObject $acl
}

function Get-NetworkSnapshot {
    [ordered] @{
        time = [DateTime]::UtcNow
        routes = @(Get-NetRoute -PolicyStore ActiveStore | ForEach-Object {
            '{0}|{1}|{2}|{3}|{4}' -f $_.AddressFamily, $_.DestinationPrefix, $_.InterfaceIndex, $_.NextHop, $_.RouteMetric
        } | Sort-Object)
        dns = @(Get-DnsClientServerAddress | Where-Object ServerAddresses | ForEach-Object {
            '{0}|{1}|{2}' -f $_.InterfaceIndex, $_.AddressFamily, ($_.ServerAddresses -join ',')
        } | Sort-Object)
        vrtAdapters = @(Get-VrtAdapters | ForEach-Object { $_.Name })
        journalPresent = Test-Path -LiteralPath $journal
    }
}

function Get-WfpSnapshot($Binary) {
    $lines = & $Binary --exact wintun_wfp_snapshot --ignored --nocapture 2>&1
    if ($LASTEXITCODE -ne 0) { throw 'Unable to read VRT DNS guard objects from the Windows filtering engine.' }
    $record = @($lines | ForEach-Object { $_.ToString() } | Where-Object { $_.StartsWith('VRT_WFP=') })
    if ($record.Count -ne 1) { throw 'The WFP snapshot did not return exactly one record.' }
    $record[0].Substring(8) | ConvertFrom-Json
}

function Invoke-PktMon([string[]] $Arguments, [int] $Seconds, [string] $Log, [switch] $CancelOnRollback) {
    $info = [Diagnostics.ProcessStartInfo]::new($pktmon)
    $info.UseShellExecute = $false
    $info.CreateNoWindow = $true
    $info.RedirectStandardOutput = $true
    $info.RedirectStandardError = $true
    $info.StandardOutputEncoding = [Text.Encoding]::UTF8
    $info.StandardErrorEncoding = [Text.Encoding]::UTF8
    foreach ($argument in $Arguments) { $info.ArgumentList.Add($argument) }
    $process = [Diagnostics.Process]::Start($info)
    try {
        $stdout = $process.StandardOutput.ReadToEndAsync()
        $stderr = $process.StandardError.ReadToEndAsync()
        $timer = [Diagnostics.Stopwatch]::StartNew()
        while (!$process.WaitForExit(150)) {
            if ($CancelOnRollback) { Assert-RunningTest }
            if ($timer.Elapsed.TotalSeconds -ge $Seconds) { throw "PktMon $($Arguments[0]) timed out." }
        }
        $output = $stdout.GetAwaiter().GetResult() + $stderr.GetAwaiter().GetResult()
        if ($Log) { Set-Content -LiteralPath (Join-Path $run $Log) -Value $output }
        [pscustomobject] @{ Code = $process.ExitCode; Output = $output }
    } finally {
        if (!$process.HasExited) {
            $process.Kill()
            $null = $process.WaitForExit(1000)
        }
        $process.Dispose()
    }
}

function Get-OwnedCapture {
    if (!(Test-Path -LiteralPath (Join-Path $run 'capture.intent'))) { return $false }
    $status = Invoke-PktMon @('status') 5 'pktmon-status.log'
    if ($status.Code -ne 0) { throw 'Unable to read PktMon status.' }
    $status.Output -match [regex]::Escape($captureName)
}

function Stop-OwnedCapture {
    if (!(Get-OwnedCapture)) { return $false }
    if ((Invoke-PktMon @('stop') 10 'pktmon-stop.log').Code -ne 0) { throw 'PktMon failed to stop the capture.' }
    Remove-Item -LiteralPath (Join-Path $run 'capture.intent')
    return $true
}

function Invoke-WithGate([scriptblock] $Action) {
    try { $locked = $gate.WaitOne([TimeSpan]::FromSeconds(10)) }
    catch [Threading.AbandonedMutexException] { $locked = $true }
    if (!$locked) { throw 'Could not acquire the test process lock.' }
    try { & $Action } finally { $gate.ReleaseMutex() }
}

function Wait-ServiceState($State, $Seconds) {
    $timer = [Diagnostics.Stopwatch]::StartNew()
    do {
        if ((Get-Service -Name $serviceName).Status -eq $State) { return $true }
        Start-Sleep -Milliseconds 250
    } while ($timer.Elapsed.TotalSeconds -lt $Seconds)
    return $false
}

function Restore-VrtService($Reason) {
    $service = Get-VrtService
    if ($Reason -ne 'normal' -or (Test-Path -LiteralPath $journal) -or @(Get-VrtAdapters).Count -gt 0) {
        if ($service.State -ne 'Stopped') {
            $null = & $sc stop $serviceName 2>&1
            if (!(Wait-ServiceState 'Stopped' 8)) {
                $service = Get-VrtService
                $owned = if ($service.ProcessId) { Get-Process -Id $service.ProcessId -ErrorAction SilentlyContinue }
                if ($owned -and $owned.Path -eq $serviceBinary -and (Get-VrtService).ProcessId -eq $owned.Id) {
                    $owned.Kill()
                    $null = $owned.WaitForExit(5000)
                }
            }
        }
    }
    # Startup replays the service's own GUID-scoped route journal.
    if (!(Wait-ServiceState 'Running' 2)) { $null = & $sc start $serviceName 2>&1 }
    if (!(Wait-ServiceState 'Running' 14)) { throw 'VRT service did not return to Running.' }
}

function Clear-RawCapture {
    foreach ($path in $etl, (Join-Path $run 'capture.pcapng')) {
        if (Test-Path -LiteralPath $path) { Remove-Item -LiteralPath $path }
    }
}

function Invoke-Watchdog {
    $plan = Get-Content -LiteralPath (Join-Path $run 'plan.json') -Raw | ConvertFrom-Json
    $initial = Get-Content -LiteralPath (Join-Path $run 'before.json') -Raw | ConvertFrom-Json
    $deadline = ([DateTimeOffset] $plan.deadline).UtcDateTime
    $timer = [Diagnostics.Stopwatch]::StartNew()
    $remaining = $deadline - [DateTime]::UtcNow
    New-Item -ItemType File -Path (Join-Path $run 'watchdog.ready') | Out-Null
    $reason = 'controller-exited'
    while ($true) {
        if ($timer.Elapsed -ge $remaining -or [DateTime]::UtcNow -ge $deadline) { $reason = 'timeout'; break }
        if (Test-Path -LiteralPath (Join-Path $run 'finish')) {
            $reason = Get-Content -LiteralPath (Join-Path $run 'finish') -Raw
            break
        }
        $parent = Get-Process -Id $plan.pid -ErrorAction SilentlyContinue
        if (!$parent) { break }
        try {
            if ($parent.StartTime.ToUniversalTime().Ticks.ToString() -ne $plan.startTicks) { break }
        } catch { break }
        Start-Sleep -Milliseconds 200
    }
    Invoke-Recovery $reason $plan $initial
}

function Invoke-Recovery($Reason, $Plan, $Initial) {
    $issues = [Collections.Generic.List[string]]::new()
    New-Item -ItemType File -Path (Join-Path $run 'rollback.started') -Force | Out-Null
    try {
        Invoke-WithGate {
            # The unique executable path also covers termination just after CreateProcess.
            Get-Process -Name wintun -ErrorAction SilentlyContinue | Where-Object Path -EQ $runProbe |
                ForEach-Object { $_.Kill(); if (!$_.WaitForExit(5000)) { $issues.Add('Probe process did not exit.') } }
        }
    } catch { $issues.Add($_.Exception.Message) }
    try { Restore-VrtService $Reason } catch { $issues.Add($_.Exception.Message) }
    try { $null = Stop-OwnedCapture } catch { $issues.Add($_.Exception.Message) }
    if (!$Plan.keepCapture) {
        try {
            if (Get-OwnedCapture) { throw 'The owned capture is still active.' }
            Clear-RawCapture
        } catch { $issues.Add($_.Exception.Message) }
    }
    $routes = @()
    $dns = @()
    $wfp = $null
    $restored = $false
    try {
        $after = Get-NetworkSnapshot
        $wfp = Get-WfpSnapshot $runProbe
        $after['wfp'] = $wfp
        Write-JsonFile (Join-Path $run 'after.json') $after
        $routes = @(Compare-Object @($Initial.routes) @($after.routes))
        $dns = @(Compare-Object @($Initial.dns) @($after.dns))
        $restored = !$after.journalPresent -and $after.vrtAdapters.Count -eq 0 -and
            !$routes.Count -and !$dns.Count -and $wfp.filters -eq 0 -and $wfp.sublayers -eq 0 -and
            (Get-Service -Name $serviceName).Status -eq 'Running'
    } catch { $issues.Add($_.Exception.Message) }
    Write-JsonFile (Join-Path $run 'recovery.json') ([ordered] @{
        reason = $Reason
        restored = $restored
        routeDifferences = $routes
        dnsDifferences = $dns
        wfpAfter = $wfp
        issues = $issues.ToArray()
    })
}

function Assert-RunningTest {
    if ((Test-Path -LiteralPath (Join-Path $run 'rollback.started')) -or $watchdog.HasExited) {
        throw 'The watchdog ended the test.'
    }
}

function Invoke-Probe($Phase, $TestName, [switch] $Baseline, [switch] $Capture) {
    $worker = Invoke-WithGate {
        Assert-RunningTest
        $launch = @{
            FilePath = $runProbe; WindowStyle = 'Hidden'; PassThru = $true
            ArgumentList = @('--exact', $TestName, '--ignored', '--nocapture', '--test-threads=1')
            RedirectStandardOutput = Join-Path $run "$Phase.out.log"
            RedirectStandardError = Join-Path $run "$Phase.err.log"
            Environment = @{
                VRT_OFFLINE_REPORT = $run
                VRT_OFFLINE_DNS_LABEL = $dnsLabel
                VRT_TEST_PROFILE = [string] $Profile
                VRT_OFFLINE_BASELINE = if ($Baseline) { '1' } else { $null }
                VRT_WINTUN_EXIT_CHILD = $null
            }
        }
        Start-Process @launch
    }
    if ($Capture) {
        $ready = Join-Path $run 'full.ready'
        while (!$worker.HasExited -and !(Test-Path -LiteralPath $ready)) {
            Assert-RunningTest
            Start-Sleep -Milliseconds 100
        }
        if (!$worker.HasExited) {
            $script:captureStarted = Invoke-WithGate {
                Assert-RunningTest
                New-Item -ItemType File -Path (Join-Path $run 'capture.intent') | Out-Null
                # Start after Wintun exists. PktMon refuses to replace an active capture.
                $arguments = @('start', '--capture', '--comp', 'all', '--pkt-size', '256',
                    '--file-name', $etl, '--file-size', '32', '--log-mode', 'circular')
                (Invoke-PktMon $arguments 6 'pktmon-start.log' -CancelOnRollback).Code -eq 0
            }
            New-Item -ItemType File -Path (Join-Path $run 'capture.ready') | Out-Null
        }
    }
    while (!$worker.WaitForExit(200)) {
        if ($watchdog.HasExited) {
            $worker.Kill()
            throw 'The watchdog exited unexpectedly.'
        }
        Assert-RunningTest
        if ($Capture -and (Test-Path -LiteralPath (Join-Path $run 'capture.stop-request')) -and
            !(Test-Path -LiteralPath (Join-Path $run 'capture.stopped'))) {
            $script:captureStopped = $false
            if ($captureStarted) {
                $script:captureStopped = Invoke-WithGate { Assert-RunningTest; Stop-OwnedCapture }
            }
            # Publish atomically. A zero-length file is never an acknowledgement.
            $ack = Join-Path $run 'capture.stopped'
            $status = if ($captureStopped) { 'stopped' } elseif (!$captureStarted) { 'not-started' } else { 'failed' }
            [IO.File]::WriteAllText("$ack.part", $status)
            [IO.File]::Move("$ack.part", $ack)
        }
    }
    $phaseResults[$Phase] = if ($worker.ExitCode -eq 0) { 'passed' } else { "failed (exit $($worker.ExitCode))" }
    Write-JsonFile (Join-Path $run 'phases.json') $phaseResults
    Write-Host "$Phase $($phaseResults[$Phase])"
}

function Initialize-RunPaths($Directory) {
    $script:run = [IO.Path]::GetFullPath($Directory)
    $id = Split-Path -Leaf $run
    if ((Split-Path -Parent $run) -ne $reportRoot -or $id -notmatch '^\d{8}-\d{6}-[0-9a-f]{32}$') {
        throw 'Invalid report directory for this VRT installation.'
    }
    $script:runProbe = Join-Path $run 'wintun.exe'
    $script:captureName = "vrt-$id.etl"
    $script:etl = Join-Path $run $captureName
    $script:gate = [Threading.Mutex]::new($false, "Global\VRTConnectOffline-$id")
}

if ($Watch) {
    Initialize-RunPaths $RunDirectory
    $recoveryLock = [Threading.Mutex]::new($false, 'Global\VRTConnectOfflineWatchdog')
    try {
        try { $recovering = $recoveryLock.WaitOne(0) }
        catch [Threading.AbandonedMutexException] { $recovering = $true }
        if (!$recovering) { throw 'A watchdog is already active.' }
        Invoke-Watchdog
    } finally {
        if ($recovering) { $recoveryLock.ReleaseMutex() }
        $recoveryLock.Dispose()
        $gate.Dispose()
    }
    return
}

$mutex = [Threading.Mutex]::new($false, 'Global\VRTConnectOfflineTest')
try {
    try { $exclusive = $mutex.WaitOne(0) } catch [Threading.AbandonedMutexException] { $exclusive = $true }
    if (!$exclusive) { throw 'Another offline test is running.' }
    $recoveryLock = [Threading.Mutex]::new($false, 'Global\VRTConnectOfflineWatchdog')
    try {
        try { $available = $recoveryLock.WaitOne(0) } catch [Threading.AbandonedMutexException] { $available = $true }
        if (!$available) { throw 'The previous watchdog is still active.' }
    } finally {
        if ($available) { $recoveryLock.ReleaseMutex() }
        $recoveryLock.Dispose()
    }
    if (!$ScopedSplit -and @(Get-NetAdapter | Where-Object { $_.Name -match 'quattro' -and $_.Status -eq 'Up' }).Count) {
        throw 'Quattro is active. Disconnect it manually before starting this test.'
    }
    if (!(Get-MpComputerStatus).RealTimeProtectionEnabled) { throw 'Microsoft Defender real-time protection is not enabled.' }
    $sourceProbe = (Get-Item -LiteralPath $Probe).FullName
    $service = Get-VrtService
    if ($service.State -ne 'Running') { throw 'The installed VRT service must be Running before the test.' }
    $initial = Get-NetworkSnapshot
    if ($initial.journalPresent -or $initial.vrtAdapters.Count) { throw 'An existing VRT session or route journal was found.' }
    $release = (Get-Item -LiteralPath (Join-Path $PSScriptRoot '..\target\release\vrt.exe')).FullName
    $releaseHash = (Get-FileHash -LiteralPath $release -Algorithm SHA256).Hash
    $knownCoreHash = 'EDFF63565F767B921C5A07497A5793A9ED39F3837AEF0DB63F79EAED66AC32A4'
    $coreHash = (Get-FileHash -LiteralPath (Join-Path $serviceDirectory 'sing-box.exe') -Algorithm SHA256).Hash
    if ($coreHash -ne $knownCoreHash) { throw 'The installed sing-box SHA-256 differs from the verified build.' }
    if ((Get-FileHash -LiteralPath $serviceBinary -Algorithm SHA256).Hash -ne $releaseHash) {
        if (!$UpdateService) { throw 'The installed service differs from the prepared release. Run with -UpdateService to test the new version.' }
        $installation = @{
            Binary = $release
            Sha256 = $releaseHash
            SingBox = Join-Path $PSScriptRoot '..\cores\sing-box\1.14.5\sing-box.exe'
            SingBoxSha256 = $knownCoreHash
            OwnerSid = $sid
            Update = $true
        }
        & (Join-Path $PSScriptRoot 'Install-VrtTunService.ps1') @installation
        $service = Get-VrtService
        if ($service.State -ne 'Running' -or (Get-FileHash -LiteralPath $serviceBinary -Algorithm SHA256).Hash -ne $releaseHash) {
            throw 'The service update did not reach Running with the prepared release.'
        }
        $initial = Get-NetworkSnapshot
        if ($initial.journalPresent -or $initial.vrtAdapters.Count) { throw 'A VRT session appeared during the service update.' }
    }
    $physical = @(Get-NetAdapter -Physical | Where-Object Status -eq 'Up')
    $initial['wfp'] = Get-WfpSnapshot $sourceProbe
    if ($initial.wfp.filters -ne 0 -or $initial.wfp.sublayers -ne 0) {
        throw 'Existing VRT DNS guard objects must be removed by their owner before testing.'
    }
    $underlayIndices = @($physical | ForEach-Object ifIndex)
    $underlayAddresses = @(Get-NetIPAddress | Where-Object { $_.InterfaceIndex -in $underlayIndices } | ForEach-Object IPAddress)
    $underlayMacs = @($physical | ForEach-Object MacAddress | Where-Object { $_ -match '^([0-9a-f]{2}-){5}[0-9a-f]{2}$' })
    if (!$underlayAddresses.Count -or !$underlayMacs.Count) { throw 'No IP/MAC addresses found on an active physical network adapter.' }

    $nonce = [Guid]::NewGuid().ToString('N')
    $dnsLabel = "vrt-$nonce"
    if (!(Test-Path -LiteralPath $reportRoot)) { New-Item -ItemType Directory -Path $reportRoot | Out-Null }
    Protect-ReportDirectory $reportRoot
    $folder = Join-Path $reportRoot "$([DateTime]::UtcNow.ToString('yyyyMMdd-HHmmss'))-$nonce"
    Initialize-RunPaths $folder
    New-Item -ItemType Directory -Path $run | Out-Null
    Protect-ReportDirectory $run
    Copy-Item -LiteralPath $sourceProbe -Destination $runProbe
    Write-Host "Report directory $run"
    Write-JsonFile (Join-Path $run 'before.json') $initial
    Write-JsonFile (Join-Path $run 'underlay.json') @{ addresses = $underlayAddresses; macs = $underlayMacs }
    $plan = @{
        pid = $PID
        startTicks = (Get-Process -Id $PID).StartTime.ToUniversalTime().Ticks.ToString()
        deadline = [DateTime]::UtcNow.AddSeconds($TimeoutSeconds).ToString('o')
        keepCapture = [bool] $KeepCapture
        profile = $Profile
        probeSha256 = (Get-FileHash -LiteralPath $runProbe).Hash
        serviceSha256 = $releaseHash
        servicePid = $service.ProcessId
        singBoxSha256 = $coreHash
        scopedSplit = [bool] $ScopedSplit
    }
    Write-JsonFile (Join-Path $run 'plan.json') $plan
    $launch = @{
        FilePath = (Get-Process -Id $PID).Path; WindowStyle = 'Hidden'; PassThru = $true
        ArgumentList = @('-NoProfile', '-File', ('"{0}"' -f $PSCommandPath), '-Watch', '-RunDirectory', ('"{0}"' -f $run))
        RedirectStandardOutput = Join-Path $run 'watchdog.out.log'
        RedirectStandardError = Join-Path $run 'watchdog.err.log'
    }
    $watchdog = Start-Process @launch
    $phaseResults = [ordered] @{}
    $reason = 'controller-error'
    try {
        $ready = Join-Path $run 'watchdog.ready'
        $timer = [Diagnostics.Stopwatch]::StartNew()
        while (!(Test-Path -LiteralPath $ready)) {
            if ($watchdog.HasExited -or $timer.Elapsed.TotalSeconds -ge 10) { throw 'The independent watchdog did not start.' }
            Start-Sleep -Milliseconds 200
        }
        if ($ScopedSplit) {
            Invoke-Probe 'split' 'wintun_ipv4_application_routes_and_rollback'
        } else {
            Invoke-Probe 'baseline' 'wintun_offline_full' -Baseline
            $phaseResults['leaks'] = 'inconclusive (capture not available)'
            if ($phaseResults.baseline -eq 'passed') {
                Invoke-Probe 'full-tun' 'wintun_offline_full' -Capture
                if ($captureStopped -and (Test-Path -LiteralPath $etl)) {
                    $full = Get-Content -LiteralPath (Join-Path $run 'full-tun.json') -Raw | ConvertFrom-Json
                    if ($full.capture_stopped_before_tunnel) {
                        Assert-RunningTest
                        $argsForConversion = @('etl2pcap', $etl, '--out', (Join-Path $run 'capture.pcapng'))
                        $conversion = Invoke-PktMon $argsForConversion 20 'pktmon-convert.log' -CancelOnRollback
                        if ($conversion.Code -eq 0) { Invoke-Probe 'leaks' 'wintun_capture::wintun_offline_capture' }
                    }
                }
            } else {
                $phaseResults['full-tun'] = 'skipped (baseline unavailable)'
            }
            Invoke-Probe 'split' 'wintun_ipv4_application_routes_and_rollback'
            Invoke-Probe 'udp' 'wintun_ipv4_udp'
            Invoke-Probe 'ipv6-udp-dns' 'wintun_ipv6_https_and_udp_dns'
            Invoke-Probe 'abrupt-client' 'wintun_abrupt_client_exit'
        }
        $reason = if (@($phaseResults.Values | Where-Object { $_ -ne 'passed' }).Count) { 'probe-failure' } else { 'normal' }
    } finally {
        [IO.File]::WriteAllText((Join-Path $run 'finish'), $reason)
        Write-JsonFile (Join-Path $run 'phases.json') $phaseResults
        if (!$watchdog.WaitForExit(65000)) { Write-Warning 'The watchdog is still recovering the network. Check recovery.json.' }
        $report = Join-Path $run 'recovery.json'
        if ($watchdog.HasExited -and (Test-Path -LiteralPath $ready) -and !(Test-Path -LiteralPath $report)) {
            Invoke-Recovery 'watchdog-failed' $plan $initial
        }
        if (!(Test-Path -LiteralPath $report)) { throw "Rollback could not be confirmed. See $run." }
        $recovery = Get-Content -LiteralPath $report -Raw | ConvertFrom-Json
        Write-Host "Rollback report $report"
        if (!$recovery.restored -or $recovery.issues.Count) { throw "Rollback could not be fully confirmed. See $report." }
    }
    if ($reason -ne 'normal' -or $recovery.reason -ne 'normal') { throw "Test did not pass every phase. See $run." }
} finally {
    if ($gate) { $gate.Dispose() }
    if ($exclusive) { $mutex.ReleaseMutex() }
    $mutex.Dispose()
}
