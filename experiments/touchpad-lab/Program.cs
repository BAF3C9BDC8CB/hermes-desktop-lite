using System.Diagnostics;
using System.Drawing.Drawing2D;

class Lab : Form
{
    [STAThread]
    static void Main(string[] args)
    {
        ApplicationConfiguration.Initialize();
        using var gate = new Mutex(true, @"Local\LiteCUA-PadLab-" + Environment.UserName, out bool only);
        if (!only) return;
        using var lab = new Lab();
        if (args.Contains("--simulate"))
        {
            if (!TouchpadSlide.Supported) { Environment.ExitCode = 2; return; }
            lab.mode.SelectedIndex = 2;
            lab.diagnostics.Checked = true;
            lab.Shown += (_, _) => lab.BeginInvoke(async () =>
            {
                await lab.RunOnce();
                Environment.ExitCode = lab.trial.Result == "本轮完成" ? 0 : 1;
                if (!lab.IsDisposed && lab.trial.IsOpen) await lab.RunOnce(shut:true);
                if (!lab.IsDisposed) lab.Close();
            });
        }
        else if (args.Contains("--open")) lab.Shown += (_, _) => lab.BeginInvoke(() => lab.BeginRun(false, true));
        Application.Run(lab);
    }
    readonly Color ink = Color.FromArgb(31, 38, 62), dim = Color.FromArgb(87, 98, 125), purple = Color.FromArgb(83, 67, 190);
    readonly System.Windows.Forms.Timer clock = new() { Interval = 95 };
    readonly Button start = new(), fresh = new(), stop = new(), copy = new(), logs = new();
    readonly ComboBox mode = new(), duration = new();
    readonly CheckBox diagnostics = new();
    readonly TextBox edit = new();
    readonly Button open = new(), close = new();
    readonly ToolTip help = new();
    readonly Trial trial = new();
    bool quitting;
    string tip = "";
    int run;
    float D => DeviceDpi / 96f;
    int U(int v) => (int)Math.Round(v * D);
    Font Face(float n, bool bold = false) => new("Microsoft YaHei UI", n * D, bold ? FontStyle.Bold : FontStyle.Regular, GraphicsUnit.Pixel);
    void Place(Control c, int x, int y, int width, int height)
    {
        c.SetBounds(U(x), U(y), U(width), U(height)); Controls.Add(c);
    }
    void ButtonStyle(Button b, string s, int x, int y, int width, Color bg, Color fg, Action click)
    {
        b.Text = s; b.FlatStyle = FlatStyle.Flat; b.FlatAppearance.BorderSize = 0; b.BackColor = bg; b.ForeColor = fg;
        b.Font = Face(14, true); b.Cursor = Cursors.Hand;
        b.Click += (_, _) => click();
        Place(b, x, y, width, 37);
    }
    void Options(ComboBox c, string[] options, int x, int w)
    {
        c.DropDownStyle = ComboBoxStyle.DropDownList; c.Font = Face(14);
        c.Items.AddRange(options); c.SelectedIndex = 0; Place(c, x, 68, w, 30);
    }
    public Lab()
    {
        Text = "LiteCUA  ·  双屏输入测试"; DoubleBuffered = true; AutoScaleMode = AutoScaleMode.None;
        FormBorderStyle = FormBorderStyle.FixedSingle; MaximizeBox = false; TopMost = true;
        BackColor = Color.FromArgb(245, 246, 251); ForeColor = ink; Font = Face(14);
        StartPosition = FormStartPosition.Manual;
        var screen = Screen.PrimaryScreen!.WorkingArea;
        ClientSize = new Size(U(644), U(679)); Location = new(screen.Left + U(48), screen.Top + Math.Max(0, (screen.Height - Height) / 2));
        Options(mode, TouchpadSlide.Supported ? ["触控板滑动", "连续打字", "自动滑动"] : ["触控板滑动", "连续打字"], 24, 143);
        mode.SelectedIndexChanged += (_, _) => {
            tip = mode.SelectedIndex == 2 ? "自动滑动会在面板内移动系统指针。按 Esc 或切换到其他窗口即可停止。" : "";
            Invalidate();
        };
        Options(duration, ["约 10 秒", "约 30 秒"], 180, 119);
        diagnostics.Text = "详细诊断"; diagnostics.ForeColor = dim; diagnostics.Font = Face(13); Place(diagnostics, 318, 67, 106, 29);
        help.SetToolTip(diagnostics, "记录触控板上报、系统移动和补偿次数。起笔前多等 1.1 秒，收笔后多等 0.75 秒。");
        diagnostics.CheckedChanged += (_, _) => Invalidate();
        ButtonStyle(open, "打开工作屏", 24, 604, 136, Color.White, ink, () => BeginRun(false, true));
        ButtonStyle(close, "关闭工作屏", 170, 604, 136, Color.White, ink, () => BeginRun(false, false, true));
        close.Enabled = false;
        ButtonStyle(start, "开始", 24, 558, 136, purple, Color.White, () => BeginRun(false));
        ButtonStyle(fresh, "换新画布", 170, 558, 110, Color.White, ink, () => BeginRun(true));
        ButtonStyle(stop, "结束本轮", 290, 558, 110, Color.FromArgb(255, 230, 233), Color.FromArgb(165, 39, 62), () => trial.Cancel("已手动结束"));
        ButtonStyle(copy, "复制诊断", 422, 558, 100, Color.White, ink, () =>
        {
            try { Clipboard.SetText(Summary()); tip = "诊断已复制"; } catch { tip = "剪贴板正忙"; }
            Invalidate();
        });
        ButtonStyle(logs, "记录", 532, 558, 88, Color.White, ink, () => Process.Start(new ProcessStartInfo(Trial.Logs) { UseShellExecute = true }));
        stop.Enabled = false; copy.Enabled = false;
        edit.Multiline = true; edit.WordWrap = true; edit.ScrollBars = ScrollBars.Vertical; edit.BorderStyle = BorderStyle.None;
        edit.PlaceholderText = "可以直接在这里打字、选字、退格。内容不会写入诊断。";
        edit.Font = Face(16); edit.ForeColor = ink;
        edit.Leave += (_, _) => { if (trial is { Active: true } t && t.Motion.Phase >= 0) t.Losses++; };
        Place(edit, 38, 245, 573, 60);
        clock.Tick += (_, _) =>
        {
            if (!trial.Active && !trial.IsOpen && close.Enabled)
            {
                open.Enabled = true; close.Enabled = false; trial.ScreenState = "主屏";
                trial.Status = "工作屏已关闭"; trial.Detail = "点击开始可重新打开"; clock.Stop();
            }
            Invalidate();
        }; KeyPreview = true;
        KeyDown += (_, e) =>
        {
            if (e.KeyCode == Keys.Escape)
            {
                if (trial.Active) trial.Exit("Esc 已退出");
                else if (trial.IsOpen) BeginRun(false, false, true);
                e.SuppressKeyPress = true;
            }
        };
        FormClosing += (_, e) =>
        {
            if (trial.Active || trial.IsOpen)
            {
                e.Cancel = true; quitting = true;
                if (trial.Active) trial.Exit("正在退出");
                else BeginRun(false, false, true);
            }
        };
        trial.Status = "准备就绪"; trial.Detail = "点击开始，倒数 3 秒时按提示操作。";
    }
    string Summary() => trial.Summary();
    async void BeginRun(bool blank, bool onlyOpen = false, bool shut = false) => await RunOnce(blank,onlyOpen,shut);
    async Task RunOnce(bool blank = false, bool onlyOpen = false, bool shut = false)
    {
        if (trial.Active) return;
        tip = "";
        if (!onlyOpen && !shut) run++;
        var t = trial; bool sample = diagnostics.Checked, typing = mode.SelectedIndex == 1; int seconds = duration.SelectedIndex == 1 ? 30 : 10;
        open.Enabled = close.Enabled = start.Enabled = fresh.Enabled = mode.Enabled = duration.Enabled = diagnostics.Enabled = copy.Enabled = false;
        stop.Enabled = !shut; clock.Interval = 95; clock.Start(); Invalidate();
        t.Active = true;
        try
        {
            if (shut) await Task.Run(t.CloseScreen);
            else {
                var area = RectangleToScreen(ClientRectangle);
                area.Inflate(-U(32), -U(50));
                var slide = mode.SelectedIndex == 2 ? new TouchpadSlide(Handle, area) : null;
                await Task.Run(() => t.Run(blank, sample, typing, seconds, () => Invoke(() => { Activate(); edit.Focus(); }), onlyOpen, slide));
            }
        }
        catch (Exception e) { t.Exit("正在退出"); t.Active = false; t.Status = "测试已停止"; t.Detail = e.Message; }
        if (!t.IsOpen) clock.Stop(); else clock.Interval = 600;
        open.Enabled = !t.IsOpen; close.Enabled = t.IsOpen;
        if (run > 0) start.Text = "再画一轮";
        start.Enabled = fresh.Enabled = mode.Enabled = duration.Enabled = diagnostics.Enabled = copy.Enabled = true;
        stop.Enabled = false; copy.Enabled = t.Name != ""; Invalidate(); if (quitting && !t.IsOpen) Close();
    }
    protected override void OnPaint(PaintEventArgs e)
    {
        var g = e.Graphics; g.SmoothingMode = SmoothingMode.AntiAlias;
        void Txt(string text, int x, int y, int width, int height, int size, Color color, bool bold = false, bool right = false)
        {
            using var f = Face(size, bold);
            TextRenderer.DrawText(g, text, f, new Rectangle(U(x), U(y), U(width), U(height)), color,
                TextFormatFlags.NoPadding | TextFormatFlags.VerticalCenter | TextFormatFlags.SingleLine | TextFormatFlags.EndEllipsis |
                (right ? TextFormatFlags.Right : TextFormatFlags.Left));
        }
        void Box(int y, int height, Color color)
        {
            using var p = new GraphicsPath(); int d = U(18), x = U(24), w = U(596); y = U(y); height = U(height);
            p.AddArc(x, y, d, d, 180, 90); p.AddArc(x + w - d, y, d, d, 270, 90);
            p.AddArc(x + w - d, y + height - d, d, d, 0, 90); p.AddArc(x, y + height - d, d, d, 90, 90); p.CloseFigure();
            using var brush = new SolidBrush(color); g.FillPath(brush, p);
        }
        var t = trial; var m = t?.Motion; int phase = m?.Phase ?? -1;
        bool active = t?.Active == true;
        Txt("双屏输入测试", 24, 15, 272, 38, 23, ink, true);
        Txt($"LiteCUA   /   {trial.Build}    ·    {t?.ScreenState ?? "主屏"}", 295, 18, 325, 33, 13, dim, false, true);
        Txt(run > 0 ? $"第 {run} 轮" : "Windows  画图", 438, 66, 182, 30, 13, dim, false, true);
        Box(112, 102, Color.FromArgb(232, 231, 255));
        Txt(t?.Status ?? "准备就绪", 42, 122, 422, 40, 24, purple, true);
        Txt(t?.Detail ?? (mode.SelectedIndex == 1 ? "点击开始，倒数 3 秒时在下方输入文字。" : "点击开始，倒数 3 秒时开始单指左右滑动。"), 42, 162, 558, 33, 16, ink);
        if (phase >= 0) Txt($"{m!.Parts[phase].Time / 1000.0:0.0} s", 460, 122, 139, 42, 21, purple, true, true);
        Box(230, 90, Color.White);
        Txt($"光标  {m?.Shape ?? "—"}", 24, 330, 165, 32, 14, ink, true);
        Txt($"输入区失焦  {t?.Losses ?? 0} 次", 195, 330, 178, 32, 14, ink);
        Txt(m?.Front == true ? "画图曾进入前台" : $"输入路径  {t?.Route ?? "自动"}", 370, 330, 250, 32, 14, dim, false, true);
        Box(368, 172, Color.White);
        int[] xs = [40, 126, 215, 300, 414, 513]; int[] widths = [80, 67, 65, 96, 80, 90];
        string[] hdr = ["阶段", "时长", "移动", "最长静止", "忙碌", "隐藏"];
        for (int i = 0; i < 6; i++) Txt(hdr[i], xs[i], 373, widths[i], 29, 13, dim, false, i > 0);
        var list = m?.Parts ?? new Motion().Parts;
        for (int j = 0; j < 4; j++)
        {
            var s = list[j]; int y = 403 + j * 32;
            string[] cells = [s.Name, $"{s.Time / 1000.0:0.0} s", $"{s.Moves}", $"{s.Longest} ms", $"{s.Wait} ms", $"{s.Hidden} ms"];
            for (int i = 0; i < 6; i++) Txt(i > 0 && s.Time == 0 ? "—" : cells[i], xs[i], y, widths[i], 31, 14,
                i == 4 && s.Wait > 0 ? Color.Firebrick : active && phase == j ? purple : ink, active && phase == j, i > 0);
        }
        Txt("Esc 紧急退出   ·   本轮结束后保留工作屏", 311, 605, 309, 34, 13, dim, false, true);
        Txt(tip != "" ? tip : diagnostics.Checked ? "详细诊断会记录触控板与补偿次数，起笔前和收笔后合计多等约 2 秒。" : "换新画布会另开一张图并开始测试。静止时间包括主动停手。", 24, 646, 596, 26, 12, dim);
    }
}
