using System.Diagnostics;
using System.Drawing.Drawing2D;
using System.Runtime.InteropServices;
using static ScreenLab.Native;

namespace LiteControl;

// Only this local panel is a recipient. Never emit a delayed click at the
// desktop or to a different foreground window.
internal sealed class GesturePanel : Form
{
    static string T(string zh, string en) => System.Globalization.CultureInfo.CurrentUICulture.TwoLetterISOLanguageName == "zh" ? zh : en;
    [DllImport("user32")] static extern nint SendMessageW(nint handle, uint message, nint wparam, nint lparam);
    readonly Font heading = new("Microsoft YaHei UI", 21, FontStyle.Bold);
    readonly Font body = new("Microsoft YaHei UI", 12);
    readonly Font detail = new("Microsoft YaHei UI", 10);
    readonly bool[] delivered = new bool[4], restored = new bool[4];
    readonly Stopwatch clock = Stopwatch.StartNew();
    readonly System.Windows.Forms.Timer timer = new() { Interval = 50 };
    int step;
    long next;
    int nativeClicks, nativeWheel, assistedClicks, assistedWheel, skipped;
    bool synthetic;
    sealed record Delivery(int Step, int Delta, long Due);
    Delivery? queued;
    volatile int awaiting;
    internal int Waiting => awaiting;
    internal bool Started => step > 0;
    internal bool Done => step == 4;
    internal bool Finished => Done && clock.ElapsedMilliseconds > next;
    internal GesturePanel()
    {
        Text = T("LiteCUA · 触摸板检测", "LiteCUA · Touchpad check");
        Cursor = Cursors.Arrow;
        FormBorderStyle = FormBorderStyle.FixedSingle;
        MinimizeBox = MaximizeBox = false;
        StartPosition = FormStartPosition.Manual;
        DoubleBuffered = true;
        BackColor = Color.FromArgb(246, 250, 253);
        var area = Screen.PrimaryScreen!.WorkingArea;
        Bounds = new(area.X + area.Width / 12, area.Y + area.Height / 7, area.Width * 2 / 3, area.Height * 5 / 7);
        TopMost = true;
        timer.Tick += (_, _) =>
        {
            var req = Volatile.Read(ref queued);
            if (req != null && Environment.TickCount64 >= req.Due &&
                Interlocked.CompareExchange(ref queued, null, req) == req)
                Receive(req.Step, req.Delta);
            if (step < 4 && delivered[step] && clock.ElapsedMilliseconds >= next)
            {
                step++;
                awaiting = step;
                if (step == 4) next = clock.ElapsedMilliseconds + 1550;
                Invalidate();
            }
        };
        Show();
        Activate();
        timer.Start();
    }

    internal bool CanReceive()
    {
        if (IsDisposed || !Visible || !IsHandleCreated) return false;
        var pt = Cursor.Position;
        return WindowFromPoint(pt) == Handle && ClientRectangle.Contains(PointToClient(pt));
    }

    internal void Offer(int which, int delta) =>
        Interlocked.Exchange(ref queued, new Delivery(which, delta, Environment.TickCount64 + 100));

    void Receive(int which, int delta)
    {
        if (which != awaiting || step != which || delivered[step] || !CanReceive()) { skipped++; return; }
        var p = Cursor.Position;
        synthetic = true;
        try
        {
            if (which == 3)
                SendMessageW(Handle, 0x20a, delta << 16, Messages.Packed(p));
            else if (which is 1 or 2)
            {
                int local = Messages.Packed(PointToClient(p));
                SendMessageW(Handle, 0x201, 1, local);
                SendMessageW(Handle, 0x202, 0, local);
            }
        }
        finally { synthetic = false; }
    }

    void Acknowledge()
    {
        if (Done || delivered[step]) return;
        delivered[step] = true;
        restored[step] = synthetic;
        awaiting = -1;
        next = clock.ElapsedMilliseconds + 750;
        Invalidate();
    }

