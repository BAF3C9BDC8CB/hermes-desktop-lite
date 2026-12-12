using ScreenLab;
using System.Drawing.Imaging;
using System.Runtime.InteropServices;
using System.Text.Json;

namespace LiteControl;

internal sealed partial class PreviewWindow : Form
{
    [StructLayout(LayoutKind.Sequential)]
    struct WindowRect { public int Left, Top, Right, Bottom; }
    [DllImport("dwmapi")] static extern int DwmSetWindowAttribute(nint h, int key, ref int value, int size);
    [DllImport("user32")] static extern bool SetWindowDisplayAffinity(nint h, uint mode);
    [DllImport("user32", CharSet = CharSet.Unicode)] static extern bool SetPropW(nint h, string key, nint value);
    readonly Action<string> command;
    readonly bool english = Environment.GetEnvironmentVariable("LITE_PREVIEW_LANG") == "en";
    readonly System.Windows.Forms.Timer hintDelay = new() { Interval = 320 };
    PreviewHint? hint;
    Bitmap? frame;
    Size resolution;
    string[] apps = [];
    bool paused, ready, folded, expanded, positioned, assisting;
    string? helpText;
    Rectangle normal;
    string hover = "", pressed = "";
    const int Header = 28, Footer = 5, Inset = 5;
    int Unit(float n) => (int)Math.Round(n * DeviceDpi / 96.0);
    string T(string cn, string en) => english ? en : cn;
    internal bool NeedsFrame => Visible && !folded && !paused && !assisting;
    protected override bool ShowWithoutActivation => true;
    protected override CreateParams CreateParams
    {
        get
        {
            var p = base.CreateParams;
            p.ExStyle |= 0x08000080; // WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW
            p.Style |= 0x40000; // WS_THICKFRAME supplies native edge resizing
            return p;
        }
    }

    internal PreviewWindow(Action<string> command)
    {
        this.command = command;
        hintDelay.Tick += ShowHint;
        Text = T("Hermes Lite · 工作屏", "Hermes Lite · Work screen");
        FormBorderStyle = FormBorderStyle.None;
        AutoScaleMode = AutoScaleMode.None;
        StartPosition = FormStartPosition.Manual;
        ShowInTaskbar = false;
        TopMost = true;
        DoubleBuffered = true;
        ResizeRedraw = true;
        BackColor = Hex(colors[0]);
        SetStyle(ControlStyles.StandardDoubleClick, true);
    }

    protected override void OnHandleCreated(EventArgs e)
    {
        base.OnHandleCreated(e);
        int rounding = 2, border = ColorTranslator.ToWin32(Hex(colors[3]));
        DwmSetWindowAttribute(Handle, 33, ref rounding, 4);
        DwmSetWindowAttribute(Handle, 34, ref border, 4);
        SetWindowDisplayAffinity(Handle, 0x11);
        SetPropW(Handle, "HermesLite.WorkPreview", 1);
    }

    Rectangle Area => Screen.PrimaryScreen!.WorkingArea;
    Rectangle Fit(Rectangle r)
    {
        var a = Area;
        int w = Math.Clamp(r.Width, Math.Min(Unit(340), a.Width), a.Width);
        int h = folded ? Unit(Header) : Math.Clamp(r.Height, Math.Min(Unit(208), a.Height), a.Height);
        return new(Math.Clamp(r.X, a.Left, a.Right - w), Math.Clamp(r.Y, a.Top, a.Bottom - h), w, h);
    }

