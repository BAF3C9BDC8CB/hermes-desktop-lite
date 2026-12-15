using System.Text.Json;
using System.Runtime.InteropServices;
using System.Text;

internal sealed class Fixture : Form
{
    [DllImport("user32")] static extern bool ShowWindow(nint h, int command);
    [DllImport("user32")] static extern int GetWindowLongW(nint h, int index);
    readonly TextBox edit = new() { AccessibleName = "ProbeField" };
    readonly Button button = new() { AccessibleName = "TestButton", Text = "Count" };
    readonly System.Windows.Forms.Timer timer = new() { Interval = 65 };
    readonly StringBuilder posted = new();
    readonly PointerProbe pointer = new();
    int penDown, penUp, penMoves, activations, deactivations;
    int downs, ups, moves, clicks, wheel, changes;
    int minY = int.MaxValue, maxY, lastX, lastY;
    bool dirty = true;
    readonly string folder;
    static bool activatable, primary, underPointer;
    protected override bool ShowWithoutActivation => !primary;
    protected override CreateParams CreateParams { get { var cp = base.CreateParams; if (!activatable) cp.ExStyle |= 0x08000000; return cp; } }
    [STAThread]
    static void Main(string[] args)
    {
        if (args.Contains("--system-dpi")) Application.SetHighDpiMode(HighDpiMode.SystemAware);
        else ApplicationConfiguration.Initialize();
        activatable = args.Contains("--activatable");
        primary = args.Contains("--primary");
        underPointer = args.Contains("--under-pointer");
        Application.Run(new Fixture(args[0]));
    }
    Fixture(string dir)
    {
        folder = dir;
        StartPosition = FormStartPosition.Manual;
        FormBorderStyle = FormBorderStyle.None;
        ShowInTaskbar = primary;
        bool pointerMode = Environment.GetCommandLineArgs().Contains("--pointer-mode");
        Point origin = pointerMode ? Cursor.Position : default;
        var endpoint = new Point(260,206);
        TopMost = pointerMode;
        Text = "Lite Control · local test fixture";
        BackColor = Color.FromArgb(23, 48, 72);
        DoubleBuffered = true;
        Bounds = new Rectangle(primary ? 80 : Screen.PrimaryScreen.WorkingArea.Right - 502, 80, 470, 360);
        if (primary && underPointer)
        {
            var point = Cursor.Position;
            Location = new Point(point.X - 180, point.Y - 192);
        }
        Activated += (_, _) => { activations++; dirty = true; };
        Deactivate += (_, _) => { deactivations++; dirty = true; };
        Controls.Add(edit); Controls.Add(button);
        LayoutControls();
        edit.TextChanged += (_, _) => { changes++; dirty = true; };
        button.Click += (_, _) => { clicks++; dirty = true; };
        LocationChanged += (_, _) => dirty = true;
        Resize += (_, _) => { LayoutControls(); dirty = true; };
        var timeout = DateTime.UtcNow.AddMinutes(15);
        timer.Tick += (_, _) =>
        {
            if (File.Exists(Path.Combine(folder, "close")) || DateTime.UtcNow > timeout)
            {
                if (pointerMode && Cursor.Position == PointToScreen(endpoint)) Cursor.Position = origin;
                Close(); return;
            }
            if (pointerMode) dirty = true;
            var freeze = Path.Combine(folder, "freeze");
            if (File.Exists(freeze))
            {
                File.Delete(freeze);
                Thread.Sleep(8000);
                File.WriteAllText(Path.Combine(folder, "responsive"), "ready");
            }
            var placement = Path.Combine(folder, "placement");
            if (File.Exists(placement))
            {
                var mode = File.ReadAllText(placement).Trim();
                File.Delete(placement);
                ShowWindow(Handle, mode switch { "min" => 7, "max" => 3, _ => 4 });
                dirty = true;
            }
            var offset = Path.Combine(folder, "offset");
            if (File.Exists(offset)) { File.Delete(offset); Left -= 180; dirty = true; }
            var move = Path.Combine(folder, "shift");
            if (File.Exists(move)) { File.Delete(move); Left -= 12; dirty = true; }
            if (!Visible) ShowWindow(Handle, 4);
            if (primary && File.Exists(Path.Combine(folder, "sample-pointer")) && pointer.Read(this)) dirty = true;
            if (!dirty) return;
            dirty = false;
            var path = Path.Combine(folder, "state.json");
            var text = JsonSerializer.Serialize(new
            {
                pid = Environment.ProcessId,
                window = (long)Handle,
                x = Left,
                y = Top,
                width = Width,
                height = Height,
                placement = WindowState.ToString(),
                atOrigin = pointerMode && Cursor.Position == origin,
                atEndpoint = pointerMode && Cursor.Position == PointToScreen(endpoint),
                edit = edit.Text,
                posted = posted.ToString(),
                penDown, penUp, penMoves, activations, deactivations,
                pointerSamples = pointer.Samples, pointerVisible = pointer.Visible,
                noActivate = (GetWindowLongW(Handle, -20) & 0x08000000) != 0,
                changes,
                downs,
                ups,
                moves,
                clicks,
                wheel,
                minY,
                maxY,
                lastX,
                lastY
            });
            File.WriteAllText(path + ".new", text);
            File.Move(path + ".new", path, true);
        };
        timer.Start();
    }
    void LayoutControls()
    {
        edit.SetBounds(20, 16, Width - 160, 42);
        button.SetBounds(Width - 126, 16, 100, 42);
    }
    protected override void OnPaint(PaintEventArgs e)
    {
        e.Graphics.FillRectangle(Brushes.LightSeaGreen, 12, 100, Width - 24, Height - 115);
        // An upper-left crop still contains the edit field, but loses this marker.
        e.Graphics.FillRectangle(Brushes.Lime, Width * 82 / 100, Height * 79 / 100, Width / 10, Height / 10);
        e.Graphics.DrawString("ScreenLab  |  Background input", Font, Brushes.White, 16, 65);
        e.Graphics.DrawString($"Wheel {wheel}     Moves {moves}", Font, Brushes.Black, 24, 110);
    }
    protected override void WndProc(ref Message m)
    {
        if (m.Msg == 0x7d) dirty = true;
        if (!activatable && m.Msg is (0x21 or 0x24B)) { m.Result = 3; return; }
        if (m.Msg is 0x245 or 0x246 or 0x247)
        {
            if (m.Msg == 0x246) penDown++;
            if (m.Msg == 0x247) penUp++;
            if (m.Msg == 0x245) penMoves++;
            dirty = true;
            return;
        }
        if (m.Msg == 0x102) { posted.Append((char)(int)m.WParam); dirty = true; return; }
        if (m.Msg is 0x201 or 0x202 or 0x200 or 0x20a)
        {
            int x = (short)m.LParam.ToInt64(), y = (short)(m.LParam.ToInt64() >> 16);
            if (m.Msg == 0x201) downs++;
            if (m.Msg == 0x202) { ups++; lastX = x; lastY = y; }
            if (m.Msg == 0x200 && m.WParam == 1) { moves++; minY = Math.Min(minY, y); maxY = Math.Max(maxY, y); }
            if (m.Msg == 0x20a) { wheel += (short)(m.WParam.ToInt64() >> 16) / 120; lastX = x; lastY = y; }
            dirty = true; Invalidate(); return;
        }
        base.WndProc(ref m);
    }
}
