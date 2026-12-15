using System.ComponentModel;
using System.Diagnostics;
using System.Drawing.Imaging;
using System.Runtime.InteropServices;
using System.Text;
using static ScreenLab.Native;
using static LiteControl.Problem;

namespace LiteControl;

internal static class Win
{
    [DllImport("user32")] internal static extern nint GetWindow(nint h, uint command);
    [DllImport("user32", CharSet = CharSet.Unicode)] static extern int GetClassNameW(nint h, StringBuilder name, int count);
    [DllImport("user32", CharSet = CharSet.Unicode)] static extern int GetWindowTextW(nint h, StringBuilder name, int count);
    [DllImport("user32")] internal static extern bool IsWindowEnabled(nint h);
    [DllImport("user32")] internal static extern bool GetClientRect(nint h, out Rect r);
    [DllImport("user32")] internal static extern bool ClientToScreen(nint h, ref Point point);
    [DllImport("user32")] internal static extern uint GetDpiForWindow(nint h);
    [DllImport("user32")] internal static extern nint GetWindowDpiAwarenessContext(nint h);
    [DllImport("user32")] internal static extern nint SetThreadDpiAwarenessContext(nint context);
    [DllImport("user32", CharSet = CharSet.Unicode)] internal static extern bool SetPropW(nint h, string name, nint value);
    [DllImport("user32", CharSet = CharSet.Unicode)] internal static extern nint GetPropW(nint h, string name);
    [DllImport("user32", CharSet = CharSet.Unicode)] internal static extern nint RemovePropW(nint h, string name);
    [DllImport("dwmapi")] static extern int DwmGetWindowAttribute(nint h, uint attribute, out int value, int size);

    [StructLayout(LayoutKind.Sequential)]
    internal struct Placement
    {
        public int Size, Flags, Show;
        public Point Min, Max;
        public Rect Normal;
    }
    [DllImport("user32", SetLastError = true)] static extern bool GetWindowPlacement(nint h, ref Placement value);
    [DllImport("user32", SetLastError = true)] static extern bool SetWindowPlacement(nint h, ref Placement value);
    internal static Placement SavedPlacement(nint h)
    {
        var value = new Placement { Size = Marshal.SizeOf<Placement>() };
        if (!GetWindowPlacement(h, ref value)) throw new Win32Exception();
        return value;
    }
    internal static void SetPlacement(nint h, Placement value, int show)
    {
        value.Show = show;
        value.Flags = (value.Flags & 2) | 4; // preserve restore-to-maximized, apply asynchronously
        if (!SetWindowPlacement(h, ref value)) throw new Win32Exception();
    }

