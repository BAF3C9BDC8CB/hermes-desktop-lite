using System.Diagnostics;
using System.Runtime.InteropServices;
using System.ComponentModel;
using System.IO.Pipes;
using System.Security.Principal;
using System.Text;
using System.Text.Json;
using ScreenLab;

namespace LiteControl;

internal static class Program
{
    [STAThread]
    static int Main(string[] args)
    {
        Application.SetHighDpiMode(HighDpiMode.PerMonitorV2);
#if LITECUA
        Standalone.Configure();
#endif
        if (args is ["--manage-display", var p, var operation] && int.TryParse(p, out int parent))
            return VirtualDisplay.Admin(parent, operation);
        if (args is ["--worker"]) return Worker.Run();
        // Console code pages are shared with sibling programs in the same shell.
        if (Console.IsOutputRedirected)
            Console.SetOut(new StreamWriter(Console.OpenStandardOutput(), new UTF8Encoding(false)) { AutoFlush = true });
        try
        {
            if (args is ["help" or "--help", "request"] or ["request", "--help" or "-h"])
            {
                Console.WriteLine(Wire.Encode(new { ok = true, request = Request.RequestHelp() }));
                return 0;
            }
#if LITECUA
            if (Standalone.Handle(args) is int code) return code;
#endif
            if (args.Length == 0 || args[0] is "help" or "--help") { Console.WriteLine(Wire.Encode(Request.Help())); return 0; }
            if (args is ["--window-probe", var host] && int.TryParse(host, out int hostId))
                return Task.Run(() => WindowProbe.Run(hostId)).GetAwaiter().GetResult();
            if (args is ["--lite-watch", var label, var view]) return Watcher.Run(label, view == "preview");
            if (args is ["--gateway", ..]) return GatewayEndpoint.Run(args[1..]);
            if (args is ["--close-idle-display"] && Bridge.Label == null)
                return Worker.CloseIdleDisplay();
            if (args is ["driver-restart"] or ["driver-repair"])
            {
                bool repair = args[0] == "driver-repair";
                Problem.Check(Bridge.Label == null, "local_only", "Use the local display settings to manage the driver.");
                Problem.Check(!Worker.Running(), "workspace_busy", "Close the work screen first.");
                var before = Topology.Diagnose();
                Problem.Check(repair ? before.CanRepair : before.CanRestart, "restart_unavailable", "Check the work display diagnostics.");
                VirtualDisplay.Manage(repair ? "repair" : "restart").GetAwaiter().GetResult();
                var report = Topology.Diagnose();
                for (int i = 0; i < 25 && report.State is not ("active" or "ready"); i++)
                {
                    Thread.Sleep(400);
                    report = Topology.Diagnose();
                }
                if (report.State == "active" && report.Instance is string restarted && !Worker.Running())
                {
                    Topology.Hide(restarted).GetAwaiter().GetResult();
                    report = Topology.Diagnose();
                }
                Console.WriteLine(Wire.Encode(new { ok = true, diagnostic = report }));
                return 0;
            }
            if (args is ["driver-install"] or ["driver-uninstall"])
            {
                Problem.Check(Bridge.Label == null, "local_only", "Use Lite settings to change drivers.");
                Problem.Check(!Worker.Running(), "workspace_busy", "Close the work screen first.");
                bool remove = args[0] == "driver-uninstall";
                if (remove && VirtualDisplay.Instance is string old) Topology.Hide(old).GetAwaiter().GetResult();
                bool fresh = VirtualDisplay.Instance == null;
                VirtualDisplay.Manage(remove ? "remove" : "install").GetAwaiter().GetResult();
                if (!remove && fresh && VirtualDisplay.Instance is string installed)
                {
                    Thread.Sleep(1100);
                    Topology.Hide(installed).GetAwaiter().GetResult();
                }
                Console.WriteLine(Wire.Encode(new { ok = true, driver_installed = VirtualDisplay.Instance != null }));
                return 0;
            }
            var request = Request.Parse(args);
            Problem.Check(request.Command != "gate", "invalid_command", "Use the gateway endpoint.");
            if (Bridge.Label is string binding)
            {
                request.Options["session"] = binding;
                Problem.Check(!request.Has("gesture-panel") && request.Options.GetValueOrDefault("via") != "desktop",
                    "local_only", "Interactive diagnostics are local-only.");
                if (request.Command == "resume" && Environment.GetEnvironmentVariable("LITE_CONTROL_OPERATOR") != "1")
                    throw new Problem("user_takeover", "Use the Lite controls to hand the screen back.");
                if (Bridge.Only && request.Command == "move" && request.Need("display") != "virtual")
                    throw new Problem("work_screen_only", "Select the virtual display");
                if (Bridge.Only && request.Command == "attach")
                    throw new Problem("work_screen_only", "Move the window to the virtual display first");
            }
            request.Validate();
            if (request.Command == "diagnose")
            {
                Console.WriteLine(Wire.Encode(new { ok = true, diagnostic = Topology.Diagnose() }));
                return 0;
            }
            if (request.Command == "capture" && request.Has("output")) request.Options["output"] = Path.GetFullPath(request.Need("output"));
            string response = Client(request).GetAwaiter().GetResult();
            using var doc = JsonDocument.Parse(response);
            Console.WriteLine(response);
            return doc.RootElement.GetProperty("ok").GetBoolean() ? 0 : 1;
        }
        catch (Exception e) { Console.WriteLine(Wire.Encode(Wire.Error(e))); return 1; }
    }

