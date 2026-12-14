using System.Diagnostics;
using System.Drawing.Imaging;
using System.Runtime.InteropServices;
using ScreenLab;
using static ScreenLab.Native;
using static LiteControl.Problem;

namespace LiteControl;

internal sealed partial class Engine : IAsyncDisposable
{
    delegate void EventCallback(nint hook, uint evt, nint window, int obj, int child, uint thread, uint time);
    [DllImport("user32")] static extern nint SetWinEventHook(uint first, uint last, nint module, EventCallback callback, uint pid, uint thread, uint flags);
    [DllImport("user32")] static extern bool UnhookWinEvent(nint hook);
    readonly EventCallback onForeground;
    readonly nint hook;
    readonly Dictionary<nint, Target> targets = [];
    readonly Stopwatch idle = Stopwatch.StartNew();
    readonly System.Windows.Forms.Timer timer = new() { Interval = 120 };
    string? session;
    EventWaitHandle? interrupt, turnEnded, displayClosed;
    string? instance;
    Problem? displayFailure;
    Screen? work;
    Driver? driver;
    string? pauseReason;
    long foregroundEntries;
    bool closed;
    internal bool MayHaveActed { get; private set; }
    internal bool Stopping { get; private set; }
    // Peek does not extend a lease. Never impose a wall-clock limit on bound
    // work or an active Lite process, including human approval waits.
    internal bool Expired => turnEnded?.WaitOne(0) == true || hostProcess?.HasExited == true ||
        (session == null && idle.Elapsed.TotalSeconds >= 30) ||
        (hostProcess == null && targets.Count == 0 && idle.Elapsed.TotalMinutes >= 15);
    internal Engine()
    {
        onForeground = (_, _, h, _, _, _, _) =>
        {
            // Activation is an observation, not evidence of human intent. A posted
            // click can activate its target for less than one timer interval.
            if (h != 0 && targets.ContainsKey(h)) foregroundEntries++;
        };
        hook = SetWinEventHook(3, 3, 0, onForeground, 0, 0, 0);
        timer.Tick += (_, _) => CheckInterrupts();
        timer.Start();
    }
    void CheckInterrupts()
    {
        if (interrupt?.WaitOne(0) == true) Pause("paused_by_user");
        else if (work != null && !Screen.AllScreens.Any(s => s.DeviceName == work.DeviceName && s.Bounds == work.Bounds && !s.Primary))
            Pause("display_changed");
    }
    void Pause(string why)
    {
        if (pauseReason != null) return;
        pauseReason = why;
        overview = null;
        frames.Clear();
        foreach (var t in targets.Values) t.Invalidate();
    }
    void Guard()
    {
        CheckInterrupts();
        Check(pauseReason == null, "paused", pauseReason ?? "");
        Check(!Expired, "expired", "Workspace expired");
    }
    static object[] Displays(Screen? work) => Screen.AllScreens.Select(s => (object)new
    {
        id = Win.DisplayId(s),
        primary = s.Primary,
        owned_virtual = s.DeviceName == work?.DeviceName,
        bounds = Win.Box(s.Bounds),
        working_area = Win.Box(s.WorkingArea)
    }).ToArray();
    static object Capabilities() => new
    {
        window_capture = true,
        virtual_display = true,
        display_actions = new[] { "observe", "capture", "select", "click", "scroll" },
        independent_pointer = File.Exists(
        Path.Combine(AppContext.BaseDirectory, "cua-driver.exe")),
        uia = true,
        window_messages = true,
        background_path = true,
        work_screen_pen = OperatingSystem.IsWindowsVersionAtLeast(10, 0, 17763) && Environment.Is64BitProcess,
        foreground_fallback = false,
        coordinate_space = "client_physical_px",
        requires_revision = true
    };
    internal static object Offline(Request request) => request.Command switch
    {
        "windows" => Win.Windows(request),
        "displays" => new { ok = true, displays = Displays(null) },
        _ => new { ok = true, version = Request.Version, running = false, driver_installed = VirtualDisplay.Instance != null, capabilities = Capabilities() }
    };
    void RetireClosedTargets()
    {
        foreach (var target in targets.Values.Where(t => !t.Live).ToArray())
        {
            frames.Remove(target.H);
            targets.Remove(target.H);
            target.Dispose();
        }
        if (targets.Count == 0 && routeMode == "work") routeMode = "idle";
    }

