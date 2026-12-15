namespace LiteControl;

internal sealed partial class PreviewWindow
{
    // These buttons share one non-activating HWND. A control-wide ToolTip
    // cannot track their individual hit regions on an inactive form.
    sealed class PreviewHint : Form
    {
        [System.Runtime.InteropServices.DllImport("user32")]
        static extern bool ShowWindow(nint window, int mode);
        internal new bool Visible => IsHandleCreated && ScreenLab.Native.IsWindowVisible(Handle);
        internal new void Hide() { if (IsHandleCreated) ShowWindow(Handle, 0); }
        readonly TextFormatFlags flags = TextFormatFlags.SingleLine | TextFormatFlags.NoPadding |
            TextFormatFlags.NoPrefix | TextFormatFlags.HorizontalCenter | TextFormatFlags.VerticalCenter;
        Font? labelFont;
        protected override bool ShowWithoutActivation => true;
        protected override CreateParams CreateParams
        {
            get
            {
                var p = base.CreateParams;
                p.ExStyle |= 0x08000080; // WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW
                return p;
            }
        }

        internal PreviewHint()
        {
            FormBorderStyle = FormBorderStyle.None;
            AutoScaleMode = AutoScaleMode.None;
            StartPosition = FormStartPosition.Manual;
            ShowInTaskbar = false;
            TopMost = true;
            DoubleBuffered = true;
        }

        internal void Present(PreviewWindow owner, ButtonSpec button)
        {
            Text = button.Hint;
            BackColor = Hex(owner.colors[1]);
            ForeColor = Hex(owner.colors[0]);
            labelFont?.Dispose();
            labelFont = new Font(owner.english ? "Segoe UI" : "Microsoft YaHei UI", owner.Unit(12), GraphicsUnit.Pixel);
            var size = TextRenderer.MeasureText(Text, labelFont, Size.Empty, flags);
            int w = size.Width + owner.Unit(18), h = Math.Max(owner.Unit(25), size.Height + owner.Unit(8));
            var area = owner.Area;
            var center = owner.PointToScreen(new Point(button.Box.Left + button.Box.Width / 2, owner.Unit(Header)));
            int x = Math.Clamp(center.X - w / 2, area.Left, area.Right - w);
            int y = center.Y + owner.Unit(4);
            if (y + h > area.Bottom) y = owner.Top - h - owner.Unit(4);
            Bounds = new Rectangle(x, y, w, h);
            // A taskbar restore can activate the owner. Show the hint without
            // changing the active window even when both share the UI thread.
            Owner = owner;
            ShowWindow(Handle, 8); // SW_SHOWNA
            Invalidate();
            ScreenLab.Native.PinPreview(Handle);
        }

        protected override void OnHandleCreated(EventArgs e)
        {
            base.OnHandleCreated(e);
            int rounding = 3;
            DwmSetWindowAttribute(Handle, 33, ref rounding, 4);
            SetWindowDisplayAffinity(Handle, 0x11);
            SetPropW(Handle, "HermesLite.WorkPreview", 1);
        }

        protected override void OnPaint(PaintEventArgs e)
        {
            TextRenderer.DrawText(e.Graphics, Text, labelFont, ClientRectangle, ForeColor, flags);
        }

        protected override void Dispose(bool disposing)
        {
            if (disposing) labelFont?.Dispose();
            base.Dispose(disposing);
        }
    }
}
