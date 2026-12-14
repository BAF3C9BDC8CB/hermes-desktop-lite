using System.Diagnostics;
using System.Runtime.InteropServices;

namespace LiteControl;

// Own the WM_INPUT queue on a separate thread. Drawing and preview capture
// can keep the work window's STA busy for several touchpad frames.
internal sealed class MotionStats : IDisposable
{
    readonly Thread worker;
    readonly WindowsFormsSynchronizationContext context;
    readonly MotionReader input;
    bool disposed;

    internal MotionStats()
    {
        var ready = new TaskCompletionSource<(WindowsFormsSynchronizationContext, MotionReader)>(
            TaskCreationOptions.RunContinuationsAsynchronously);
        worker = new Thread(() =>
        {
            try
            {
                using var sync = new WindowsFormsSynchronizationContext();
                SynchronizationContext.SetSynchronizationContext(sync);
                using var reader = new MotionReader();
                ready.SetResult((sync, reader));
                Application.Run();
            }
            catch (Exception error) { ready.TrySetException(error); }
        }) { IsBackground = true, Name = "LiteCUA touchpad" };
        worker.SetApartmentState(ApartmentState.STA);
        worker.Start();
        (context, input) = ready.Task.GetAwaiter().GetResult();
    }
    GesturePanel? panel;
    internal void Begin(bool assist, GesturePanel? surface)
    {
        panel = surface;
        var area = panel?.RectangleToScreen(panel.ClientRectangle);
        context.Send(_ => input.Begin(assist, area, surface), null);
    }
    internal void Down() => context.Send(_ => input.Down(), null);
    internal void Up() => context.Send(_ => input.Up(), null);
    internal bool WaitingForGesture => panel is { Done: false, IsDisposed: false };
    internal void End() { panel = null; context.Send(_ => input.End(), null); }
    internal void Cancel() => context.Send(_ => input.StopReading(), null);
    internal object Report()
    {
        object? result = null;
        context.Send(_ => result = input.Report(), null);
        return result!;
    }
    internal static async Task Baseline(Action check, int intervals = 22)
    {
        for (int i = 0; i < intervals; i++) { await Task.Delay(90); check(); }
    }
    public void Dispose()
    {
        if (disposed) return;
        disposed = true;
        if (worker.IsAlive) context.Post(_ => Application.ExitThread(), null);
        worker.Join(1200);
    }
}

internal sealed class MotionReader : NativeWindow, IDisposable
{
    [StructLayout(LayoutKind.Sequential)]
    struct Device { public ushort Page, Usage; public uint Flags; public nint Window; }
    [StructLayout(LayoutKind.Sequential)]
    struct Cursor { public int Size, Flags; public nint Handle; public Point Position; }
    [DllImport("user32")] static extern bool RegisterRawInputDevices(Device[] devices, uint count, uint size);
    [DllImport("user32")] static extern uint GetRawInputData(nint h, uint command, nint buffer, ref uint size, uint header);
    [DllImport("user32")] static extern bool GetPhysicalCursorPos(out Point position);
    [DllImport("user32")] static extern bool GetCursorInfo(ref Cursor info);
    sealed class Counts
    {
        public int PadReports, MouseMoves, MovesWithDevice, Samples, CursorMoves, Hidden, Suppressed;
        public int Fingers, FingerMoves, Assisted, Failed;
        public int Presses, TouchStarts, TwoFingers, MouseDowns, Wheels;
        public int LongGaps, MaxGapMs, FirstAssistMs = -1;
        public long Milliseconds;
    }
    Counts before = new(), during = new(), after = new();
    readonly Stopwatch clock = Stopwatch.StartNew();
    readonly System.Windows.Forms.Timer tick = new() { Interval = 15 };
    readonly nint buffer = Marshal.AllocHGlobal(4096);
    Counts phase;
    Point? previous;
    bool pad, mouse, active, armed, requested;

