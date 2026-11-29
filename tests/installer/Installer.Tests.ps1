# Run in a disposable PowerShell process. SCM, ACL writes, and sc.exe are simulated.
$ErrorActionPreference = 'Stop'
$repo = Split-Path (Split-Path $PSScriptRoot)
$tmp = Join-Path ([IO.Path]::GetTempPath()) ('vrt-installer-test-' + [guid]::NewGuid().ToString('N'))
$null = New-Item -ItemType Directory -Path $tmp
$previousRoot = $env:ProgramW6432
$env:ProgramW6432 = $tmp
$svcDir = Join-Path $tmp 'VRT Connect Service'
$sid = 'S-1-5-21-123-456-789-1000'
$script:status = ''
$script:clientActive = $false
$script:adapterActive = $false
$script:journalActive = $false
$script:failStart = $false

function Get-FileHash { throw 'Get-FileHash unavailable in this fixture' }
function Set-Acl { param($LiteralPath, $AclObject) }
function Get-CimInstance {
    param($ClassName, $Filter)
    if ($ClassName -eq 'Win32_Process' -and $Filter -like '*explorer.exe*') { [pscustomobject]@{ ProcessId = 99 } }
}
function Invoke-CimMethod { param($InputObject, $MethodName) [pscustomobject]@{ ReturnValue=0; Sid=$sid } }
function Get-VrtService {
    if (!$script:status) { return $null }
    [pscustomobject]@{
        Name = 'VRTConnectTunnel'
        PathName = ('"{0}" tun-service {1}' -f (Join-Path $svcDir 'vrt.exe'), $sid)
        State = $script:status
        ProcessId = 0
        StartName = 'LocalSystem'
    }
}
function Get-VrtIdleState {
    [pscustomobject]@{
        Service = Get-VrtService
        Clients = if ($script:clientActive) { @([pscustomobject]@{ Pid = 42; SessionId = 1 }) } else { @() }
        Adapters = if ($script:adapterActive) { @([pscustomobject]@{ Name = 'vrt-fixture'; OperationalStatus = 'Up' }) } else { @() }
        Journal = $script:journalActive
        Transition = $false
    }
}
function Get-Service {
    param($Name, $ErrorAction)
    if (!$script:status) { return }
    $result = [pscustomobject]@{ Status = $script:status }
    $result | Add-Member -MemberType ScriptMethod -Name WaitForStatus -Value {
        param($Expected, $Timeout)
        if ($this.Status -ne $Expected) { throw 'Fixture status mismatch' }
    }
    $result
}
function New-Service { param($Name,$DisplayName,$Description,$BinaryPathName,$StartupType) $script:status = 'Stopped' }
function Stop-Service { param($Name) $script:status = 'Stopped' }
function Start-Service {
    param($Name)
    if ($script:failStart) { $script:failStart = $false; throw 'Injected start error' }
    $script:status = 'Running'
}
function Invoke-FakeSc {
    if ($args[0] -eq 'delete') { $script:status = '' }
    $global:LASTEXITCODE = 0
}
function Assert-Equal($Actual, $Expected) {
    if ($Actual -ne $Expected) { throw "Expected '$Expected', got '$Actual'." }
}
function Expect-Rejection([scriptblock] $Operation, [string] $Pattern) {
    try { & $Operation; throw 'Operation unexpectedly succeeded' }
    catch { if ($_.Exception.Message -notlike $Pattern) { throw } }
}