    void Present(Target target)
    {
        if (work == null || !target.Moved) return;
        if (targets.Count < 2) return;
        target.Valid();
        var layout = Layout.Read(target.H);
        if (!work.Bounds.Contains(layout.Client)) return;
        bool Covered() => Layers(work.Bounds).TakeWhile(layer => layer.Target != target)
            .Any(layer => layer.Layout.Bounds.IntersectsWith(layout.Bounds));
        if (!Covered()) return;
        // Leave the foreground app alone. Reordering the selected work window
        // avoids delivering a click to the other app at the same point.
        RaiseWithoutFocus(target.H);
        // HWND_TOP can succeed without changing the actual stacking order.
        if (Covered() && !IsTopmost(target.H)) RevealForHandoff(target.H);
        Guard();
        Check(!Covered(), "occluded", "Another managed window still covers the target. Capture the work display again.");
        Check(target.Live && Layout.Read(target.H) == layout, "stale_observation", "Window changed during switch.");
    }

    object Status()
    {
        CheckInterrupts();
        var entries = new List<object>();
        foreach (var t in targets.Values)
        {
            try { t.Refresh(); entries.Add(t.Info()); }
            catch (Problem e) { entries.Add(new { window = (long)t.H, pid = t.Id, unavailable = e.Code }); }
        }
        return new
        {
            ok = true,
            version = Request.Version,
            running = true,
            route = routeMode,
            fallback = fallback,
            display_issue = displayFailure?.Message,
            diagnostic = displayFailure?.Diagnostic,
            paused = pauseReason != null,
            reason = pauseReason,
            foreground_entries = foregroundEntries,
            displays = Displays(work),
            windows = entries,
            display_active = work != null,
            driver_installed = VirtualDisplay.Instance != null,
            capabilities = Capabilities()
        };
    }
    async Task<object> Start(Request q)
    {
        if (session == null)
        {
            if (Environment.GetEnvironmentVariable("LITE_CONTROL_SCOPED") == "1")
            {
                turnEnded = EventWaitHandle.OpenExisting(@"Local\HermesLite-End-" + q.Session);
                EventWaitHandle.TryOpenExisting(@"Local\HermesLite-Closed-" + q.Session, out displayClosed);
                Check(!turnEnded.WaitOne(0), "turn_ended", "Computer use ended");
            }
            session = q.Session;
            interrupt = new EventWaitHandle(false, EventResetMode.ManualReset, Worker.PauseName(session));
        }
        if (q.Has("virtual") && work == null)
        {
            Guard();
            try
            {
                var id = VirtualDisplay.Instance ?? throw new Problem("driver_required", "Install the work display driver from Lite settings first.");
                displayClosed?.Reset();
                work = await Topology.Open(id, () => instance = id);
                instance = id;
            }
            catch (Exception error)
            {
                var report = Topology.Diagnose();
                var code = (error as Problem)?.Code ?? "display_unavailable";
                var win32 = (error as System.ComponentModel.Win32Exception)?.NativeErrorCode;
                string detail = win32 == null ? error.Message : $"Win32 {win32}: {error.Message}";
                if (instance != null)
                {
                    try
                    {
                        await Topology.Hide(instance);
                        instance = null;
                    }
                    catch (Exception cleanup) { detail += $" Cleanup failed: {cleanup.Message}"; }
                }
                if (instance == null) displayClosed?.Set();
                displayFailure = new Problem(code, $"{detail} {report.Summary} Use lite-control diagnose for details.")
                    { Diagnostic = report with { Win32 = win32 ?? report.Win32 } };
                throw displayFailure;
            }
            displayFailure = null;
            retryDisplayAfter = 0; fallback = null;
        }
        return Status();
    }
    Screen Destination(string id)
    {
        if (id == "virtual")
        {
            Check(work != null && instance != null && Topology.IsOwned(work, instance), "virtual_unavailable", "Start with --virtual or select an attached monitor");
            return work!;
        }
        return Screen.AllScreens.FirstOrDefault(s => Win.DisplayId(s) == id || (id == "primary" && s.Primary)) ??
            throw new Problem("display_missing", "Display not active");
    }
    Target Binding(Request q) => targets.TryGetValue(q.Window, out var target) ? target :
        throw new Problem("not_attached", "Attach a matching PID and window first");
    async Task<object> Bind(Request q)
    {
        Guard();
        var display = q.Command == "move" ? Destination(q.Need("display")) : null;
        var h = q.Window;
        int pid = q.Number("pid", 1);
        Check(hostProcess?.Id != pid, "invalid_target", "Cannot hand over Lite itself");
        if (!targets.TryGetValue(h, out var target))
        {
            target = new Target(pid, h); targets.Add(h, target);
        }
        Check(target.Id == pid && target.Live, "target_changed", "Window identity mismatch");
        if (display == null) target.Refresh();
        if (display != null)
        {
            MayHaveActed = true;
            await target.Move(display);
            // Windows can restore an unrelated window over the new work area
            // when the display reconnects. Only raise the requested window.
            if (display == work && target.Live && !IsTopmost(h) && !target.CenterVisible())
            {
                Guard();
                target.Valid();
                RevealForHandoff(h);
                await Task.Delay(100);
                target.Refresh();
            }
        }
        CheckInterrupts();
        return new { ok = true, target = target.Info(), paused = pauseReason != null, reason = pauseReason, recapture_required = true };
    }

