# PowerShell 7. Run on Windows with a built Lite client. Only -Virtual starts the IDD.
param([switch]$Virtual, [string]$Lite, [switch]$SystemDpi)
$ErrorActionPreference='Stop'
$env:DOTNET_CLI_TELEMETRY_OPTOUT='1'
$env:DO_NOT_TRACK='1'
$OutputEncoding=[Text.UTF8Encoding]::new($false)
$root=(Resolve-Path (Join-Path $PSScriptRoot '..\..')).Path
$id=[Guid]::NewGuid().ToString('N')
$dir=(New-Item -ItemType Directory -Path (Join-Path $root "target\bridge-$id")).FullName
$env:LITE_CONTROL_SESSION="lite-$id"
$env:LITE_CONTROL_SCOPED="1"
$turn=[Threading.EventWaitHandle]::new($false,[Threading.EventResetMode]::ManualReset,"Local\HermesLite-End-$env:LITE_CONTROL_SESSION")
$env:LITE_CONTROL_MODE="work"
$closed=[Threading.EventWaitHandle]::new($true,[Threading.EventResetMode]::ManualReset,"Local\HermesLite-Closed-$env:LITE_CONTROL_SESSION")
$env:LITE_CONTROL_PARENT="$PID"
$env:MSYS2_ARG_CONV_EXCL="*"
$env:DOTNET_DISABLE_GUI_ERRORS='1'
$env:BASH_ENV=''
$socket="/tmp/hcua-$($id.Substring(0,10)).sock"
$pipe="\\.\pipe\hermes-lite-$($id.Substring(0,16))-hcua-$($id.Substring(0,10))"
$driver=Join-Path $dir 'cua-driver.exe'
$tool=Join-Path $dir 'lite-control.exe'
$bash=Join-Path $dir 'shell\usr\bin\bash.exe'
$shim=Join-Path $dir 'cua-driver'
foreach($zip in 'windows-x64.zip','work-screen-x64.zip'){
    [IO.Compression.ZipFile]::ExtractToDirectory((Join-Path $root "assets\device\$zip"),$dir)
}
$source=[IO.File]::ReadAllText((Join-Path $root 'src\device_cua_windows.sh'))
[IO.File]::WriteAllText($shim,$source.Replace([string][char]13,'').Replace('# @pointer-mode@','shared_pointer=0').Replace('@bundle-id@',$id.Substring(0,16)))
function Get-BashPath([string]$p){return '/'+$p.Substring(0,1).ToLowerInvariant()+$p.Substring(2).Replace('\','/')}
$env:LITE_CONTROL_BIN=Get-BashPath $tool
$env:HERMES_LITE_CUA_EXECUTABLE=Get-BashPath $driver
if(!$Lite){$Lite=Join-Path $root 'target\release\hermes-desktop-lite.exe'}
$env:HERMES_LITE_CUA_HELPER=Get-BashPath (Resolve-Path -LiteralPath $Lite).Path
function Run-Driver([string]$action,[hashtable]$payload){
    $payload.session="bridge$id"
    $json=$payload | ConvertTo-Json -Depth 6 -Compress
    $out=& $bash --noprofile --norc (Get-BashPath $shim) call $action $json --socket $socket
    if(!$out){throw "No Cua reply for $action"}
    return $out | ConvertFrom-Json -Depth 30
}
function Assert-Bridge($condition,[string]$description){
    if(!$condition){throw "FAIL $description"}
    Write-Host "PASS $description"
}
function Run-Local {
    $out=& $tool @args
    if($LASTEXITCODE){throw "CLI failed $out"}
    return $out|ConvertFrom-Json
}
$project=Join-Path $PSScriptRoot 'Fixture\Fixture.csproj'
dotnet build $project -c Release -p:NuGetAudit=false --nologo | Out-Host
if($LASTEXITCODE){throw 'Fixture compilation failed'}
$fixtureArgs=@('"'+$dir+'"')
if($SystemDpi){$fixtureArgs+='--system-dpi'}
$sample=Start-Process -FilePath (Join-Path $PSScriptRoot 'Fixture\bin\Release\net8.0-windows\LiteControlFixture.exe') -ArgumentList $fixtureArgs -WindowStyle Hidden -PassThru
$state=Join-Path $dir 'state.json'
$daemon=$null
$viewer=$null
try{
    for($i=0;$i -lt 60 -and !(Test-Path $state);$i++){Start-Sleep -Milliseconds 120}
    $initial=Get-Content -LiteralPath $state -Raw -Encoding utf8 | ConvertFrom-Json
    $hwnd=$initial.window
    Assert-Bridge ($initial.pid -eq $sample.Id) 'isolated target'
    $check=(Run-Local diagnose).diagnostic
    Assert-Bridge ($check.state -and $check.paths.Count -le 16 -and !(Run-Local status).running -and $closed.WaitOne(0)) 'diagnosis is bounded and leaves idle workspace closed'
    $viaPipe=([char]0xFEFF + '{"command":"diagnose"}') | & $tool request | ConvertFrom-Json
    Assert-Bridge ($viaPipe.ok -and $viaPipe.diagnostic.state -eq $check.state) 'accept UTF-8 BOM in piped requests'
    $available=Run-Local windows --app LiteControlFixture --titles
    Assert-Bridge ($available.windows.window -contains $hwnd -and !(Run-Local status).running -and $closed.WaitOne(0)) 'listing choices does not start a workspace'
    $blocked=Run-Driver get_desktop_state @{}
    Assert-Bridge ($blocked.isError -and $blocked.code -eq 'work_screen_only') 'no main-screen capture'
    $blocked=Run-Driver drag @{pid=$sample.Id;window_id=$hwnd;path='M 10 10 L 40 40';delivery_mode='foreground'}
    Assert-Bridge ($blocked.isError -and $blocked.code -eq 'work_screen_only') 'foreground path refusal in work-only mode'
    $blocked=Run-Driver click @{pid=$sample.Id;window_id=$hwnd;x=110;y=140}
    Assert-Bridge ($blocked.isError -and $blocked.code -eq 'stale_observation') 'missing capture refusal'
    $status=Run-Local status --session other
    Assert-Bridge ($status.running -and $status.version -eq '2.0.20') 'Lite-owned session binding'
    $null=Run-Local pause
    $blocked=Run-Driver get_window_state @{pid=$sample.Id;window_id=$hwnd}
    Assert-Bridge ($blocked.isError -and $blocked.code -eq 'paused') 'paused device'
    $remote=& $tool resume | ConvertFrom-Json
    Assert-Bridge ($remote.code -eq 'user_takeover') 'agent cannot resume local takeover'
    $env:LITE_CONTROL_OPERATOR='1'
    $null=Run-Local resume
    Remove-Item Env:LITE_CONTROL_OPERATOR
    $daemon=Start-Process -FilePath $driver -ArgumentList @('serve','--permission-mode','standard','--socket',$pipe) -WindowStyle Hidden -PassThru
    Start-Sleep -Milliseconds 950
    $started=Run-Driver start_session @{}
    Assert-Bridge ($started.active -eq $true) 'official start_session'
    if(!$Virtual){
        # Exercise the original primary-screen transport without activating or moving the target.
        $env:LITE_CONTROL_BIN=''
    }
    $shot=Join-Path $env:TEMP "hermes-cua-shot-$($id.Substring(0,12)).png"
    if (!$Virtual) {
        # Older gateways pass the declared Bash temp path inside the driver's JSON.
        $legacy=Run-Driver get_window_state @{pid=$sample.Id;window_id=$hwnd;tree_format='elements';screenshot_out_file=(Get-BashPath $shot)}
        Assert-Bridge (!$legacy.isError -and ($legacy.screenshot_png_b64 -or (Test-Path -LiteralPath $shot))) 'Bash temp destination reaches native screenshot driver'
        if (Test-Path -LiteralPath $shot) { Remove-Item -LiteralPath $shot }
    }
    $body=@{pid=$sample.Id;window_id=$hwnd;tree_format='elements';screenshot_out_file=$shot.Replace('\','/')}
    $obs=Run-Driver get_window_state $body
    # A system-DPI window may finish moving after the first read. A stale
    # observation calls for a fresh capture, never a replay of an input.
    if($obs.isError -and $obs.code -eq 'stale_observation'){
        $pending=Get-Content -LiteralPath $state -Raw | ConvertFrom-Json
        Assert-Bridge ($pending.window -eq $hwnd -and $pending.pid -eq $sample.Id -and !$pending.downs) 'stale initial capture rejected before input'
        Start-Sleep -Milliseconds 400
        $obs=Run-Driver get_window_state $body
    }
    if($obs.isError){throw $obs.message}
    Assert-Bridge ($obs.elements.Count -gt 0) 'structured elements for official capture'
    Assert-Bridge ($obs.screenshot_png_b64 -or (Test-Path -LiteralPath $shot)) 'Lite screenshot transport'
    if($obs.screenshot_png_b64){$bytes=[Convert]::FromBase64String($obs.screenshot_png_b64)}else{$bytes=[IO.File]::ReadAllBytes($shot)}
    $buffer=[IO.MemoryStream]::new($bytes)
    $bitmap=[Drawing.Bitmap]::new($buffer)
    try {
        $p=$bitmap.GetPixel([int]($bitmap.Width*0.87),[int]($bitmap.Height*0.84))
        Assert-Bridge ($p.G -gt 216 -and $p.R -lt 42 -and $p.B -lt 42) 'full frame includes lower-right marker at screenshot-local coordinates'
    }finally{
        $bitmap.Dispose()
        $buffer.Dispose()
        if(Test-Path -LiteralPath $shot){Remove-Item -LiteralPath $shot}
    }
    if(!$Virtual -and !(Run-Local status).driver_installed){
        $env:LITE_CONTROL_BIN=Get-BashPath $tool
        $env:LITE_CONTROL_MODE='smart'
        $reading=Run-Driver get_window_state @{pid=$sample.Id;window_id=$hwnd;include_screenshot=$false;tree_format='elements'}
        Assert-Bridge ($reading.elements.Count -gt 0 -and (Run-Local status).route -eq 'main') 'smart fallback with unmodified window schema'
        Set-Content -LiteralPath (Join-Path $dir 'shift') -Value 'move'
        Start-Sleep -Milliseconds 350
        $changed=Run-Driver click @{pid=$sample.Id;window_id=$hwnd;x=130;y=164}
        Assert-Bridge ($changed.isError -and $changed.code -eq 'stale_observation') 'stale coordinates refused before delivery'
        $snapshot=Get-Content -LiteralPath $state -Raw | ConvertFrom-Json
        Assert-Bridge ($snapshot.downs -eq 0) 'no stale click reached target'
    }
    if($Virtual){
        $status=Run-Local status
        Assert-Bridge (!$closed.WaitOne(0)) 'work display marked active'
        $check=(Run-Local diagnose).diagnostic
        Assert-Bridge ($check.state -eq 'active' -and !$check.can_restart -and !$closed.WaitOne(0)) 'diagnosis keeps the active display online and blocks restart'
        $screen=$status.displays|Where-Object owned_virtual
        Assert-Bridge ($screen.id -and $status.route -eq 'work' -and $status.windows[0].display -eq $screen.id) 'automatic handoff before capture'
        $desk=Run-Driver get_desktop_state @{screenshot_out_file=$shot.Replace('\','/')}
        Assert-Bridge ($desk.scope -eq 'virtual' -and $desk.screenshot_width -eq $screen.bounds.width -and $desk.screenshot_height -eq $screen.bounds.height -and ($desk.screenshot_png_b64 -or (Test-Path -LiteralPath $shot))) 'desktop capture stays on the owned work screen'
        if(Test-Path -LiteralPath $shot){Remove-Item -LiteralPath $shot}
        $vision=Run-Driver get_window_state @{pid=$sample.Id;window_id=$hwnd;max_elements=1;max_depth=1;screenshot_out_file=$shot.Replace('\','/')}
        Assert-Bridge (!$vision.isError -and !$vision.elements.Count -and ($vision.screenshot_png_b64 -or (Test-Path -LiteralPath $shot))) 'vision screenshot without accessibility walk'
        if(Test-Path -LiteralPath $shot){Remove-Item -LiteralPath $shot}
        $tap=Run-Driver click @{pid=$sample.Id;window_id=$hwnd;x=[int]($obs.screenshot_width*0.87);y=[int]($obs.screenshot_height*0.84);delivery_mode='background'}
        Start-Sleep -Milliseconds 350
        $hit=Get-Content -LiteralPath $state -Raw -Encoding utf8|ConvertFrom-Json
        Write-Host ("Click observation: {0}x{1} screenshot, {2}x{3} client, ({4},{5}) delivered" -f $obs.screenshot_width,$obs.screenshot_height,$hit.width,$hit.height,$hit.lastX,$hit.lastY)
        Assert-Bridge (!$tap.isError -and $hit.downs -eq 1 -and $hit.ups -eq 1 -and [Math]::Abs($hit.lastX/$hit.width-0.87) -lt 0.025 -and [Math]::Abs($hit.lastY/$hit.height-0.84) -lt 0.025) 'background click lands on screenshot marker'
        $otherDir=(New-Item -ItemType Directory -Path (Join-Path $dir 'other')).FullName
        $other=Start-Process -FilePath $sample.Path -ArgumentList ('"'+$otherDir+'"') -WindowStyle Hidden -PassThru
        $otherState=Join-Path $otherDir 'state.json'
        try{
            for($i=0;$i -lt 60 -and !(Test-Path $otherState);$i++){Start-Sleep -Milliseconds 100}
            $initialOther=Get-Content -LiteralPath $otherState -Raw | ConvertFrom-Json
            Assert-Bridge ($initialOther.pid -eq $other.Id) 'second bridge target identified'
            $otherBody=@{pid=$other.Id;window_id=$initialOther.window;tree_format='elements'}
            $otherImage=Run-Driver get_window_state $otherBody
            $hosted=Run-Local status
            Assert-Bridge ($otherImage.screenshot_width -gt 0 -and $hosted.windows.Count -eq 2) 'two automatic window handoffs'
            $a=Run-Driver get_window_state @{pid=$sample.Id;window_id=$hwnd;tree_format='elements'}
            $tap=Run-Driver click @{pid=$sample.Id;window_id=$hwnd;x=[int]($a.screenshot_width*0.46);y=[int]($a.screenshot_height*0.53);delivery_mode='background'}
            Start-Sleep -Milliseconds 250
            $again=Get-Content -LiteralPath $state -Raw | ConvertFrom-Json
            $untouched=Get-Content -LiteralPath $otherState -Raw | ConvertFrom-Json
            Assert-Bridge (!$tap.isError -and $again.downs -eq 2 -and $untouched.downs -eq 0) 'switch back to first target and click without cross-delivery'
            $b=Run-Driver get_window_state $otherBody
            $tap=Run-Driver click @{pid=$other.Id;window_id=$initialOther.window;x=[int]($b.screenshot_width*0.48);y=[int]($b.screenshot_height*0.54);delivery_mode='background'}
            Start-Sleep -Milliseconds 250
            $unchanged=Get-Content -LiteralPath $state -Raw | ConvertFrom-Json
            $secondHit=Get-Content -LiteralPath $otherState -Raw | ConvertFrom-Json
            Assert-Bridge (!$tap.isError -and $unchanged.downs -eq 2 -and $secondHit.downs -eq 1) 'switch to second target and click without cross-delivery'
            # The model selects the first app even though it touched the second one last.
            $denied=& $tool release --window $hwnd --pid $other.Id --display primary | ConvertFrom-Json
            Assert-Bridge ($denied.code -eq 'target_changed') 'handoff refuses mismatched process'
            $released=Run-Local release --window $hwnd --pid $sample.Id --display primary
            $waiting=Run-Local status
            $location=(Run-Local windows --app LiteControlFixture).windows | Where-Object window -eq $hwnd
            $main=$waiting.displays | Where-Object primary
            Assert-Bridge ($released.released -eq $hwnd -and $location.display -eq $main.id) 'chosen app returned to main'
            Assert-Bridge ($released.center_visible -and !$released.topmost -and !$location.foreground) 'handoff visible without stealing focus or pinning'
            Assert-Bridge (!$waiting.paused -and $waiting.windows.Count -eq 1 -and $waiting.windows[0].window -eq $initialOther.window) 'other app stays on work screen without global pause'
            $old=Run-Driver click @{pid=$sample.Id;window_id=$hwnd;x=100;y=120}
            Assert-Bridge ($old.isError -and $old.code -eq 'stale_observation') 'released target does not accept previous coordinates'
            $fresh=Run-Driver get_window_state $otherBody
            $location=(Run-Local windows --app LiteControlFixture).windows | Where-Object window -eq $hwnd
            Assert-Bridge ($fresh.screenshot_width -gt 0 -and $location.display -eq $main.id) 'choosing a different window leaves the first on main'
            $fresh=Run-Driver get_window_state @{pid=$sample.Id;window_id=$hwnd;tree_format='elements'}
            Assert-Bridge ($fresh.screenshot_width -gt 0 -and (Run-Local status).windows.Count -eq 2) 'fresh selection schedules original window again'
            $null=Run-Local release --window $initialOther.window --pid $other.Id --display primary
        }finally{
            Set-Content -LiteralPath (Join-Path $otherDir 'close') -Value done
            [void]$other.WaitForExit(3000)
        }
        Assert-Bridge ((Run-Local status).windows.Count -eq 1) 'user closes released app without losing the other window'
        $pi=[Diagnostics.ProcessStartInfo]::new()
        $pi.FileName=$tool
        $pi.Arguments="--lite-watch $env:LITE_CONTROL_SESSION preview"
        $pi.UseShellExecute=$false
        $pi.CreateNoWindow=$true
        $pi.RedirectStandardOutput=$true
        $viewer=[Diagnostics.Process]::Start($pi)
        $ready=$false
        for($i=0;$i -lt 10 -and !$ready;$i++){
            $line=$viewer.StandardOutput.ReadLineAsync().WaitAsync([TimeSpan]::FromSeconds(5)).GetAwaiter().GetResult()
            if(!$line){break}
            $ready=$line -eq 'preview ready'
        }
        Assert-Bridge ($ready -and !$viewer.HasExited) 'independent preview has live frame'
        $viewer.StandardOutput.Close()
        $null=Run-Local takeback
        $status=Run-Local status
        Assert-Bridge ($status.paused -and !$status.windows.Count) 'return and pause'
        $blocked=Run-Driver get_window_state @{pid=$sample.Id;window_id=$hwnd}
        Assert-Bridge ($blocked.isError -and $blocked.code -eq 'paused') 'no application capture during manual handoff'
        $blocked=Run-Driver click @{pid=$sample.Id;window_id=$hwnd;x=120;y=160}
        Assert-Bridge ($blocked.isError -and $blocked.code -eq 'paused') 'no device input during manual handoff'
        $final=Get-Content -LiteralPath $state -Raw | ConvertFrom-Json
        Assert-Bridge ($initial.x -eq $final.x -and $initial.y -eq $final.y) 'original placement restored'
        $env:LITE_CONTROL_OPERATOR='1'
        $null=Run-Local resume
        Remove-Item Env:LITE_CONTROL_OPERATOR
        $env:LITE_CONTROL_MODE='smart'
        $blocked=Run-Driver click @{pid=$sample.Id;window_id=$hwnd;x=120;y=160}
        Assert-Bridge ($blocked.isError -and $blocked.code -eq 'stale_observation') 'takeback invalidates coordinates after local resume'
        $reading=Run-Driver get_window_state @{pid=$sample.Id;window_id=$hwnd;include_screenshot=$false;tree_format='elements'}
        Assert-Bridge ($reading.elements.Count -gt 0 -and (Run-Local status).route -eq 'work') 'smart capture on work display'
        $null=Run-Local return-all
        $null=Run-Local start --virtual
        $moved=Run-Local move --pid $sample.Id --window $hwnd --display virtual
        Assert-Bridge ($moved.target.managed -and $moved.target.display -eq $screen.id) 'manual handoff can reuse the automatic display'
    }
    # Start the next turn before the old worker has finished returning windows.
    $null=$turn.Set()
    $env:LITE_CONTROL_SESSION="lite-$([Guid]::NewGuid().ToString('N'))"
    $next=[Threading.EventWaitHandle]::new($false,[Threading.EventResetMode]::ManualReset,"Local\HermesLite-End-$env:LITE_CONTROL_SESSION")
    try {
        $fresh=Run-Local start
        Assert-Bridge ($closed.WaitOne(1500)) 'window restoration may proceed after display cleanup'
        Assert-Bridge ($fresh.running -and !$fresh.paused -and !$fresh.display_active -and !$fresh.windows.Count) 'fresh workspace per turn'
        if($Virtual){
            $final=Get-Content -LiteralPath $state -Raw | ConvertFrom-Json
            Assert-Bridge ($initial.x -eq $final.x -and $initial.y -eq $final.y) 'turn end restored target'
        }
    }finally{
        $null=$next.Set()
        $next.Dispose()
    }
}finally{
    $null=$turn.Set()
    $turn.Dispose()
    $closed.Dispose()
    Set-Content -LiteralPath (Join-Path $dir 'close') -Value done
    if($null -ne $daemon -and !$daemon.HasExited){& $driver stop --socket $pipe | Out-Null}
    # The scoped event, independent of the tool transport, ends the worker.
    if($viewer -and !$viewer.HasExited){$viewer.Kill()}
    [void]$sample.WaitForExit(3500)
    Write-Host $dir
}
