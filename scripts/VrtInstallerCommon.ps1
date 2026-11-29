# Compatible with Windows PowerShell 5.1, including hosts without Get-FileHash.
function Get-VrtSha256([string] $Path) {
    $stream = [IO.File]::OpenRead($Path)
    try {
        $sha = [Security.Cryptography.SHA256]::Create()
        try { [BitConverter]::ToString($sha.ComputeHash($stream)).Replace('-', '') }
        finally { $sha.Dispose() }
    } finally { $stream.Dispose() }
}

function Assert-VrtQuiescent([uint32] $ServicePid) {
    $clients = @(Get-CimInstance Win32_Process -Filter "Name='vrt.exe'" | Where-Object ProcessId -ne $ServicePid)
    $adapters = @(Get-CimInstance Win32_NetworkAdapter | Where-Object NetConnectionID -like 'vrt-*')
    $journal = Join-Path ([Environment]::GetFolderPath('ProgramFiles')) 'VRT Connect Service\routes.json'
    if ($clients.Count -or $adapters.Count -or (Test-Path -LiteralPath $journal)) {
        throw 'Close VRT and disconnect its tunnel before changing the service. A VRT client, adapter, or recovery journal is still present.'
    }
}

function Get-VrtInteractiveSid {
    $session = [Diagnostics.Process]::GetCurrentProcess().SessionId
    if (!$session) { throw 'Run setup in the desktop session of the user who will use VRT Connect.' }
    $sids = @(Get-CimInstance Win32_Process -Filter "Name='explorer.exe' AND SessionId=$session" | ForEach-Object {
        $owner = Invoke-CimMethod -InputObject $_ -MethodName GetOwnerSid
        if ($owner.ReturnValue -eq 0 -and $owner.Sid) { $owner.Sid }
    } | Sort-Object -Unique)
    if ($sids.Count -ne 1) { throw 'Could not identify one Explorer owner in the setup session. Sign in to the desktop and retry.' }
    $sids[0]
}

function New-VrtInstallerLog([string] $Operation) {
    $directory = Join-Path ([Environment]::GetFolderPath('ProgramFiles')) 'VRT Connect Installer Logs'
    $item = New-Item -ItemType Directory -Path $directory -Force
    if ($item.Attributes -band [IO.FileAttributes]::ReparsePoint) { throw 'The installer log directory is a reparse point.' }
    Join-Path $directory ('{0}-{1:yyyyMMdd-HHmmss}-{2}.log' -f $Operation, (Get-Date), [guid]::NewGuid().ToString('N'))
}