    async Task<object> Release(Request q)
    {
        var t = Binding(q);
        if (q.Has("display"))
        {
            Guard();
            Check(t.Id == q.Number("pid", 1) && t.Moved && t.Live && work != null &&
                work.Bounds.Contains(Win.Client(t.H)), "target_changed", "Choose a managed work window.");
            MayHaveActed = true;
            await t.HandToUser();
        }
        else
        {
            MayHaveActed = true;
            await t.Return();
        }
        object result = q.Has("display")
            ? new { ok = true, released = (long)t.H, center_visible = t.CenterVisible(), topmost = t.Live && IsTopmost(t.H) }
            : new { ok = true, released = (long)t.H };
        frames.Remove(t.H); targets.Remove(t.H); t.Dispose();
        return result;
    }
    internal async Task<object> Dispatch(Request q)
    {
        MayHaveActed = false;
        if (session != null && session != q.Session && Expired)
            throw new Problem("worker_draining", "Returning windows from the previous turn");
        Check(session == null || session == q.Session, "workspace_busy", "A different session owns this workspace");
        RetireClosedTargets();
        if (q.Command is not ("peek" or "status" or "windows" or "displays") &&
            !(q.Has("display") && q.Command is "click" or "scroll" or "select"))
            overview = null;
        if (q.Command == "peek") return session == null ? Offline(q) : Status();
        idle.Restart();
        if (q.Command == "gate") return await Route(q);
        if (q.Command == "desktop")
        {
            Guard();
            Check(work != null && routeMode != "main", "virtual_unavailable", "Capture a work window first.");
            var view = ObserveDisplay();
            var png = ScreenPixels(view.Area);
            Describe(view, null);
            return new { ok = true, png, width = view.Area.Width, height = view.Area.Height };
        }
        if (q.Command == "frame") return await Frame(q);
        if (q.Command == "start") return await Start(q);
        if (session == null && q.Command is "windows" or "displays" or "status") return Offline(q);
        Check(session != null, "not_started", "Use start first");
        switch (q.Command)
        {
            case "takeback": Pause("paused_by_user"); return await ReturnAll();
            case "return-all": return await ReturnAll();
            case "status": return Status();
            case "windows": return Win.Windows(q);
            case "displays": return new { ok = true, displays = Displays(work) };
            case "stop":
                Stopping = true; MayHaveActed = true;
                await Shutdown();
                return new { ok = true, stopped = true };
            case "pause": Pause("paused_by_user"); return Status();
            case "resume":
                interrupt!.Reset(); pauseReason = null; frames.Clear(); Guard();
                foreach (var item in targets.Values) item.Invalidate();
                return Status();
            case "release": return await Release(q);
            case "attach": case "move": return await Bind(q);
        }
        Guard();
        if (q.Has("display")) return await DisplayAction(q);
        var t = Binding(q);
        t.Refresh();
        if (t.Moved && work != null && Bridge.Only)
            Check(work.Bounds.Contains(t.Current.Client), "target_changed", "Window left the work screen. Recapture after returning it.");
        if (q.Command is "capture" or "observe" or "inspect") Present(t);
        if (q.Command == "capture") return await Capture(q, t);
        if (q.Command is "observe" or "inspect")
        {
            var revision = t.Observe();
            object? fields = q.Command == "inspect" ? await WindowProbe.Inspect(t, q.Has("labels")) : null;
            Guard();
            return new { ok = true, revision, target = t.Info(), fields };
        }
        t.Match(q);
        Present(t);
        if (q.Command == "cursor")
        {
            Point p = Messages.Absolute(t, Messages.PointOf(q));
            if (driver == null)
            {
                var fresh = new Driver();
                try { await fresh.Start(CancellationToken.None); driver = fresh; }
                catch { await fresh.DisposeAsync(); throw; }
            }
            Guard(); t.Match(q);
            await driver.Move(p, CancellationToken.None);
            Guard(); t.Match(q);
            return new { ok = true, window = (long)t.H, screen_x = p.X, screen_y = p.Y, revision = t.Revision };
        }
        return await Act(q, t);
    }

