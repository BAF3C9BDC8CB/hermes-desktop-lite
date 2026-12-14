# Called by run.ps1 while the first fixture is hosted on the virtual screen.
$secondDir=(New-Item -ItemType Directory -Path (Join-Path $work.FullName 'second')).FullName
$secondExe=Join-Path $secondDir 'bin'
dotnet build $fixtureProject -c Release -o $secondExe -p:AssemblyName=LiteControlSecond -p:NuGetAudit=false --nologo | Out-Host
if($LASTEXITCODE){throw 'Second fixture compilation failed'}
$second=Start-Process -FilePath (Join-Path $secondExe 'LiteControlSecond.exe') -ArgumentList @(('"'+$secondDir+'"'),'--system-dpi') -WindowStyle Hidden -PassThru
$statePath=Join-Path $secondDir 'state.json'
function Read-Second { Get-Content -LiteralPath $statePath -Raw -Encoding utf8 | ConvertFrom-Json }
function Select-Fixture([long]$handle) {
    $seen=Run-Tool observe --window $handle
    $x=[int]($seen.target.client.width*0.45)
    $y=[int]($seen.target.client.height*0.50)
    $null=Run-Tool click --window $handle --revision $seen.revision --x $x --y $y
}
try{
    for($i=0;$i -lt 60 -and !(Test-Path -LiteralPath $statePath);$i++){Start-Sleep -Milliseconds 100}
    $secondOriginal=Read-Second
    $otherHandle=$secondOriginal.window
    Assert-Condition ($secondOriginal.pid -eq $second.Id -and $second.Id -ne $initial.pid) 'separate application instances'
    $null=Run-Tool move --window $otherHandle --pid $second.Id --display virtual
    $both=Run-Tool status
    Assert-Condition ($both.windows.Count -eq 2 -and ($both.windows|Where-Object display -ne $screen.id).Count -eq 0) 'two apps share one work screen'
    $stale=Run-Tool observe --display virtual
    Set-Content -LiteralPath (Join-Path $secondDir 'offset') -Value 'offset'
    Start-Sleep -Milliseconds 440
    Check-Error stale_observation click --display virtual --revision $stale.revision --x 950 --y 501
    Check-Error invalid_target observe --display primary
    $screenFrame=Run-Tool capture --display virtual --output (Join-Path $work.FullName 'overlap.png')
    Assert-Condition ($screenFrame.windows.Count -eq 2 -and $screenFrame.windows[0].window -eq $otherHandle) 'overview lists managed windows in stacking order'
    $clientA=$screenFrame.windows[1].client
    $clientB=$screenFrame.windows[0].client
    $edgeX=$clientA.x+$clientA.width-40
    $lineY=$clientA.y+[int]($clientA.height/2)
    $baseDowns=(Read-Fixture).downs
    Assert-Condition ($edgeX -ge $clientB.x+$clientB.width) 'lower window has exposed edge'
    $selected=Run-Tool select --display virtual --revision $screenFrame.revision --x $edgeX --y $lineY
    Check-Error stale_observation click --display virtual --revision $screenFrame.revision --x $edgeX --y $lineY
    $screenFrame=Run-Tool observe --display virtual
    if($screenFrame.windows[0].window -ne $h){
        Write-Host "Expected top window $h, selected $($selected.window)"
        Write-Host ($screenFrame.windows | ConvertTo-Json -Depth 5 -Compress)
    }
    Assert-Condition ($selected.window -eq $h -and $screenFrame.windows[0].window -eq $h -and (Read-Fixture).downs -eq $baseDowns -and (Read-Second).downs -eq 0) 'select exposed window without clicking through'
    $xCenter=$clientA.x+[int]($clientA.width/2)
    $tap=Run-Tool click --display virtual --revision $screenFrame.revision --x $xCenter --y $lineY
    Assert-Condition ($tap.window -eq $h -and (Read-Fixture).downs -eq $baseDowns+1 -and (Read-Second).downs -eq 0) 'virtual display click with no PID or HWND'
    $screenFrame=Run-Tool observe --display virtual
    $beforeWheel=(Read-Fixture).wheel
    $wheel=Run-Tool scroll --display virtual --revision $screenFrame.revision --x $xCenter --y $lineY --steps 1
    Assert-Condition ($wheel.window -eq $h -and (Read-Fixture).wheel -eq $beforeWheel+1 -and (Read-Second).wheel -eq 0) 'display-local wheel stays in visible target'
    $screenFrame=Run-Tool observe --display virtual
    $otherX=$clientB.x+24
    $otherY=$clientB.y+[int]($clientB.height/2)
    Assert-Condition ($otherX -lt $clientA.x -and $screenFrame.windows[0].window -eq $h) 'second target partly covered'
    $tap=Run-Tool click --display virtual --revision $screenFrame.revision --x $otherX --y $otherY
    $raised=Run-Tool observe --display virtual
    Assert-Condition ($tap.window -eq $otherHandle -and $raised.windows[0].window -eq $otherHandle -and (Read-Second).downs -eq 1 -and (Read-Fixture).downs -eq $baseDowns+1) 'direct screen click raises exposed app and delivers exactly once'
    $screenFrame=Run-Tool observe --display virtual
    Check-Error occluded click --display virtual --revision $screenFrame.revision --x 8 --y 8
    $screenFrame=Run-Tool observe --display virtual
    Check-Error outside_display click --display virtual --revision $screenFrame.revision --x $screenFrame.width --y 8
    $beforeFirst=Read-Fixture
    $firstObs=Run-Tool observe --window $h
    Check-Error stale_observation click --window $otherHandle --revision $firstObs.revision --x 110 --y 150
    Select-Fixture $h
    Select-Fixture $otherHandle
    Select-Fixture $h
    Assert-Condition ((Read-Fixture).downs -eq $beforeFirst.downs+2 -and (Read-Second).downs -eq 2) 'alternate overlapping windows without crossing input'
    $secondObs=Run-Tool observe --window $otherHandle
    $null=Run-Tool scroll --window $otherHandle --revision $secondObs.revision --x 110 --y 166 --steps -2
    Assert-Condition ((Read-Second).wheel -eq -2 -and (Read-Fixture).wheel -eq $beforeFirst.wheel) 'wheel stays in selected application'
    $editObs=Run-Tool inspect --window $otherHandle
    $otherField=$editObs.fields | Where-Object role -eq edit | Select-Object -First 1
    Assert-Condition ($null -ne $otherField) 'independent second edit field'
    $null=Run-Tool type --window $otherHandle --revision $editObs.revision --field $otherField.field --text '第二个程序'
    Assert-Condition ((Read-Second).edit -ceq '第二个程序' -and (Read-Fixture).edit -ceq '中文输入') 'typed drafts isolated across processes'
    Assert-Condition ((Run-Tool status).foreground_entries -eq 0) 'switch without foreground activation'
    $null=Run-Tool return-all
    Start-Sleep -Milliseconds 280
    $afterA=Read-Fixture
    $afterB=Read-Second
    Assert-Condition ($afterA.x -eq $initial.x -and $afterA.y -eq $initial.y -and $afterB.x -eq $secondOriginal.x -and $afterB.y -eq $secondOriginal.y) 'both applications restored'
    Set-Content -LiteralPath (Join-Path $work.FullName 'placement') -Value 'min'
    Start-Sleep -Milliseconds 400
    Assert-Condition ((Read-Fixture).placement -eq 'Minimized') 'fixture minimized'
    $null=Run-Tool move --window $h --pid $initial.pid --display virtual
    Assert-Condition ((Read-Fixture).placement -eq 'Normal') 'move minimized window'
    $null=Run-Tool release --window $h
    Assert-Condition ((Read-Fixture).placement -eq 'Minimized') 'restore minimized state'
    Set-Content -LiteralPath (Join-Path $work.FullName 'placement') -Value 'normal'
    Start-Sleep -Milliseconds 400
    $null=Run-Tool move --window $h --pid $initial.pid --display virtual
    Set-Content -LiteralPath (Join-Path $work.FullName 'placement') -Value 'max'
    Start-Sleep -Milliseconds 400
    Assert-Condition ((Read-Fixture).placement -eq 'Maximized') 'maximize on secondary'
    $null=Run-Tool move --window $h --pid $initial.pid --display virtual
    Assert-Condition ((Read-Fixture).placement -eq 'Normal') 'fit a maximized work window'
    $null=Run-Tool move --window $otherHandle --pid $second.Id --display virtual
    Set-Content -LiteralPath (Join-Path $secondDir 'close') -Value 'done'
    Assert-Condition ($second.WaitForExit(3500)) 'second app exited'
    $remaining=Run-Tool status
    Assert-Condition ($remaining.windows.Count -eq 1 -and $remaining.windows[0].window -eq $h) 'closed window retired from workspace'
    Select-Fixture $h
    Assert-Condition ((Read-Fixture).downs -eq $beforeFirst.downs+3) 'surviving window still receives input'
}finally{
    if(!$second.HasExited){
        Set-Content -LiteralPath (Join-Path $secondDir 'close') -Value 'done'
        [void]$second.WaitForExit(3500)
    }
}
