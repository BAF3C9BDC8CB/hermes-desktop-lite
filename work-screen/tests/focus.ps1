# Interactive opt-in: run.ps1 -Virtual -Focus. Use a normal drawing window
# and a separate primary window to detect even momentary losses of focus.
# -Pointer also samples the locator. Leave the mouse still on the primary.
function Start-ProbeWindow([string]$name, [string]$options) {
    $folder=(New-Item -ItemType Directory -Path (Join-Path $work.FullName $name)).FullName
    $proc=Start-Process -FilePath $fixturePath -ArgumentList ('"'+$folder+'" --activatable '+$options) -WindowStyle Hidden -PassThru
    for($i=0;$i -lt 80 -and !(Test-Path "$folder\state.json");$i++){Start-Sleep -Milliseconds 100}
    $state=Get-Content "$folder\state.json" -Raw | ConvertFrom-Json
    Assert-Condition ($proc.Id -eq $state.pid) "$name test process"
    $state
}
$canvasDir=Join-Path $work.FullName 'canvas'
$deskDir=Join-Path $work.FullName 'desk'
try {
    $canvas=Start-ProbeWindow canvas ''
    $deskArgs=if($Pointer){'--primary --under-pointer'}else{'--primary'}
    $desk=Start-ProbeWindow desk $deskArgs
    $fit=Run-Tool move --pid $canvas.pid --window $canvas.window --display virtual --fit
    $area=$screen.working_area
    Assert-Condition ($fit.target.bounds.width -eq $area.width -and $fit.target.bounds.height -eq $area.height -and !$fit.target.foreground) 'fit fills the work area without activating the canvas'
    # Windows can deny foreground activation to a test launched in the background.
    for ($i=0;$i -lt 85;$i++) {
        $front=(Run-Tool windows --app LiteControlFixture).windows | Where-Object foreground
        if ($front.window -eq $desk.window) { break }
        if ($i -eq 1) { Write-Host "Click the blank green area of primary probe $($desk.window), then hold the mouse still." }
        Start-Sleep -Milliseconds 350
    }
    Assert-Condition ($front.window -eq $desk.window) 'primary probe has focus before drawing'
    $desk=Get-Content "$deskDir\state.json" -Raw | ConvertFrom-Json
    $probe=Run-Tool observe --window $canvas.window
    if ($Pointer) {
        $motion='M 52 175 '+('Q 170 225 365 152 L 52 175 '*3)
        $pen=Start-Process -FilePath $tool -WindowStyle Hidden -RedirectStandardOutput "$canvasDir\stroke.log" -PassThru -ArgumentList @('drag','--via','pen','--session',$session,'--window',$canvas.window,'--revision',$probe.revision,'--path',('"'+$motion+'"'))
        for($i=0;$i -lt 100 -and !$pen.HasExited;$i++){
            if((Get-Content "$canvasDir\state.json" -Raw | ConvertFrom-Json).moves -gt 2){break}
            Start-Sleep -Milliseconds 50
        }
        Set-Content "$deskDir\sample-pointer" test
        try {
            Start-Sleep -Milliseconds 950
            $midStroke=Get-Content "$deskDir\state.json" -Raw | ConvertFrom-Json
            $inkState=Get-Content "$canvasDir\state.json" -Raw | ConvertFrom-Json
            Assert-Condition ($inkState.downs -eq 1 -and $inkState.ups -eq 0 -and !$inkState.penDown) 'sampling during an isolated drag'
            Assert-Condition ($midStroke.pointerSamples -ge 4 -and $midStroke.pointerVisible -eq $midStroke.pointerSamples) 'composited mouse locator is visible throughout contact'
        } finally {
            Remove-Item -LiteralPath "$deskDir\sample-pointer"
        }
        Assert-Condition ($pen.WaitForExit(15000) -and $pen.ExitCode -eq 0) 'pen contact released'
    } else {
        $null=Run-Tool drag --window $canvas.window --via pen --revision $probe.revision --path 'M 52 175 Q 170 225 297 152'
    }
    $probe=Run-Tool observe --window $canvas.window
    $null=Run-Tool click --window $canvas.window --via pen --revision $probe.revision --x 145 --y 154
    $front=(Run-Tool windows --app LiteControlFixture).windows | Where-Object foreground
    $mainState=Get-Content "$deskDir\state.json" -Raw | ConvertFrom-Json
    $canvasState=Get-Content "$canvasDir\state.json" -Raw | ConvertFrom-Json
    Assert-Condition ($front.window -eq $desk.window -and $mainState.deactivations -eq $desk.deactivations) 'primary keeps focus during contact and release'
    Assert-Condition (!$canvas.noActivate -and !$canvasState.noActivate -and $canvasState.downs -eq 2 -and $canvasState.ups -eq 2 -and $canvasState.moves -gt 0 -and !$canvasState.penDown) 'ordinary window receives isolated gestures and keeps its activation style'
    $null=Run-Tool release --window $canvas.window
    $restored=Get-Content "$canvasDir\state.json" -Raw | ConvertFrom-Json
    Assert-Condition ($restored.width -eq $canvas.width -and $restored.height -eq $canvas.height) 'fit restores original size'
} finally {
    foreach($folder in $deskDir,$canvasDir){
        if(Test-Path $folder){Set-Content "$folder\close" done}
    }
}
