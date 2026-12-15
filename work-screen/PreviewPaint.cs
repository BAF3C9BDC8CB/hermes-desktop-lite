using System.Drawing.Drawing2D;
using System.Drawing.Imaging;
using System.Text.Json;
using System.Xml.Linq;
using System.Runtime.InteropServices;

namespace LiteControl;

internal sealed partial class PreviewWindow
{
    readonly int[] colors = ReadColors();
    readonly Bitmap? tint = ReadTint();
    readonly Dictionary<string, GraphicsPath> glyphs = [];
    static int[] ReadColors()
    {
        if (Environment.GetEnvironmentVariable("LITE_PREVIEW_COLORS") is string json &&
            JsonSerializer.Deserialize<int[]>(json) is { Length: 8 } palette) return palette;
        return [0xdcf0f9, 0x163345, 0x52718a, 0xb6dbee, 0xcfe9f7, 0x23866a, 0xae7710, 0xc2473f];
    }

    static Bitmap? ReadTint()
    {
        if (Environment.GetEnvironmentVariable("LITE_PREVIEW_TINT") != "1") return null;
        byte[] pixels = new byte[96 * 54 * 4];
        Console.OpenStandardInput().ReadExactly(pixels);
        var bmp = new Bitmap(96, 54, PixelFormat.Format32bppArgb);
        var bits = bmp.LockBits(new(0, 0, 96, 54), ImageLockMode.WriteOnly, bmp.PixelFormat);
        try { Marshal.Copy(pixels, 0, bits.Scan0, pixels.Length); }
        finally { bmp.UnlockBits(bits); }
        return bmp;
    }

    internal record struct ButtonSpec(string Id, Rectangle Box, string Hint);
    internal IEnumerable<ButtonSpec> Buttons()
    {
        int right = Width - Unit(5);
        ButtonSpec Next(string id, string hint, int width = 32)
        {
            right -= Unit(width);
            return new(id, new(right, Unit(1), Unit(width), Unit(Header - 2)), hint);
        }
        yield return Next("hide", T("隐藏预览", "Hide preview"), 36);
        yield return Next("zoom", expanded ? T("还原", "Restore") : T("放大", "Enlarge"), 36);
        yield return Next("minimize", T("最小化到任务栏", "Minimize to taskbar"), 36);
        right -= Unit(13);
        yield return Next("stop", T("停止电脑操作", "Stop computer use"));
        if (assisting)
        {
            int width = Unit(english ? 146 : 122);
            yield return new("complete-assist", new((Width - width) / 2, Height / 2 + Unit(24), width, Unit(30)), T("已完成，继续", "Done, continue"));
            yield return Next(paused ? "resume" : "pause", paused ? T("继续操作", "Resume") : T("暂停操作", "Pause"));
            yield break;
        }
        yield return Next("takeback", T("取回窗口并暂停", "Return windows and pause"));
        yield return Next(paused ? "resume" : "pause", paused ? T("继续操作", "Resume") : T("暂停操作", "Pause"));
    }

    static Color Hex(int hex) => Color.FromArgb(unchecked((int)0xff000000) | hex);
    void Label(Graphics g, string text, Rectangle r, int color, float size = 12, bool bold = false, bool center = false)
    {
        if (r.Width < Unit(14)) return;
        using var font = new Font(english ? "Segoe UI" : "Microsoft YaHei UI", Unit(size), bold ? FontStyle.Bold : FontStyle.Regular, GraphicsUnit.Pixel);
        TextRenderer.DrawText(g, text, font, r, Hex(color),
            TextFormatFlags.VerticalCenter | TextFormatFlags.NoPadding | TextFormatFlags.SingleLine |
            TextFormatFlags.NoPrefix | TextFormatFlags.EndEllipsis | (center ? TextFormatFlags.HorizontalCenter : TextFormatFlags.Left));
    }
    static void Round(Graphics g, Rectangle box, int radius, Color fill)
    {
        using var path = Rounded(box, radius);
        using var brush = new SolidBrush(fill);
        g.FillPath(brush, path);
    }
    static GraphicsPath Rounded(Rectangle box, int radius)
    {
        int d = Math.Min(radius * 2, Math.Min(box.Width, box.Height));
        var path = new GraphicsPath();
        path.AddArc(box.Left, box.Top, d, d, 180, 90);
        path.AddArc(box.Right - d, box.Top, d, d, 270, 90);
        path.AddArc(box.Right - d, box.Bottom - d, d, d, 0, 90);
        path.AddArc(box.Left, box.Bottom - d, d, d, 90, 90);
        path.CloseFigure();
        return path;
    }