    internal static string Class(nint h)
    {
        var s = new StringBuilder(260);
        GetClassNameW(h, s, s.Capacity);
        return s.ToString();
    }
    internal static string Title(nint h)
    {
        var s = new StringBuilder(180);
        GetWindowTextW(h, s, s.Capacity);
        return s.ToString();
    }
    internal static object Box(Rectangle r) => new { x = r.X, y = r.Y, width = r.Width, height = r.Height };
    internal static string DisplayId(Screen screen) => screen.DeviceName.Replace(@"\\.\", "", StringComparison.Ordinal);
    // A maximized return can put an inactive app over the user's editor.
    // Only lower the returning window if it now obscures that editor.
    internal static void KeepForegroundVisible(nint window)
    {
        nint front = GetForegroundWindow();
        if (front == 0 || front == window || IsTopmost(window) || IsTopmost(front) ||
            Class(front) is "Progman" or "WorkerW" or "Shell_TrayWnd" or "Shell_SecondaryTrayWnd" ||
            Pid(front) == Environment.ProcessId ||
            !IsWindowVisible(front) || !IsWindowVisible(window) || IsIconic(front) || IsIconic(window) ||
            GetAncestor(front, 3) == GetAncestor(window, 3)) return;
        nint first = 0;
        EnumWindows((h, _) =>
        {
            if (h != front && h != window) return true;
            first = h;
            return false;
        }, 0);
        if (first != window || !GetWindowRect(front, out var a) || !GetWindowRect(window, out var b) ||
            !a.Bounds.IntersectsWith(b.Bounds) || GetForegroundWindow() != front) return;
        const uint flags = 1 | 2 | 0x10 | 0x200 | 0x4000; // SWP_NOSIZE | NOMOVE | NOACTIVATE | NOOWNERZORDER | ASYNCWINDOWPOS
        SetWindowPos(window, front, 0, 0, 0, 0, flags);
    }
    internal static bool EmptyDisplay(Screen screen)
    {
        // Skip shell surfaces but leave even a small user window alone.
        return EnumWindows((h, _) =>
        {
            if (!IsWindowVisible(h) || Screen.FromHandle(h).DeviceName != screen.DeviceName) return true;
            if (Class(h) is "Progman" or "WorkerW" or "Shell_TrayWnd" or "Shell_SecondaryTrayWnd" or "PerryShadowWnd")
                return true;
            return DwmGetWindowAttribute(h, 14, out var cloaked, 4) == 0 && cloaked != 0;
        }, 0);
    }
    internal static bool Usable(nint h)
    {
        if (GetPropW(h, "HermesLite.WorkPreview") != 0) return false;
        if (!IsWindowVisible(h) || GetAncestor(h, 2) != h || (DwmGetWindowAttribute(h, 14, out var cloaked, 4) == 0 && cloaked != 0)) return false;
        if (Class(h) is "Progman" or "WorkerW" or "Shell_TrayWnd" or "Shell_SecondaryTrayWnd" or
            "PerryShadowWnd" or "NotifyIconOverflowWindow" or "Windows.UI.Core.CoreWindow" or "#32768") return false;
        if (IsIconic(h))
        {
            var restored = SavedPlacement(h).Normal.Bounds;
            return restored.Width >= 100 && restored.Height >= 80;
        }
        return GetClientRect(h, out var r) && r.Right >= 100 && r.Bottom >= 80;
    }
    internal static object Windows(Request q)
    {
        string app = q.Options.GetValueOrDefault("app", "").Replace(".exe", "", StringComparison.OrdinalIgnoreCase);
        var list = new List<object>();
        var front = GetForegroundWindow();
        EnumWindows((h, _) =>
        {
            try
            {
                if (!Usable(h)) return true;
                var pid = Pid(h);
                if (pid <= 0 || pid == Environment.ProcessId) return true;
                using var p = Process.GetProcessById(pid);
                if (app.Length != 0 && !app.Equals(p.ProcessName, StringComparison.OrdinalIgnoreCase)) return true;
                var owner = GetWindow(h, 4); // GW_OWNER
                list.Add(new
                {
                    pid,
                    window = (long)h,
                    owner_window = owner == 0 ? (long?)null : (long)owner,
                    enabled = IsWindowEnabled(h),
                    app = p.ProcessName,
                    window_class = Class(h),
                    display = DisplayId(Screen.FromHandle(h)),
                    bounds = Box(Bounds(h)),
                    minimized = IsIconic(h),
                    maximized = IsZoomed(h),
                    foreground = front == h,
                    title = q.Has("titles") ? Title(h) : null
                });
            }
            catch (Exception e) when (e is ArgumentException or InvalidOperationException or Win32Exception) {/* A window may close during enumeration. */}
            return list.Count < 512;
        }, 0);
        return new { ok = true, windows = list, truncated = list.Count == 512 };
    }
    internal static Rectangle Client(nint h)
    {
        Point origin = Point.Empty;
        Check(GetClientRect(h, out var r) && ClientToScreen(h, ref origin), "target_changed", "Client bounds unavailable");
        return new(origin, r.Bounds.Size);
    }
    internal static Size LogicalSize(nint h, bool wholeWindow = false)
    {
        var old = SetThreadDpiAwarenessContext(GetWindowDpiAwarenessContext(h));
        Check(old != 0, "dpi_unavailable", "No DPI context");
        try
        {
            if (wholeWindow) return Bounds(h).Size;
            Check(GetClientRect(h, out var rect), "target_changed", "No client rectangle");
            return rect.Bounds.Size;
        }
        finally { SetThreadDpiAwarenessContext(old); }
    }
    internal static Point Local(nint h, Point screen)
    {
        // The sending thread is per-monitor aware. Windows maps posted
        // WM_MOUSE* client coordinates into the receiver's DPI context.
        var r = Client(h);
        Check(r.Contains(screen), "outside_window", "Point outside client area");
        return new(screen.X - r.Left, screen.Y - r.Top);
    }
    internal static Point LogicalLocal(nint h, Point screen)
    {
        var r = Client(h);
        var size = LogicalSize(h);
        Check(r.Contains(screen) && !size.IsEmpty, "outside_window", "Point outside client area");
        return new((int)((long)(screen.X - r.Left) * size.Width / r.Width), (int)((long)(screen.Y - r.Top) * size.Height / r.Height));
    }
    internal static Bitmap Snapshot(nint h, Size physical, bool wholeWindow = false)
    {
        var logical = LogicalSize(h, wholeWindow);
        Check(logical.Width > 0 && logical.Height > 0 && (long)logical.Width * logical.Height < 40000000, "capture_size", "Invalid window capture size");
        using var frame = new Bitmap(logical.Width, logical.Height, PixelFormat.Format24bppRgb);
        using (var graphics = Graphics.FromImage(frame))
        {
            var dc = graphics.GetHdc();
            try { Check(PrintWindow(h, dc, wholeWindow ? 2u : 3u), "capture_failed", "Window declined capture"); }
            finally { graphics.ReleaseHdc(dc); }
        }
        return new Bitmap(frame, physical);
    }
}

internal record Layout(Rectangle Bounds, Rectangle Client, Size Logical, uint Dpi, string Display, Rectangle ScreenBounds)
{
    internal static Layout Read(nint h)
    {
        var s = Screen.FromHandle(h);
        return new(Bounds: ScreenLab.Native.Bounds(h), Win.Client(h), Win.LogicalSize(h), Win.GetDpiForWindow(h), Win.DisplayId(s), s.Bounds);
    }
}

internal sealed class Target : IDisposable
{
    readonly Process owner;
    readonly string marker;
    readonly bool ownsMarker;
    internal string Marker => marker;
    internal WindowProbe? Probe;
    readonly Rectangle original;
    readonly Win.Placement placement;
    readonly bool minimized, maximized;
    readonly string windowClass;
    internal readonly nint H;
    internal readonly int Id;
    internal bool Moved { get; private set; }
    internal Layout Current { get; private set; }
    internal string? Revision { get; private set; }
    internal long Generation { get; private set; }
    internal readonly Dictionary<int, Field> Fields = [];
    internal Target(int pid, nint h, string? existingMarker = null)
    {
        ownsMarker = existingMarker == null;
        marker = existingMarker ?? "ScreenLab-" + Guid.NewGuid().ToString("N");
        Check(Pid(h) == pid && pid > 0 && pid != Environment.ProcessId && Win.Usable(h),
            "invalid_target", "Expected an existing visible top-level window and matching PID");
        H = h; Id = pid; owner = Process.GetProcessById(pid);
        try
        {
            Check(!owner.HasExited && owner.SessionId == Process.GetCurrentProcess().SessionId, "invalid_target", "Target session changed");
            windowClass = Win.Class(h);
            Current = Layout.Read(h);
            original = Current.Bounds;
            placement = Win.SavedPlacement(h);
            minimized = IsIconic(h);
            maximized = IsZoomed(h);
            Check(Pid(h) == pid && (ownsMarker ? Win.SetPropW(h, marker, 1) : Win.GetPropW(h, marker) == 1),
                "target_denied", "Cannot bind target at this integrity level");
        }
        catch { owner.Dispose(); throw; }
    }
    internal bool Live => !owner.HasExited && Pid(H) == Id && Win.GetPropW(H, marker) == 1 && Win.Class(H) == windowClass;
    internal void Valid()
    {
        Check(Live, "target_changed", "Window closed or identity changed");
        Check(Win.Usable(H) && !IsIconic(H) && Win.IsWindowEnabled(H), "target_unavailable", "Window hidden, minimized or blocked");
    }
    internal string App => owner.ProcessName;
    internal object Info() => new
    {
        window = (long)H,
        pid = Id,
        app = App,
        managed = Moved,
        display = Current.Display,
        bounds = Win.Box(Current.Bounds),
        client = Win.Box(Current.Client),
        dpi = Current.Dpi,
        logical_width = Current.Logical.Width,
        logical_height = Current.Logical.Height,
        generation = Generation,
        foreground = GetForegroundWindow() == H
    };
    internal void Invalidate() { Generation++; Revision = null; Fields.Clear(); Probe?.Dispose(); Probe = null; }
    internal bool Refresh()
    {
        Valid();
        var now = Layout.Read(H);
        if (now == Current) return false;
        Current = now; Invalidate(); return true;
    }
    internal string Observe()
    {
        Refresh(); Invalidate();
        return Revision = Guid.NewGuid().ToString("N");
    }
    internal void Match(Request request)
    {
        Refresh();
        Check(request.Need("revision") == Revision,
            "stale_observation", "Capture or inspect this exact window again");
    }
    internal async Task Move(Screen s, bool fit = false)
    {
        Check(Live && Win.Usable(H) && Win.IsWindowEnabled(H), "target_unavailable", "Window is unavailable");
        if (IsIconic(H) || IsZoomed(H))
        {
            Invalidate();
            Moved = true;
            Win.SetPlacement(H, Win.SavedPlacement(H), 4); // SW_SHOWNOACTIVATE
            for (int i = 0; i < 20 && Live && (IsIconic(H) || IsZoomed(H)); i++) await Task.Delay(50);
            Check(Live && !IsIconic(H) && !IsZoomed(H), "restore_failed", "Application did not restore its window");
        }
        Refresh();
        var a = s.WorkingArea;
        var preferred = minimized || maximized ? Current.Bounds : original;
        var desired = fit ? a.Size : new Size(Math.Min(a.Width - 40, preferred.Width), Math.Min(a.Height - 40, preferred.Height));
        Check(desired.Width >= 100 && desired.Height >= 80, "display_small", "Workspace is too small");
        var r = new Rectangle(new(a.X + (a.Width - desired.Width) / 2, a.Y + (a.Height - desired.Height) / 2), desired);
        Invalidate();
        Moved = true;
        Place(H, r, true);
        await Task.Delay(380);
        Refresh();
        // System-DPI apps can finish a second layout pass after WM_DISPLAYCHANGE.
        if (Current.Logical != Current.Client.Size)
        {
            for (int i = 0; i < 4; i++)
            {
                await Task.Delay(180);
                if (!Refresh() && i > 0) break;
            }
        }
        // A per-monitor DPI change can resize the window after the initial move.
        if (!s.Bounds.Contains(Current.Client) || fit && Current.Bounds != r)
        {
            Place(H, r, true); await Task.Delay(350); Refresh();
        }
        Check(s.Bounds.Contains(Current.Client), "move_failed", "Target does not fit work display");
    }
    internal async Task HandToUser()
    {
        var primary = Screen.PrimaryScreen ?? throw new Problem("display_missing", "No primary screen");
        if (!minimized && primary.Bounds.Contains(original))
        {
            await Return(handToUser: true);
            if (Live) RaiseWithoutFocus(H);
        }
        else
        {
            await Move(primary);
            Moved = false;
        }
        if (Live && IsWindowVisible(H) && !IsIconic(H) && !IsTopmost(H) && !CenterVisible()) RevealForHandoff(H);
    }
    internal bool CenterVisible()
    {
        if (!Live || !IsWindowVisible(H) || IsIconic(H)) return false;
        var r = Win.Client(H);
        return GetAncestor(WindowFromPoint(new Point(r.Left + r.Width / 2, r.Top + r.Height / 2)), 2) == H;
    }

