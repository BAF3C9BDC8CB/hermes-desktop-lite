param([switch]$Virtual,[switch]$Focus,[switch]$Pointer,[string]$Bin=(Join-Path $PSScriptRoot '..\..\target\work-screen\bin\lite-control.exe'))
if ($Pointer) { $Focus=$true }
$ErrorActionPreference='Stop'
$env:DOTNET_CLI_TELEMETRY_OPTOUT='1'
$OutputEncoding=[Text.UTF8Encoding]::new($false)
$tool=(Resolve-Path -LiteralPath $Bin).Path
$assets=Join-Path $PSScriptRoot '..\..\assets\device'
if (!(Test-Path -LiteralPath (Join-Path (Split-Path $tool -Parent) 'cua-driver.exe'))) {
    $zip=[IO.Compression.ZipFile]::OpenRead((Resolve-Path (Join-Path $assets 'windows-x64.zip')).Path)
    try { [IO.Compression.ZipFileExtensions]::ExtractToFile($zip.GetEntry('cua-driver.exe'),(Join-Path (Split-Path $tool -Parent) 'cua-driver.exe')) } finally {$zip.Dispose()}
}
$session='test-'+[Guid]::NewGuid().ToString('N')
$work=New-Item -ItemType Directory -Path (Join-Path $PSScriptRoot "..\out\$session")
$results=[Collections.Generic.List[string]]::new()
function Assert-Condition($ok,[string]$name){
    if(!$ok){ throw "FAIL $name" }
    Write-Output "PASS $name" | Out-Host
    $results.Add($name)
}
function Run-Tool {
    $out=& $tool @args '--session' $session
    if($LASTEXITCODE){throw "$($args[0]) failed: $out"}
    $out|ConvertFrom-Json
}
function Check-Error([string]$want){
    $out=& $tool @args '--session' $session
    $code=($out|ConvertFrom-Json).code
    if($LASTEXITCODE -eq 0 -or $code -ne $want){throw "Expected $want, got $out"}
    Assert-Condition $true "reject $want"
}
function Read-Fixture {Get-Content -LiteralPath (Join-Path $work.FullName 'state.json') -Raw -Encoding utf8 | ConvertFrom-Json}
$fixtureProject=Join-Path $PSScriptRoot 'Fixture\Fixture.csproj'
dotnet build $fixtureProject -c Release -p:NuGetAudit=false --nologo | Out-Host
if($LASTEXITCODE){throw 'Fixture build failed'}
$fixturePath=(Resolve-Path -LiteralPath (Join-Path $PSScriptRoot 'Fixture\bin\Release\net8.0-windows\LiteControlFixture.exe')).Path
if($Focus){
    # Isolate foreground ownership from the placement and activation tests.
    $Virtual=$true
    $screen=(Run-Tool start --virtual).displays | Where-Object owned_virtual
    try { . (Join-Path $PSScriptRoot 'focus.ps1') }
    finally { $null=Run-Tool stop }
    Start-Sleep -Milliseconds 500
}
$app=Start-Process -FilePath $fixturePath -ArgumentList ('"'+$work.FullName+'"') -WindowStyle Hidden -PassThru
$started=$false
try {
    for($i=0;$i -lt 60 -and !(Test-Path (Join-Path $work.FullName 'state.json'));$i++){ Start-Sleep -Milliseconds 125 }
    $initial=Read-Fixture
    $h=[string]$initial.window
    Assert-Condition ($initial.pid -eq $app.Id) 'fixture PID'
    $null=Run-Tool start
    $started=$true
    $other= & $tool status --session "other-$session" | ConvertFrom-Json
    Assert-Condition ($other.code -eq 'workspace_busy') 'separate sessions'
    $windows=Run-Tool windows --app LiteControlFixture
    Assert-Condition ($windows.windows.window -contains $initial.window) 'discover window'
    Check-Error invalid_target attach --pid 1 --window $h
    Check-Error invalid_target move --window $h --pid $initial.pid --display primary --fit
    Check-Error virtual_unavailable capture --display virtual --output (Join-Path $work.FullName 'bad.png')
    if ($Virtual){
        $init=Run-Tool start --virtual
        $screen=$init.displays | Where-Object owned_virtual
        Assert-Condition ($null -ne $screen -and !$screen.primary) 'owned secondary display'
        $dst='virtual'
    }else{
        $dst='primary'
    }
    $moved=Run-Tool move --window $h --pid $initial.pid --display $dst
    Assert-Condition ($moved.target.managed -and !$moved.paused) 'move without activation'
    if($Virtual) {
        Assert-Condition ($moved.target.display -eq $screen.id) 'display binding'
        # The very first display capture must show the test window.
        Add-Type -AssemblyName System.Drawing
        $shot=Run-Tool capture --display virtual --output (Join-Path $work.FullName 'virtual.png')
        $client=$shot.windows[0].client
        $image=[Drawing.Bitmap]::FromFile($shot.path)
        try{
            $pixel=$image.GetPixel(($client.x+45),($client.y+175))
            Assert-Condition ($pixel.ToArgb() -eq [Drawing.Color]::LightSeaGreen.ToArgb()) 'first frame contains the fixture'
        }finally{$image.Dispose()}
        Assert-Condition ($shot.width -eq $screen.bounds.width -and $shot.height -eq $screen.bounds.height) 'capture only work display'
    }
    $png=Join-Path $work.FullName 'window.png'
    $obs=Run-Tool capture --window $h --output $png
    Add-Type -AssemblyName System.Drawing
    $bitmap=[Drawing.Bitmap]::FromFile($png)
    try{
        $pixel=$bitmap.GetPixel(45,175)
        Assert-Condition ($bitmap.Width -eq $obs.width -and $pixel.G -gt $pixel.R) 'window pixel oracle'
    }finally{$bitmap.Dispose()}
    Check-Error invalid_output capture --window $h --output $png
    $obs=Run-Tool observe --window $h
    $cursorResult=Run-Tool cursor --window $h --revision $obs.revision --x 90 --y 185
    Assert-Condition ($cursorResult.screen_x -eq ($obs.target.client.x+90)) 'independent Cua pointer'
    $null=Run-Tool scroll --window $h --revision $obs.revision --x 107 --y 189 --steps -2
    $state=Read-Fixture
    Assert-Condition ($state.wheel -eq -2 -and $state.lastX -eq ($obs.target.client.x+107) -and $state.lastY -eq ($obs.target.client.y+189)) 'physical wheel coordinates'
    Check-Error stale_observation scroll --window $h --revision $obs.revision --x 107 --y 189 --steps -2
    $o=Run-Tool observe --window $h
    Check-Error outside_window click --window $h --revision $o.revision --x 99999 --y 0
    $null=Run-Tool click --window $h --revision $o.revision --x 103 --y 156
    $state=Read-Fixture
    Assert-Condition ($state.downs -eq 1 -and $state.ups -eq 1 -and $state.lastX -eq 103) 'single paired click'
    $o=Run-Tool observe --window $h
    Check-Error invalid_path drag --window $h --revision $o.revision --path 'M10 12 L40 20 M100 20'
    $null=Run-Tool drag --window $h --revision $o.revision --path 'M 45 160 C 100 240 180 115 205 191'
    $state=Read-Fixture
    Assert-Condition ($state.downs -eq 2 -and $state.ups -eq 2 -and $state.moves -gt 10 -and $state.maxY -gt 180 -and $state.lastX -eq 205) 'continuous background SVG stroke'
    $o=Run-Tool observe --window $h
    $message="note 123"
    $payload=@{command='type';window=$h;session=$session;revision=$o.revision;via='message';text=$message}|ConvertTo-Json -Compress
    $out=$payload | & $tool request | ConvertFrom-Json
    Assert-Condition ($out.effect -eq 'unverified' -and (Read-Fixture).posted -eq $message) 'window message input and JSON stdin'
    $inspectPath=Join-Path $work.FullName 'controls.png'
    $o=Run-Tool inspect --window $h --labels --output $inspectPath
    Assert-Condition ($o.revision -and $o.fields -and (Test-Path -LiteralPath $inspectPath)) 'shared image and control revision'
    $field=$o.fields|Where-Object role -eq edit|Select-Object -First 1
    Assert-Condition ($null -ne $field) 'UIA edit discovery'
    $changedPath=Join-Path $work.FullName 'changed.png'
    $put=Run-Tool type --window $h --field $field.field --revision $o.revision --text '中文输入' --after changed --crop --output $changedPath
    Assert-Condition ($put.wait.matched -and $put.revision -ne $o.revision -and (Test-Path -LiteralPath $changedPath)) 'verified action and fresh image'
    $region=[Drawing.Bitmap]::FromFile($changedPath)
    try {
        Assert-Condition ($region.Width -eq $put.image_region.width -and $region.Height -eq $put.image_region.height) 'changed image geometry'
    } finally { $region.Dispose() }
    $state=Read-Fixture
    Write-Output ($put | ConvertTo-Json -Compress -Depth 8)
    Assert-Condition ($put.effect -eq 'verified' -and $state.edit -ceq '中文输入' -and $state.changes -ge 1) 'UIA draft verified by application'
    $o=Run-Tool inspect --window $h
    $read=Run-Tool read --window $h --field $field.field --revision $o.revision
    Assert-Condition ($read.text -ceq $state.edit -and $read.revision -eq $o.revision) 'targeted control read keeps the inspect revision'
    Check-Error occupied_field type --window $h --field $field.field --revision $o.revision --text 'overwrite'
    $after=Read-Fixture
    Assert-Condition ($after.edit -ceq $state.edit -and $after.changes -eq $state.changes) 'existing draft unchanged'
    $button=$o.fields|Where-Object role -eq button|Select-Object -First 1
    Assert-Condition ($null -ne $button) 'UIA button discovery'
    $invoked=Run-Tool invoke --window $h --field $button.field --revision $o.revision
    Write-Output ($invoked | ConvertTo-Json -Compress)
    Assert-Condition ((Read-Fixture).clicks -eq 1) 'UIA button invoked'
    $o=Run-Tool observe --window $h
    Set-Content -LiteralPath (Join-Path $work.FullName 'shift') -Value 'move'
    Start-Sleep -Milliseconds 210
    Check-Error stale_observation click --window $h --revision $o.revision --x 45 --y 160
    $o=Run-Tool observe --window $h
    $null=Run-Tool pause
    Check-Error paused click --window $h --revision $o.revision --x 45 --y 160
    $null=Run-Tool resume
    Check-Error stale_observation click --window $h --revision $o.revision --x 45 --y 160
    $rev=(Run-Tool observe --window $h).revision
    $trace='M40,155 L345,155 L40,155 L345,155 L40,155 L345,155 L40,155 L345,155 L40,155'
    $log=Join-Path $work.FullName 'gesture.json'
    $last=Read-Fixture
    $drag=Start-Process -FilePath $tool -WindowStyle Hidden -RedirectStandardOutput $log -PassThru -ArgumentList @('drag','--session',$session,'--window',$h,'--revision',$rev,'--path',('"'+$trace+'"'))
    for($i=0;$i -lt 60;$i++){
        if((Read-Fixture).moves -gt $last.moves+2){break}
        Start-Sleep -Milliseconds 35
    }
    $null=Run-Tool pause
    if(!$drag.WaitForExit(5000)){throw 'gesture interruption timeout'}
    $gesture=Get-Content -LiteralPath $log -Raw -Encoding utf8 | ConvertFrom-Json
    Assert-Condition ($gesture.code -eq 'paused' -and $gesture.effect -eq 'unknown') 'interrupted gesture not replayed'
    for($i=0;$i -lt 60;$i++){
        $end=Read-Fixture
        if($end.ups -gt $last.ups -and $end.downs -eq $end.ups){break}
        Start-Sleep -Milliseconds 40
    }
    Assert-Condition ($end.downs -eq ($last.downs+1) -and $end.downs -eq $end.ups -and $end.moves -lt ($last.moves+400)) 'release held button on pause'
    $null=Run-Tool resume
    $status=Run-Tool status
    Assert-Condition ($status.foreground_entries -eq 0) 'no target activation'
    $rev=(Run-Tool observe --window $h).revision
    $payload=@{command='sequence';window=$h;session=$session;revision=$rev;after='auto';actions=@(
        @{action='click';x=93;y=169}
        @{action='drag';path=$trace}
        @{action='click';x=131;y=169}
    )}|ConvertTo-Json -Depth 5 -Compress
    $source=Join-Path $work.FullName 'sequence.json'
    $answer=Join-Path $work.FullName 'sequence-result.json'
    [IO.File]::WriteAllText($source,$payload,[Text.UTF8Encoding]::new($false))
    $before=Read-Fixture
    $batch=Start-Process -FilePath $tool -WindowStyle Hidden -PassThru -ArgumentList 'request' -RedirectStandardInput $source -RedirectStandardOutput $answer
    for($i=0;$i -lt 100;$i++){
        if((Read-Fixture).moves -gt $before.moves+2){break}
        Start-Sleep -Milliseconds 30
    }
    $null=Run-Tool pause
    if(!$batch.WaitForExit(5000)){throw 'sequence interruption timeout'}
    $result=Get-Content -LiteralPath $answer -Raw -Encoding utf8 | ConvertFrom-Json
    Assert-Condition ($result.code -eq 'paused' -and $result.completed -eq 1 -and $result.failed_step -eq 2 -and $result.failed_step_attempted) 'report partial sequence on pause'
    Start-Sleep -Milliseconds 150
    $after=Read-Fixture
    Assert-Condition ($after.downs -eq $before.downs+2 -and $after.downs -eq $after.ups) 'release current gesture and skip later actions'
    $null=Run-Tool resume
    $null=Run-Tool release --window $h
    Start-Sleep -Milliseconds 210
    $final=Read-Fixture
    Assert-Condition ($initial.x -eq $final.x -and $initial.y -eq $final.y -and $initial.width -eq $final.width) 'restored original rectangle'
    $null=Run-Tool move --window $h --pid $initial.pid --display $dst
    if($Virtual){
        $obs=Run-Tool observe --window $h
        $before=Read-Fixture
        $longPath='M 48 165 '+('Q 180 195 360 170 L 48 165 '*8)+'Z'
        $ink=Run-Tool drag --via pen --window $h --revision $obs.revision --path $longPath
        $after=Read-Fixture
        Assert-Condition ($ink.route -eq 'work_pen' -and $after.penDown -eq $before.penDown+1 -and $after.penUp -eq $before.penUp+1 -and $after.penMoves -gt $before.penMoves) 'explicit pen contact, updates and release'
        Assert-Condition ($after.noActivate) 'existing no-activate style preserved'
        Set-Content -LiteralPath (Join-Path $work.FullName 'freeze') -Value 'stall'
        Start-Sleep -Milliseconds 250
        Check-Error uia_timeout inspect --window $h
        $recovery=Run-Tool capture --display virtual --output (Join-Path $work.FullName 'during-hang.png')
        Assert-Condition ($recovery.scope -eq 'virtual' -and !(Test-Path (Join-Path $work.FullName 'responsive'))) 'screen pixels available while app is hung'
        for($n=0;$n -lt 60 -and !(Test-Path (Join-Path $work.FullName 'responsive'));$n++){Start-Sleep -Milliseconds 120}
        . (Join-Path $PSScriptRoot 'multiple.ps1')
    }else{
        $obs=Run-Tool observe --window $h
        Check-Error virtual_unavailable click --via pen --window $h --revision $obs.revision --x 45 --y 151
    }
    $null=Run-Tool stop
    $started=$false
    Start-Sleep -Milliseconds 210
    $final=Read-Fixture
    Assert-Condition ($initial.x -eq $final.x -and $initial.y -eq $final.y) 'automatic return on stop'
    [pscustomobject]@{passed=$results.Count;tests=$results;virtual=$Virtual.IsPresent;state=$final;status=$status}|ConvertTo-Json -Depth 9|Set-Content -LiteralPath (Join-Path $work.FullName 'result.json') -Encoding UTF8
} finally {
    if($started){& $tool stop --session $session | Out-Host}
    Set-Content -LiteralPath (Join-Path $work.FullName 'close') -Value 'done'
    [void]$app.WaitForExit(3000)
    $work.FullName
}
