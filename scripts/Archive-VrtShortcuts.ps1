# Runs as the original user after a verified installation. It preserves a
# portable launcher instead of deleting it, so the installed client remains the
# single desktop entry without losing the user's portable copy.
$ErrorActionPreference = 'Stop'
$backup = Join-Path $env:LOCALAPPDATA 'Programs\VRTConnect-backup'
$log = Join-Path $backup 'shortcut-archive.log'
$null = New-Item -ItemType Directory -Path $backup -Force
$lines = New-Object System.Collections.Generic.List[string]
function Add-Log([string] $Text) { $lines.Add(('{0} {1}' -f (Get-Date -Format 'yyyy-MM-dd HH:mm:ss'), $Text)) }

function Test-PortableTarget([string] $Target, [string] $Arguments) {
    $portableRoots = @(
        (Join-Path $env:LOCALAPPDATA 'Programs\VRTConnect\'),
        (Join-Path $env:LOCALAPPDATA 'Programs\VRTConnect-alpha2\'),
        (Join-Path $env:LOCALAPPDATA 'Programs\VRTConnect-alpha3\'),
        (Join-Path $env:LOCALAPPDATA 'Programs\vrt-connect\'),
        (Join-Path $env:LOCALAPPDATA 'Programs\vrt-connect-alpha2\'),
        (Join-Path $env:LOCALAPPDATA 'Programs\vrt-connect-alpha3\')
    )
    foreach ($root in $portableRoots) {
        if ($Target -and $Target.StartsWith($root, [StringComparison]::OrdinalIgnoreCase)) { return $true }
        if ($Arguments -and $Arguments.IndexOf($root, [StringComparison]::OrdinalIgnoreCase) -ge 0 -and
            $Arguments.IndexOf('vrt.exe', [StringComparison]::OrdinalIgnoreCase) -ge 0) { return $true }
    }
    $false
}

function Move-ToBackup([string] $Path, [string] $Name) {
    $destination = Join-Path $backup $Name
    if (Test-Path -LiteralPath $destination) {
        $destination = Join-Path $backup ('{0}-{1}.lnk' -f [IO.Path]::GetFileNameWithoutExtension($Name), (Get-Date -Format 'yyyyMMdd-HHmmss'))
    }
    Move-Item -LiteralPath $Path -Destination $destination
    Add-Log ('Archived ' + $Path + ' -> ' + $destination)
}

try {
    $desktop = [Environment]::GetFolderPath('Desktop')
    $shell = New-Object -ComObject WScript.Shell
    $link = Join-Path $desktop 'VRT Connect.lnk'
    if (Test-Path -LiteralPath $link) {
        $shortcut = $shell.CreateShortcut($link)
        if (Test-PortableTarget $shortcut.TargetPath $shortcut.Arguments) {
            Move-ToBackup $link 'VRT Connect (portable).lnk'
        } else {
            Move-ToBackup $link 'VRT Connect (duplicate).lnk'
        }
    }
    $legacy = Join-Path $desktop 'VRT Connect.lnk.lnk'
    if (Test-Path -LiteralPath $legacy) {
        Move-ToBackup $legacy 'VRT Connect (legacy).lnk'
    }
    $lines | Set-Content -LiteralPath $log -Encoding UTF8
    exit 0
} catch {
    Add-Log ('ERROR: ' + $_.Exception.Message)
    $lines | Set-Content -LiteralPath $log -Encoding UTF8
    exit 1
}
