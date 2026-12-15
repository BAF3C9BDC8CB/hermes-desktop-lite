using System.Runtime.InteropServices;

namespace LiteControl;

internal sealed partial class PreviewWindow
{
    [DllImport("user32")] static extern nint GetForegroundWindow();

    // Windows queues real cursor movement when our fixture moves under the
    // desktop pointer. Keep that separate from this test's simulated cursor.
    sealed class FixturePointer(nint window) : IMessageFilter
    {
        public bool PreFilterMessage(ref Message m) => m.HWnd == window &&
            m.Msg is 0x200 or 0xa0 or 0x2a3 or 0x2a2;
    }
    void ExpectHint(string id, string text)
    {
        Application.DoEvents();
        var button = Buttons().Single(b => b.Id == id);
        var foreground = GetForegroundWindow();
        OnMouseMove(new MouseEventArgs(MouseButtons.None, 0, button.Box.Left + button.Box.Width / 2, button.Box.Top + button.Box.Height / 2, 0));
        var wait = System.Diagnostics.Stopwatch.StartNew();
        while (hint?.Visible != true && wait.ElapsedMilliseconds < 1600)
        {
            Application.DoEvents();
            Thread.Sleep(10);
        }
        if (hint?.Visible != true || hint.Text != text || !Area.Contains(hint.Bounds) || GetForegroundWindow() != foreground) Console.WriteLine($"hover={hover}, visible={hint?.Visible}, text={hint?.Text}, bounds={hint?.Bounds}, focus={foreground}->{GetForegroundWindow()} viewer={Handle} hint={hint?.Handle}");
        Check(hint?.Visible == true && hint.Text == text && Area.Contains(hint.Bounds) &&
            GetForegroundWindow() == foreground, "non-activating hint for " + id + " " + text);
        if (id == "stop")
        {
            using var b = new Bitmap(Width, Unit(72));
            using var panel = new Bitmap(Width, Height);
            DrawToBitmap(panel, ClientRectangle);
            using (var g = Graphics.FromImage(b)) g.DrawImageUnscaled(panel, 0, 0);
            hint!.DrawToBitmap(b, new Rectangle(hint.Left - Left, hint.Top - Top, hint.Width, hint.Height));
            b.Save(Path.Combine("target", "floating-hint.png"), System.Drawing.Imaging.ImageFormat.Png);
        }
    }
    [DllImport("user32")] static extern nint GetWindowDC(nint h);
    [DllImport("gdi32")] static extern uint GetPixel(nint dc, int x, int y);
    [DllImport("user32")] static extern nint SendMessageW(nint h, int message, nint w, nint l);

    uint[] EdgePixels()
    {
        nint dc = GetWindowDC(Handle);
        try
        {
            var pixels = new List<uint>();
            for (int i = 1; i <= Unit(4); i++)
            {
                pixels.Add(GetPixel(dc, i, Height / 2));
                pixels.Add(GetPixel(dc, Width - 1 - i, Height / 2));
                pixels.Add(GetPixel(dc, Width / 2, i));
                pixels.Add(GetPixel(dc, Width / 2, Height - 1 - i));
            }
            return pixels.ToArray();
        }
        finally { ReleaseDC(Handle, dc); }
    }

    void CheckFrame()
    {
        Refresh();
        var edges = EdgePixels();
        Check(edges.Any(p => p != 0 && p != 0xffffffff), "read visible preview frame");
        foreach (int active in new[] { 1, 0 })
        {
            SendMessageW(Handle, 0x86, active, 0); // WM_NCACTIVATE
            Check(edges.SequenceEqual(EdgePixels()), $"activation {active} keeps themed edges");
            SendMessageW(Handle, 0x85, 1, 0); // WM_NCPAINT
            var after = EdgePixels();
            if (!edges.SequenceEqual(after))
                Console.WriteLine($"edge colors {string.Join(',', edges.Select(p => p.ToString("X6")))} -> {string.Join(',', after.Select(p => p.ToString("X6")))}");
            Check(edges.SequenceEqual(after), $"custom frame survives native activation {active}");
        }
    }

    [DllImport("user32", EntryPoint = "GetWindowLongW")] static extern int ProbeStyle(nint h, int index);
    [DllImport("user32", EntryPoint = "SetWindowPos")] static extern bool ProbeOrder(nint h, nint after, int x, int y, int width, int height, uint flags);
    [DllImport("user32")] static extern nint WindowFromPoint(Point point);

