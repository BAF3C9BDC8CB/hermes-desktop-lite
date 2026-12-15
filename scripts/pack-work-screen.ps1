param([string]$DriverArchive, [string]$Windows10Archive)
$ErrorActionPreference = 'Stop'
$env:DOTNET_CLI_TELEMETRY_OPTOUT = '1'
$env:DOTNET_GENERATE_ASPNET_CERTIFICATE = 'false'
$root = Split-Path $PSScriptRoot -Parent
$project = Join-Path $root 'work-screen\LiteControl.csproj'
$dest = Join-Path $root 'target\work-screen\bin'
$bundle = Join-Path $root 'assets\device\work-screen-x64.zip'
$driverName = 'VirtualDisplayDriver-x64.Driver.Only.zip'
if (!$DriverArchive) {
    $DriverArchive = Join-Path $root "target\work-screen\$driverName"
    if (!(Test-Path -LiteralPath $DriverArchive)) {
        New-Item -ItemType Directory -Force -Path (Split-Path $DriverArchive -Parent) | Out-Null
        Invoke-WebRequest -Uri "https://github.com/VirtualDrivers/Virtual-Display-Driver/releases/download/26.12.3/$driverName" -OutFile $DriverArchive
    }
}
if ((Get-FileHash -LiteralPath $DriverArchive).Hash -ne '9238068C6288E05445381E7BFB111D71E1A554D44F5F9293D5156D181C83C066') {
    throw 'Unexpected VirtualDrivers package'
}
$win10Name = 'Signed-Driver-v24.12.24-x64.zip'
if (!$Windows10Archive) {
    $Windows10Archive = Join-Path $root "target\work-screen\$win10Name"
    if (!(Test-Path -LiteralPath $Windows10Archive)) {
        New-Item -ItemType Directory -Force -Path (Split-Path $Windows10Archive -Parent) | Out-Null
        Invoke-WebRequest -Uri "https://github.com/VirtualDrivers/Virtual-Display-Driver/releases/download/24.12.24/$win10Name" -OutFile $Windows10Archive
    }
}
if ((Get-FileHash -LiteralPath $Windows10Archive).Hash -ne 'F93E7CE3D640C83C419B1B72D2C83B2D8E34D83E8B7BA11F3328A40D2DA82FA4') {
    throw 'Unexpected Windows 10 VirtualDrivers package'
}
dotnet publish $project -r win-x64 -c Release -o $dest --self-contained true -p:PublishSingleFile=true -p:IncludeNativeLibrariesForSelfExtract=true -p:EnableCompressionInSingleFile=true -p:NuGetAudit=false -p:DebugType=None -p:ContinuousIntegrationBuild=true
if ($LASTEXITCODE) { throw 'Failed to build work screen' }
Copy-Item -LiteralPath $DriverArchive -Destination (Join-Path $dest $driverName) -Force
Copy-Item -LiteralPath $Windows10Archive -Destination (Join-Path $dest $win10Name) -Force
Copy-Item -LiteralPath (Join-Path $root 'work-screen\VirtualDrivers-LICENSE.txt') -Destination $dest -Force
Add-Type -AssemblyName System.IO.Compression.FileSystem
$files = @('lite-control.exe',$driverName,$win10Name,'VirtualDrivers-LICENSE.txt')
$assets=Get-Content -Raw (Join-Path $root 'work-screen/obj/project.assets.json') | ConvertFrom-Json
$deps=$assets.project.frameworks.PSObject.Properties.Value.downloadDependencies
foreach ($pack in 'Microsoft.NETCore.App.Runtime.win-x64','Microsoft.WindowsDesktop.App.Runtime.win-x64') {
    $version=($deps | Where-Object name -eq $pack | Select-Object -First 1).version.Trim('[',']').Split(',')[0]
    $dir=Join-Path $assets.project.restore.packagesPath "$($pack.ToLowerInvariant())/$version"
    Get-ChildItem $dir -File | Where-Object Name -Match '^LICENSE|^THIRD-PARTY-NOTICES' | ForEach-Object {
        $name="$pack-$($_.Name).txt"
        Copy-Item -LiteralPath $_.FullName -Destination (Join-Path $dest $name) -Force
        $files += $name
    }
}
$temporary = "$bundle.$([guid]::NewGuid().ToString('N')).zip"
$out = [IO.Compression.ZipFile]::Open($temporary, [IO.Compression.ZipArchiveMode]::Create)
try {
    foreach ($file in $files) {
        $entry=$out.CreateEntry($file)
        $entry.LastWriteTime=[DateTimeOffset]::new(2026,1,1,0,0,0,[TimeSpan]::Zero)
        $stream=$entry.Open()
        try { $stream.Write([IO.File]::ReadAllBytes((Join-Path $dest $file))) } finally { $stream.Dispose() }
    }
} finally { $out.Dispose() }
Move-Item -LiteralPath $temporary -Destination $bundle -Force
Get-FileHash -LiteralPath $bundle
