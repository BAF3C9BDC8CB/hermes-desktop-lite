param([string]$DriverArchive)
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
dotnet publish $project -c Release -o $dest --self-contained false -p:NuGetAudit=false -p:DebugType=None -p:ContinuousIntegrationBuild=true
if ($LASTEXITCODE) { throw 'Failed to build work screen' }
Copy-Item -LiteralPath $DriverArchive -Destination (Join-Path $dest $driverName) -Force
Copy-Item -LiteralPath (Join-Path $root 'work-screen\VirtualDrivers-LICENSE.txt') -Destination $dest -Force
Add-Type -AssemblyName System.IO.Compression.FileSystem
$files = 'lite-control.exe','lite-control.dll','lite-control.runtimeconfig.json','lite-control.deps.json',$driverName,'VirtualDrivers-LICENSE.txt'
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
