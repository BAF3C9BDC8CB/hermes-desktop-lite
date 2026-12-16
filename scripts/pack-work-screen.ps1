#Requires -Version 7.0
param([string]$LiteCUA, [string]$DriverArchive, [string]$Windows10Archive, [string]$LiteDisplaySdk)
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent
if (!$LiteCUA) { $LiteCUA = Join-Path $root '..\..\..\LiteCUA' }
$source = (Resolve-Path -LiteralPath $LiteCUA).Path
$dest = Join-Path $root 'target/work-screen/bin'
$bundle = Join-Path $root 'assets/device/work-screen-x64.zip'
if ($LiteDisplaySdk) {
    $dest = Join-Path $root 'target/litedisplay/bin'
    $bundle = Join-Path $root 'target/litedisplay/work-screen-x64.zip'
}
& "$source/scripts/build-engine.ps1" -Output $bundle -Destination $dest -DriverArchive $DriverArchive -Windows10Archive $Windows10Archive -LiteDisplaySdk $LiteDisplaySdk