    internal object Results() => new { delivered, restored, nativeClicks, assistedClicks, nativeWheel, assistedWheel, skipped };
    protected override void OnMouseDown(MouseEventArgs e)
    {
        base.OnMouseDown(e);
        if (e.Button != MouseButtons.Left || !ClientRectangle.Contains(e.Location)) return;
        if (synthetic) assistedClicks++; else nativeClicks++;
        if (step < 3) Acknowledge();
    }
    protected override void OnMouseWheel(MouseEventArgs e)
    {
        base.OnMouseWheel(e);
        if (!ClientRectangle.Contains(e.Location)) return;
        if (synthetic) assistedWheel++; else nativeWheel++;
        if (step == 3) Acknowledge();
    }

    internal async Task Ready(Action guard)
    {
        while (!Started)
        {
            guard();
            if (clock.Elapsed.TotalSeconds > 50) throw new Problem("panel_timeout", "The touchpad panel is idle.");
            await Task.Delay(40);
        }
    }

    protected override void OnPaint(PaintEventArgs e)
    {
        base.OnPaint(e);
        int h = ClientSize.Height, w = ClientSize.Width;
        bool received = Done || delivered[step];
        Color ink = Color.FromArgb(33, 53, 76), accent = Color.FromArgb(0, 128, 112);
        void Line(string text, int y, Font font, Color color) =>
            TextRenderer.DrawText(e.Graphics, text, font, new Rectangle(0, y-h/14, w, h/7), color,
                TextFormatFlags.HorizontalCenter | TextFormatFlags.VerticalCenter | TextFormatFlags.WordBreak);
        var g = e.Graphics;
        g.SmoothingMode = SmoothingMode.AntiAlias;
        int dots = step == 3 && !received ? 2 : 1, r = h/25;
        using var fill = new SolidBrush(received ? accent : Color.FromArgb(218, 236, 248));
        using var pen = new Pen(received ? Color.White : Color.FromArgb(30, 122, 186), Math.Max(2, r/10));
        for (int i = 0; i < dots; i++)
        {
            int x = w/2 + (2*i-dots+1)*r*5/4, y=h*34/100;
            g.FillEllipse(fill,x-r,y-r,r*2,r*2);
            if (received) g.DrawLines(pen, new Point[] {new(x-r/2,y),new(x-r/8,y+r/3),new(x+r/2,y-r/3)});
            else g.DrawEllipse(pen,x-r/2,y-r/2,r,r);
        }
        string title = step switch
        {
            0 => T("把箭头移进来，轻点一下开始", "Move the pointer here and tap to begin"),
            1 => T("单指轻点一下", "Tap with one finger"),
            2 => T("按下触摸板左下角，再松开", "Click the lower left corner and release"),
            3 => T("两根手指一起向上滑", "Slide two fingers up"),
            _ => T("检测完成，可以停手了", "Touchpad check complete")
        };
        string hint = step switch
        {
            0 => T("把指针放在窗口中央，全程只用触摸板", "Keep the pointer near the center and use only the touchpad."),
            1 => T("用一根手指轻碰一下就抬起，不要用力按", "Touch the pad briefly without pressing down."),
            2 => T("像按鼠标左键一样，按出咔哒感", "Press firmly until you feel a click."),
            3 => T("两指并排，像平时滚动网页一样", "Use the same gesture you use to scroll a page."),
            _ => T("窗口即将关闭", "This window will close automatically.")
        };
        Line(step is 0 or 4 ? T("触摸板检测", "Touchpad check") : T($"第 {step} 步 / 共 3 步",$"Step {step} of 3"), h/6, detail, Color.SlateGray);
        Line(received && !Done ? T("已收到","Got it") : title, h/2, heading, received ? accent : ink);
        Line(received && !Done ? T("请稍等","One moment") : hint, h*61/100, body, Color.SlateGray);
        Line(T("Esc 退出","Esc to exit"),h*9/10,detail,Color.SlateGray);
    }

    protected override void Dispose(bool disposing)
    {
        if (disposing) { timer.Dispose(); heading.Dispose(); body.Dispose(); detail.Dispose(); }
        base.Dispose(disposing);
    }
}
