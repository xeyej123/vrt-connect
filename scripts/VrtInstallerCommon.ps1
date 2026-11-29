# Compatible with Windows PowerShell 5.1, including hosts without Get-FileHash.

$script:VrtServiceName = 'VRTConnectTunnel'
$script:VrtProgramFiles = if ($env:ProgramW6432) {
    $env:ProgramW6432
} else {
    [Environment]::GetFolderPath([Environment+SpecialFolder]::ProgramFiles)
}
$script:VrtServiceDirectory = Join-Path $script:VrtProgramFiles 'VRT Connect Service'

function Get-VrtSha256([string] $Path) {
    $stream = [IO.File]::OpenRead($Path)
    try {
        $sha = [Security.Cryptography.SHA256]::Create()
        try { [BitConverter]::ToString($sha.ComputeHash($stream)).Replace('-', '') }
        finally { $sha.Dispose() }
    } finally { $stream.Dispose() }
}

function Get-VrtService {
    $sc = Join-Path $env:SystemRoot 'System32\sc.exe'
    $query = @(& $sc query $script:VrtServiceName 2>&1)
    $queryCode = $LASTEXITCODE
    if ($queryCode -eq 1060) { return $null }
    if ($queryCode -ne 0) {
        throw "Could not query the VRT service (sc.exe exit $queryCode): $($query -join ' ')"
    }

    Add-Type -AssemblyName System.ServiceProcess -ErrorAction Stop
    $controller = New-Object System.ServiceProcess.ServiceController -ArgumentList $script:VrtServiceName
    $controller.Refresh()
    try {
        $qc = @(& $sc qc $script:VrtServiceName 2>&1)
        if ($LASTEXITCODE -ne 0) {
            throw "sc.exe qc failed with exit code $LASTEXITCODE"
        }
        $pathLine = @($qc | Where-Object { $_ -match 'tun-service' } | Select-Object -First 1)
        if ($pathLine.Count -ne 1) { throw 'The service image path is not in the expected VRT format.' }
        $startLine = @($qc | Where-Object { $_ -match 'LocalSystem|NT AUTHORITY' } | Select-Object -First 1)
        if ($startLine.Count -ne 1) { throw 'The service account is not readable.' }
        $path = ($pathLine[0] -split ':', 2)[1].Trim()
        $start = ($startLine[0] -split ':', 2)[1].Trim()
        [pscustomobject]@{
            Name = $script:VrtServiceName
            State = $controller.Status.ToString()
            StartName = $start
            PathName = $path
            ProcessId = 0
        }
    } catch {
        throw "Could not query the VRT service: $($_.Exception.Message)"
    } finally {
        $controller.Dispose()
    }
}

function Get-VrtDataRoot {
    $preferred = Join-Path $env:LOCALAPPDATA 'VRT\VRTConnect\data'
    $legacy = Join-Path $env:LOCALAPPDATA 'VRTConnect'
    foreach ($candidate in @($preferred, $legacy)) {
        foreach ($entry in @('config.json', 'subscriptions', 'secrets', 'themes')) {
            if (Test-Path -LiteralPath (Join-Path $candidate $entry)) { return $candidate }
        }
    }
    $preferred
}

function Get-VrtIdleState {
    $service = Get-VrtService

    $clients = New-Object System.Collections.Generic.List[object]
    foreach ($process in [System.Diagnostics.Process]::GetProcessesByName('vrt')) {
        try {
            if ($process.SessionId -ne 0) {
                $clients.Add([pscustomobject]@{ Pid = $process.Id; SessionId = $process.SessionId })
            }
        } finally {
            $process.Dispose()
        }
    }

    try {
        $adapters = @(
            [System.Net.NetworkInformation.NetworkInterface]::GetAllNetworkInterfaces() |
                Where-Object {
                    $_.Name -like 'vrt-*' -and
                    $_.OperationalStatus -eq [System.Net.NetworkInformation.OperationalStatus]::Up
                }
        )
    } catch {
        throw "Could not query network adapters: $($_.Exception.Message)"
    }

    try {
        $journal = Test-Path -LiteralPath (Join-Path $script:VrtServiceDirectory 'routes.json') -ErrorAction Stop
    } catch {
        throw "Could not read the VRT service recovery journal: $($_.Exception.Message)"
    }

    [pscustomobject]@{
        Service = $service
        Clients = $clients
        Adapters = $adapters
        Journal = $journal
        Transition = [bool]($service -and $service.State -match 'Pending')
    }
}

function Assert-VrtQuiescent {
    $state = Get-VrtIdleState
    $details = New-Object System.Collections.Generic.List[string]
    if ($state.Clients.Count) {
        $details.Add(('client PIDs: ' + (($state.Clients | ForEach-Object { $_.Pid }) -join ', ')))
    }
    if ($state.Adapters.Count) {
        $details.Add(('active adapters: ' + (($state.Adapters | ForEach-Object { $_.Name }) -join ', ')))
    }
    if ($state.Journal) {
        $details.Add('the service recovery journal exists')
    }
    if ($state.Transition) {
        $details.Add('the service is changing state')
    }
    if ($details.Count) {
        throw ('Close VRT and disconnect its tunnel before changing the service. ' + ($details -join '; '))
    }
}

function Get-VrtInteractiveSid {
    $session = [Diagnostics.Process]::GetCurrentProcess().SessionId
    if (!$session) { throw 'Run setup in the desktop session of the user who will use VRT Connect.' }
    for ($attempt = 1; $attempt -le 3; $attempt++) {
        try {
            Import-Module CimCmdlets -ErrorAction Stop
            $sids = @(Get-CimInstance Win32_Process -Filter "Name='explorer.exe' AND SessionId=$session" -ErrorAction Stop | ForEach-Object {
                $owner = Invoke-CimMethod -InputObject $_ -MethodName GetOwnerSid -ErrorAction Stop
                if ($owner.ReturnValue -eq 0 -and $owner.Sid) { $owner.Sid }
            } | Sort-Object -Unique)
            if ($sids.Count -eq 1) { return $sids[0] }
            throw ("Found $($sids.Count) Explorer owners in session $session.")
        } catch {
            if ($attempt -eq 3) {
                throw "Could not identify the interactive user's SID: $($_.Exception.Message)"
            }
            Start-Sleep -Milliseconds 500
        }
    }
}

function New-VrtInstallerLog([string] $Operation) {
    $directory = Join-Path $script:VrtProgramFiles 'VRT Connect Installer Logs'
    $item = New-Item -ItemType Directory -Path $directory -Force
    if ($item.Attributes -band [IO.FileAttributes]::ReparsePoint) { throw 'The installer log directory is a reparse point.' }
    Join-Path $directory ('{0}-{1:yyyyMMdd-HHmmss}-{2}.log' -f $Operation, (Get-Date), [guid]::NewGuid().ToString('N'))
}
