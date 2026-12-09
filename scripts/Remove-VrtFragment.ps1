# Removes the Windows Terminal fragment profile owned by VRT Connect.
# Called by the Inno Setup uninstaller with the rights of the original user,
# so it only ever touches %LOCALAPPDATA%\Microsoft\Windows Terminal\Fragments\VRT:
# the vrt.json fragment written by the VRT launcher or setup, and the VRT
# folder itself when nothing else remains in it. Global Windows Terminal
# settings and other applications' fragments are never modified.
# Deletes nothing else and never fails: a missing fragment is not an error.
[CmdletBinding()]
param(
    [string] $FragmentDir
)

$ErrorActionPreference = 'Stop'

if (-not $FragmentDir) {
    $local = [Environment]::GetFolderPath('LocalApplicationData')
    $FragmentDir = Join-Path $local 'Microsoft\Windows Terminal\Fragments\VRT'
}

$fragment = Join-Path $FragmentDir 'vrt.json'
try {
    if (Test-Path -LiteralPath $fragment -PathType Leaf) {
        Remove-Item -LiteralPath $fragment -Force
    }
    # Fails on a non-empty directory and leaves it alone.
    Remove-Item -LiteralPath $FragmentDir -Force -ErrorAction Stop
} catch [System.IO.IOException], [System.IO.DirectoryNotFoundException], [System.Management.Automation.ItemNotFoundException] {
    # The directory still holds other fragments or is already gone: keep it.
} catch {
    throw
}
