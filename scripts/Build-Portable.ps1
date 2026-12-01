# Builds the portable ZIP from the installer payload produced by Build-Installer.ps1.
[CmdletBinding()]
param(
    [string] $PayloadDir,
    [string] $Version,
    [string] $OutputDir
)

$ErrorActionPreference = 'Stop'
$repo = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
if (-not $PayloadDir) {
    $PayloadDir = Join-Path $repo 'dist\installer-payload'
}
if (-not $OutputDir) {
    $OutputDir = Join-Path $repo 'dist\portable'
}
if (-not $Version) {
    $manifest = Get-Content -LiteralPath (Join-Path $repo 'Cargo.toml') -Raw
    if ($manifest -notmatch '(?m)^version = "([^"]+)"') {
        throw 'Could not read the workspace version from Cargo.toml.'
    }
    $Version = $Matches[1]
}

$exe = Join-Path $PayloadDir 'vrt.exe'
$payloadSums = Join-Path $PayloadDir 'SHA256SUMS.txt'
if (-not (Test-Path -LiteralPath $exe -PathType Leaf) -or
    -not (Test-Path -LiteralPath $payloadSums -PathType Leaf)) {
    throw "Installer payload is missing. Run scripts\Build-Installer.ps1 first."
}

$actual = (& $exe --version | Out-String).Trim()
if ($actual -notmatch [regex]::Escape($Version)) {
    throw "Payload version '$actual' does not match workspace version '$Version'."
}

foreach ($line in Get-Content -LiteralPath $payloadSums) {
    if (-not $line.Trim()) {
        continue
    }
    if ($line -notmatch '^([0-9a-fA-F]{64})\s+(.+)$') {
        throw "Invalid payload checksum line: $line"
    }
    $expected = $Matches[1].ToUpperInvariant()
    $relative = $Matches[2].Trim()
    $path = Join-Path $PayloadDir ($relative.Replace('/', '\'))
    if (-not (Test-Path -LiteralPath $path -PathType Leaf)) {
        throw "Missing payload file: $relative"
    }
    $hash = (Get-FileHash -LiteralPath $path -Algorithm SHA256).Hash
    if ($hash -ne $expected) {
        throw "Payload checksum mismatch: $relative"
    }
}

$tar = (Get-Command tar.exe -ErrorAction SilentlyContinue).Source
if (-not $tar) {
    throw 'tar.exe was not found. Windows 11 includes it in System32.'
}

$rootName = "vrt-$Version-windows-x64"
$stageRoot = Join-Path $OutputDir '_stage'
$stagePackage = Join-Path $stageRoot $rootName
if (Test-Path -LiteralPath $stageRoot) {
    Remove-Item -LiteralPath $stageRoot -Recurse -Force
}
$null = New-Item -ItemType Directory -Force -Path $stagePackage
Copy-Item -Path (Join-Path $PayloadDir '*') -Destination $stagePackage -Recurse -Force

$zip = Join-Path $OutputDir "$rootName.zip"
if (Test-Path -LiteralPath $zip) {
    Remove-Item -LiteralPath $zip -Force
}
$fileCount = (Get-ChildItem -LiteralPath $stagePackage -Recurse -File | Measure-Object).Count
& $tar -a -c -f $zip -C $stageRoot $rootName
if ($LASTEXITCODE -ne 0) {
    throw "tar.exe failed with exit code $LASTEXITCODE"
}
Remove-Item -LiteralPath $stageRoot -Recurse -Force

$zipHash = (Get-FileHash -LiteralPath $zip -Algorithm SHA256).Hash
'{0}  {1}' -f $zipHash, (Split-Path -Leaf $zip) |
    Set-Content -LiteralPath (Join-Path $OutputDir 'SHA256SUMS.txt') -Encoding ASCII

[pscustomobject]@{
    Portable = $zip
    SizeMB = [math]::Round((Get-Item -LiteralPath $zip).Length / 1MB, 2)
    SHA256 = $zipHash
    Files = $fileCount
} | Format-List
