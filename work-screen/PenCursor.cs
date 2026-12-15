using System.Drawing.Drawing2D;
using System.Drawing.Imaging;
using System.Runtime.InteropServices;

namespace LiteControl;

// Windows can report a visible *pen* cursor on the work display while the
// mouse stays on the primary. Keep a locator at the mouse hotspot throughout
// a stroke without changing the system cursor visibility counter.
internal sealed class PenCursor : IDisposable
{
    [StructLayout(LayoutKind.Sequential)]
    struct CursorInfo
    {
        internal int Size, Flags;
        internal nint Cursor;
        internal Point Position;
    }
    [DllImport("user32")] static extern bool GetCursorInfo(ref CursorInfo info);
    [DllImport("user32")] static extern bool GetPhysicalCursorPos(out Point point);
    [DllImport("user32")] static extern bool SetPhysicalCursorPos(int x, int y);
    [DllImport("user32")] static extern short GetAsyncKeyState(int vkey);
    const int Suppressed = 2;
    readonly HashSet<Point> issued = [];
    Point? origin;
    bool followed, contacts;
    internal string? Recovery { get; private set; }
    static bool ButtonsHeld() => GetAsyncKeyState(1) < 0 || GetAsyncKeyState(2) < 0 ||
        GetAsyncKeyState(4) < 0 || GetAsyncKeyState(5) < 0 || GetAsyncKeyState(6) < 0;
    readonly System.Windows.Forms.Timer timer = new() { Interval = 15 };
    Marker? marker;
    bool drawing;
    long releaseUntil;

    internal PenCursor() => timer.Tick += (_, _) => Refresh();

    internal void Begin(bool contacts = false)
    {
        this.contacts = contacts;
        issued.Clear();
        followed = false;
        Recovery = null;
        origin = GetPhysicalCursorPos(out var p) && Screen.PrimaryScreen?.Bounds.Contains(p) == true && !ButtonsHeld() ? p : null;
        drawing = true;
        Refresh();
        timer.Start();
    }

    internal void Sent(Point point) => issued.Add(point);

    internal async Task End(Point last)
    {
        if (!drawing) return;
        // Legacy pen-to-mouse promotion can leave the pointer at the exact last
        // contact. Never move it during a drag or chase a user's new position.
        if (!contacts && origin != null && issued.Contains(last))
        {
            await Task.Delay(24);
            Refresh();
            if (followed) Recovery = "left_in_place";
            if (followed && origin is Point home && Screen.PrimaryScreen is { } primary &&
                primary.Bounds.Contains(home) && !primary.Bounds.Contains(last))
            {
                var info = new CursorInfo { Size = Marshal.SizeOf<CursorInfo>() };
                if (GetCursorInfo(ref info) && (info.Flags & Suppressed) != 0 && info.Position == last &&
                    !ButtonsHeld() && GetPhysicalCursorPos(out var current) && current == last)
                {
                    Recovery = SetPhysicalCursorPos(home.X, home.Y) && GetPhysicalCursorPos(out var result) &&
                        result == home ? "restored" : "unconfirmed";
                }
            }
        }
        drawing = false;
        origin = null;
        issued.Clear();
        // Bridge pen-up and the next stroke. The OS may remain suppressed
        // beyond this interval until the mouse moves again.
        releaseUntil = Environment.TickCount64 + 650;
        Refresh();
    }

    void Refresh()
    {
        var info = new CursorInfo { Size = Marshal.SizeOf<CursorInfo>() };
        bool tracking = drawing || Environment.TickCount64 < releaseUntil;
        bool read = GetCursorInfo(ref info);
        bool main = read && Screen.PrimaryScreen?.Bounds.Contains(info.Position) == true;
        if (drawing && read && origin != null)
        {
            if (main) origin = info.Position;
            else if (issued.Contains(info.Position)) followed = true;
            else origin = null;
        }
        bool hidden = (info.Flags & Suppressed) != 0 || info.Cursor == 0;
        if (main && (contacts ? hidden : tracking || hidden))
        {
            marker ??= new Marker(info.Position);
            marker.At(info.Position, hidden);
            timer.Interval = tracking ? 15 : 50;
            return;
        }
        marker?.Hide();
        if (!tracking) { timer.Stop(); timer.Interval = 15; }
    }

    public void Dispose()
    {
        timer.Dispose();
        marker?.DestroyHandle();
    }