    [StructLayout(LayoutKind.Sequential)]
    struct StartupInfo
    {
        public int size;
        public nint reserved, desktop, title;
        public uint x, y, width, height, cols, rows, fill, flags;
        public ushort show, extra;
        public nint buffer, input, output, error;
    }
    [StructLayout(LayoutKind.Sequential)]
    struct ChildInfo { public nint process, thread; public uint pid, tid; }
    [DllImport("kernel32", CharSet = CharSet.Unicode, SetLastError = true)]
    static extern bool CreateProcessW(string path, StringBuilder line, nint proc, nint thread, bool inherit,
        uint flags, nint env, string directory, ref StartupInfo startup, out ChildInfo child);
    [DllImport("kernel32")] static extern bool CloseHandle(nint handle);
    static void Launch()
    {
        // An inherited stdout keeps PowerShell command substitution open for the worker's lifetime.
        var start = new StartupInfo { size = Marshal.SizeOf<StartupInfo>() };
        string exe = Environment.ProcessPath!;
        var line = new StringBuilder("\"" + exe + "\" --worker");
        if (!CreateProcessW(exe, line, 0, 0, false, 0x08000000, 0, AppContext.BaseDirectory, ref start, out var child))
            throw new Win32Exception();
        CloseHandle(child.thread);
        CloseHandle(child.process);
    }
    internal static async Task<string> Client(Request request)
    {
        var packet = Wire.Encode(request);
        Problem.Check(Encoding.UTF8.GetByteCount(packet) <= Request.Limit, "size_limit", "Request too large");
        if (request.Command is "pause" or "stop" or "takeback") Worker.Interrupt(request.Session);
        var reply = await Exchange(request, packet);
        if (request.Command is not ("gate" or "start")) return reply;
        using var doc = JsonDocument.Parse(reply);
        var result = doc.RootElement;
        // Only a pre-dispatch rejection can be retried. Never replay uncertain input.
        if (result.TryGetProperty("code", out var code) && code.GetString() == "worker_draining" &&
            result.GetProperty("effect").GetString() == "not_attempted")
            return await Exchange(request, packet);
        return reply;
    }
    static async Task<string> Exchange(Request request, string packet)
    {
        using var pipe = new NamedPipeClientStream(".", Worker.PipeName, PipeDirection.InOut,
            PipeOptions.Asynchronous | PipeOptions.CurrentUserOnly, TokenImpersonationLevel.Identification);
        // A previous turn may still own the singleton while returning its windows.
        var connecting = Stopwatch.StartNew();
        while (!pipe.IsConnected)
        {
            try { await pipe.ConnectAsync(250); }
            catch (TimeoutException) when (connecting.ElapsedMilliseconds < 6000)
            {
                if (Worker.Running())
                {
#if LITECUA
                    if (connecting.ElapsedMilliseconds > 1800 && !Worker.StandaloneRunning())
                        throw new Problem("workspace_busy", "Another desktop client owns the work screen.");
#endif
                    continue;
                }
                if (request.Command is "status" or "displays" or "windows" or "peek") return Wire.Encode(Engine.Offline(request));
                Problem.Check(request.Command is "start" or "gate", "not_started", "Start a local workspace first");
                Launch();
                await pipe.ConnectAsync(6000);
            }
        }
        using var timeout = new CancellationTokenSource(TimeSpan.FromSeconds(request.Has("gesture-panel") ? 130 : request.Command == "stop" ? 45 : 20));
        try
        {
            await Wire.Write(pipe, packet, timeout.Token);
            // A sequence runs several individually bounded gestures. Dropping
            // the client pipe interrupts the worker instead of orphaning input.
            if (request.Command == "sequence") timeout.CancelAfter(Timeout.InfiniteTimeSpan);
            return await Wire.Read(pipe, (request.Feedback || request.Command is "gate" or "frame" or "desktop" or "capture" or "inspect" ? 32 : 2) * 1024 * 1024, timeout.Token);
        }
        catch (Exception e) when (e is IOException or OperationCanceledException)
        {
            return Wire.Encode(Wire.Error(new Problem("transport_lost", "Check status and observe before continuing. No automatic replay."), true));
        }
    }
}