try {
    $common = Get-Content -LiteralPath (Join-Path $repo 'scripts\VrtInstallerCommon.ps1') -Raw
    $common = $common.Replace("[Environment]::GetFolderPath('ProgramFiles')", '$env:ProgramW6432')
    $common = $common.Replace('[Diagnostics.Process]::GetCurrentProcess().SessionId', '17')
    Set-Content -LiteralPath (Join-Path $tmp 'VrtInstallerCommon.ps1') -Value $common
    . ([scriptblock]::Create($common))
    # The production helpers are replaced only inside this disposable fixture.
    function Get-VrtService {
        if (!$script:status) { return $null }
        [pscustomobject]@{
            Name = 'VRTConnectTunnel'
            PathName = ('"{0}" tun-service {1}' -f (Join-Path $svcDir 'vrt.exe'), $sid)
            State = $script:status
            ProcessId = 0
            StartName = 'LocalSystem'
        }
    }
    function Get-VrtIdleState {
        [pscustomobject]@{
            Service = Get-VrtService
            Clients = if ($script:clientActive) { @([pscustomobject]@{ Pid = 42; SessionId = 1 }) } else { @() }
            Adapters = if ($script:adapterActive) { @([pscustomobject]@{ Name = 'vrt-fixture'; OperationalStatus = 'Up' }) } else { @() }
            Journal = $script:journalActive
            Transition = $false
        }
    }
    $source = Get-Content -LiteralPath (Join-Path $repo 'scripts\Install-VrtTunService.ps1') -Raw
    $source = $source.Replace("(Join-Path `$env:SystemRoot 'System32\sc.exe')", 'Invoke-FakeSc').Replace('sc.exe failure','Invoke-FakeSc failure').Replace(". (Join-Path `$PSScriptRoot 'VrtInstallerCommon.ps1')", '')
    $install = [scriptblock]::Create($source)
    $binary = Join-Path $tmp 'client.bin'
    $core = Join-Path $tmp 'core.bin'
    [IO.File]::WriteAllText($binary, 'abc')
    [IO.File]::WriteAllText($core, 'old core')
    Assert-Equal (Get-VrtSha256 $binary) 'BA7816BF8F01CFEA414140DE5DAE2223B00361A396177A9CB410FF61F20015AD'
    Assert-Equal (Get-VrtInteractiveSid) $sid
    function Invoke-Install([switch] $Update) {
        & $install -Binary $binary -Sha256 (Get-VrtSha256 $binary) -SingBox $core `
            -SingBoxSha256 (Get-VrtSha256 $core) -OwnerSid $sid -Update:$Update
    }
    $script:clientActive = $true
    Expect-Rejection { Invoke-Install } '*Close VRT and disconnect*'
    $script:clientActive = $false
    $script:adapterActive = $true
    Expect-Rejection { Invoke-Install } '*Close VRT and disconnect*'
    $script:adapterActive = $false
    $script:journalActive = $true
    Expect-Rejection { Invoke-Install } '*Close VRT and disconnect*'
    $script:journalActive = $false
    $script:failStart = $true
    Expect-Rejection { Invoke-Install } '*Injected start error*'
    Assert-Equal (Test-Path -LiteralPath $svcDir) $false
    Invoke-Install
    Assert-Equal $script:status 'Running'
    Expect-Rejection { Invoke-Install } '*already exists*'
    [IO.File]::WriteAllText($binary, 'new client')
    [IO.File]::WriteAllText($core, 'new core')
    $script:failStart = $true
    Expect-Rejection { Invoke-Install -Update } '*previous installation was restored*'
    Assert-Equal ([IO.File]::ReadAllText((Join-Path $svcDir 'vrt.exe'))) 'abc'
    Assert-Equal ([IO.File]::ReadAllText((Join-Path $svcDir 'sing-box.exe'))) 'old core'
    Assert-Equal $script:status 'Running'
    $locked = [IO.File]::Open((Join-Path $svcDir 'vrt.exe'), 'Open', 'Read', 'Read')
    try { Expect-Rejection { Invoke-Install -Update } '*previous installation was restored*' }
    finally { $locked.Dispose() }
    Invoke-Install -Update
    Invoke-Install -Update
    Assert-Equal ([IO.File]::ReadAllText((Join-Path $svcDir 'vrt.exe'))) 'new client'
    Assert-Equal ([IO.File]::ReadAllText((Join-Path $svcDir 'sing-box.exe'))) 'new core'
    $uninstall = Get-Content -LiteralPath (Join-Path $repo 'scripts\Uninstall-VrtTunService.ps1') -Raw
    $uninstall = $uninstall.Replace("(Join-Path `$env:SystemRoot 'System32\sc.exe')", 'Invoke-FakeSc').Replace(". (Join-Path `$PSScriptRoot 'VrtInstallerCommon.ps1')", '').Replace('exit 0','return').Replace('exit 1','throw')
    $report = Join-Path $svcDir 'OfflineTest.fixture'
    Set-Content -LiteralPath $report -Value 'retained'
    & ([scriptblock]::Create($uninstall))
    Assert-Equal $script:status ''
    Assert-Equal (Test-Path -LiteralPath (Join-Path $svcDir 'vrt.exe')) $false
    Assert-Equal (Test-Path -LiteralPath $report) $true
    Invoke-Install
    Assert-Equal $script:status 'Running'
    $iss = Get-Content -LiteralPath (Join-Path $repo 'installer\VRT-Connect.iss') -Raw
    $icons = [regex]::Match($iss, '(?ms)^\[Icons\]\s*(.*?)^\[Run\]').Groups[1].Value
    $names = @([regex]::Matches($icons, '(?m)^Name: "([^"]+)"') | ForEach-Object { $_.Groups[1].Value })
    Assert-Equal $names.Count 2
    Assert-Equal @($names | Where-Object { $_ -match '\.lnk$' }).Count 0
    Assert-Equal ($iss.Contains('if CompareText(VarText(Shortcut.TargetPath), Target) = 0 then')) $true
    'PASS: SHA-256 without Get-FileHash, interactive SID, active guard, registration, failed start cleanup, locked file, upgrade rollback, reinstall and targeted uninstall.'
} finally {
    $env:ProgramW6432 = $previousRoot
    $resolved = (Get-Item -LiteralPath $tmp).FullName
    if ($resolved -eq $tmp -and (Split-Path -Leaf $resolved) -like 'vrt-installer-test-*') {
        Remove-Item -LiteralPath $resolved -Recurse -Force
    }
}
