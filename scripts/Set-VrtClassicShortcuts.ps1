#Requires -Version 5.1
[CmdletBinding(SupportsShouldProcess)]
param()

$ErrorActionPreference = 'Stop'
$programFiles = if ($env:ProgramW6432) { $env:ProgramW6432 } else { $env:ProgramFiles }
$app = Join-Path $programFiles 'VRT Connect'
$client = Join-Path $app 'vrt.exe'
$launcher = Join-Path $app 'vrt-window.exe'
$console = Join-Path $env:SystemRoot 'System32\conhost.exe'
if (!(Test-Path -LiteralPath $client -PathType Leaf) -or !(Test-Path -LiteralPath $console -PathType Leaf)) {
    throw 'The installed VRT executable or the Windows Console Host was not found.'
}

$links = @(
    (Join-Path ([Environment]::GetFolderPath('CommonDesktopDirectory')) 'VRT Connect.lnk'),
    (Join-Path ([Environment]::GetFolderPath('CommonPrograms')) 'VRT Connect\VRT Connect.lnk')
)
$shell = New-Object -ComObject WScript.Shell
$argsForConsole = '"{0}"' -f $client
foreach ($path in $links) {
    if (!(Test-Path -LiteralPath $path -PathType Leaf)) { continue }
    $shortcut = $shell.CreateShortcut($path)
    if ($shortcut.TargetPath -eq $console -and $shortcut.Arguments -eq $argsForConsole) {
        Write-Output "Already uses ConHost: $path"
        continue
    }
    if ($shortcut.TargetPath -ne $launcher -or $shortcut.Arguments -notin @('', '--conhost')) {
        Write-Warning "Skipped shortcut with an unexpected target or arguments: $path"
        continue
    }
    if ($PSCmdlet.ShouldProcess($path, 'Set VRT Connect shortcut to launch through ConHost')) {
        $shortcut.TargetPath = $console
        $shortcut.Arguments = $argsForConsole
        try {
            $shortcut.Save()
        } catch {
            throw "Cannot save '$path'. Run this script in PowerShell as administrator. $($_.Exception.Message)"
        }
        Write-Output "Updated: $path"
    }
}
