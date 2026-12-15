using System.ComponentModel;
using System.Drawing.Imaging;
using System.Runtime.InteropServices;

namespace LiteControl;

internal sealed partial class PreviewWindow
{
    [DllImport("user32")] static extern nint GetDC(nint window);
    [DllImport("user32")] static extern int ReleaseDC(nint window, nint dc);
    [DllImport("gdi32")] static extern int SetStretchBltMode(nint dc, int mode);
    [DllImport("gdi32")] static extern bool SetBrushOrgEx(nint dc, int x, int y, nint old);
    [DllImport("gdi32", SetLastError = true)]
    static extern bool StretchBlt(nint dst, int x, int y, int w, int h, nint src, int sx, int sy, int sw, int sh, uint op);
    [DllImport("msvcrt", CallingConvention = CallingConvention.Cdecl)]
    static extern int memcmp(nint a, nint b, nuint count);

    Bitmap? pending;

    // Downsample in the screen copy. The agent's full-resolution screenshots
    // go through a separate path and never use the preview buffers.
    internal void ReadFrame(Rectangle area)
    {
        int w = Math.Max(1, ClientSize.Width - Unit(2 * Inset));
        int h = Math.Max(1, ClientSize.Height - Unit(Header + Footer));
        double scale = Math.Min(1, Math.Min((double)w / area.Width, (double)h / area.Height));
        var size = new Size(Math.Max(1, (int)Math.Round(area.Width * scale)), Math.Max(1, (int)Math.Round(area.Height * scale)));
        if (pending != null && pending.Size != size) { pending.Dispose(); pending = null; }
        pending ??= new Bitmap(size.Width, size.Height, PixelFormat.Format32bppRgb);
        using var g = Graphics.FromImage(pending);
        var src = GetDC(0);
        if (src == 0) throw new Win32Exception();
        try
        {
            var dst = g.GetHdc();
            try
            {
                const int halftone = 4;
                const uint copy = 0x00cc0020;
                SetStretchBltMode(dst, halftone);
                SetBrushOrgEx(dst, 0, 0, 0);
                if (!StretchBlt(dst, 0, 0, size.Width, size.Height, src, area.X, area.Y, area.Width, area.Height, copy))
                    throw new Win32Exception();
            }
            finally { g.ReleaseHdc(dst); }
        }
        finally { ReleaseDC(0, src); }
    }

    static bool SamePixels(Bitmap a, Bitmap b)
    {
        if (a.Size != b.Size) return false;
        var bounds = new Rectangle(Point.Empty, a.Size);
        // Both are our top-down, packed 32-bit preview buffers.
        var left = a.LockBits(bounds, ImageLockMode.ReadOnly, a.PixelFormat);
        try
        {
            var right = b.LockBits(bounds, ImageLockMode.ReadOnly, b.PixelFormat);
            try
            {
                return left.Stride == a.Width * 4 && right.Stride == left.Stride &&
                    memcmp(left.Scan0, right.Scan0, (nuint)(left.Stride * a.Height)) == 0;
            }
            finally { b.UnlockBits(right); }
        }
        finally { a.UnlockBits(left); }
    }

    internal bool PublishFrame()
    {
        if (pending == null || frame != null && SamePixels(frame, pending)) return false;
        (pending, frame) = (frame, pending);
        if (!ready) { ready = true; Invalidate(); }
        else Invalidate(new Rectangle(0, Unit(Header), Width, Math.Max(1, Height - Unit(Header + Footer))));
        return true;
    }
}
