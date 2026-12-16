using System.Runtime.InteropServices;
using System.Diagnostics;

sealed class Motion
{
    [StructLayout(LayoutKind.Sequential)] struct Info { public int size, flags; public nint handle; public Point pos; }
    [DllImport("user32")] static extern bool GetCursorInfo(ref Info c);
    [DllImport("user32", EntryPoint = "LoadCursorW")] static extern nint LoadCursor(nint module, nint id);
    [DllImport("user32")] static extern short GetAsyncKeyState(int key);
    [DllImport("user32")] static extern nint GetForegroundWindow();
    [DllImport("user32")] static extern uint GetWindowThreadProcessId(nint h, out uint pid);
    public sealed class Slice(string name)
    {
        public readonly string Name = name;
        public int Moves, Longest, Wait, Hidden, Time;
        public int Last = -1;
        public override string ToString() => $"{Name}   {Time / 1000.0:0.0}s   移动 {Moves} 次   最长间隔 {Longest} ms   忙碌 {Wait} ms   隐藏 {Hidden} ms";
    }
    public Slice[] Parts = { new("起笔前"), new("画圈中"), new("收笔后"), new("关屏后") };
    public volatile int Phase = -1;
    public volatile string Shape = "就绪";
    public volatile bool Front;
    public string Snapshot() => string.Join(Environment.NewLine, Parts.AsEnumerable());
    public void Watch(int paint, CancellationToken cancel, Action<string> abort)
    {
        var known = new Dictionary<nint, string>();
        foreach (var (id, name) in new[] { (32512, "箭头"), (32513, "文本"), (32514, "忙碌"), (32650, "后台忙碌"), (32649, "手形") }) known[LoadCursor(0, id)] = name;
        var sw = Stopwatch.StartNew();
        Point? prev = null;
        int last = 0, old = -1;
        while (!cancel.WaitHandle.WaitOne(7))
        {
            if (GetAsyncKeyState(27) < 0) { abort("Esc 已结束测试"); return; }
            int now = (int)sw.ElapsedMilliseconds;
            if (now > 76000) { abort("已超时，测试结束"); return; }
            int i = Phase;
            if (i < 0) continue;
            if (i < 3)
            {
                GetWindowThreadProcessId(GetForegroundWindow(), out uint fg);
                if (fg == paint) Front = true;
            }
            Info c = new() { size = Marshal.SizeOf<Info>() };
            if (!GetCursorInfo(ref c)) continue;
            int dt = i == old ? now - last : 0;
            old = i; last = now;
            Shape = (c.flags & 1) == 0 ? "隐藏" : known.GetValueOrDefault(c.handle, "其他");
            var s = Parts[i];
            s.Time += dt;
            if (Shape.Contains("忙碌")) s.Wait += dt;
            if (Shape == "隐藏") s.Hidden += dt;
            if (prev.HasValue && prev.Value != c.pos) s.Moves++;
            if (!prev.HasValue || prev.Value != c.pos || s.Last < 0) s.Last = now;
            s.Longest = Math.Max(s.Longest, now - s.Last);
            prev = c.pos;
        }
    }
}