    internal async Task Return(bool handToUser = false)
    {
        if (!Moved || !Live) return;
        Invalidate();
        if (minimized || maximized || IsIconic(H) || IsZoomed(H) || !IsWindowVisible(H))
        {
            // Keep placement coordinates paired with SetWindowPlacement, including negative origins.
            int show = !IsWindowVisible(H) ? 0 : minimized ? 7 : maximized ? 3 : 4;
            Win.SetPlacement(H, placement, show);
            await Task.Delay(300);
            if (Live && show != 0)
            {
                if (!handToUser) Win.KeepForegroundVisible(H);
                var now = Win.SavedPlacement(H);
                Check(IsZoomed(H) == maximized && IsIconic(H) == minimized &&
                    Screen.FromRectangle(now.Normal.Bounds).DeviceName == Screen.FromRectangle(placement.Normal.Bounds).DeviceName,
                    "restore_failed", "Check window placement");
            }
            Moved = false;
            return;
        }
        var dest = original;
        if (!Screen.AllScreens.Any(s => s.WorkingArea.IntersectsWith(dest)))
        {
            var a = Screen.PrimaryScreen!.WorkingArea;
            dest = new Rectangle(a.Location, new Size(Math.Min(a.Width, dest.Width), Math.Min(a.Height, dest.Height)));
        }
        Place(H, dest, false); await Task.Delay(360);
        if (Live && Bounds(H) != dest) { Place(H, dest, false); await Task.Delay(300); }
        Check(!Live || Bounds(H) == dest, "restore_failed", "Check window placement");
        if (!handToUser && Live) Win.KeepForegroundVisible(H);
        Moved = false;
    }
    public void Dispose() { Invalidate(); if (ownsMarker && Live) Win.RemovePropW(H, marker); owner.Dispose(); }
}