    // Lite's title bar and transcript icons are monochrome SVG paths.
    GraphicsPath GlyphPath(string name)
    {
        if (glyphs.TryGetValue(name, out var icon)) return icon;
        icon = new GraphicsPath();
        using var data = typeof(PreviewWindow).Assembly.GetManifestResourceStream("preview." + name)!;
        var svg = XElement.Load(data);
        foreach (var path in svg.Elements())
        {
            if (path.Attribute("d") is not { } d) continue;
            var geometry = System.Windows.Media.Geometry.Parse(d.Value).GetFlattenedPathGeometry(0.05, System.Windows.Media.ToleranceType.Absolute);
            foreach (var figure in geometry.Figures)
            {
                var points = new List<PointF> { new((float)figure.StartPoint.X, (float)figure.StartPoint.Y) };
                foreach (var segment in figure.Segments)
                {
                    if (segment is System.Windows.Media.PolyLineSegment line)
                        points.AddRange(line.Points.Select(p => new PointF((float)p.X, (float)p.Y)));
                    if (segment is System.Windows.Media.LineSegment single)
                        points.Add(new((float)single.Point.X, (float)single.Point.Y));
                }
                if (points.Count < 2) continue;
                icon.StartFigure();
                icon.AddLines(points.ToArray());
                if (figure.IsClosed) icon.CloseFigure();
            }
        }
        if (name == "desktop")
        {
            icon.StartFigure();
            icon.AddArc(3, 4, 4, 4, 180, 90);
            icon.AddArc(17, 4, 4, 4, 270, 90);
            icon.AddArc(17, 13, 4, 4, 0, 90);
            icon.AddArc(3, 13, 4, 4, 90, 90);
            icon.CloseFigure();
        }
        return glyphs[name] = icon;
    }

    void Glyph(Graphics g, string id, int x, int y, int color)
    {
        var state = g.Save();
        g.TranslateTransform(x, y);
        float s = DeviceDpi / 96f * 0.92f;
        g.ScaleTransform(s, s);
        using var pen = new Pen(Hex(color), 1.5f) { StartCap = LineCap.Round, EndCap = LineCap.Round, LineJoin = LineJoin.Round };
        using var brush = new SolidBrush(Hex(color));
        if (id == "resume") g.DrawPolygon(pen, new Point[] { new(-4, -6), new(5, 0), new(-4, 6) });
        else if (id == "stop")
        {
            g.DrawEllipse(pen, -7, -7, 14, 14);
            Round(g, new Rectangle(-3, -3, 6, 6), 1, brush.Color);
        }
        else if (id == "pause")
        {
            g.DrawLine(pen, -3, -5, -3, 5); g.DrawLine(pen, 3, -5, 3, 5);
        }
        else
        {
            string name = id switch
            {
                "minimize" => "chrome-minimize",
                "zoom" => expanded ? "chrome-restore" : "chrome-maximize",
                "hide" => "chrome-close",
                "takeback" => "arrow-back-up",
                _ => "desktop"
            };
            if (name.StartsWith("chrome-"))
            {
                g.TranslateTransform(-8, -8);
                g.FillPath(brush, GlyphPath(name));
            }
            else
            {
                g.ScaleTransform(0.75f, 0.75f);
                g.TranslateTransform(-12, -12);
                pen.Width = name == "desktop" ? 1.6f : 2;
                g.DrawPath(pen, GlyphPath(name));
            }
        }
        g.Restore(state);
    }

