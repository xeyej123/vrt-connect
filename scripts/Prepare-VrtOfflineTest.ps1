#Requires -Version 7.4
[CmdletBinding()]
param(
    [string] $VsDevCmd = (Join-Path $env:USERPROFILE 'OpenOpto-2A\tools\BuildTools\Common7\Tools\VsDevCmd.bat')
)

$ErrorActionPreference = 'Stop'
$repo = Split-Path -Parent $PSScriptRoot
Push-Location -LiteralPath $repo
try {
    $arguments = 'cargo test --offline -p vrt-cli --test wintun --no-run --message-format=json'
    if ($env:VSCMD_VER) {
        $output = & cargo.exe test --offline -p vrt-cli --test wintun --no-run --message-format=json
    } else {
        $buildEnvironment = (Get-Item -LiteralPath $VsDevCmd).FullName
        if ($buildEnvironment -match '[%"&|<>^!]') { throw 'Unsupported character in the VS environment path.' }
        $command = '""{0}" -arch=x64 -no_logo && {1}"' -f $buildEnvironment, $arguments
        $output = & cmd.exe /d /s /c $command
    }
    if ($LASTEXITCODE -ne 0) { throw 'Could not compile the Wintun test executable.' }
    $artifact = $output | Where-Object { $_.StartsWith('{') } | ConvertFrom-Json |
        Where-Object { $_.reason -eq 'compiler-artifact' -and $_.target.name -eq 'wintun' -and $_.executable } |
        Select-Object -Last 1 -ExpandProperty executable
    if (!$artifact) { throw 'Cargo did not report the Wintun test executable.' }
    $directory = Join-Path $repo 'target\vrt-offline'
    New-Item -ItemType Directory -Path $directory -Force | Out-Null
    $destination = Join-Path $directory 'wintun.exe'
    Copy-Item -LiteralPath $artifact -Destination $destination -Force
    Get-FileHash -LiteralPath $destination
} finally {
    Pop-Location
}