    void Position()
    {
        Location = Area.Location;
        _ = Handle;
        var a = Area;
        int width = Math.Clamp(a.Width * 28 / 100, Unit(396), Unit(550));
        int height = Unit(Header + Footer) + (width - Unit(Inset * 2)) * resolution.Height / resolution.Width;
        var initial = new Rectangle(a.Right - width - Unit(14), a.Top + (a.Height - height) * 3 / 10, width, height);
        if (Environment.GetEnvironmentVariable("LITE_PREVIEW_RECT") is string saved &&
            JsonSerializer.Deserialize<int[]>(saved) is [var x, var y, var w, var h] &&
            x is >= 0 and < 100000 && y is >= 0 and < 100000 && w is >= 300 and < 100000 && h is >= 160 and < 100000)
            initial = new Rectangle(a.Left + Unit(x), a.Top + Unit(y), Unit(w), Unit(h));
        normal = Bounds = Fit(initial);
        positioned = true;
    }

    void Remember()
    {
        if (!positioned) return;
        Bounds = Fit(Bounds);
        // Moving or resizing the enlarged view must not replace the restore rectangle.
        if (expanded) return;
        normal = folded ? new Rectangle(Location, normal.Size) : Bounds;
        int Logical(int n) => (int)Math.Round(n * 96.0 / DeviceDpi);
        var r = normal;
        command("bounds " + JsonSerializer.Serialize(new[] { Logical(r.X - Area.X), Logical(r.Y - Area.Y), Logical(r.Width), Logical(r.Height) }));
        Invalidate();
    }

    internal void ShowWork(Size size, string[] names, bool stopped, string? question = null)
    {
        bool help = !string.IsNullOrWhiteSpace(question);
        bool changed = helpText != question;
        if (resolution != size || changed) NoFrame();
        if (changed)
        {
            Hover("");
            pressed = "";
            assisting = help;
            helpText = question;
            if (help && folded) ToggleSize("fold");
        }
        resolution = size;
        if (!positioned) Position();
        if (!Visible)
        {
            Bounds = Fit(Bounds);
            Show();
            Native.PinPreview(Handle);
        }
        else if (!Native.IsTopmost(Handle))
        {
            // Form.TopMost can remain true after Windows changes the actual z-order band.
            Native.PinPreview(Handle);
        }
        if (!changed && apps.SequenceEqual(names) && paused == stopped) return;
        apps = names;
        paused = stopped;
        if (hover is "resume" or "pause") Hover("");
        Invalidate();
    }
    internal void Conceal() { Hover(""); Hide(); NoFrame(); }
    internal void NoFrame()
    {
        frame?.Dispose(); frame = null; ready = false;
        Invalidate();
    }
    internal Bitmap Buffer(Size size)
    {
        if (frame != null && frame.Size != size) NoFrame();
        return frame ??= new Bitmap(size.Width, size.Height, PixelFormat.Format24bppRgb);
    }
    internal void FrameReady()
    {
        if (!ready) { ready = true; Invalidate(); return; }
        Invalidate(new Rectangle(0, Unit(Header), Width, Math.Max(1, Height - Unit(Header + Footer))));
    }

    void ToggleSize(string action)
    {
        if (action == "fold")
        {
            folded = !folded;
            expanded = false;
            Bounds = Fit(normal);
        }
        else
        {
            folded = false;
            expanded = !expanded;
            var a = Area;
            int w = Math.Max(normal.Width, a.Width * 62 / 100);
            int h = Math.Min(a.Height * 88 / 100, Unit(Header + Footer) + (w - Unit(Inset * 2)) * resolution.Height / resolution.Width);
            Bounds = Fit(!expanded ? normal : new Rectangle(normal.Right - w, normal.Y + (normal.Height - h) / 2, w, h));
        }
        Hover("");
        Invalidate();
    }