    PrecisionPad? device;
    Rectangle? testArea;
    PadGestures? gestures;
    GesturePanel? panelSurface;
    bool down;
    int contacts;
    Rectangle main;
    PrecisionPad.Contact? lastContact;
    long lastFrame, nativeUntil, lastOutput;
    bool assisting;
    double fingerMm, cursorPixels, fractionX, fractionY, gain = 12;
    const uint Tag = 0x4c545041;
    [StructLayout(LayoutKind.Explicit, Size = 40)]
    struct Motion
    {
        [FieldOffset(8)] internal int X;
        [FieldOffset(12)] internal int Y;
        [FieldOffset(20)] internal uint Flags;
        [FieldOffset(32)] internal nuint Extra;
    }
    [DllImport("user32")] static extern uint SendInput(uint count, ref Motion movement, int size);
    [DllImport("user32")] static extern short GetAsyncKeyState(int key);
    internal MotionReader()
    {
        phase = before;
        CreateHandle(new CreateParams { Parent = -3 });
        tick.Tick += Sample;
    }
    internal void Begin(bool assist, Rectangle? region, GesturePanel? surface)
    {
        main = Screen.PrimaryScreen?.Bounds ?? Rectangle.Empty;
        gestures = null;
        panelSurface = surface;
        testArea = region;
        down = false;
        contacts = 0;
        if (!assist && armed) StopReading();
        requested = assist;
        before = new(); during = new(); after = new();
        fingerMm = cursorPixels = 0;
        previous = null;
        if (assist && device == null)
        {
            device = PrecisionPad.Find();
            gain = PrecisionPad.InitialGain();
        }
        if (!pad) pad = Subscribe(13, 5, true);
        if (!mouse) mouse = Subscribe(1, 2, true);
        active = true;
        phase = before;
        clock.Restart();
        tick.Start();
    }
    internal void End()
    {
        active = false;
        if (testArea.HasValue) { StopReading(); return; }
        // A native touchpad can stay muted until this finger is lifted.
        // Keep only this contact, never a subsequent tap or gesture.
        if (phase != after || (gestures?.Pending != true && (!assisting || lastContact == null))) StopReading();
    }
    internal void StopReading()
    {
        gestures = null;
        panelSurface = null;
        armed = false;
        ResetAssist();
        lastContact = null;
        previous = null;
        tick.Stop();
        if (pad) Subscribe(13, 5, false);
        if (mouse) Subscribe(1, 2, false);
        pad = mouse = false;
    }
    bool Subscribe(ushort page, ushort usage, bool start) =>
        RegisterRawInputDevices([new Device { Page = page, Usage = usage, Flags = start ? 0x100u : 1u,
            Window = start ? Handle : 0 }], 1, (uint)Marshal.SizeOf<Device>());

