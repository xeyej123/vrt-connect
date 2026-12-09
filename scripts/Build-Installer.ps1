# Requires Windows 11 x64, Rust MSVC toolchain and Inno Setup 6.7+.
[CmdletBinding()]
param(
    [string] $CargoTarget,
    [string] $WintunDll,
    [string] $WintunSha256 = 'E5DA8447DC2C320EDC0FC52FA01885C103DE8C118481F683643CACC3220DAFCE',
    [string] $Iscc,
    [string] $DistDir,
    [switch] $SkipBuild
)

$ErrorActionPreference = 'Stop'
$repo = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
$dist = if ($DistDir) {
    if ([IO.Path]::IsPathRooted($DistDir)) { $DistDir } else { Join-Path $repo $DistDir }
} else {
    Join-Path $repo 'dist'
}
$payload = Join-Path $dist 'installer-payload'
$installerOut = Join-Path $dist 'installer'
if (-not $CargoTarget) {
    $CargoTarget = Join-Path $repo 'target\installer'
}

function Assert-Hash([string] $Path, [string] $Expected) {
    $actual = (Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash
    if ($actual -ne $Expected.ToUpperInvariant()) {
        throw "SHA-256 mismatch for $Path`n expected $($Expected.ToUpperInvariant())`n actual   $actual"
    }
}

if (-not $SkipBuild) {
    $cargo = (Get-Command cargo -ErrorAction SilentlyContinue).Source
    if (-not $cargo) {
        $cargo = Join-Path $env:USERPROFILE '.cargo\bin\cargo.exe'
    }
    if (-not (Test-Path -LiteralPath $cargo)) {
        throw 'cargo.exe was not found. Install the Rust MSVC toolchain.'
    }
    $env:CARGO_TARGET_DIR = $CargoTarget
    $remap = "--remap-path-prefix=$env:USERPROFILE=/build"
    if ($env:RUSTFLAGS) {
        $env:RUSTFLAGS = "$remap $env:RUSTFLAGS"
    } else {
        $env:RUSTFLAGS = $remap
    }
    & $cargo build --release -p vrt-cli
    if ($LASTEXITCODE -ne 0) {
        throw "cargo build failed with exit code $LASTEXITCODE"
    }
}

$exe = Join-Path $CargoTarget 'release\vrt.exe'
if (-not (Test-Path -LiteralPath $exe -PathType Leaf)) {
    throw "Release binary not found: $exe"
}

if (-not $Iscc) {
    $candidates = @((Join-Path $env:LOCALAPPDATA 'Programs\Inno Setup 6\ISCC.exe'))
    if (${env:ProgramFiles(x86)}) {
        $candidates += (Join-Path ${env:ProgramFiles(x86)} 'Inno Setup 6\ISCC.exe')
    }
    if ($env:ProgramFiles) {
        $candidates += (Join-Path $env:ProgramFiles 'Inno Setup 6\ISCC.exe')
    }
    $Iscc = $candidates | Where-Object { $_ -and (Test-Path -LiteralPath $_ -PathType Leaf) } | Select-Object -First 1
}
if (-not $Iscc -or -not (Test-Path -LiteralPath $Iscc -PathType Leaf)) {
    throw 'ISCC.exe was not found. Install Inno Setup 6.7 or pass -Iscc.'
}

if (-not $WintunDll) {
    $localWintun = Join-Path $repo 'cores\wintun\0.14.1\wintun.dll'
    if (Test-Path -LiteralPath $localWintun -PathType Leaf) {
        $WintunDll = $localWintun
    } else {
        $cache = Join-Path $dist 'cache'
        $zip = Join-Path $cache 'wintun-0.14.1.zip'
        $extract = Join-Path $cache 'wintun-0.14.1'
        New-Item -ItemType Directory -Force -Path $cache | Out-Null
        if (-not (Test-Path -LiteralPath $zip)) {
            Invoke-WebRequest -Uri 'https://www.wintun.net/builds/wintun-0.14.1.zip' -OutFile $zip -UseBasicParsing
        }
        if (Test-Path -LiteralPath $extract) {
            Remove-Item -LiteralPath $extract -Recurse -Force
        }
        Expand-Archive -LiteralPath $zip -DestinationPath $extract
        $WintunDll = Join-Path $extract 'wintun\bin\amd64\wintun.dll'
    }
}
Assert-Hash $WintunDll $WintunSha256

$null = New-Item -ItemType Directory -Force -Path $dist
if (Test-Path -LiteralPath $payload) {
    Remove-Item -LiteralPath $payload -Recurse -Force
}
$null = New-Item -ItemType Directory -Force -Path $payload
$copy = {
    param([string[]] $Sources, [string] $Destination)
    $null = New-Item -ItemType Directory -Force -Path $Destination
    foreach ($source in $Sources) {
        Copy-Item -Path $source -Destination $Destination -Recurse -Force
    }
}

& $copy @($exe, (Join-Path $CargoTarget 'release\vrt-window.exe')) $payload
& $copy @((Join-Path $repo 'cores\sing-box\1.14.5\sing-box.exe')) (Join-Path $payload 'cores\sing-box\1.14.5')
$null = New-Item -ItemType Directory -Force -Path (Join-Path $payload 'cores\xray\26.11.9')
& $copy @(
    (Join-Path $repo 'cores\xray\26.11.9\xray.exe'),
    (Join-Path $repo 'cores\xray\26.11.9\geoip.dat'),
    (Join-Path $repo 'cores\xray\26.11.9\geosite.dat'),
    (Join-Path $repo 'cores\xray\26.11.9\geoip.dat.sha256sum'),
    (Join-Path $repo 'cores\xray\26.11.9\geosite.dat.sha256sum')
) (Join-Path $payload 'cores\xray\26.11.9')
& $copy @($WintunDll) (Join-Path $payload 'wintun')
& $copy @((Join-Path $repo 'assets\vrt.ico'), (Join-Path $repo 'assets\vrt-logo.png')) (Join-Path $payload 'assets')
& $copy @((Join-Path $repo 'assets\ascii\vrt.txt')) (Join-Path $payload 'assets\ascii')
& $copy @(
    (Join-Path $repo 'scripts\Install-VrtTunService.ps1'),
    (Join-Path $repo 'scripts\Install-VrtFromSetup.ps1'),
    (Join-Path $repo 'scripts\VrtInstallerCommon.ps1'),
    (Join-Path $repo 'scripts\Uninstall-VrtTunService.ps1'),
    (Join-Path $repo 'scripts\Archive-VrtShortcuts.ps1'),
    (Join-Path $repo 'scripts\Remove-VrtFragment.ps1')
) (Join-Path $payload 'scripts')
& $copy @(
    (Join-Path $repo 'README.md'),
    (Join-Path $repo 'README.en.md'),
    (Join-Path $repo 'CHANGELOG.md'),
    (Join-Path $repo 'SECURITY.md'),
    (Join-Path $repo 'THIRD-PARTY-NOTICES.md'),
    (Join-Path $repo 'AGENTS.md'),
    (Join-Path $repo 'LICENSE')
) $payload
& $copy @((Join-Path $repo 'docs\*')) (Join-Path $payload 'docs')
& $copy @((Join-Path $repo 'licenses\*')) (Join-Path $payload 'licenses')

Assert-Hash (Join-Path $payload 'cores\sing-box\1.14.5\sing-box.exe') 'EDFF63565F767B921C5A07497A5793A9ED39F3837AEF0DB63F79EAED66AC32A4'
Assert-Hash (Join-Path $payload 'cores\xray\26.11.9\xray.exe') '1CA7A2CF61BA2C5D20B21A80D405B57933939751081CB289F07BD8DDF7CC3185'
Assert-Hash (Join-Path $payload 'wintun\wintun.dll') $WintunSha256

$definition = Get-Content -LiteralPath (Join-Path $repo 'installer\VRT-Connect.iss') -Raw
if ($definition -notmatch '(?m)^#define AppVersion "([^"]+)"\r?$') {
    throw 'Could not read AppVersion from the installer source.'
}
$expectedVersion = $Matches[1]
$version = (& $exe --version | Out-String).Trim()
$productVersion = (Get-Item -LiteralPath $exe).VersionInfo.ProductVersion
if ($version -ne "vrt $expectedVersion" -or $productVersion -ne $expectedVersion) {
    throw "Client and setup versions differ: setup '$expectedVersion', CLI '$version', PE ProductVersion '$productVersion'."
}
$exeBytes = [IO.File]::ReadAllBytes($exe)
$exeText = [Text.Encoding]::ASCII.GetString($exeBytes)
$exeWide = [Text.Encoding]::Unicode.GetString($exeBytes)
if ($exeText.Contains($env:USERPROFILE) -or $exeWide.Contains($env:USERPROFILE)) {
    throw 'The release binary contains the local user profile path.'
}
Add-Type -AssemblyName System.Drawing
$icon = [System.Drawing.Icon]::ExtractAssociatedIcon($exe)
if (-not $icon) {
    throw 'vrt.exe has no associated application icon.'
}
$icon.Dispose()

$rows = Get-ChildItem -LiteralPath $payload -Recurse -File |
    Where-Object { $_.Name -ne 'SHA256SUMS.txt' } |
    ForEach-Object {
        $relative = $_.FullName.Substring($payload.Length + 1).Replace('\', '/')
        '{0}  {1}' -f (Get-FileHash -LiteralPath $_.FullName -Algorithm SHA256).Hash.ToLowerInvariant(), $relative
    } |
    Sort-Object
$rows | Set-Content -LiteralPath (Join-Path $payload 'SHA256SUMS.txt') -Encoding ASCII

New-Item -ItemType Directory -Force -Path $installerOut | Out-Null
$isccArgs = @((Join-Path $repo 'installer\VRT-Connect.iss'))
if ($DistDir) {
    $isccArgs += "/DPayloadDir=$payload"
    $isccArgs += "/DOutputDir=$installerOut"
}
& $Iscc @isccArgs
if ($LASTEXITCODE -ne 0) {
    throw "Inno Setup compilation failed with exit code $LASTEXITCODE"
}

$setup = Join-Path $installerOut 'VRT-Connect-Setup-x64.exe'
if (-not (Test-Path -LiteralPath $setup -PathType Leaf)) {
    throw "Installer was not produced: $setup"
}
$setupHash = (Get-FileHash -LiteralPath $setup -Algorithm SHA256).Hash
'{0}  {1}' -f $setupHash, (Split-Path -Leaf $setup) |
    Set-Content -LiteralPath (Join-Path $installerOut 'SHA256SUMS.txt') -Encoding ASCII

[pscustomobject]@{
    Installer = $setup
    SizeMB = [math]::Round((Get-Item -LiteralPath $setup).Length / 1MB, 2)
    SHA256 = $setupHash
    Payload = $payload
    PayloadFiles = (Get-ChildItem -LiteralPath $payload -Recurse -File | Measure-Object).Count
} | Format-List
