# Run in an isolated interactive Windows desktop. Tests use real foreground input.
param([string]$Engine=(Join-Path $PSScriptRoot '..\..\target\work-screen\bin\lite-control.exe'))
$ErrorActionPreference='Stop'
$enginePath=(Resolve-Path -LiteralPath $Engine).Path
$id=[Guid]::NewGuid().ToString('N')
$folder=(New-Item -ItemType Directory -Path (Join-Path $env:TEMP "lite-click-$id")).FullName
$pipe="hermes-lite-$($id.Substring(0,16))-hcua-$id"
$env:HERMES_LITE_OWNER="$PID"
$env:DO_NOT_TRACK='1'
$source=@'
using System;
using System.IO;
using System.Drawing;
using System.Windows.Forms;

public sealed class ChatFixture : Form {
    ChatFixture(string title,int left) {
        Text = title;
        StartPosition = FormStartPosition.Manual;
        Bounds = new Rectangle(left,110,330,260);
    }
    [STAThread] public static void Main(string[] args) {
        string mode=args[0], path=args[1];
        var root=new ChatFixture("Test list",90);
        var sibling=new ChatFixture("Prior document",470);
        root.Shown += delegate {
            if(mode=="prior" || mode=="hidden") {
                sibling.Show();
                if(mode=="hidden") sibling.Hide();
                root.Activate();
            }
            File.WriteAllText(path+".root",root.Handle.ToInt64().ToString());
        };
        root.MouseDoubleClick += delegate {
            var next=root;
            if(mode=="prior" || mode=="hidden") next=sibling;
            if(mode=="new" || mode=="multiple") next=new ChatFixture("New document",470);
            if(mode=="multiple") new ChatFixture("Other document",530).Show();
            if(next!=root) { next.Show(); next.Activate(); }
            File.AppendAllText(path+".clicked",next.Handle.ToInt64().ToString()+Environment.NewLine);
        };
        var timer=new Timer{Interval=30000};
        timer.Tick+=delegate {root.Close();};
        timer.Start();
        Application.Run(root);
    }
}
'@
$fixture=Join-Path $folder 'LiteClickTest.exe'
$src=Join-Path $folder 'LiteClickTest.cs'
Set-Content -LiteralPath $src -Value $source -Encoding ASCII
& "$env:WINDIR\Microsoft.NET\Framework64\v4.0.30319\csc.exe" /nologo /target:winexe "/out:$fixture" /r:System.Windows.Forms.dll,System.Drawing.dll $src
if($LASTEXITCODE){throw 'Fixture compile failed'}
function Invoke-ClickDriver([string]$action,[hashtable]$payload) {
    $payload.session="click$id"
    $json=($payload|ConvertTo-Json -Compress).Replace('"','\"')
    $stdout=Join-Path $folder "$action.out"
    $stderr=Join-Path $folder "$action.err"
    $proc=Start-Process -FilePath $enginePath -ArgumentList "--gateway call $action ""$json"" --socket $pipe" -RedirectStandardOutput $stdout -RedirectStandardError $stderr -PassThru -WindowStyle Hidden
    if(!$proc.WaitForExit(9000)){throw "Driver timeout: $action"}
    return @{code=$proc.ExitCode;message=((Get-Content -LiteralPath $stdout -Raw -Encoding UTF8)+(Get-Content -LiteralPath $stderr -Raw -Encoding UTF8))}
}
$daemon=Start-Process -FilePath $enginePath -ArgumentList "--gateway serve --permission-mode standard --socket $pipe" -WindowStyle Hidden -PassThru
try {
    Start-Sleep -Milliseconds 1200
    $start=Invoke-ClickDriver start_session @{}
    if($start.code -or $start.message -notmatch '"active"\s*:\s*true'){throw $start.message}
    foreach($mode in 'new','same','prior','hidden','multiple') {
        $file=Join-Path $folder $mode
        $app=Start-Process -FilePath $fixture -ArgumentList "$mode ""$file""" -PassThru
        try {
            for($i=0;$i -lt 60 -and !(Test-Path "$file.root");$i++){Start-Sleep -Milliseconds 60}
            Start-Sleep -Milliseconds 240
            $window=[long](Get-Content "$file.root" -Raw)
            $obs=Invoke-ClickDriver get_window_state @{pid=$app.Id;window_id=$window;include_screenshot=$true;tree_format='elements'}
            if($obs.code){throw $obs.message}
            $reply=Invoke-ClickDriver double_click @{pid=$app.Id;window_id=$window;x=130;y=130;delivery_mode='foreground'}
            Start-Sleep -Milliseconds 250
            if(!(Test-Path "$file.clicked")){throw "No double click for $mode. $($reply.message)"}
            $seen=@(Get-Content "$file.clicked")
            if($seen.Count -ne 1){throw "Expected one double click for $mode"}
            $expected="window_id=$($seen[0])"
            if($mode -in 'prior','hidden','multiple'){
                if($reply.message -notmatch 'foreground_unavailable'){throw "$mode should be refused: $($reply.message)"}
            } elseif($reply.code -or $reply.message -match 'foreground_unavailable' -or ($mode -eq 'new' -and !$reply.message.Contains($expected))){
                throw "$mode did not report the expected result ($expected): $($reply.message)"
            }
            if($mode -eq 'new'){
                $follow=Invoke-ClickDriver get_window_state @{pid=$app.Id;window_id=[long]$seen[0];include_screenshot=$false;tree_format='elements'}
                if($follow.code -or $follow.message -notmatch 'New document'){throw 'New window not observable by its reported ID'}
            }
            "PASS $mode, one delivery"
        } finally {
            if(!$app.HasExited){$app.Kill();$app.WaitForExit()}
        }
    }
} finally {
    if(!$daemon.HasExited){& $enginePath --gateway stop --socket $pipe |Out-Null}
}