    protected override void OnPaint(PaintEventArgs e)
    {
        base.OnPaint(e);
        var g = e.Graphics;
        g.SmoothingMode = SmoothingMode.AntiAlias;
        g.InterpolationMode = InterpolationMode.HighQualityBilinear;
        if (tint != null) g.DrawImage(tint, ClientRectangle);
        int top = Unit(Header), cy = top / 2;
        var area = new Rectangle(Unit(Inset), top, Width - Unit(Inset) * 2, Height - top - Unit(Footer));
        if (area.Height > 0)
        {
            var saved = g.Save();
            using var clip = Rounded(area, Unit(5));
            g.SetClip(clip, CombineMode.Intersect);
            using var backdrop = new SolidBrush(Color.FromArgb(assisting ? 18 : 75, Hex(colors[2])));
            g.FillRectangle(backdrop, area);
            if (assisting)
            {
                int mid = Height / 2;
                Label(g, T("Hermes 等待你操作", "Hermes is waiting for you"),
                    new(Unit(18), mid - Unit(37), Width - Unit(36), Unit(25)), colors[1], 14, true, true);
                Label(g, helpText ?? "",
                    new(Unit(12), mid - Unit(9), Width - Unit(24), Unit(23)), colors[1], 12, false, true);
                var button = Buttons().Single(b => b.Id == "complete-assist").Box;
                Round(g, button, Unit(6), Hex(colors[1]));
                if (hover == "complete-assist") Round(g, button, Unit(6), Color.FromArgb(35, Hex(colors[0])));
                Label(g, T("已完成，继续", "Done, continue"), button, colors[0], 12, true, true);
            }
            else if (ready && frame != null)
            {
                double factor = Math.Min((double)area.Width / frame.Width, (double)area.Height / frame.Height);
                int w = (int)Math.Round(frame.Width * factor), h = (int)Math.Round(frame.Height * factor);
                var dest = new Rectangle((Width - w) / 2, area.Top + (area.Height - h) / 2, w, h);
                if (dest.Size == frame.Size) g.DrawImageUnscaled(frame, dest.Location);
                else g.DrawImage(frame, dest);
                pointerBox = dest;
                if (NeedsFrame && pointerLive)
                    pointerMotion.Draw(g, pointerMotion.Tip, Math.Max(.75f, DeviceDpi / 120f), Environment.TickCount64);
            }
            else Label(g, paused ? T("已暂停", "Paused") : T("正在获取副屏画面", "Waiting for preview"), area, colors[1], 12, false, true);
            g.Restore(saved);
            using var outline = new Pen(Color.FromArgb(100, Hex(colors[3])), 1);
            g.DrawPath(outline, clip);
            using var grip = new Pen(Hex(colors[2]), Math.Max(1, Unit(.75f)));
            g.DrawLine(grip, Width - Unit(6), Height - Unit(2), Width - Unit(2), Height - Unit(6));
            g.DrawLine(grip, Width - Unit(10), Height - Unit(2), Width - Unit(2), Height - Unit(10));
        }
        if (!e.ClipRectangle.IntersectsWith(new Rectangle(0, 0, Width, top))) return;
        Glyph(g, "monitor", Unit(19), cy, colors[1]);
        int titleWidth = Unit(english ? 76 : 43);
        bool narrowPaused = paused && Width - Unit(277) - titleWidth <= Unit(42);
        Label(g, narrowPaused ? T("已暂停", "Paused") : T("工作屏", "Work screen"), new(Unit(34), 0, titleWidth, top), colors[1], 12, true);
        int dot = Unit(36) + titleWidth;
        Round(g, new(dot, cy - Unit(3), Unit(6), Unit(6)), Unit(3), Hex(colors[paused ? 6 : ready ? 5 : 2]));
        int start = dot + Unit(14);
        int room = Width - Unit(227) - start;
        string status = assisting ? T("等待你操作", "Waiting for you") : paused ? T("已暂停", "Paused") : apps.Length > 0 ? string.Join(" · ", apps) : "";
        if (!narrowPaused && room > Unit(42)) Label(g, status, new(start, 0, room, top), colors[paused ? 6 : 2], 12);
        using var divider = new Pen(Color.FromArgb(95, Hex(colors[2])), 1);
        g.DrawLine(divider, Width - Unit(119), Unit(6), Width - Unit(119), top - Unit(6));
        foreach (var b in Buttons())
        {
            if (b.Id == "complete-assist") continue;
            bool hot = hover == b.Id;
            bool danger = b.Id is "stop" or "hide";
            var r = b.Box;
            if (hot || pressed == b.Id)
            {
                var fill = danger ? Hex(colors[7]) : Hex(colors[4]);
                Round(g, Rectangle.Inflate(r, -Unit(1), 0), Unit(5),
                    Color.FromArgb(danger ? (pressed == b.Id ? 70 : 35) : (pressed == b.Id ? 190 : 150), fill));
            }
            Glyph(g, b.Id, r.Left + r.Width / 2, cy, b.Id == "stop" || (hot && danger) ? colors[7] : colors[1]);
        }
    }
}