internal static class Worker
{
    // Both products use the same signed adapter. A shared mutex prevents two
    // owners. Separate pipe names prevent crossover between their clients.
    static readonly string Desktop = $"HermesLiteControl-v2-{Process.GetCurrentProcess().SessionId}-{WindowsIdentity.GetCurrent().User!.Value}";
#if LITECUA
    internal static readonly string PipeName = "LiteCUA-" + Desktop;
#else
    internal static readonly string PipeName = Desktop;
#endif
    private static string MutexName => @"Local\" + Desktop;
    internal static string PauseName(string session) => @"Local\" + PipeName + "-pause-" + session;
    internal static int CloseIdleDisplay()
    {
        using var singleton = new Mutex(false, MutexName, out bool first);
        if (first) Topology.CloseIdleDisplay().GetAwaiter().GetResult();
        return 0;
    }
    internal static bool Running()
    {
        if (!Mutex.TryOpenExisting(MutexName, out var mutex)) return false;
        mutex.Dispose(); return true;
    }
    internal static void Interrupt(string session)
    {
        if (EventWaitHandle.TryOpenExisting(PauseName(session), out var stop))
        {
            using (stop) stop.Set();
        }
    }
#if LITECUA
    internal static bool StandaloneRunning()
    {
        if (!Mutex.TryOpenExisting(@"Local\" + PipeName, out var app)) return false;
        app.Dispose();
        return true;
    }
#endif
    internal static int Run()
    {
#if LITECUA
        using var app = new Mutex(false, @"Local\" + PipeName);
#endif
        using var singleton = new Mutex(false, MutexName, out bool first);
        if (!first) return 2;
        return Pump(Listen);
    }
    internal static int Pump(Func<Task> listen)
    {
        using var context = new ApplicationContext();
        SynchronizationContext.SetSynchronizationContext(new WindowsFormsSynchronizationContext());
        using var starter = new System.Windows.Forms.Timer { Interval = 15 };
        int code = 1;
        starter.Tick += async (_, _) =>
        {
            starter.Stop();
            try { await listen(); code = 0; }
            catch (Exception e) { Console.Error.WriteLine(e.Message); code = 1; }
            finally { context.ExitThread(); }
        };
        starter.Start();
        Application.Run(context);
        return code;
    }
    static async Task Listen()
    {
        await using var engine = new Engine();
        while (!engine.Stopping && !engine.Expired)
        {
            using var pipe = new NamedPipeServerStream(PipeName, PipeDirection.InOut, 1, PipeTransmissionMode.Byte,
                PipeOptions.Asynchronous | PipeOptions.CurrentUserOnly);
            // Keep one pending accept while idle. Replacing it on every poll
            // races a client that has just connected to the old pipe.
            using var shutdown = new CancellationTokenSource();
            var connection = pipe.WaitForConnectionAsync(shutdown.Token);
            while (!connection.IsCompleted && !engine.Expired)
                await Task.WhenAny(connection, Task.Delay(250));
            if (!connection.IsCompleted) shutdown.Cancel();
            try { await connection; }
            catch (OperationCanceledException) when (shutdown.IsCancellationRequested) { break; }
            string output;
            try
            {
                using var timeout = new CancellationTokenSource(4000);
                var frame = await Wire.Read(pipe, Request.Limit, timeout.Token);
                var req = JsonSerializer.Deserialize<Request>(frame, Wire.Json) ?? throw new InvalidDataException();
                req.Validate();
                if (req.Command is "sequence" or "gate")
                {
                    using var monitor = new CancellationTokenSource();
                    var disconnected = pipe.ReadAsync(new byte[1].AsMemory(), monitor.Token).AsTask();
                    engine.SequenceConnection = disconnected;
                    try { output = Wire.Encode(await engine.Dispatch(req)); }
                    finally
                    {
                        engine.SequenceConnection = null;
                        monitor.Cancel();
                        try { await disconnected; }
                        catch (Exception e) when (e is OperationCanceledException or IOException) { /* Request ended. */ }
                    }
                }
                else output = Wire.Encode(await engine.Dispatch(req));
            }
            catch (Exception e) { output = Wire.Encode(Wire.Error(e, engine.MayHaveActed)); }
            try
            {
                using var timeout = new CancellationTokenSource(4000);
                await Wire.Write(pipe, output, timeout.Token);
            }
            catch (Exception e) when (e is IOException or OperationCanceledException) { /* Client may have left. Never replay. */ }
        }
    }
}