    sealed class Cover : Form
    {
        protected override bool ShowWithoutActivation => true;
    }

    void CheckOrder(Size size)
    {
        var original = Bounds;
        bool Pinned() => (ProbeStyle(Handle, -20) & 8) != 0;
        var center = new Point(Left + Width / 2, Top + Height / 2);
        bool Above() => WindowFromPoint(center) == Handle;
        const uint keep = 0x213; // no focus or geometry changes
        Check(Pinned(), "native topmost flag after first show");
        using var cover = new Cover
        {
            FormBorderStyle = FormBorderStyle.None,
            ShowInTaskbar = false,
            StartPosition = FormStartPosition.Manual,
            Bounds = new Rectangle(center.X - 105, center.Y - 60, 210, 120)
        };
        cover.Show();
        Application.DoEvents();
        ProbeOrder(cover.Handle, 0, 0, 0, 0, 0, keep);
        var foreground = GetForegroundWindow();
        Check(Pinned() && Above(), "preview stays above a normal window brought forward");
        ProbeOrder(cover.Handle, -1, 0, 0, 0, 0, keep);
        Check(WindowFromPoint(center) == cover.Handle, "second topmost window can cover the preview");
        ShowWork(size, ["照片"], false);
        Check(WindowFromPoint(center) == cover.Handle, "status refresh does not fight a different topmost window");
        var result = SendMessageW(Handle, 0x21, Handle, (0x201 << 16) | 1);
        Check(result == 3 && GetForegroundWindow() == foreground, "preview click leaves keyboard focus alone");
        Check(Above(), "click raises preview over competing topmost window");
        ProbeOrder(Handle, -2, 0, 0, 0, 0, keep);
        ProbeOrder(cover.Handle, -2, 0, 0, 0, 0, keep);
        ProbeOrder(cover.Handle, 0, 0, 0, 0, 0, keep);
        Check(!Pinned(), "simulate loss of topmost style");
        ShowWork(size, ["照片"], false);
        Check(Pinned() && Above(), "watcher repairs lost topmost state");
        Check(Bounds == original && GetForegroundWindow() == foreground, "restacking leaves geometry and focus intact");
        ProbeOrder(Handle, -2, 0, 0, 0, 0, keep);
        FinishDrag(original);
        Check(Pinned() && Above(), "drag completion restores topmost state");
        Conceal();
        ProbeOrder(Handle, -2, 0, 0, 0, 0, keep);
        ShowWork(size, ["照片"], false);
        Check(Pinned() && Above() && GetForegroundWindow() == foreground, "reshow remains above normal windows without activation");
    }

