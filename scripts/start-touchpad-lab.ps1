#Requires -Version 7.0
param([switch]$RebuildEngine, [switch]$OpenScreen, [switch]$BuildOnly, [switch]$Simulate)
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot -Parent
$output = Join-Path $root 'target/touchpad-lab'
$exe = Join-Path $output 'bin/TouchpadLab.exe'
$lite = Join-Path $root '../../../LiteCUA'
$engine = Join-Path $lite 'dist/LiteCUA.exe'
if (Get-Process -Name TouchpadLab -ErrorAction SilentlyContinue) {
    throw '请先退出正在运行的双屏输入测试。'
}
if ($RebuildEngine -or !(Test-Path -LiteralPath $engine)) {
    & "$lite/scripts/build.ps1"
    if ($LASTEXITCODE) { throw 'LiteCUA 构建失败。' }
}
dotnet build "$root/experiments/touchpad-lab/TouchpadLab.csproj" --configuration Release --artifacts-path "$output/build" --output "$output/bin"
if ($LASTEXITCODE) { throw '测试面板构建失败。' }
Copy-Item -LiteralPath $engine -Destination "$output/bin/LiteCUA.exe" -Force
if ($BuildOnly) { return }
if ($Simulate) {
    $test = Start-Process -FilePath $exe -ArgumentList '--simulate' -WindowStyle Normal -PassThru
    $test.WaitForExit()
    if ($test.ExitCode) { throw "模拟滑动未完成，详见 $output/runs" }
} elseif ($OpenScreen) {
    Start-Process -FilePath $exe -ArgumentList '--open' -WindowStyle Normal
} else {
    Start-Process -FilePath $exe -WindowStyle Normal
}
