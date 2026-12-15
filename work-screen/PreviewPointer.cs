using System.Drawing.Drawing2D;
using System.IO.MemoryMappedFiles;
using System.Runtime.InteropServices;

namespace LiteControl;

internal enum PointerPhase { Hidden, Move, Down, Drag, Up, Scroll }

[StructLayout(LayoutKind.Sequential)]
internal readonly record struct PointerSample(long Updated, long Gesture, long Pulse,
    int X, int Y, PointerPhase Phase, bool Dragging)
{
    internal bool Held => Phase is PointerPhase.Down or PointerPhase.Drag;
    internal bool Visible(long now) => Phase != PointerPhase.Hidden && now >= Updated &&
        now - Updated < (Held ? 1800 : 1200);
}

// A preview can run in another process while the serial command pipe is
// occupied by a long drag. Share only the latest virtual-display point.
internal sealed class PointerChannel : IDisposable
{
    readonly MemoryMappedFile mapping;
    readonly MemoryMappedViewAccessor view;
    internal PointerChannel(string label)
    {
        mapping = MemoryMappedFile.CreateOrOpen(@"Local\LitePointer-v1-" + label, 128);
        view = mapping.CreateViewAccessor(0, 128);
    }
    internal void Write(PointerSample sample)
    {
        int serial = view.ReadInt32(0) | 1;
        view.Write(0, serial);
        Thread.MemoryBarrier();
        view.Write(8, ref sample);
        Thread.MemoryBarrier();
        view.Write(0, unchecked(serial + 1));
    }
    internal PointerSample Read()
    {
        int serial = view.ReadInt32(0);
        if ((serial & 1) != 0) return default;
        Thread.MemoryBarrier();
        view.Read<PointerSample>(8, out var sample);
        Thread.MemoryBarrier();
        return serial == view.ReadInt32(0) ? sample : default;
    }
    public void Dispose() { view.Dispose(); mapping.Dispose(); }
}

internal sealed class PointerMotion
{
    readonly Queue<(PointF point, long time)> trail = new();
    PointF from, end;
    long started, duration;
    PointerSample current;
    internal PointF Tip { get; private set; }
    internal bool Moving(long now) => now < started + duration || now - current.Pulse < 300 ||
        trail.Count != 0 || now - current.Updated > 930;
    internal void Reset()
    {
        current = default;
        trail.Clear();
        duration = 0;
    }
    internal void Update(PointerSample next, PointF destination, long now)
    {
        bool fresh = !current.Visible(now);
        if (fresh || end != destination || current.Gesture != next.Gesture)
        {
            if (fresh || !next.Dragging || current.Gesture != next.Gesture) trail.Clear();
            else if (Tip != destination)
            {
                trail.Enqueue((Tip,now));
                while (trail.Count > 10) trail.Dequeue();
            }
            from = Tip;
            end = destination;
            started = now;
            duration = fresh || next.Dragging ? 0 : next.Held ? 55 : 88;
        }
        current = next;
        while (trail.Count > 0 && now - trail.Peek().time > 160) trail.Dequeue();
        float u = duration == 0 ? 1 : Math.Clamp((now - started)/(float)duration, 0, 1);
        float progress = u * u * (3 - 2 * u);
        Tip = u == 1 ? end : new(from.X + (end.X - from.X)*progress, from.Y + (end.Y - from.Y)*progress);
    }
    internal void Draw(Graphics graphics, PointF tip, float scale, long now, bool arrow = true)
    {
        if (!current.Visible(now)) return;
        var saved = graphics.Save();
        graphics.SmoothingMode = SmoothingMode.AntiAlias;
        graphics.TranslateTransform(tip.X, tip.Y);
        graphics.ScaleTransform(scale, scale);
        float fade = current.Held ? 1 : Math.Clamp((1200 - (now - current.Updated))/270f, 0, 1);
        Color Teal(int alpha) => Color.FromArgb((int)(alpha * fade), 0, 153, 140);
        using var tail = new Pen(Teal(160), 2.6f) { StartCap = LineCap.Round, EndCap = LineCap.Round };
        PointF? previous = null;
        foreach (var (p,time) in trail)
        {
            var local = new PointF((p.X - Tip.X)/scale,(p.Y - Tip.Y)/scale);
            if (previous is PointF old)
            {
                tail.Color = Teal((int)(170 * Math.Clamp(1 - (now - time)/160f,0,1)));
                graphics.DrawLine(tail, old, local);
            }
            previous = local;
        }
        if (previous is PointF last) graphics.DrawLine(tail,last,PointF.Empty);
        float pulse = current.Pulse == 0 ? 1 : Math.Clamp((now-current.Pulse)/300f,0,1);
        if (pulse < 1 || current.Held)
        {
            float radius = current.Held ? 8 : 8 + 14*pulse;
            using var rim = new Pen(Teal(current.Held ? 216 : (int)(210*(1-pulse))), 2f);
            using var inside = new SolidBrush(Teal(current.Held ? 64 : (int)(42*(1-pulse))));
            graphics.FillEllipse(inside,-radius,-radius,2*radius,2*radius);
            graphics.DrawEllipse(rim,-radius,-radius,2*radius,2*radius);
        }
        if (!arrow)
        {
            using var ring = new Pen(Teal(190),1.6f);
            graphics.DrawEllipse(ring,-11,-11,22,22);
        }
        else
        {
            if (current.Held) graphics.ScaleTransform(.88f,.88f);
            PointF[] shape = [new(0,0), new(1,17), new(5,13), new(9,21), new(12,19.5f), new(8,12), new(14,12)];
            using var shadow = new Pen(Color.FromArgb((int)(190*fade),20,35,50),3.6f){ LineJoin=LineJoin.Round };
            using var rim = new Pen(Color.FromArgb((int)(255*fade),Color.White),1.4f){ LineJoin=LineJoin.Round };
            using var fill = new SolidBrush(current.Held ? Color.FromArgb((int)(255*fade),0,94,96) : Teal(255));
            graphics.DrawPolygon(shadow,shape);
            graphics.FillPolygon(fill,shape);
            graphics.DrawPolygon(rim,shape);
        }
        graphics.Restore(saved);
    }
}