    void FinishDrag(Rectangle next)
    {
        var begin = Message.Create(Handle, 0x231, 0, 0);
        WndProc(ref begin);
        Bounds = next;
        var end = Message.Create(Handle, 0x232, 0, 0);
        WndProc(ref end);
        Application.DoEvents();
    }
    void Press(string id)
    {
        var r = Buttons().Single(b => b.Id == id).Box;
        var e = new MouseEventArgs(MouseButtons.Left, 1, r.Left + r.Width / 2, r.Top + r.Height / 2, 0);
        OnMouseDown(e);
        OnMouseUp(e);
        Application.DoEvents();
    }
    void Save(string suffix)
    {
        using var b = new Bitmap(Width, Height);
        DrawToBitmap(b, ClientRectangle);
        b.Save(Path.Combine("target", "floating-" + suffix + ".png"), System.Drawing.Imaging.ImageFormat.Png);
        if (suffix == "live")
        {
            Color Center(string id)
            {
                var box = Buttons().Single(button => button.Id == id).Box;
                return b.GetPixel(box.Left + box.Width / 2, Unit(Header) / 2);
            }
            Check(Center("stop").ToArgb() == Hex(colors[7]).ToArgb() &&
                  Center("zoom").ToArgb() != Center("stop").ToArgb(),
                  "stop has a solid warning-colored center distinct from zoom");
            using var title = b.Clone(new Rectangle(0, 0, Width, Unit(Header)), b.PixelFormat);
            title.Save(Path.Combine("target", "floating-toolbar.png"), System.Drawing.Imaging.ImageFormat.Png);
        }
    }
    static void Check(bool ok, string name)
    {
        if (!ok) throw new Exception(name);
        Console.WriteLine("PASS " + name);
    }
    [STAThread]
    static void Main(string[] args)
    {
        Application.SetUnhandledExceptionMode(UnhandledExceptionMode.ThrowException);
        Application.SetHighDpiMode(HighDpiMode.PerMonitorV2);
        Application.EnableVisualStyles();
        if(args is ["--probe-motion",var session])
        {
            using var reader = new PointerChannel(session);
            long gesture = 0;
            int updates = 0;
            var timeout = System.Diagnostics.Stopwatch.StartNew();
            while (timeout.ElapsedMilliseconds < 15000)
            {
                var sample = reader.Read();
                if (sample.Phase == PointerPhase.Drag)
                {
                    gesture = sample.Gesture;
                    updates++;
                }
                if (sample.Phase == PointerPhase.Up && gesture > 0 && sample.Gesture == gesture && updates >= 2) return;
                Thread.Sleep(18);
            }
            Environment.ExitCode = 1;
            return;
        }
        Environment.SetEnvironmentVariable("LITE_PREVIEW_RECT", null);
        var events = new List<string>();
        var focus = GetForegroundWindow();
        var size = new Size(1920, 1080);
        string label = "test-" + Guid.NewGuid().ToString("N");
        using var output = new PointerChannel(label);
        using var input = new PointerChannel(label);
        using var w = new PreviewWindow(events.Add, input.Read);
        var filter = new FixturePointer(w.Handle);
        Application.AddMessageFilter(filter);
        w.ShowWork(size, ["照片"], false);
        Application.DoEvents();
        Check(w.Visible && w.Area.Contains(w.Bounds) && focus != w.Handle && GetForegroundWindow() != w.Handle, "visible on main without activation");
        Console.WriteLine(w.Bounds.ToString() + " " + w.DeviceDpi);
        if (!args.Contains("--motion")) w.CheckOrder(size);
        events.Clear();
        w.pending = new Bitmap(size.Width,size.Height,System.Drawing.Imaging.PixelFormat.Format32bppRgb);
        using (var g = Graphics.FromImage(w.pending))
        {
            using var sample = Image.FromFile(Path.Combine("assets", "backgrounds", "summer.jpg"));
            var factor = Math.Max((float)size.Width / sample.Width, (float)size.Height / sample.Height);
            var width = sample.Width * factor;
            var height = sample.Height * factor;
            g.DrawImage(sample, (size.Width - width) / 2, (size.Height - height) / 2, width, height);
        }
        w.PublishFrame();
        if (args.Contains("--motion"))
        {
            w.Update();
            void Sample(int x, PointerPhase phase, long age=0)
            {
                long now = Environment.TickCount64 - age;
                var sample = new PointerSample(now, 2, phase==PointerPhase.Up ? now : 0, x, 630, phase, phase!=PointerPhase.Move);
                output.Write(sample);
                Check(input.Read() == sample, "pointer channel " + phase);
                w.AdvancePointer();
            }
            Sample(710, PointerPhase.Move);
            var start = w.pointerMotion.Tip;
            Sample(950, PointerPhase.Move);
            Thread.Sleep(36);
            w.AdvancePointer();
            Check(w.pointerMotion.Tip.X > start.X && w.pointerMotion.Tip.X < w.Width/2, "intermediate pointer position");
            for (int i=0;i<7;i++) { Sample(950+i*14, PointerPhase.Drag); Thread.Sleep(10); }
            w.Save("drag");
            Sample(1034,PointerPhase.Up,90);
            w.Save("released");
            Check(w.PointerLive, "release stays visible");
            Sample(1034,PointerPhase.Up,1300);
            Check(!w.PointerLive, "expired feedback removed");
            w.Save("idle");
            w.Conceal();
            return;
        }
        w.Save("live");
        w.CheckFrame();
        Check(w.Buttons().All(b => w.Hit(new Point(b.Box.Left + b.Box.Width / 2, b.Box.Top + b.Box.Height / 2)) == 1), "buttons remain clickable");
        Check(w.Hit(new(1, 1)) == 13 && w.Hit(new(w.Width - 1, w.Height - 1)) == 17 && w.Hit(new(90, 22)) == 2, "resize corners and draggable header");
        w.ExpectHint("pause", w.T("暂停操作", "Pause"));
        w.ExpectHint("takeback", w.T("取回窗口并暂停", "Return windows and pause"));
        w.ExpectHint("stop", w.T("停止电脑操作", "Stop computer use"));
        w.ExpectHint("minimize", w.T("最小化到任务栏", "Minimize to taskbar"));
        w.ExpectHint("zoom", w.T("放大", "Enlarge"));
        w.ExpectHint("hide", w.T("隐藏预览", "Hide preview"));
        w.OnMouseLeave(EventArgs.Empty);
        Check(w.hint?.Visible == false, "leave dismisses hint");
        var original = w.Bounds;
        Check(w.Top < w.Area.Top + (w.Area.Height - w.Height) / 2, "starts above the vertical center");
        Check(Math.Abs(w.Area.Right - w.Right - w.Unit(14)) < 2, "right inset preserved");
        w.Press("zoom"); Check(w.Width > original.Width, "expand");
        w.Press("zoom"); Check(w.Bounds == original, "restore");
        w.Press("zoom");
        w.FinishDrag(new Rectangle(w.Left + 12, w.Top + 10, w.Width - 65, w.Height - 39));
        Check(w.expanded && !events.Any(x => x.StartsWith("bounds ")), "expanded resize preserves normal placement");
        w.CheckFrame();
        w.ExpectHint("zoom", w.T("还原", "Restore"));
        w.Press("zoom"); Check(w.Bounds == original, "restore original size and position after expanded resize");
        w.Press("minimize"); Check(!w.NeedsFrame && w.WindowState == FormWindowState.Minimized, "minimize stops frames");
        w.WindowState = FormWindowState.Normal;
        // The taskbar restore can finish after the first WM_SIZE.
        var settling = System.Diagnostics.Stopwatch.StartNew();
        while (settling.ElapsedMilliseconds < 420) { Application.DoEvents(); Thread.Sleep(10); }
        Application.DoEvents();
        Check(w.Bounds == original && w.NeedsFrame, "restore resumes preview");
        w.Press("pause");
        w.ShowWork(size, ["照片"], true);
        w.Save("paused");
        Check(!w.NeedsFrame && w.ready, "pause keeps last frame");
        w.ExpectHint("resume", w.T("继续操作", "Resume"));
        w.Press("resume"); w.Press("takeback"); w.Press("stop"); w.Press("hide");
        Check(events.SequenceEqual(new[] { "pause", "resume", "takeback", "stop", "hide" }), "control actions stay distinct");
        w.FinishDrag(new Rectangle(55, 61, w.Unit(350), w.Unit(250)));
        w.Save("small");
        Check(events.Last().StartsWith("bounds "), "resize produces placement event");
        var saved = events.Last();
        var small = w.Bounds;
        w.Press("zoom");
        w.FinishDrag(new Rectangle(w.Left, w.Top, w.Width - 40, w.Height - 22));
        w.FinishDrag(new Rectangle(w.Left + 18, w.Top + 7, w.Width, w.Height));
        w.Press("zoom");
        Check(w.Bounds == small && events.Last() == saved, "custom small layout survives repeated enlarged drags");
        Environment.SetEnvironmentVariable("LITE_PREVIEW_RECT", events.Last()[7..]);
        using var reopened = new PreviewWindow(events.Add);
        reopened.ShowWork(size, [], false);
        Check(Math.Abs(reopened.Left - w.Left) <= 1 && Math.Abs(reopened.Top - w.Top) <= 1 && Math.Abs(reopened.Width - w.Width) <= 1, "reopen within the same turn");
        reopened.Conceal();
        Environment.SetEnvironmentVariable("LITE_PREVIEW_RECT", null);
        using var next = new PreviewWindow(events.Add);
        next.ShowWork(size, [], false);
        Check(next.Bounds == original && next.Bounds != small, "new turn starts with default right-side preview");
        var count = events.Count;
        next.ShowWork(size, [], false, next.T("请在应用中完成登录", "Sign in directly in the app"));
        Check(!next.paused && !next.NeedsFrame && !next.ready && events.Count == count, "help displays a question without pausing the device");
        next.Save("assist");
        next.Press("complete-assist");
        Check(events.Count == count + 1 && events.Last() == "complete-assist", "one completion request without resume or window moves");
        next.ShowWork(size, [], false);
        Check(next.NeedsFrame && !next.Buttons().Any(b => b.Id == "complete-assist"), "settled question leaves live preview");
        next.Conceal();
        w.Conceal(); Check(!w.Visible && w.frame == null, "hide releases frame");
        Application.RemoveMessageFilter(filter);
    }
}
