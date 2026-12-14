param(
    [Parameter(Mandatory)][string]$SourceDirectory,
    [Parameter(Mandatory)][string]$OutputDirectory
)
$ErrorActionPreference = 'Stop'
$source = (Resolve-Path -LiteralPath $SourceDirectory).Path
$outputDir = [IO.Path]::GetFullPath($OutputDirectory)
$pin = 'ca6a6434ea8469ce08417bf1f639240d7a30352b'
if ((git -C $source rev-parse HEAD) -ne $pin) { throw "Expected Cua Driver 0.52.0 at $pin" }
$strokePatch = Join-Path $PSScriptRoot 'cua-stroke.patch'
git -C $source apply --reverse --check --quiet $strokePatch
$patches = @()
if ($LASTEXITCODE -ne 0) {
    $patches = @('cua-shared-pointer.patch', 'cua-windows-drag.patch', 'cua-stroke.patch')
}
foreach ($name in ($patches + 'cua-double-click.patch')) {
    $patch = Join-Path $PSScriptRoot $name
    git -C $source apply --reverse --check --quiet $patch
    if ($LASTEXITCODE -ne 0) {
        git -C $source apply $patch
        if ($LASTEXITCODE -ne 0) { throw "Could not apply $name" }
    }
}
$workspace = Join-Path $source 'libs/cua-driver/rust'
Push-Location $workspace
try {
    cargo build --release --locked --target-dir target -p cua-driver --bin cua-driver --config 'profile.release.lto=false' --config 'profile.release.codegen-units=16'
    if ($LASTEXITCODE -ne 0) { throw 'Cua Driver build failed' }
    New-Item -ItemType Directory -Force -Path $outputDir | Out-Null
    Copy-Item -LiteralPath 'target/release/cua-driver.exe','THIRD_PARTY_NOTICES.md' -Destination $outputDir
    Copy-Item -LiteralPath (Join-Path $source 'LICENSE.md') -Destination $outputDir
} finally {
    Pop-Location
}
