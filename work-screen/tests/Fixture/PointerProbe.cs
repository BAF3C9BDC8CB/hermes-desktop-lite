using System.Runtime.InteropServices;

// Sample only the blank green region of this test window. A visible HWND or
// CURSOR_SHOWING alone says nothing about the pixels on the primary display.
internal sealed class PointerProbe
{
    [DllImport("user32")] static extern nint GetDC(nint h);
    [DllImport("user32")] static extern int ReleaseDC(nint window, nint dc);
    [DllImport("user32")] static extern nint WindowFromPoint(Point p);
    [DllImport("gdi32")] static extern bool BitBlt(nint dst, int x, int y, int w, int h, nint src, int sx, int sy, uint operation);

    internal int Samples { get; private set; }
    internal int Visible { get; private set; }
    internal bool Read(Form form)
    {
        Point mouse = Cursor.Position;
        Point local = form.PointToClient(mouse);
        int r = (int)Math.Round(10 * form.DeviceDpi / 96.0);
        if (local.X < r + 18 || local.X >= form.Width * .8 - r ||
            local.Y < 138 + r || local.Y >= form.Height - r - 22 ||
            WindowFromPoint(mouse) != form.Handle) return false;

        int half = r + 3;
        using var bitmap = new Bitmap(half * 2 + 1, 5);
        using (var g = Graphics.FromImage(bitmap))
        {
            nint src = GetDC(0);
            if (src == 0) return false;
            try
            {
                nint dst = g.GetHdc();
                try
                {
                    const uint copyLayered = 0x40cc0020;
                    if (!BitBlt(dst, 0, 0, bitmap.Width, bitmap.Height, src, mouse.X - half, mouse.Y - 2, copyLayered))
                        return false;
                }
                finally { g.ReleaseHdc(dst); }
            }
            finally { ReleaseDC(0, src); }
        }
        if (Cursor.Position != mouse) return false;
        bool Rim(int center)
        {
            bool light = false, dark = false;
            for (int x = center - 3; x <= center + 3; x++)
            for (int y = 0; y < bitmap.Height; y++)
            {
                var color = bitmap.GetPixel(x, y);
                light |= color.R > 180;
                dark |= color.G < 110;
            }
            return light && dark;
        }
        Samples++;
        if (Rim(half - r) && Rim(half + r)) Visible++;
        return true;
    }
}