    protected override void WndProc(ref Message msg)
    {
        if (msg.Msg == 0xff)
        {
            if (testArea is Rectangle box && (!GetPhysicalCursorPos(out var current) || !box.Contains(current)))
            {
                lastContact = null;
                ResetAssist();
                base.WndProc(ref msg);
                return;
            }
            uint size = 4096;
            uint n = GetRawInputData(msg.LParam, 0x10000003, buffer, ref size, 24);
            if (n is >= 32 and <= 4096)
            {
                int kind = Marshal.ReadInt32(buffer);
                if (kind == 2)
                {
                    int bytes = Marshal.ReadInt32(buffer, 24), count = Marshal.ReadInt32(buffer, 28);
                    if (bytes > 0 && count > 0 && (long)bytes * count <= n - 32)
                    {
                        phase.PadReports += count;
                        if (requested && device != null && device.Handle == Marshal.ReadIntPtr(buffer, 8))
                            for (int i = 0; i < count; i++) ReadFinger(device, buffer + 32 + bytes * i, bytes);
                    }
                }
                if (kind == 0 && n >= 48 && Marshal.ReadInt32(buffer, 44) != Tag)
                {
                    int flags = Marshal.ReadInt16(buffer, 28);
                    if (flags != 0) gestures?.NativeEvent();
                    if ((flags & 1) != 0) phase.MouseDowns++;
                    if ((flags & 0xc00) != 0) phase.Wheels++;
                }
                if (kind == 0 && n >= 48 && Marshal.ReadInt32(buffer, 44) != Tag &&
                    (Marshal.ReadInt32(buffer, 36) != 0 || Marshal.ReadInt32(buffer, 40) != 0))
                {
                    phase.MouseMoves++;
                    bool external = Marshal.ReadIntPtr(buffer, 8) != 0;
                    gestures?.NativeEvent();
                    if (external) phase.MovesWithDevice++;
                    nativeUntil = Stopwatch.GetTimestamp() + Stopwatch.Frequency * (external ? 250 : 9) / 1000;
                    ResetAssist();
                }
            }
        }
        base.WndProc(ref msg);
    }
    void ResetAssist()
    {
        assisting = false;
        if (phase == after || !active) armed = false;
        fractionX = fractionY = 0;
        lastOutput = 0;
    }
    void ReadFinger(PrecisionPad pad, nint packet, int size)
    {
        var frame = pad.Read(packet, size);
        if (phase == during && armed && mouse && gestures != null)
        {
            var cursor = new Cursor { Size = Marshal.SizeOf<Cursor>() };
            if (GetCursorInfo(ref cursor) && (cursor.Flags & 2) != 0) gestures.Suppression();
            if (Stopwatch.GetTimestamp() >= nativeUntil) gestures.Feed(frame);
        }
        if (testArea.HasValue)
        {
            if (frame.Pressed && !down) phase.Presses++;
            if (frame.Count > 0 && contacts == 0) phase.TouchStarts++;
            if (frame.Count == 2) phase.TwoFingers++;
            down = frame.Pressed;
            contacts = frame.Count;
        }
        var current = frame.First;
        if (frame.Count != 1 || frame.Pressed)
        {
            lastContact = null;
            ResetAssist();
            return;
        }
        phase.Fingers++;
        long now = Environment.TickCount64;
        var old = lastContact;
        lastContact = current;
        long elapsed = now - lastFrame;
        lastFrame = now;
        if (old == null || old.Value.Id != current.Id || elapsed > 75) { ResetAssist(); return; }
        double dx = current.Xmm - old.Value.Xmm, dy = current.Ymm - old.Value.Ymm;
        double distance = Math.Sqrt(dx * dx + dy * dy);
        if (distance > 12) { ResetAssist(); return; }
        if (distance < 0.02) return;
        phase.FingerMoves++;
        if (phase == before && !assisting) { fingerMm += distance; return; }
        if (!armed || !this.pad || !mouse) return;
        if (Stopwatch.GetTimestamp() < nativeUntil || phase.Failed != 0 || !GetPhysicalCursorPos(out var pos) || !main.Contains(pos) ||
            GetAsyncKeyState(1) < 0 || GetAsyncKeyState(2) < 0 || GetAsyncKeyState(4) < 0)
        {
            ResetAssist();
            return;
        }
        // Only start on suppressed input. A movement we provide can make the
        // cursor visible again. The first untagged native move always wins.
        if (!assisting)
        {
            var info = new Cursor { Size = Marshal.SizeOf<Cursor>() };
            if (!GetCursorInfo(ref info) || (info.Flags & 2) == 0) return;
            assisting = true;
        }
        fractionX += dx * gain;
        fractionY += dy * gain;
        int mx = (int)Math.Round(fractionX), my = (int)Math.Round(fractionY);
        fractionX -= mx; fractionY -= my;
        if (mx == 0 && my == 0) return;
        int x = Math.Clamp(pos.X + Math.Clamp(mx, -64, 64), main.Left, main.Right - 1);
        int y = Math.Clamp(pos.Y + Math.Clamp(my, -64, 64), main.Top, main.Bottom - 1);
        // The primary monitor starts at (0,0). Target the pixel centre.
        var motion = new Motion { X = (int)((x + .5) * 65536 / main.Width),
            Y = (int)((y + .5) * 65536 / main.Height), Flags = 0x8001, Extra = Tag };
        if (SendInput(1, ref motion, 40) == 1)
        {
            long stamp = Stopwatch.GetTimestamp();
            if (lastOutput != 0)
            {
                int gap = (int)Math.Round(Stopwatch.GetElapsedTime(lastOutput, stamp).TotalMilliseconds);
                if (gap > 22) phase.LongGaps++;
                phase.MaxGapMs = Math.Max(gap, phase.MaxGapMs);
            }
            lastOutput = stamp;
            if (phase.Assisted++ == 0) phase.FirstAssistMs = (int)clock.ElapsedMilliseconds;
        }
        else phase.Failed++;
    }
    void Sample(object? sender, EventArgs args)
    {
        if (phase != before) gestures?.Flush();
        if (!active && gestures?.Pending != true && (!assisting || Environment.TickCount64 - lastFrame > 125))
        {
            StopReading();
            return;
        }
        if (!GetPhysicalCursorPos(out var point)) return;
        phase.Samples++;
        if (previous is Point p && p != point)
        {
            phase.CursorMoves++;
            if (phase == before)
                cursorPixels += Math.Sqrt(Math.Pow(p.X - point.X, 2) + Math.Pow(p.Y - point.Y, 2));
        }
        previous = point;
        var info = new Cursor { Size = Marshal.SizeOf<Cursor>() };
        if (GetCursorInfo(ref info))
        {
            if ((info.Flags & 1) == 0) phase.Hidden++;
            if ((info.Flags & 2) != 0) phase.Suppressed++;
        }
    }
    void Next(Counts next)
    {
        phase.Milliseconds = clock.ElapsedMilliseconds;
        phase = next;
        clock.Restart();
        previous = null;
    }
    internal void Down()
    {
        if (requested && PadSettings.Read() is { Active: true } settings)
            gestures = new PadGestures(panelSurface, settings, main);
        if (fingerMm > 12 && cursorPixels > 80 && before.MovesWithDevice == 0)
            gain = Math.Clamp(cursorPixels / fingerMm, 3, 32);
        armed = requested;
        Next(during);
    }
    internal void Up()
    {
        armed = assisting && lastContact != null;
        Next(after);
    }
    static object Report(Counts c) => new { c.Milliseconds, c.PadReports, c.MouseMoves, c.MovesWithDevice,
        c.Samples, c.CursorMoves, c.Hidden, c.Suppressed, c.Fingers, c.FingerMoves, c.Assisted, c.Failed,
        c.LongGaps, c.MaxGapMs, c.FirstAssistMs, c.Presses, c.TouchStarts, c.TwoFingers, c.MouseDowns, c.Wheels };
    internal object Report()
    {
        after.Milliseconds = clock.ElapsedMilliseconds;
        return new { pad, mouse, assist = requested && device != null, pixels_per_mm = Math.Round(gain, 2),
            following_contact = assisting && armed,
            recognized = gestures == null ? null : new { gestures.Taps, gestures.Buttons, gestures.Scrolls, gestures.Posted, gestures.Skipped },
            before = Report(before), during = Report(during), after = Report(after) };
    }
    public void Dispose()
    {
        StopReading();
        tick.Dispose();
        DestroyHandle();
        device?.Dispose();
        Marshal.FreeHGlobal(buffer);
    }
}