    internal sealed class Marker : NativeWindow
    {
        [DllImport("user32")] static extern bool SetWindowPos(nint h, nint after, int x, int y, int w, int height, uint flags);
        [DllImport("user32")] static extern bool ShowWindow(nint h, int command);
        [DllImport("user32")] static extern bool UpdateLayeredWindow(nint h, nint dest, ref Point position,
            ref Size size, nint source, ref Point origin, uint key, ref uint blend, uint flags);
        [DllImport("gdi32")] static extern nint CreateCompatibleDC(nint dc);
        [DllImport("gdi32")] static extern nint SelectObject(nint dc, nint bitmap);
        [DllImport("gdi32")] static extern bool DeleteObject(nint bitmap);
        [DllImport("gdi32")] static extern bool DeleteDC(nint dc);

        Point? position;
        bool arrow;
        uint dpi;

        internal Marker(Point p)
        {
            CreateHandle(new CreateParams
            {
                X = p.X, Y = p.Y, Width = 1, Height = 1,
                Style = unchecked((int)0x80000000), // WS_POPUP
                ExStyle = 0x080800a0 // NOACTIVATE | TOOLWINDOW | LAYERED | TRANSPARENT
            });
        }

        internal void Hide()
        {
            if (position != null) ShowWindow(Handle, 0);
            position = null;
        }

        internal bool At(Point mouse, bool showArrow, uint targetDpi = 0)
        {
            var currentDpi = targetDpi == 0 ? Win.GetDpiForWindow(Handle) : targetDpi;
            if (position == mouse && dpi == currentDpi && arrow == showArrow) return true;
            float scale = Math.Max(1, currentDpi / 96f);
            int radius = (int)Math.Ceiling(24 * scale);
            var location = new Point(mouse.X - radius, mouse.Y - radius);
            if (dpi != currentDpi || arrow != showArrow)
            {
                if (!Draw(location, radius, scale, showArrow)) return false;
                dpi = currentDpi;
                arrow = showArrow;
            }
            const uint noSize = 1, noActivate = 0x10, show = 0x40, noOwner = 0x200;
            if (!SetWindowPos(Handle, -1, location.X, location.Y, 0, 0, noSize | noActivate | show | noOwner)) return false;
            position = mouse;
            return true;
        }

        bool Draw(Point location, int radius, float scale, bool showArrow)
        {
            using var image = new Bitmap(radius * 2, radius * 2, PixelFormat.Format32bppPArgb);
            using (var g = Graphics.FromImage(image))
            {
                g.SmoothingMode = SmoothingMode.AntiAlias;
                g.TranslateTransform(radius, radius);
                g.ScaleTransform(scale, scale);
                using var dark = new Pen(Color.FromArgb(220, 20, 28, 42), 3);
                using var light = new Pen(Color.White, 1.4f) { LineJoin = LineJoin.Round };
                g.DrawEllipse(dark, -10, -10, 20, 20);
                g.DrawEllipse(light, -10, -10, 20, 20);
                if (showArrow)
                {
                    // Draw our own arrow: the system cursor handle may be empty.
                    PointF[] outline = [new(0, 0), new(1, 17), new(5, 13), new(9, 21),
                        new(12, 19.5f), new(8, 12), new(14, 12)];
                    g.FillPolygon(Brushes.Black, outline);
                    g.DrawPolygon(light, outline);
                }
                else
                {
                    g.FillEllipse(Brushes.Black, -2, -2, 4, 4);
                    g.DrawEllipse(light, -2, -2, 4, 4);
                }
            }

            return Present(image, location);
        }

        internal bool Render(PointerMotion motion, float scale, long now, bool arrow)
        {
            int radius = (int)Math.Ceiling(43 * scale);
            var tip = Point.Round(motion.Tip);
            var location = new Point(tip.X - radius, tip.Y - radius);
            using var image = new Bitmap(2 * radius, 2 * radius, PixelFormat.Format32bppPArgb);
            using (var g = Graphics.FromImage(image))
                motion.Draw(g, new PointF(radius, radius), scale, now, arrow);
            if (!Present(image, location)) return false;
            if (position == null && !SetWindowPos(Handle, -1, location.X, location.Y, 0, 0, 1 | 0x10 | 0x40 | 0x200))
                return false;
            position = tip;
            return true;
        }

        bool Present(Bitmap image, Point location)
        {
            var bitmap = image.GetHbitmap(Color.FromArgb(0));
            var dc = CreateCompatibleDC(0);
            var previous = SelectObject(dc, bitmap);
            try
            {
                Point origin = default;
                Size size = image.Size;
                uint blend = 0x01ff0000; // AC_SRC_OVER, opacity 255, AC_SRC_ALPHA
                return UpdateLayeredWindow(Handle, 0, ref location, ref size, dc, ref origin, 0, ref blend, 2);
            }
            finally
            {
                SelectObject(dc, previous);
                DeleteObject(bitmap);
                DeleteDC(dc);
            }
        }
    }
}
