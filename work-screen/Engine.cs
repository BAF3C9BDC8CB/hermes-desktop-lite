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
    readonly PenCursor penCursor = new();
    MotionStats? motion;
    bool padAssist, requestedPad;
    readonly System.Windows.Forms.Timer timer = new() { Interval = 120 };
    string? session;
    EventWaitHandle? interrupt, turnEnded, displayClosed;
    string? instance;
    Problem? displayFailure;
    Screen? work;
    readonly AgentPointer agentPointer = new();
    bool sharedPointer;
    PointerReturn? hoverReturn;
    long hoverEnds;
    internal void HidePointer() => agentPointer.Hide();
    void FinishHover()
    {
        hoverReturn?.Finish();
        hoverReturn = null;
    }
    string? pauseReason;
    long foregroundEntries;
    bool closed;
    internal bool MayHaveActed { get; private set; }
    internal Task? SequenceConnection { get; set; }
    internal bool Stopping { get; private set; }
    // Peek does not extend a lease. Never impose a wall-clock limit on bound
    // work or an active Lite process, including human approval waits.
#if LITECUA
    Process? OwnerProcess => standaloneOwner;
    bool Ending => stopRequested;
#else
    Process? OwnerProcess => hostProcess;
    bool Ending => turnEnded?.WaitOne(0) == true;