    static byte[] ScreenPixels(Rectangle area)
    {
        Check(area.Width > 0 && area.Height > 0 && (long)area.Width * area.Height <= 40000000, "capture_size", "Invalid screen size");
        using var image = new Bitmap(area.Width, area.Height, PixelFormat.Format24bppRgb);
        using (var g = Graphics.FromImage(image))
            g.CopyFromScreen(area.Location, Point.Empty, area.Size, CopyPixelOperation.SourceCopy);
        using var data = new MemoryStream();
        image.Save(data, ImageFormat.Png);
        return data.ToArray();
    }
    async Task<object> Capture(Request q, Target? t)
    {
        string output = q.Need("output");
        Check(!output.StartsWith(@"\\") && !output[2..].Contains(':') && !File.Exists(output),
            "invalid_output", "Choose a new local PNG filename");
        var rev = t?.Observe();
        var view = t == null ? ObserveDisplay() : null;
        var area = t?.Current.Client ?? view!.Area;
        Check(area.Width > 0 && area.Height > 0 && (long)area.Width * area.Height <= 40000000, "capture_size", "Invalid capture area");
        var png = t == null ? ScreenPixels(area) : await WindowProbe.Snapshot(t, area.Size);
        Guard();
        if (t != null) Check(!t.Refresh(), "stale_observation", "Target moved during capture");
        var description = view == null ? null : Describe(view, output);
        using var stream = new FileStream(output, FileMode.CreateNew, FileAccess.Write, FileShare.None);
        stream.Write(png);
        return description ?? new { ok = true, path = output, width = area.Width, height = area.Height, scope = "client", revision = rev, target = t?.Info() };
    }

    async Task<object> Act(Request q, Target t)
    {
        Check(q.IsInput, "unknown_command", "Action unavailable");
        var saved = t.Current;
        long entries = foregroundEntries;
        void Verify()
        {
            Guard(); t.Valid();
            Check(Layout.Read(t.H) == saved, "target_changed", "Coordinates changed");
        }
        void Begin()
        {
            Verify();
            t.Match(q); t.Invalidate(); MayHaveActed = true;
        }
        string effect;
        string route = "window_message";
        switch (q.Command)
        {
            case "scroll": effect = await Messages.Scroll(t, q, Begin, Verify); break;
            case "click":
            case "drag":
                var points = q.Command == "click" ? new List<Point> { Messages.PointOf(q) } : Stroke.Parse(q.Need("path"));
                if (q.Options.GetValueOrDefault("via") == "pen")
                {
                    Check(t.Moved && work != null && work.Bounds.Contains(saved.Client) &&
                        instance != null && Topology.IsOwned(work, instance), "virtual_unavailable", "Pen requires a visible window on the work display.");
                    route = "work_pen";
                    effect = await WorkPen.Draw(t, points, Begin, Verify);
                }
                else
                {
                    Check(!q.Has("via") || q.Need("via") == "message", "invalid_method", "Choose message or pen.");
                    effect = await Messages.Gesture(t, points, Begin, Verify);
                }
                break;
            case "invoke": (effect, route) = await WindowProbe.Act(t, q, Begin); break;
            case "type":
                string text = q.Need("text");
                Check(text.Length is > 0 and <= 1024 && !text.Any(char.IsControl), "invalid_text", "Use a single line of up to 1024 characters");
                var via = q.Options.GetValueOrDefault("via", "auto");
                Check(via is "uia" or "auto" || via == "message" && !q.Has("field"), "invalid_method", "Use uia with --field or explicit message without --field");
                if (via == "message") effect = await Messages.Type(t, text, Begin, Verify);
                else (effect, route) = await WindowProbe.Act(t, q, Begin);
                break;
            default: throw new Problem("unknown_command", "Unrecognized input");
        }
        await Task.Delay(145);
        CheckInterrupts();
        return new
        {
            ok = true,
            action = q.Command,
            window = (long)t.H,
            route,
            effect,
            paused = pauseReason != null,
            reason = pauseReason,
            foreground_entries = foregroundEntries - entries,
            recapture_required = true
        };
    }
    async Task Shutdown()
    {
        if (closed) return;
        closed = true; timer.Stop();
        var errors = new List<string>();
        foreach (var t in targets.Values.Reverse())
        {
            try { await t.Return(); }
            catch (Exception ex) { errors.Add(ex.Message); }
            finally { t.Dispose(); }
        }
        targets.Clear();
        if (driver != null) try { await driver.DisposeAsync(); } catch (Exception ex) { errors.Add(ex.Message); }
        if (instance != null)
        {
            try { await Topology.Hide(instance); }
            catch (Exception ex) { errors.Add(ex.Message); }
        }
        Check(errors.Count == 0, "cleanup_incomplete", string.Join(" / ", errors));
    }
    public async ValueTask DisposeAsync()
    {
        try { await Shutdown(); }
        finally
        {
            displayClosed?.Set();
            displayClosed?.Dispose();
            timer.Dispose(); turnEnded?.Dispose(); hostProcess?.Dispose(); interrupt?.Dispose(); if (hook != 0) UnhookWinEvent(hook); GC.KeepAlive(onForeground);
        }
    }
}