    internal int Hit(Point p)
    {
        if (p.Y >= Unit(2) && ButtonAt(p) != "") return 1;
        int edge = Unit(6);
        bool l = p.X < edge, r = p.X >= Width - edge, t = p.Y < edge, b = p.Y >= Height - edge;
        if (!folded)
        {
            if (t) return l ? 13 : r ? 14 : 12;
            if (b) return l ? 16 : r ? 17 : 15;
            if (l || r) return l ? 10 : 11;
        }
        return 2;
    }
    protected override void WndProc(ref Message m)
    {
        switch (m.Msg)
        {
            // Keep WS_THICKFRAME for edge dragging, but let the themed client
            // own all pixels even when Windows repaints an active/inactive frame.
            case 0x83: // WM_NCCALCSIZE
            case 0x85: // WM_NCPAINT
                m.Result = 0; return;
            case 0x86: // WM_NCACTIVATE
                m.Result = 1; return;
            case 0x21: // WM_MOUSEACTIVATE
                Native.PinPreview(Handle);
                m.Result = 3; return; // MA_NOACTIVATE
            case 0x84:
                var p = PointToClient(new Point(unchecked((short)(long)m.LParam), unchecked((short)((long)m.LParam >> 16))));
                m.Result = Hit(p); return;
            case 0xa3 when m.WParam == 2: ToggleSize(folded ? "fold" : "zoom"); return;
            case 0x24:
                base.WndProc(ref m);
                Marshal.WriteInt32(m.LParam, 24, Unit(340));
                Marshal.WriteInt32(m.LParam, 28, Unit(folded ? Header : 208));
                return;
            case 0x216: // Keep the viewer off its own source display during a drag.
            case 0x214:
                var rect = Marshal.PtrToStructure<WindowRect>(m.LParam);
                var box = Fit(Rectangle.FromLTRB(rect.Left, rect.Top, rect.Right, rect.Bottom));
                Marshal.StructureToPtr(new WindowRect { Left = box.Left, Top = box.Top, Right = box.Right, Bottom = box.Bottom }, m.LParam, false);
                m.Result = 1; return;
            case 0xa0: // WM_NCMOUSEMOVE over the draggable area or the resize border.
            case 0x231: Hover(""); break;
            case 0x232: Remember(); Native.PinPreview(Handle); break;
        }
        base.WndProc(ref m);
    }

    string ButtonAt(Point p) => Buttons().FirstOrDefault(b => b.Box.Contains(p)).Id ?? "";
    void Hover(string id)
    {
        if (hover == id) return;
        hintDelay.Stop();
        bool switching = hint?.Visible == true;
        hint?.Hide();
        hover = id;
        Cursor = id == "" ? Cursors.Default : Cursors.Hand;
        if (id != "" && pressed == "")
        {
            hintDelay.Interval = switching ? 80 : 320;
            hintDelay.Start();
        }
        Invalidate();
    }
    void ShowHint(object? sender, EventArgs e)
    {
        hintDelay.Stop();
        if (!Visible || hover == "" || hover == "complete-assist" || pressed != "") return;
        var button = Buttons().FirstOrDefault(b => b.Id == hover);
        if (button.Hint == null) return;
        hint ??= new PreviewHint();
        hint.Present(this, button);
    }
    protected override void OnMouseMove(MouseEventArgs e) { base.OnMouseMove(e); Hover(ButtonAt(e.Location)); }
    protected override void OnMouseLeave(EventArgs e) { base.OnMouseLeave(e); Hover(""); }
    protected override void OnMouseDown(MouseEventArgs e)
    {
        base.OnMouseDown(e);
        if (e.Button == MouseButtons.Left) { pressed = ButtonAt(e.Location); Hover(""); Invalidate(); }
    }
    protected override void OnMouseUp(MouseEventArgs e)
    {
        base.OnMouseUp(e);
        string id = pressed;
        pressed = "";
        Invalidate();
        if (id == "" || e.Button != MouseButtons.Left || id != ButtonAt(e.Location)) return;
        if (id is "fold" or "zoom") ToggleSize(id);
        else command(id);
    }
    protected override void Dispose(bool disposing)
    {
        if (disposing) { hintDelay.Dispose(); hint?.Dispose(); frame?.Dispose(); tint?.Dispose(); foreach (var path in glyphs.Values) path.Dispose(); }
        base.Dispose(disposing);
    }
}
