using System.Diagnostics;
using System.Text.Json.Nodes;
using System.Text;
using System.Security.Cryptography;

sealed class Trial
{
    public static readonly string Folder = Path.GetFullPath(Path.Combine(AppContext.BaseDirectory, ".."));
    static readonly string Engine = Path.Combine(AppContext.BaseDirectory, "LiteCUA.exe");
    public static readonly string Logs = Directory.CreateDirectory(Path.Combine(Folder, "runs")).FullName;
    public static string Version => Convert.ToHexString(SHA256.HashData(File.ReadAllBytes(Engine)))[..8];
    static string title = "";
    static int target, round;
    static long handle;
    string session = "pad-" + Guid.NewGuid().ToString("N")[..12];
    public Motion Motion = new();
    public volatile string Status = "正在准备", Detail = "检查工作屏和测试画布", Route = "自动", ScreenState = "主屏", Result = "";
    public string Name { get; private set; } = "";
    public string Build = Version;
    public bool IsOpen => closed != null && !closed.WaitOne(0);
    EventWaitHandle? closed;
    volatile bool closing;
    volatile bool paused;
    public string Mode = "";
    public int Losses;
    public volatile bool Active = false;
    CancellationTokenSource stop = new();
    CancellationTokenSource monitor = new();
    EventWaitHandle? end;
    public void Exit(string why)
    {
        Signal();
        Cancel(why);
    }
    public void Cancel(string why)
    {
        if (!Active) return;
        Interlocked.CompareExchange(ref Result, why, "");
        stop.Cancel();
        if (Motion.Phase == 1 && !closing)
        {
            paused = true;
            try { using var pause = Spawn(["pause", "--session", session]); } catch (Exception) { Signal(); }
        }
    }
    void Signal()
    {
        closing = true;
        try { end?.Set(); } catch (ObjectDisposedException) { }
    }
    Process Spawn(string[] args)
    {
        var p = new ProcessStartInfo(Engine) { UseShellExecute = false, CreateNoWindow = true, RedirectStandardOutput = true, StandardOutputEncoding = Encoding.UTF8 };
        foreach (var s in args) p.ArgumentList.Add(s);
        p.Environment["LITE_CONTROL_SCOPED"] = "1";
        p.Environment["LITE_CONTROL_PARENT"] = Environment.ProcessId.ToString();
        p.Environment["LITE_CONTROL_MODE"] = "work";
        p.Environment["LITE_PREVIEW_LANG"] = "zh";
        return Process.Start(p)!;
    }
    async Task<JsonNode> Call(params string[] args)
    {
        stop.Token.ThrowIfCancellationRequested();
        using var c = Spawn([.. args, "--session", session]);
        var result = await c.StandardOutput.ReadToEndAsync().WaitAsync(TimeSpan.FromSeconds(args[0] == "drag" ? 52 : 15), stop.Token);
        var data = JsonNode.Parse(result) ?? throw new Exception("引擎无响应");
        if (args[0] == "drag") File.WriteAllText(Path.Combine(Logs, Name + ".json"), result);
        if (data["ok"]?.GetValue<bool>() != true) throw new Exception(data["code"]?.ToString() ?? "引擎请求失败");
        return data;
    }
    static bool Matches(Process p)
    {
        try { return p.ProcessName == "mspaint" && p.MainWindowHandle != 0 && p.MainWindowTitle.Contains(title, StringComparison.OrdinalIgnoreCase); } catch { return false; }
    }
    static bool Valid()
    {
        if (target == 0) return false;
        try { using var p = Process.GetProcessById(target); return Matches(p) && p.MainWindowHandle == handle; } catch { return false; }
    }
    async Task Prepare(bool fresh)
    {
        if (!fresh && Valid()) return;
        title = "Touchpad-" + Guid.NewGuid().ToString("N")[..8] + ".bmp";
        var file = Path.Combine(Logs, title);
        using (var b = new Bitmap(780, 620))
        {
            using (var g = Graphics.FromImage(b)) g.Clear(Color.White);
            b.Save(file, System.Drawing.Imaging.ImageFormat.Bmp);
        }
        var paint = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "Microsoft", "WindowsApps", "mspaint.exe");
        if (!File.Exists(paint)) paint = Path.Combine(Environment.SystemDirectory, "mspaint.exe");
        var launch = new ProcessStartInfo(paint) { UseShellExecute = false };
        launch.ArgumentList.Add(file);
        using var started = Process.Start(launch);
        for (int i = 0; i < 60; i++)
        {
            await Task.Delay(125, stop.Token);
            foreach (var p in Process.GetProcessesByName("mspaint"))
            {
                using (p) if (Matches(p)) { target = p.Id; handle = p.MainWindowHandle; round = 0; return; }
            }
        }
        throw new Exception("未找到专用测试画布");
    }
    string Circles(int w, int h, int seconds)
    {
        if (w < 1250 || h < 840) throw new Exception("工作屏画布尺寸不足");
        int x = w / 2 + 115, y = h / 2 + 48;
        var path = new StringBuilder();
        int count = seconds == 30 ? 24 : 8;
        for (int i = 0; i < count; i++)
        {
            int r = 52 + (int)Math.Round(i * 139.0 / (count - 1)) + round * 3 % 7, d = (int)Math.Round(r * .5523);
            path.Append($"{(i == 0 ? "M" : "L")} {x + r} {y} C {x + r} {y + d} {x + d} {y + r} {x} {y + r} C {x - d} {y + r} {x - r} {y + d} {x - r} {y} C {x - r} {y - d} {x - d} {y - r} {x} {y - r} C {x + d} {y - r} {x + r} {y - d} {x + r} {y} ");
        }
        return path.ToString().Trim();
    }
    void DisposeHandles()
    {
        end?.Dispose(); end = null;
        closed?.Dispose(); closed = null;
    }
    async Task EnsureOpen(bool blank)
    {
        bool opening = !IsOpen;
        if (opening)
        {
            DisposeHandles();
            if (Process.GetProcessesByName("lite-control").Any() || Process.GetProcessesByName("LiteCUA").Any()) throw new Exception("有其他控制进程正在运行，请稍后再试");
            session = "pad-" + Guid.NewGuid().ToString("N")[..12]; closing = false; paused = false;
            Build = Version;
            closed = new EventWaitHandle(true, EventResetMode.ManualReset, @"Local\HermesLite-Closed-" + session);
            end = new EventWaitHandle(false, EventResetMode.ManualReset, @"Local\HermesLite-End-" + session);
            Status = "正在打开工作屏";
            await Call("start", "--virtual");
            ScreenState = "工作屏已开启";
        }
        if (paused) { await Call("resume"); paused = false; }
        if (blank && Valid()) await Call("return-all");
        bool move = blank || !Valid() || opening;
        await Prepare(blank);
        if (!Valid()) throw new Exception("测试窗口已变化");
        if (move) await Call("move", "--window", handle.ToString(), "--pid", target.ToString(), "--display", "virtual", "--fit");
    }
    public async Task CloseScreen()
    {
        Active = true; Signal();
        Status = "正在关闭工作屏"; Detail = "继续滑动两秒，或保持输入";
        bool track = Name != "" && IsOpen;
        Motion.Phase = 3;
        using var tail = new CancellationTokenSource();
        var counter = track ? Task.Run(() => Motion.Watch(0, tail.Token, _ => { })) : Task.CompletedTask;
        if (closed != null && !closed.WaitOne(6000))
        {
            tail.Cancel(); await counter;
            Status = "工作屏未确认关闭"; Detail = "请再次点击关闭工作屏"; Active = false; return;
        }
        ScreenState = "主屏";
        if (track) await Task.Delay(2000);
        tail.Cancel(); await counter;

        DisposeHandles();
        Status = "工作屏已关闭"; Detail = "可以停止滑动了"; Active = false;
        if (track) Save();
    }
    public async Task Run(bool fresh, bool diagnostics, bool typing, int seconds, Action focus, bool onlyOpen, TouchpadSlide? slide)
    {
        stop.Dispose(); monitor.Dispose();
        stop = new(); monitor = new(); Motion = new(); Losses = 0; Result = ""; Route = "自动"; Active = true;
        Status = "正在准备"; Detail = "检查工作屏和测试画布";
        Name = onlyOpen ? "" : "trial-" + DateTime.Now.ToString("yyyyMMdd-HHmmss-fff");
        Mode = $"{(typing ? "打字" : "滑动")}  目标 {seconds}s  详细诊断 {(diagnostics ? "开" : "关")}";
        Task? watcher = null;
        Task? sliding = null;
        using var untilDone = CancellationTokenSource.CreateLinkedTokenSource(stop.Token, monitor.Token);
        if (slide != null) Mode = Mode.Replace("滑动", "自动滑动");
        try
        {
            await EnsureOpen(fresh);
            if (onlyOpen) { Status = "画布已就绪"; Detail = "选择时长，点击开始"; return; }
            watcher = Task.Factory.StartNew(() => Motion.Watch(target, monitor.Token, Exit), CancellationToken.None, TaskCreationOptions.LongRunning, TaskScheduler.Default);
            var temp = Path.Combine(Logs, Name + ".png");
            await Call("capture", "--window", handle.ToString(), "--output", temp);
            string path;
            try
            {
                using var b = new Bitmap(temp);
                path = Circles(b.Width, b.Height, seconds);
                int white = 0;
                for (int y = b.Height / 2 - 160; y < b.Height / 2 + 270; y += 18)
                    for (int x = b.Width / 2 - 100; x < b.Width / 2 + 340; x += 18)
                        if (b.GetPixel(x, y).GetBrightness() > .97) white++;
                if (white < 240) throw new Exception("请换新画布或关闭画图弹窗");
            }
            finally { File.Delete(temp); }
            if (slide == null) focus();
            Motion.Phase = 0;
            if (slide != null) sliding = Task.Factory.StartNew(() =>
            {
                try { slide.Run(untilDone.Token); }
                catch (Exception e) { Cancel(e.Message); }
            }, CancellationToken.None, TaskCreationOptions.LongRunning, TaskScheduler.Default);
            for (int t = 3; t > 0; t--)
            {
                Status = $"{t} 秒后开始画圈";
                Detail = slide != null ? "正在模拟单指滑动，按 Esc 退出" : typing ? "现在开始在下方打字，试试中文选字和退格" : "现在开始单指左右滑动，尽量不要抬手";
                await Task.Delay(1000, stop.Token);
            }
            if (!Valid()) throw new Exception("测试窗口已变化");
            var seen = await Call("observe", "--window", handle.ToString());
            string rev = seen["revision"]?.ToString() ?? throw new Exception("未取得窗口状态");
            string[] args = ["drag", "--window", handle.ToString(), "--revision", rev, "--path", path];
            Motion.Phase = 1;
            Status = $"正在画圈 · 约 {seconds} 秒";
            Detail = slide != null ? "自动滑动中，请保持面板可见" : typing ? "保持输入，留意有没有漏字或丢失焦点" : "继续滑动，试试慢移、加速和换向";
            var report = await Call(diagnostics ? [.. args, "--motion-stats"] : args);
            Route = report["route"]?.ToString() ?? "自动"; round++;
            bool stalled = report["input"]?["touchpad_stalled"]?.GetValue<bool>() == true;
            Result = stalled ? "本轮检测到指针停滞" : "本轮完成";
            Motion.Phase = 2;
            for (int t = 7; t > 0; t--)
            {
                Status = $"收笔观察 · 还剩 {t} 秒";
                Detail = slide != null ? "正在测量收笔后的指针响应" : typing ? "继续打字，观察输入是否顺畅" : "继续滑动，感受收笔后的变化";
                await Task.Delay(1000, stop.Token);
            }
        }
        catch (OperationCanceledException) { if (Result == "") Result = "已停止"; }
        catch (Exception e) { Result = e.Message; if (!IsOpen || e is TimeoutException) Signal(); }
        finally
        {
            monitor.Cancel();
            if (sliding != null) await sliding;
            if (watcher != null) await watcher;
            if (!onlyOpen || Result != "")
            {
                Status = Result.StartsWith("本轮") ? "可以停了" : "已停止";
                Detail = Result;
            }
            if (closing) await CloseScreen();
            if (!onlyOpen) Save();
            Active = false;
        }
    }
    void Save() => File.WriteAllText(Path.Combine(Logs, Name + ".txt"), Summary());
    public string Summary() => $"{DateTime.Now:yyyy-MM-dd HH:mm:ss}  {Name}  {Build}  {Route}  {Result}\n{Mode}\n{Motion.Snapshot()}\n画图进入前台 {(Motion.Front ? "是" : "否")}   输入区失焦 {Losses} 次   {ScreenState}";
}