#endif
    internal bool Expired => Ending || OwnerProcess?.HasExited == true ||
        (session == null && idle.Elapsed.TotalSeconds >= 30) ||
        (OwnerProcess == null && targets.Count == 0 && idle.Elapsed.TotalMinutes >= 15);
    internal Engine()
    {
        onForeground = (_, _, h, _, _, _, _) =>
        {
            // Activation is an observation, not evidence of human intent. A posted
            // click can activate its target for less than one timer interval.
            if (h == 0) return;
            if (targets.ContainsKey(h) || transient.ContainsKey(h) || (work != null &&
                targets.ContainsKey(GetAncestor(h, 3)) && Screen.FromHandle(h).DeviceName == work.DeviceName))
                foregroundEntries++;
        };
        hook = SetWinEventHook(3, 3, 0, onForeground, 0, 0, 0);
        timer.Tick += (_, _) =>
        {
            CheckInterrupts();
            if (hoverReturn != null && Environment.TickCount64 >= hoverEnds) FinishHover();
            agentPointer.CheckLayout();
        };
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
        motion?.Cancel();
        FinishHover();
        agentPointer.Hide();
        pauseReason = why;
        seat = null;
        overview = null;
        frames.Clear();
        foreach (var t in targets.Values) t.Invalidate();
    }
    void Guard()
    {
        Check(SequenceConnection?.IsCompleted != true, "client_disconnected", "Sequence client disconnected.");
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
        action_observation = true,
        action_sequence = true,
        inspect_image = true,
        inspect_tree = true,
        foreground_input = Bridge.Label == null,
        control_patterns = true,
        virtual_display = true,
        display_actions = new[] { "observe", "capture", "select", "click", "hover", "scroll", "drag", "right_click", "double_click", "type", "key", "sequence" },
        work_pointer = true,
        mixed_windows = true,
        touchpad_assist = true,
        touchpad_gestures = true,
        independent_pointer = true,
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
            agentPointer.Hide();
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

    object Peek()
    {
        CheckInterrupts();
        // The viewer needs the route and app names, not a new observation of
        // every window's geometry, focus and revision on every poll.
        return new
        {
            ok = true, running = true, route = routeMode, fallback,
            display_issue = displayFailure?.Message,
            paused = pauseReason != null, reason = pauseReason,
            displays = Displays(work), display_active = work != null,
            windows = targets.Values.Select(t => new { window = (long)t.H, app = t.App }).ToArray()
        };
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
            pointer_mode = sharedPointer ? "shared" : "independent",
            route = routeMode,
            fallback = fallback,
            display_issue = displayFailure?.Message,
            diagnostic = displayFailure?.Diagnostic,
            mouse_on_work = work != null && LocalPointer.MouseOn(work.Bounds),
            pad_assist = padAssist,
            pad_mode = requestedPad ? "requested" : "automatic",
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
        if (q.Has("pointer"))
        {
            FinishHover();
            agentPointer.Hide();
            sharedPointer = q.Need("pointer") == "shared";
        }
        if (session == null)
        {
            requestedPad = q.Has("pad-assist");
            if (Environment.GetEnvironmentVariable("LITE_CONTROL_SCOPED") == "1")
            {
                turnEnded = EventWaitHandle.OpenExisting(@"Local\HermesLite-End-" + q.Session);
                EventWaitHandle.TryOpenExisting(@"Local\HermesLite-Closed-" + q.Session, out displayClosed);
                Check(!turnEnded.WaitOne(0), "turn_ended", "Computer use ended");
            }
#if LITECUA
            BindOwner(q);
#endif
            session = q.Session;
            interrupt = new EventWaitHandle(false, EventResetMode.ManualReset, Worker.PauseName(session));
        }
#if LITECUA
        else ValidateOwner(q);
#endif
        if (q.Has("virtual") && work == null)
        {
            requestedPad |= q.Has("pad-assist");
            Guard();
            padAssist = PadSettings.Available(requestedPad);
            try
            {
                var id = VirtualDisplay.Instance ?? throw new Problem("driver_required", "Install the work display driver in the local app first.");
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
                displayFailure = new Problem(code, $"{detail} {report.Summary} Run the diagnose command for details.")
                    { Diagnostic = report with { Win32 = win32 ?? report.Win32 } };
#if LITECUA
                if (hud == null) Stopping = true;
#endif
                throw displayFailure;
            }
            displayFailure = null;
            agentPointer.BindPreview(q.Session);
            retryDisplayAfter = 0; fallback = null;
        }
#if LITECUA
        try { hud ??= new WorkHud(this, session); }
        catch { Stopping = true; throw; }
        routeMode = work == null ? "window" : "work";
#endif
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
        Check(!q.Has("fit") || q.Need("display") == "virtual", "invalid_target", "Fit requires the work display.");
        var h = q.Window;
        int pid = q.Number("pid", 1);
        Check(OwnerProcess?.Id != pid, "invalid_target", "Cannot hand over the controlling process");
        if (!targets.TryGetValue(h, out var target))
        {
            target = new Target(pid, h); targets.Add(h, target);
        }
        Check(target.Id == pid && target.Live, "target_changed", "Window identity mismatch");
        if (display == null) target.Refresh();
        if (display != null)
        {
            seat = null;
            MayHaveActed = true;
            await target.Move(display, q.Has("fit"));
            if (display == work) routeMode = "work";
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
        ClearTransient();
        return result;
    }
    internal async Task<object> Dispatch(Request q)
    {
        MayHaveActed = false;
        if (session != null && session != q.Session && Expired)
            throw new Problem("worker_draining", "Returning windows from the previous turn");
        Check(session == null || session == q.Session, "workspace_busy", "A different session owns this workspace");
        RetireClosedTargets();
        if (q.Command is "move" or "release" or "return-all" or "takeback")
        {
            FinishHover();
            agentPointer.Hide();
        }
        if (q.Command is not ("peek" or "status" or "windows" or "displays") &&
            !(q.Has("display") && (q.IsInput || q.Command == "select")))
            overview = null;
        if (q.Command == "peek") return session == null ? Offline(q) : Peek();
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
        if (q.Feedback) return await WithObservation(q);
        if (q.Command == "sequence") return await Sequence(q);
        if (q.Has("display")) return await DisplayAction(q);
        var t = Binding(q);
        t.Refresh();
#if LITECUA
        if (t.Moved && work != null && routeMode == "work")
#else
        if (t.Moved && work != null && Bridge.Only)
#endif
            Check(work.Bounds.Contains(t.Current.Client), "target_changed", "Window left the work screen. Recapture after returning it.");
        if (q.Command is "capture" or "observe" or "inspect") Present(t);
        if (q.Command == "capture") return await Capture(q, t);
        if (q.Command is "observe" or "inspect")
        {
            var revision = t.Observe();
            if (q.Command == "inspect" && (q.Has("output") || q.Has("inline")))
                return await InspectImage(q, t, revision);
            var inspection = q.Command == "inspect" ? await WindowProbe.Inspect(t, q.Has("labels"), q.Has("tree")) : null;
            Guard();
            return new { ok = true, revision, target = t.Info(), fields = inspection?.Fields, tree = inspection?.Tree };
        }
        t.Match(q);
        Present(t);
        if (q.Command == "read")
        {
            var result = await (t.Probe ?? throw new Problem("unknown_field", "Inspect the window first.")).ReadControl(q);
            Guard(); t.Match(q);
            return result;
        }
        if (q.Command == "cursor")
        {
            Point p = Messages.Absolute(t, Messages.PointOf(q));
            Guard(); t.Match(q);
            bool visible = !sharedPointer || work?.Bounds.Contains(p) == true;
            if (visible) agentPointer.Update(t, p, PointerPhase.Move, work?.Bounds, explicitMove: true);
            else agentPointer.Hide();
            return new { ok = true, window = (long)t.H, screen_x = p.X, screen_y = p.Y, visible, revision = t.Revision };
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
        string? output = q.Has("inline") ? null : q.Need("output");
        Check(output == null || !output.StartsWith(@"\\") && !output[2..].Contains(':') && !File.Exists(output),
            "invalid_output", "Choose a new local PNG filename");
        var rev = t?.Observe();
        var view = t == null ? ObserveDisplay() : null;
        var area = t?.Current.Client ?? view!.Area;
        Check(area.Width > 0 && area.Height > 0 && (long)area.Width * area.Height <= 40000000, "capture_size", "Invalid capture area");
        var png = t == null ? ScreenPixels(area) : await WindowProbe.Snapshot(t, area.Size);
        Guard();
        if (t != null) Check(!t.Refresh(), "stale_observation", "Target moved during capture");
        var description = view == null ? null : Describe(view, output);
        var result = description ?? new { ok = true, path = output, width = area.Width, height = area.Height, scope = "client", revision = rev, target = t?.Info() };
        if (output == null) return new { ok = true, observation = result, png };
        using var stream = new FileStream(output, FileMode.CreateNew, FileAccess.Write, FileShare.None);
        stream.Write(png);
        return result;
    }

    async Task<object> Act(Request q, Target t, List<Point>? localPath = null, nint keyboard = 0, WindowProbe? fields = null,
        (Point Point, nint Handle, Rectangle Bounds)? clickedEdit = null)
    {
        // A popup may return activation to its owner as it closes. Protect
        // both windows while the application is processing the request.
        using var protection = new WorkActivation();
        if (!q.GatewayForeground && work != null && (t.Moved || transient.ContainsKey(t.H)))
        {
            if (targets.TryGetValue(GetAncestor(t.H, 3), out var owner) && owner != t && owner.Moved &&
                owner.Live && work.Bounds.Contains(Win.Client(owner.H))) protection.Hold(owner);
            protection.Hold(t);
        }
        try { return await Deliver(q, t, localPath, keyboard, fields, clickedEdit); }
        finally { agentPointer.Release(); }
    }

    async Task<object> Deliver(Request q, Target t, List<Point>? localPath, nint keyboard, WindowProbe? fields,
        (Point Point, nint Handle, Rectangle Bounds)? clickedEdit)
    {
        Check(q.IsInput || q.Command is "replace" or "middle_click", "unknown_command", "Action unavailable");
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
            if (clickedEdit is { } selected)
                Check(Messages.Recipient(t, selected.Point) == selected.Handle && Win.Client(selected.Handle) == selected.Bounds,
                    "target_changed", "The clicked field changed before input.");
            t.Match(q); t.Invalidate(); MayHaveActed = true;
            if (keyboard == 0 || (q.Command == "key" && q.Need("key") is "Escape" or "Tab" or "Enter")) seat = null;
        }
        Task<(string effect, string route)> Control()
        {
            var center = q.Command is "invoke" or "toggle" or "choose" or "expand" or "collapse"
                ? (fields ?? t.Probe)?.Center(q.Number("field",1)) : null;
            void Ready()
            {
                Begin();
                if (center is Point p) Feedback(new Point(p.X + saved.Client.Left, p.Y + saved.Client.Top), PointerPhase.Down);
            }
            return fields != null ? fields.Apply(q, Ready, Verify) : WindowProbe.Act(t, q, Ready, Verify);
        }
        string effect;
        object? input = null;
        string route = "window_message";
        bool shared = (q.SharedPointer ?? sharedPointer) && work?.Bounds.Contains(saved.Client) != true;
        PointerReturn? visit = null;
        void Feedback(Point p, PointerPhase phase)
        {
            if (pauseReason != null || closed || !q.ShowPointer) return;
            if (shared && q.Options.GetValueOrDefault("via") != "foreground") return;
            agentPointer.Update(t, p, phase, work?.Bounds, arrow: !shared);
        }
        void Position(Point p) => Feedback(p, q.Command == "drag" ? PointerPhase.Drag : PointerPhase.Down);
        if (q.Command is "click" or "double_click" or "right_click" or "middle_click" or "drag" or "hover" or "scroll")
            FinishHover();
        if (q.Options.GetValueOrDefault("via") == "foreground")
        {
            if (q.Command is not ("key" or "type")) visit = new PointerReturn(shared);
            bool delivered = false;
            try
            {
                await ForegroundInput.Run(t, q, Begin, Verify, localPath, visit, Feedback);
                delivered = true;
            }
            finally
            {
                if (!shared && delivered && q.Command == "hover")
                {
                    hoverReturn = visit;
                    hoverEnds = Environment.TickCount64 + 1400;
                }
                else visit?.Finish();
            }
            route = "foreground";
            effect = "unverified";
        }
        else switch (q.Command)
        {
            case "hover":
                var point = Messages.Absolute(t, Messages.PointOf(q));
                var child = Messages.Recipient(t, point);
                int xy = Messages.Packed(Win.Local(child, point));
                Begin();
                Check(Messages.Recipient(t, point) == child, "target_changed", "Hover target changed.");
                Messages.Send(child, 0x200, 0, xy);
                Feedback(point, PointerPhase.Move);
                effect = "unverified";
                break;
            case "key": effect = await Messages.Key(t, q, Begin, Verify, keyboard); break;
            case "right_click":
            case "middle_click":
            case "double_click": effect = await Messages.Button(t, q, Begin, Verify, Feedback); break;
            case "scroll": effect = await Messages.Scroll(t, q, Begin, Verify, Feedback); break;
            case "click":
            case "drag":
                var points = localPath ?? (q.Command == "click" ? new List<Point> { Messages.PointOf(q) } : Stroke.Parse(q.Need("path")));
                var method = q.Options.GetValueOrDefault("via", "auto");
                if (method == "auto" && (t.Moved || transient.ContainsKey(t.H)) && work != null)
                {
                    Check(work.Bounds.Contains(saved.Client) && instance != null && Topology.IsOwned(work, instance),
                        "virtual_unavailable", "The window left the work display.");
                    using var panel = q.Has("gesture-panel") ? new GesturePanel() : null;
                    void CheckPanel()
                    {
                        Guard();
                        Check(panel?.IsDisposed != true, "panel_closed", "Touchpad observation ended.");
                    }
                    var pointer = new LocalPointer(t, points);
                    bool contacts = pointer.UsesContacts;
                    route = contacts ? "work_contact" : "work_pointer";
                    bool measure = q.Has("motion-stats");
                    var activePad = contacts ? PadSettings.Read()?.Active : null;
                    if (activePad == false) padAssist = false;
                    if (activePad == true && !padAssist) padAssist = PadSettings.Available(requestedPad);
                    bool assist = contacts && (padAssist || q.Has("pad-assist")) && activePad != false;
                    Check(panel == null || (activePad == true && assist), "unsupported_panel", "Choose a work-screen touch surface with an active precision touchpad.");
                    MotionStats? stats = measure || assist ? (motion ??= new MotionStats()) : null;
                    stats?.Begin(assist, panel);
                    try
                    {
                        if (panel != null) await panel.Ready(CheckPanel);
                        else if (measure) await MotionStats.Baseline(CheckPanel);
                        void CheckTarget() { Verify(); Check(panel?.IsDisposed != true, "panel_closed", "Touchpad observation ended."); }
                        input = await pointer.Perform(contacts, Begin, CheckTarget, penCursor, Position, transient.ContainsKey(t.H), stats);
                        if (measure)
                        {
                            if (panel != null)
                            {
                                while (!panel.Finished) { CheckPanel(); await Task.Delay(40); }
                            }
                            else await MotionStats.Baseline(CheckPanel);
                            input = new { gesture = input, motion = stats!.Report(), panel = panel?.Results() };
                        }
                    }
                    finally { stats?.End(); }
                    effect = "unverified";
                    RememberPointer(t, pointer, q.Command == "click" || Messages.IsEdit(pointer.Receiver));
                }
                else if (method == "pen")
                {
                    Check(t.Moved && work != null && work.Bounds.Contains(saved.Client) &&
                        instance != null && Topology.IsOwned(work, instance), "virtual_unavailable", "Pen requires a visible window on the work display.");
                    route = "work_pen";
                    effect = await WorkPen.Draw(t, points, Begin, Verify, penCursor, Position);
                }
                else
                {
                    Check(method is "auto" or "message", "invalid_method", "Choose auto, message or pen.");
                    effect = await Messages.Gesture(t, points, Begin, Verify, Position);
                }
                break;
            case "toggle": case "choose": case "expand": case "collapse": case "range": case "scroll_to": case "fill":
            case "replace":
            case "invoke": (effect, route) = await Control(); break;
            case "type":
                string text = q.Need("text");
                Check(text.Length is > 0 and <= 1024 && !text.Any(char.IsControl), "invalid_text", "Use a single line of up to 1024 characters");
                var via = q.Options.GetValueOrDefault("via", "auto");
                Check(via is "uia" or "auto" || via == "message" && !q.Has("field"), "invalid_method", "Use uia with --field or explicit message without --field");
                if (clickedEdit is { } edit) (effect, route) = await WindowProbe.WriteClicked(t, edit.Handle, text, Begin);
                else if (via == "message") effect = await Messages.Type(t, text, Begin, Verify, keyboard);
                else (effect, route) = await Control();
                break;
            default: throw new Problem("unknown_command", "Unrecognized input");
        }
        agentPointer.Release();
        // Keep the normal settle interval at the boundary of a sequence.
        // Intermediate drags have already delivered their complete up/down pair.
        await Task.Delay(transient.ContainsKey(t.H) ? 280 : route switch
        {
            "work_contact" => q.Command == "click" ? 200 : 10,
            _ when moreSteps && q.Command == "drag" => 18,
            _ when moreSteps && effect == "verified" => 35,
            "work_pen" or "work_pointer" => q.Command == "drag" ? 40 : 75,
            _ => 145
        });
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
            input,
            pointer_recovery = route == "work_pen" ? penCursor.Recovery : visit?.Result ?? (visit != null ? "deferred" : null),
            recapture_required = true
        };
    }
    async Task Shutdown()
    {
        if (closed) return;
        closed = true; timer.Stop(); FinishHover(); agentPointer.Dispose(); penCursor.Dispose();
        motion?.Dispose();
#if LITECUA
        hud?.Dispose();
        standaloneOwner?.Dispose();
#endif
        var errors = new List<string>();
        ClearTransient();
        foreach (var t in targets.Values.Reverse())
        {
            try { await t.Return(); }
            catch (Exception ex) { errors.Add(ex.Message); }
            finally { t.Dispose(); }
        }
        targets.Clear();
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
